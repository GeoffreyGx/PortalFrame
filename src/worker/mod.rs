//! The camera worker thread. It owns the libgphoto2 camera handle and does all
//! camera I/O, so the UI never blocks. The UI sends [`Cmd`]s and receives [`Msg`]s;
//! live-view frames go through a single-slot mailbox ([`Shared::live_frame`]) so a
//! busy UI can never make them pile up in memory.
//!
//! Layout: this file = protocol, main loop, connection, settings, live view, focus.
//! `shoot.rs` = sequences, capture, bulb, HDR, saving. `discovery.rs` = Wi-Fi scan.

mod discovery;
mod shoot;

pub use discovery::discover_wifi;

use crate::gp::{self, CamPath, Camera, ConfigNode, DetectedCamera, Event, Value, WidgetKind};
use crate::imaging::{self, Analyzed, RgbImage};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Protocol
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum ConnectTarget {
    /// First camera libgphoto2 finds.
    Auto,
    /// A specific camera from autodetect.
    Port(DetectedCamera),
    /// PTP/IP over Wi-Fi / Ethernet.
    Wifi(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SaveTarget {
    Computer,
    Card,
    Both,
}

#[derive(Clone, Debug)]
pub struct SaveOptions {
    /// Final folder (base folder + resolved subfolder)
    pub dir: PathBuf,
    /// File-name template, see `naming`
    pub file_template: String,
    pub target: SaveTarget,
    /// Shot counter to continue from
    pub seq: u32,
    pub session: u32,
}

#[derive(Clone, Debug)]
pub struct Sequence {
    pub delay: Duration,
    /// 0 = until stopped
    pub count: u32,
    pub interval: Duration,
    pub shot: Shot,
}

#[derive(Clone, Debug)]
pub enum Shot {
    Normal,
    Bulb(Duration),
    Bracket(BracketSpec),
}

#[derive(Clone, Debug)]
pub struct BracketSpec {
    pub shots: u32,
    /// EV between frames
    pub step: f64,
    /// Longest shutter speed allowed (seconds), Manual mode
    pub cap: Option<f64>,
    /// Pause between frames
    pub gap: Duration,
    pub merge: bool,
    pub merge_full: bool,
}

pub enum Cmd {
    Detect,
    Connect(ConnectTarget),
    /// Abandon a connection attempt that is still running
    CancelConnect,
    Disconnect,
    LiveView(bool),
    SetConfig(String, Value),
    RefreshConfig,
    Shoot(Sequence),
    Stop,
    /// Run autofocus once (press + automatic release)
    Autofocus,
    /// AF button pressed / released (holding = keep the half-press, e.g. AI Servo tracking)
    AfPress,
    AfRelease,
    /// Manual-focus drive while a button is held ("Near 1".."Far 3"), None = released
    FocusHold(Option<String>),
    Save(SaveOptions),
    Quit,
}

#[derive(Clone, Debug)]
pub struct SeqProgress {
    pub taken: u32,
    pub count: u32,
    pub next_at: Option<Instant>,
    pub bulb: Option<(Instant, Instant)>,
    /// HDR: (frame being shot, frames in bracket)
    pub bracket: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

pub struct Frame {
    pub rgb: RgbImage,
    pub analyzed: Analyzed,
}

pub enum Msg {
    Detected(Vec<DetectedCamera>),
    Connecting,
    Connected(String),
    Disconnected(Option<String>),
    Config(ConfigNode),
    /// One setting changed on the camera body (dial, button).
    Patch(String, Value),
    /// Current exposure mode (sent on connect and on every change).
    Mode(String),
    /// The exposure mode changed (mode dial): show the on-screen flash.
    ModeChanged(String),
    /// Live view was switched off by the worker (camera stopped delivering frames).
    LiveStopped,
    /// Picture to review, its name, and where it was saved (for the HDR view)
    Review(Box<Frame>, String, Option<PathBuf>),
    /// EXIF orientation (1-8) of the newest shot, for live-view auto-rotation
    ShotOrientation(u8),
    /// Camera roll in degrees from the Canon live-view data (patched libgphoto2)
    LevelRoll(f32),
    Saved(PathBuf),
    Seq(Option<SeqProgress>),
    /// Shot counter advanced (persisted by the UI)
    Counter(u32),
    WifiFound(Vec<(String, String)>),
    Log(Level, String),
}

/// State shared with the UI without going through the command queue.
pub struct Shared {
    pub mask: AtomicBool,
    pub hi: AtomicU8,
    pub lo: AtomicU8,
    pub release_macos: AtomicBool,
    /// Keep the camera's own LCD showing live view too (Canon "TFT + PC")
    pub camera_lcd: AtomicBool,
    pub peak: AtomicBool,
    pub peak_level: AtomicU8,
    pub peak_color: AtomicU32,
    /// Level overlay shown: poll the camera's tilt angle quickly during live view
    pub level: AtomicBool,
    /// Clipping-overlay colours (RGB packed as 0x00RRGGBB): highlights, shadows
    pub clip_hot: AtomicU32,
    pub clip_cold: AtomicU32,
    /// Latest live-view frame. Overwritten, never queued: a stalled UI (e.g. a native
    /// file dialog open) costs one frame of memory, not hundreds.
    pub live_frame: Mutex<Option<Frame>>,
}

impl Shared {
    /// Clipping-overlay colours `[highlights, shadows]`.
    pub fn clip_colors(&self) -> [egui::Color32; 2] {
        [&self.clip_hot, &self.clip_cold].map(|c| {
            let [_, r, g, b] = c.load(Ordering::Relaxed).to_be_bytes();
            egui::Color32::from_rgb(r, g, b)
        })
    }

    pub fn set_clip_colors(&self, hot: [u8; 3], cold: [u8; 3]) {
        let pack = |[r, g, b]: [u8; 3]| u32::from_be_bytes([0, r, g, b]);
        self.clip_hot.store(pack(hot), Ordering::Relaxed);
        self.clip_cold.store(pack(cold), Ordering::Relaxed);
    }

    pub fn take_live_frame(&self) -> Option<Frame> {
        self.live_frame.lock().ok()?.take()
    }
}

/// Settings that hold the exposure mode, per brand.
pub const MODE_KEYS: &[&str] = &["autoexposuremode", "autoexposuremodedial", "expprogram", "exposureprogram"];

/// Read-only setting added by PortalFrame's libgphoto2 patch: the non-image blocks
/// of the last Canon live-view frame as `evf <type>:<hex> ... | evt <code>:<hex> ...`.
pub const CANON_EXTRA: &str = "pfeosextra";

/// Canon SetRequestRollingPitchingLevel (PTP 0x913E) through libgphoto2's generic
/// "opcode" setting. The parameter is 0 to START and 1 to stop (EDSDK's
/// RequestRollPitchLevel; confirmed in EOS Utility's own log with an EOS 760D).
pub const LEVEL_START: &str = "0x913E,0x0";
pub const LEVEL_STOP: &str = "0x913E,0x1";

/// Roll and pitch (degrees, -180..180) from block 0x10 of the Canon live-view data:
/// a status word (0 = no reading yet), a flag word, then roll and pitch in hundredths
/// of a degree (0..36000). Seen on an EOS R6 Mark III and an EOS 760D (roll only:
/// its pitch stays 0). The block appears once 0x913E,0 has been sent.
fn canon_level(extra: &str) -> Option<(f32, f32)> {
    let evf = extra.split('|').next()?.trim().strip_prefix("evf")?;
    let hex = evf.split_whitespace().find_map(|b| b.strip_prefix("10:"))?;
    let bytes: Vec<u8> =
        (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    let word = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    if word(0)? == 0 {
        return None; // first frame after the request: sensor not read yet
    }
    let deg = |h: u32| {
        let d = (h % 36000) as f32 / 100.0;
        if d > 180.0 { d - 360.0 } else { d }
    };
    Some((deg(word(8)?), deg(word(12)?)))
}

/// Parse libgphoto2's `PTP Property d105 changed, "autoexposuremode" to "AV"`.
fn parse_prop_event(s: &str) -> Option<(String, String)> {
    let rest = s.split_once("changed, \"")?.1;
    let (name, rest) = rest.split_once('"')?;
    let value = rest.split_once(" to \"")?.1.strip_suffix('"')?;
    Some((name.to_string(), value.to_string()))
}

// ---------------------------------------------------------------------------
// Worker state
// ---------------------------------------------------------------------------

struct SeqState {
    spec: Sequence,
    taken: u32,
    next_at: Instant,
    bulb_end: Option<(Instant, Instant)>,
}

/// Everything tied to one camera connection. Replaced wholesale on (dis)connect,
/// so nothing leaks from one camera/session into the next.
#[derive(Default)]
struct Session {
    config: Option<ConfigNode>,
    live: bool,
    seq: Option<SeqState>,
    /// Files announced by the camera while we were doing something else
    pending_files: Vec<CamPath>,
    /// Manual focus drive while a button is held: (step, next drive, started)
    focus_hold: Option<(String, Instant, Instant)>,
    /// AF half-press: (pressed at, released at)
    af: Option<(Instant, Option<Instant>)>,
    /// Camera-LCD routing applied for the current live-view run
    lcd_applied: Option<bool>,
    /// Exposure mode and the last value seen for each mode setting
    mode: String,
    mode_vals: HashMap<String, String>,
    mode_poll_unsupported: bool,
    /// Shutter speed to put back after a bulb sequence: (setting, value)
    restore_shutter: Option<(&'static str, String)>,
    fails: u32,
    warned_card_only: bool,
    /// Last read of the tilt angle for the level overlay
    last_level: Option<Instant>,
    /// Canon level request (PTP 0x913E) sent for this live-view run
    level_requested: bool,
}

pub struct Worker {
    rx: Receiver<Cmd>,
    tx: Sender<Msg>,
    ui: egui::Context,
    shared: Arc<Shared>,
    cam: Option<Camera>,
    s: Session,
    save: SaveOptions,
    shot_no: u32,
    cfg_dirty: bool,
    refresh_now: bool,
    last_cfg: Instant,
    last_mode_check: Instant,
    /// Connection attempt running on its own thread (so it can be cancelled)
    connecting: Option<(ConnectTarget, Receiver<gp::Result<gp::SendCamera>>)>,
    /// Commands received during a long blocking operation (bracket, bulb download)
    deferred: Vec<Cmd>,
}

pub fn spawn(ui: egui::Context, shared: Arc<Shared>, save: SaveOptions) -> (Sender<Cmd>, Receiver<Msg>, Sender<Msg>) {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (msg_tx, msg_rx) = std::sync::mpsc::channel();
    let extra = msg_tx.clone();
    std::thread::Builder::new()
        .name("camera".into())
        .spawn(move || {
            let mut w = Worker {
                rx: cmd_rx,
                tx: msg_tx,
                ui,
                shared,
                cam: None,
                s: Session::default(),
                shot_no: save.seq,
                save,
                cfg_dirty: false,
                refresh_now: false,
                last_cfg: Instant::now(),
                last_mode_check: Instant::now(),
                connecting: None,
                deferred: Vec::new(),
            };
            w.run();
        })
        .expect("spawn camera thread");
    (cmd_tx, msg_rx, extra)
}

impl Worker {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ui.request_repaint();
    }

    fn log(&self, l: Level, s: impl Into<String>) {
        self.send(Msg::Log(l, s.into()));
    }

    // ---- main loop -------------------------------------------------------------

    fn run(&mut self) {
        loop {
            // 1. Commands. Block briefly only when there is nothing else to do.
            let first = if self.cam.is_none() {
                let wait = if self.connecting.is_some() { 50 } else { 250 };
                match self.rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                self.rx.try_recv().ok()
            };
            let mut cmds = std::mem::take(&mut self.deferred);
            cmds.extend(first);
            cmds.extend(self.rx.try_iter());
            for c in cmds {
                if matches!(c, Cmd::Quit) {
                    self.disconnect(None);
                    return;
                }
                self.handle(c);
            }
            if self.connecting.is_some() {
                self.poll_connect();
            }
            if self.cam.is_none() {
                continue;
            }
            self.tick_focus();

            // 2. Timer / interval / bulb
            if self.s.seq.is_some() && self.tick_sequence() {
                continue; // exposure in progress: no live view / polling
            }

            // 3. Live view
            if self.s.live {
                self.live_frame();
                self.poll_level();
            }

            // 4. Camera events (physical shutter, dial changes)
            let busy = self.s.live || self.s.seq.is_some();
            self.poll_events(if busy { 1 } else { 100 });

            // 5. Mode dial + settings refresh
            self.watch_mode();
            let since = self.last_cfg.elapsed();
            if self.refresh_now
                || (self.cfg_dirty && since > Duration::from_millis(300))
                || since > Duration::from_secs(if self.s.live { 10 } else { 5 })
            {
                self.refresh_config();
            }
        }
    }

    fn handle(&mut self, c: Cmd) {
        match c {
            Cmd::Detect => {
                self.release_macos();
                match gp::autodetect() {
                    Ok(list) => self.send(Msg::Detected(list)),
                    Err(e) => self.log(Level::Error, format!("Detect failed: {e}")),
                }
            }
            Cmd::Connect(t) => self.connect(t),
            Cmd::CancelConnect => {
                if self.connecting.take().is_some() {
                    self.send(Msg::Disconnected(Some("Connection cancelled".into())));
                }
            }
            Cmd::Disconnect => self.disconnect(None),
            Cmd::LiveView(on) => {
                if self.cam.is_none() {
                    return;
                }
                self.s.live = on;
                self.s.lcd_applied = None;
                self.s.level_requested = false;
                if !on && self.has("viewfinder") {
                    self.set("viewfinder", Value::Int(0)); // Canon: end live view, mirror down
                }
            }
            Cmd::SetConfig(name, v) => {
                self.set(&name, v);
                // Re-read soon either way: on failure this reverts the UI's optimistic value.
                // Debounced, so clicking through values quickly doesn't queue full re-reads.
                self.cfg_dirty = true;
            }
            Cmd::RefreshConfig => self.refresh_now = true,
            Cmd::Shoot(spec) => {
                if self.cam.is_none() {
                    self.send(Msg::Seq(None)); // the UI shows "capturing" until told otherwise
                    return;
                }
                self.s.seq = Some(SeqState { next_at: Instant::now() + spec.delay, spec, taken: 0, bulb_end: None });
                self.report_seq(false);
            }
            Cmd::Stop => {
                if self.s.seq.is_some() {
                    self.end_sequence(Some("Sequence stopped"));
                }
            }
            Cmd::Autofocus => {
                self.af_press();
                if let Some(a) = &mut self.s.af {
                    a.1 = Some(Instant::now());
                }
            }
            Cmd::AfPress => self.af_press(),
            Cmd::AfRelease => {
                if let Some(a) = &mut self.s.af {
                    a.1 = Some(Instant::now());
                }
            }
            Cmd::FocusHold(step) => {
                self.s.focus_hold = None;
                if let Some(step) = step {
                    self.drive_focus(&step);
                    // A click = one step; holding repeats after a short delay
                    let now = Instant::now();
                    self.s.focus_hold = Some((step, now + Duration::from_millis(350), now));
                }
            }
            Cmd::Save(o) => {
                self.shot_no = self.shot_no.max(o.seq);
                self.save = o;
                self.apply_capture_target();
            }
            Cmd::Quit => {}
        }
    }

    // ---- connection --------------------------------------------------------------

    fn release_macos(&self) {
        if self.shared.release_macos.load(Ordering::Relaxed) {
            kill_ptpcamerad();
        }
    }

    /// Connect on a separate thread. libgphoto2 can't interrupt a connection attempt
    /// (Wi-Fi can hang for a long time), so "Cancel" abandons the thread; if it still
    /// succeeds later, the camera is closed again there.
    fn connect(&mut self, t: ConnectTarget) {
        self.disconnect(None);
        self.send(Msg::Connecting);
        let release = self.shared.release_macos.load(Ordering::Relaxed)
            && match &t {
                ConnectTarget::Auto => true,
                ConnectTarget::Port(d) => d.port.starts_with("usb"),
                ConnectTarget::Wifi(_) => false,
            };
        let (tx, rx) = std::sync::mpsc::channel();
        let target = t.clone();
        let ui = self.ui.clone();
        let spawned = std::thread::Builder::new().name("connect".into()).spawn(move || {
            if release {
                kill_ptpcamerad();
            }
            let res = match &target {
                ConnectTarget::Auto => Camera::open(None, None),
                ConnectTarget::Port(d) => Camera::open(Some(&d.model), Some(&d.port)),
                ConnectTarget::Wifi(ip) => {
                    let ip = ip.trim();
                    let port = if ip.starts_with("ptpip:") { ip.to_string() } else { format!("ptpip:{ip}") };
                    Camera::open(Some("PTP/IP Camera"), Some(&port))
                }
            };
            let _ = tx.send(res.map(gp::SendCamera));
            ui.request_repaint();
        });
        match spawned {
            Ok(_) => self.connecting = Some((t, rx)),
            Err(e) => self.send(Msg::Disconnected(Some(format!("Could not start connecting: {e}")))),
        }
    }

    fn poll_connect(&mut self) {
        let Some((_, rx)) = &self.connecting else { return };
        let res = match rx.try_recv() {
            Ok(r) => r.map(|c| c.0),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(gp::Error::other("connection thread ended unexpectedly")),
        };
        let (t, _) = self.connecting.take().unwrap();
        match res {
            Ok(cam) => self.on_connected(t, cam),
            Err(e) => {
                let hint = match (&t, e.code) {
                    (ConnectTarget::Wifi(_), _) => {
                        " — is the camera in remote-control (EOS Utility / PC) Wi-Fi mode and on the same network?"
                    }
                    (_, -105) | (_, -52) => " — no camera found. Is it switched on and connected?",
                    (_, -53) => {
                        " — the USB device is busy. Another program (file manager, photo import, EOS Utility) is holding it."
                    }
                    _ => "",
                };
                self.send(Msg::Disconnected(Some(format!("Connection failed: {e}{hint}"))));
            }
        }
    }

    fn on_connected(&mut self, t: ConnectTarget, mut cam: Camera) {
        self.s = Session::default();
        let cfg = cam.config().ok();
        let model = cfg
            .as_ref()
            .and_then(|c| ["cameramodel", "model"].iter().find_map(|k| c.find(k)))
            .map(|n| n.value.as_text())
            .filter(|m| !m.is_empty())
            .or(match &t {
                ConnectTarget::Port(d) => Some(d.model.clone()),
                _ => None,
            })
            .unwrap_or_else(|| cam.model.clone());
        cam.model = model.clone();
        self.cam = Some(cam);
        self.s.config = cfg;
        // Clear any AF half-press left held by an earlier session (Canon refuses settings otherwise)
        if self.has("cancelautofocus")
            && let Some(cam) = &self.cam
        {
            let _ = cam.set_config("cancelautofocus", &Value::Int(1));
        }
        self.apply_capture_target();
        self.refresh_config();
        self.send(Msg::Connected(model.clone()));
        self.log(Level::Info, format!("Connected to {model}"));
    }

    fn disconnect(&mut self, reason: Option<String>) {
        if self.cam.is_none() {
            return;
        }
        if self.s.seq.is_some() {
            self.end_sequence(None);
        }
        if self.s.live && self.has("viewfinder") {
            self.set("viewfinder", Value::Int(0));
        }
        self.cam = None; // Drop closes the session
        self.s = Session::default();
        self.send(Msg::Seq(None));
        self.send(Msg::Disconnected(reason));
    }

    /// Count failures; drop the camera if it looks gone.
    fn fail(&mut self, what: &str, e: &gp::Error) {
        self.s.fails += 1;
        if e.is_fatal() || self.s.fails >= 8 {
            self.disconnect(Some(format!("Camera lost ({what}: {e})")));
        }
    }

    // ---- settings ------------------------------------------------------------------

    fn has(&self, name: &str) -> bool {
        self.node(name).is_some()
    }

    fn node(&self, name: &str) -> Option<&ConfigNode> {
        self.s.config.as_ref().and_then(|c| c.find(name))
    }

    /// First of `keys` the camera has, with its current value.
    fn value_of(&self, keys: &[&str]) -> String {
        keys.iter().find_map(|k| self.node(k)).map(|n| n.value.as_text()).unwrap_or_default()
    }

    fn set(&mut self, name: &str, v: Value) -> bool {
        // Canon answers "DeviceBusy" both when it is genuinely busy (after a capture,
        // menu open, dial being turned) and when the value is not allowed in the
        // current mode. Release a stuck AF half-press, drain events and re-sync the
        // cached property list between attempts; if it still refuses, it's the mode.
        let mut last = None;
        for attempt in 0..4 {
            let Some(cam) = &self.cam else { return false };
            match cam.set_config(name, &v) {
                Ok(()) => return true,
                Err(e) if e.is_busy() => {
                    last = Some(e);
                    if attempt == 0 && self.has("cancelautofocus") {
                        let _ = cam.set_config("cancelautofocus", &Value::Int(1));
                    }
                    if attempt == 1 {
                        let _ = cam.config(); // refreshes libgphoto2's cached Canon property descriptors
                    }
                    let _ = self.next_event(50 * (attempt + 1));
                }
                Err(e) => {
                    last = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = last {
            let msg = if e.is_busy() {
                format!(
                    "The camera refused {name} = {}: not allowed in the current mode (mode dial / lens / settings), \
                     or the camera is busy (menu open, writing to card).",
                    v.as_text()
                )
            } else {
                format!("Could not set {name} = {}: {e}", v.as_text())
            };
            self.log(Level::Warn, msg);
        }
        false
    }

    fn refresh_config(&mut self) {
        self.last_cfg = Instant::now();
        self.cfg_dirty = false;
        self.refresh_now = false;
        let Some(cam) = &self.cam else { return };
        match cam.config() {
            Ok(c) => {
                self.s.fails = 0;
                self.s.config = Some(c.clone());
                self.send(Msg::Config(c));
                if self.s.live && self.s.lcd_applied.is_some() {
                    // Canon may reset the LCD routing after a capture
                    self.apply_lcd(self.shared.camera_lcd.load(Ordering::Relaxed));
                }
                // Catches a dial change that happened while we were busy
                for k in self.mode_keys_present() {
                    let v = self.value_of(&[k]);
                    self.mode_seen(k, v);
                }
            }
            Err(e) if e.is_busy() => {}
            Err(e) => self.fail("reading settings", &e),
        }
    }

    fn apply_capture_target(&mut self) {
        let Some(n) = self.node("capturetarget").cloned() else {
            if self.cam.is_some() && self.save.target == SaveTarget::Computer && !self.s.warned_card_only {
                self.s.warned_card_only = true;
                self.log(
                    Level::Info,
                    "This camera always writes to its card; PortalFrame downloads a copy of each shot.",
                );
            }
            return;
        };
        let want_card = self.save.target != SaveTarget::Computer;
        let pick = n.choices.iter().find(|c| {
            let c = c.to_lowercase();
            if want_card { c.contains("card") } else { c.contains("ram") }
        });
        if let Some(choice) = pick.cloned()
            && n.value.as_text() != choice
            && self.set("capturetarget", Value::Text(choice.clone()))
            && let Some(n) = self.s.config.as_mut().and_then(|c| c.find_mut("capturetarget"))
        {
            n.value = Value::Text(choice);
        }
    }

    /// True only when we *know* shots land in the camera's RAM. Files are deleted from
    /// the camera after download only then; anything else might be the user's card.
    fn shots_in_ram(&self) -> bool {
        self.node("capturetarget").is_some_and(|n| n.value.as_text().to_lowercase().contains("ram"))
    }

    // ---- live view -------------------------------------------------------------------

    /// Canon: route live view to the PC only, or to the PC *and* the camera's LCD.
    /// libgphoto2 only forces "PC" when the PC bit is missing, so "TFT + PC" sticks.
    fn apply_lcd(&mut self, lcd: bool) {
        let Some(n) = self.node("output").cloned() else { return };
        let want = if lcd { "TFT + PC" } else { "PC" };
        let Some(choice) = n.choices.iter().find(|c| c.eq_ignore_ascii_case(want)).cloned() else { return };
        if n.value.as_text() != choice
            && self.set("output", Value::Text(choice.clone()))
            && let Some(n) = self.s.config.as_mut().and_then(|c| c.find_mut("output"))
        {
            n.value = Value::Text(choice);
        }
    }

    fn live_frame(&mut self) {
        let Some(cam) = &self.cam else { return };
        match cam.capture_preview() {
            Ok(bytes) => {
                self.s.fails = 0;
                let want = self.shared.camera_lcd.load(Ordering::Relaxed);
                if self.s.lcd_applied != Some(want) {
                    self.s.lcd_applied = Some(want);
                    self.apply_lcd(want);
                }
                match imaging::decode_jpeg(&bytes, None) {
                    Ok(rgb) => {
                        let sh = &self.shared;
                        let mut a = imaging::analyze(
                            &rgb,
                            sh.mask.load(Ordering::Relaxed).then(|| sh.clip_colors()),
                            sh.hi.load(Ordering::Relaxed),
                            sh.lo.load(Ordering::Relaxed),
                        );
                        if sh.peak.load(Ordering::Relaxed) {
                            let [r, g, b, al] = sh.peak_color.load(Ordering::Relaxed).to_be_bytes();
                            let col = egui::Color32::from_rgba_unmultiplied(r, g, b, al);
                            a.peak = Some(imaging::peaking(&rgb, sh.peak_level.load(Ordering::Relaxed), col));
                        }
                        if let Ok(mut slot) = sh.live_frame.lock() {
                            *slot = Some(Frame { rgb, analyzed: a });
                        }
                        self.ui.request_repaint();
                    }
                    Err(e) => self.log(Level::Warn, format!("Bad live view frame: {e}")),
                }
            }
            Err(e) if e.is_busy() => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => {
                self.log(Level::Warn, format!("Live view: {e}"));
                std::thread::sleep(Duration::from_millis(200));
                self.fail("live view", &e);
                if self.s.fails >= 3 && self.cam.is_some() {
                    self.s.live = false;
                    self.send(Msg::LiveStopped);
                    self.log(
                        Level::Error,
                        "Live view stopped: the camera does not deliver preview frames. Check its live-view setting and mode dial.",
                    );
                }
            }
        }
    }

    /// Re-read only the tilt angle (Nikon "orientation2") a few times a second while
    /// the level overlay is shown; a full settings refresh is far too slow for it.
    fn poll_level(&mut self) {
        const KEY: &str = "orientation2";
        if !self.shared.level.load(Ordering::Relaxed) {
            if self.s.level_requested
                && let Some(cam) = &self.cam
            {
                self.s.level_requested = false;
                let _ = cam.set_config("opcode", &Value::Text(LEVEL_STOP.into()));
            }
            return;
        }
        if self.node(CANON_EXTRA).is_some() {
            return self.poll_canon_level();
        }
        if self.node(KEY).is_none() || self.s.last_level.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return;
        }
        self.s.last_level = Some(Instant::now());
        let Some(cam) = &self.cam else { return };
        let Ok(n) = cam.get_config(KEY) else { return };
        if let Some(old) = self.s.config.as_mut().and_then(|c| c.find_mut(KEY))
            && old.value.as_text() != n.value.as_text()
        {
            old.value = n.value.clone();
            self.send(Msg::Patch(KEY.into(), n.value));
        }
    }

    /// Canon EOS with the patched libgphoto2: the level travels in block 0x10 of the
    /// live-view data, which the patch exposes. Reading a setting is not free on
    /// Canon (libgphoto2 polls the camera's events first, a USB round trip), so this
    /// runs 5 times a second, not after every frame.
    fn poll_canon_level(&mut self) {
        if self.s.level_requested && self.s.last_level.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return;
        }
        self.s.last_level = Some(Instant::now());
        let Some(cam) = &self.cam else { return };
        if !self.s.level_requested {
            // Some bodies only send the level once asked, as EOS Utility does
            self.s.level_requested = true;
            let _ = cam.set_config("opcode", &Value::Text(LEVEL_START.into()));
        }
        if let Ok(n) = cam.get_config(CANON_EXTRA)
            && let Some((roll, _pitch)) = canon_level(&n.value.as_text())
        {
            self.send(Msg::LevelRoll(roll));
        }
    }

    // ---- events ------------------------------------------------------------------------

    /// Wait for one camera event. Property changes are applied here and files are
    /// queued, so no caller can accidentally drop them.
    fn next_event(&mut self, timeout_ms: i32) -> gp::Result<Event> {
        let Some(cam) = &self.cam else { return Ok(Event::Timeout) };
        let ev = cam.wait_event(timeout_ms)?;
        match &ev {
            Event::Unknown(s) => {
                if let Some((name, value)) = parse_prop_event(s) {
                    self.on_prop_changed(&name, value);
                } else if s.to_lowercase().contains("property") {
                    self.cfg_dirty = true;
                }
            }
            Event::FileAdded(p) if !self.s.pending_files.contains(p) => {
                self.s.pending_files.push(p.clone());
            }
            _ => {}
        }
        Ok(ev)
    }

    fn poll_events(&mut self, first_timeout: i32) {
        let mut timeout = first_timeout;
        for _ in 0..64 {
            match self.next_event(timeout) {
                Ok(Event::Timeout) => break,
                Ok(_) => {}
                Err(e) => {
                    if !e.is_busy() {
                        self.fail("events", &e);
                    }
                    break;
                }
            }
            timeout = 1;
        }
        if !self.s.pending_files.is_empty() {
            // Shutter pressed on the camera body, or a late file from an earlier shot
            let files = std::mem::take(&mut self.s.pending_files);
            let stem = self.next_stem();
            self.handle_files(files, &stem);
        }
    }

    /// A setting changed on the camera body: show it immediately.
    fn on_prop_changed(&mut self, name: &str, value: String) {
        if let Some(n) = self.s.config.as_mut().and_then(|c| c.find_mut(name))
            && matches!(n.kind, WidgetKind::Radio | WidgetKind::Menu | WidgetKind::Text)
            && n.value.as_text() != value
        {
            n.value = Value::Text(value.clone());
            self.send(Msg::Patch(name.to_string(), Value::Text(value.clone())));
        }
        if MODE_KEYS.contains(&name) {
            self.mode_seen(name, value);
        } else {
            self.cfg_dirty = true; // choices / dependent settings may have changed too
        }
    }

    /// Record the value of one mode setting. Bodies differ in which one follows the
    /// physical dial (`autoexposuremodedial` vs `autoexposuremode`), so all are watched
    /// and whichever one *moves* is the camera's mode.
    fn mode_seen(&mut self, key: &str, value: String) {
        if value.is_empty() {
            return;
        }
        let prev = self.s.mode_vals.insert(key.to_string(), value.clone());
        let new_mode = match prev {
            // First sighting (connect): prefer the physical dial if the camera has one
            None => self.s.mode_vals.get("autoexposuremodedial").cloned().unwrap_or(value),
            Some(p) if p != value => value,
            Some(_) => return,
        };
        if new_mode == self.s.mode {
            return; // e.g. both mode settings followed the dial: announce once
        }
        let first = self.s.mode.is_empty();
        self.s.mode = new_mode.clone();
        self.send(Msg::Mode(new_mode.clone()));
        if !first {
            self.log(Level::Info, format!("Mode changed to {new_mode}"));
            self.send(Msg::ModeChanged(new_mode));
            // Allowed shutter/aperture/ISO values depend on the mode: re-read soon
            // (not here: we may be inside refresh_config already)
            self.refresh_now = true;
        }
    }

    fn mode_keys_present(&self) -> Vec<&'static str> {
        MODE_KEYS.iter().copied().filter(|k| self.has(k)).collect()
    }

    /// Backup for cameras that don't announce dial changes: poll only the mode settings.
    fn watch_mode(&mut self) {
        if self.s.mode_poll_unsupported || self.last_mode_check.elapsed() < Duration::from_millis(700) {
            return;
        }
        self.last_mode_check = Instant::now();
        for key in self.mode_keys_present() {
            let Some(cam) = &self.cam else { return };
            match cam.get_config(key) {
                Ok(n) => self.mode_seen(key, n.value.as_text()),
                Err(e) if e.code == -6 => {
                    self.s.mode_poll_unsupported = true; // GP_ERROR_NOT_SUPPORTED
                    return;
                }
                Err(_) => {}
            }
        }
    }

    // ---- focus ---------------------------------------------------------------------------

    /// AF button down. On Canon, DoAf acts like holding the shutter half-pressed: the
    /// camera keeps focusing (tracks in AI Servo) and refuses every setting until
    /// AfCancel. `tick_focus` sends the release.
    fn af_press(&mut self) {
        if !self.has("autofocusdrive") || self.s.af.is_some() {
            return;
        }
        let Some(cam) = &self.cam else { return };
        match cam.set_config("autofocusdrive", &Value::Int(1)) {
            Ok(()) => self.s.af = Some((Instant::now(), None)),
            Err(e) => self.log(Level::Warn, format!("Autofocus failed: {e}")),
        }
    }

    fn release_af(&mut self) {
        let Some(cam) = &self.cam else { return };
        let r = if self.has("cancelautofocus") {
            cam.set_config("cancelautofocus", &Value::Int(1))
        } else {
            cam.set_config("autofocusdrive", &Value::Int(0)) // libgphoto2 maps 0 to AfCancel
        };
        if let Err(e) = r {
            self.log(Level::Warn, format!("Could not release autofocus: {e}"));
        }
    }

    /// Release AF and repeat manual-focus steps. Runs every loop iteration.
    fn tick_focus(&mut self) {
        if let Some((pressed, released)) = self.s.af {
            // A click still gets time to finish focusing; a hold lasts until released.
            // The 60 s cap covers a lost button-release (e.g. focus stolen mid-press).
            let done = released.is_some() && pressed.elapsed() >= Duration::from_millis(1500);
            if done || pressed.elapsed() > Duration::from_secs(60) {
                self.s.af = None;
                self.release_af();
            }
        }
        if let Some((step, next, started)) = self.s.focus_hold.clone() {
            if started.elapsed() > Duration::from_secs(20) {
                self.s.focus_hold = None; // safety: a release was lost
            } else if Instant::now() >= next {
                self.drive_focus(&step);
                if let Some(h) = &mut self.s.focus_hold {
                    h.1 = Instant::now() + Duration::from_millis(120);
                }
            }
        }
    }

    fn drive_focus(&mut self, step: &str) {
        let Some(cam) = &self.cam else { return };
        // "Busy" just means the lens is still moving: the next repeat catches up.
        if let Err(e) = cam.set_config("manualfocusdrive", &Value::Text(step.to_string()))
            && !e.is_busy()
        {
            self.log(Level::Warn, format!("Focus drive failed: {e} (the lens must be set to AF for remote focusing)"));
            self.s.focus_hold = None;
        }
    }
}

/// macOS' ptpcamerad grabs every PTP camera over USB. It respawns on demand, so
/// killing it just frees the device for libgphoto2.
fn kill_ptpcamerad() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("killall")
            .args(["-9", "ptpcamerad"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Helper for the UI's "All settings" panel.
pub fn is_container(n: &ConfigNode) -> bool {
    matches!(n.kind, WidgetKind::Window | WidgetKind::Section)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker with no camera, plus the receiving end of its messages.
    fn worker() -> (Worker, Receiver<Msg>) {
        let (_cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared {
            mask: AtomicBool::new(false),
            hi: AtomicU8::new(250),
            lo: AtomicU8::new(4),
            release_macos: AtomicBool::new(false),
            camera_lcd: AtomicBool::new(false),
            level: AtomicBool::new(false),
            clip_hot: AtomicU32::new(0),
            clip_cold: AtomicU32::new(0),
            peak: AtomicBool::new(false),
            peak_level: AtomicU8::new(50),
            peak_color: AtomicU32::new(0),
            live_frame: Mutex::new(None),
        });
        let save = SaveOptions {
            dir: std::env::temp_dir(),
            file_template: "T_{seq}".into(),
            target: SaveTarget::Computer,
            seq: 0,
            session: 1,
        };
        let w = Worker {
            rx: cmd_rx,
            tx: msg_tx,
            ui: egui::Context::default(),
            shared,
            cam: None,
            s: Session::default(),
            save,
            shot_no: 0,
            cfg_dirty: false,
            refresh_now: false,
            last_cfg: Instant::now(),
            last_mode_check: Instant::now(),
            connecting: None,
            deferred: Vec::new(),
        };
        (w, msg_rx)
    }

    fn radio(name: &str, value: &str, choices: &[&str]) -> ConfigNode {
        ConfigNode {
            name: name.into(),
            label: name.into(),
            kind: WidgetKind::Radio,
            readonly: false,
            value: Value::Text(value.into()),
            choices: choices.iter().map(|c| c.to_string()).collect(),
            range: (0.0, 0.0, 0.0),
            children: vec![],
        }
    }

    fn window(children: Vec<ConfigNode>) -> ConfigNode {
        ConfigNode { kind: WidgetKind::Window, children, ..radio("main", "", &[]) }
    }

    #[test]
    fn mode_change_is_announced_once() {
        let (mut w, rx) = worker();
        w.mode_seen("autoexposuremode", "Manual".into());
        w.mode_seen("autoexposuremodedial", "Manual".into());
        // Turning the dial moves both settings: one announcement, not two
        w.mode_seen("autoexposuremodedial", "AV".into());
        w.mode_seen("autoexposuremode", "AV".into());
        let changed = rx.try_iter().filter(|m| matches!(m, Msg::ModeChanged(_))).count();
        assert_eq!(changed, 1);
        assert_eq!(w.s.mode, "AV");
        assert!(w.refresh_now, "a mode change must trigger a settings re-read");
    }

    #[test]
    fn dial_setting_wins_when_only_it_moves() {
        let (mut w, _rx) = worker();
        w.mode_seen("autoexposuremode", "Manual".into());
        w.mode_seen("autoexposuremodedial", "Manual".into());
        w.mode_seen("autoexposuremodedial", "TV".into()); // the 760D case
        w.mode_seen("autoexposuremode", "Manual".into()); // unchanged: ignored
        assert_eq!(w.s.mode, "TV");
    }

    #[test]
    fn files_are_only_deleted_when_known_to_be_in_ram() {
        let (mut w, _rx) = worker();
        assert!(!w.shots_in_ram(), "unknown capture target: never delete (could be the user's card)");
        w.s.config = Some(window(vec![radio("capturetarget", "Memory card", &["Internal RAM", "Memory card"])]));
        assert!(!w.shots_in_ram());
        w.s.config = Some(window(vec![radio("capturetarget", "Internal RAM", &["Internal RAM", "Memory card"])]));
        assert!(w.shots_in_ram());
    }

    #[test]
    fn shoot_without_camera_unblocks_the_ui() {
        let (mut w, rx) = worker();
        w.handle(Cmd::Shoot(Sequence {
            delay: Duration::ZERO,
            count: 1,
            interval: Duration::ZERO,
            shot: Shot::Normal,
        }));
        assert!(rx.try_iter().any(|m| matches!(m, Msg::Seq(None))));
        assert!(w.s.seq.is_none());
    }

    #[test]
    fn ending_a_sequence_forgets_the_bulb_shutter_and_notifies() {
        let (mut w, rx) = worker();
        w.s.seq = Some(SeqState {
            spec: Sequence { delay: Duration::ZERO, count: 3, interval: Duration::from_secs(1), shot: Shot::Normal },
            taken: 1,
            next_at: Instant::now(),
            bulb_end: None,
        });
        w.s.restore_shutter = Some(("shutterspeed", "1/125".into()));
        w.end_sequence(Some("Sequence stopped"));
        assert!(w.s.seq.is_none());
        assert!(w.s.restore_shutter.is_none(), "restore is attempted exactly once");
        assert!(rx.try_iter().any(|m| matches!(m, Msg::Seq(None))));
    }

    #[test]
    fn live_frames_never_queue_up() {
        let (w, _rx) = worker();
        for v in [10u8, 20, 30] {
            let rgb = RgbImage { w: 2, h: 1, px: Arc::new(vec![v; 6]), space: Default::default() };
            let a = imaging::analyze(&rgb, None, 250, 4);
            *w.shared.live_frame.lock().unwrap() = Some(Frame { rgb, analyzed: a });
        }
        let f = w.shared.take_live_frame().expect("latest frame");
        assert_eq!(f.rgb.px[0], 30, "only the newest frame is kept");
        assert!(w.shared.take_live_frame().is_none());
    }

    #[test]
    fn parses_property_events() {
        // Format from libgphoto2 camlibs/ptp2/library.c
        let (n, v) = parse_prop_event(r#"PTP Property d105 changed, "autoexposuremode" to "AV""#).unwrap();
        assert_eq!((n.as_str(), v.as_str()), ("autoexposuremode", "AV"));
        let (n, v) = parse_prop_event(r#"PTP Property d102 changed, "shutterspeed" to "1/125""#).unwrap();
        assert_eq!((n.as_str(), v.as_str()), ("shutterspeed", "1/125"));
        let (_, v) = parse_prop_event(r#"PTP Property d103 changed, "iso" to """#).unwrap();
        assert_eq!(v, "");
        assert!(parse_prop_event("PTP Property d105 changed").is_none());
        assert!(parse_prop_event("Focus Points 1,2").is_none());
    }

    #[test]
    fn canon_level_from_live_view_block() {
        // Block 0x10: status, flags, then roll 28.00° and pitch -1.00° (35900) in hundredths
        let body: Vec<u8> = [2u32, 0, 2800, 35900].iter().flat_map(|w| w.to_le_bytes()).collect();
        let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
        let extra = format!("evf 4:01000000 10:{hex} a:028e0e6b3e010000 | evt ");
        assert_eq!(canon_level(&extra), Some((28.0, -1.0)));
        assert_eq!(canon_level("evf 4:01000000 11:00 | evt "), None, "no level block (EOS 760D)");
        assert_eq!(canon_level("evf 10:0000 | evt "), None, "truncated block");
        // Captured from an EOS 760D: tilted -4.50°, then +35.50°; the first frame has no reading
        assert_eq!(canon_level("evf 10:0200000000000000de8a000000000000 | evt "), Some((-4.5, 0.0)));
        assert_eq!(canon_level("evf 10:0200000000000000de0d000000000000 | evt "), Some((35.5, 0.0)));
        assert_eq!(canon_level("evf 10:00000000000000000000000000030000 | evt "), None, "not read yet");
        assert_eq!(canon_level(""), None);
    }
}
