//! The PortalFrame window(s). State + message handling live here; the UI is split
//! into `bars` (toolbars), `viewer`, `modules` (cards), `layout` (modules/Display 2),
//! with `prefs`, `theme` and `util` as support.

mod bars;
mod layout;
mod modules;
mod prefs;
#[cfg(test)]
mod tests;
mod theme;
mod util;
mod viewer;

use modules::*;
use prefs::*;
pub use theme::icon;
use theme::*;
pub(crate) use util::tag_windows_display_p3;
use util::*;
use viewer::*;

use crate::bracket::{ExpMode, classify_mode};
use crate::gp::{ConfigNode, DetectedCamera, Value, WidgetKind};
use crate::icons;
use crate::imaging::{self, Histogram, RgbImage};
use crate::worker::{
    self, BracketSpec, Cmd, ConnectTarget, Level, Msg, SaveOptions, SaveTarget, SeqProgress, Sequence, Shared, Shot,
};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

enum Conn {
    Off,
    Connecting,
    On(String),
}

struct View {
    tex: TextureHandle,
    mask: Option<TextureHandle>,
    size: [usize; 2],
    hist: Histogram,
    clip: (f32, f32),
    rgb: RgbImage,
    peak: Option<TextureHandle>,
}

#[derive(Clone, PartialEq)]
enum Hold {
    Af,
    Mf(String),
}

/// What a window's main area shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Tab {
    Live,
    LastShots,
    Gallery,
}

/// The side-panel cards, which can live in either window.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
enum Module {
    Histogram,
    Exposure,
    Focus,
    Shooting,
    Screens,
    Saving,
    LastShot,
}

impl Module {
    const ALL: [Module; 7] = [
        Module::Histogram,
        Module::Exposure,
        Module::Focus,
        Module::Shooting,
        Module::Screens,
        Module::Saving,
        Module::LastShot,
    ];
    fn title(self) -> &'static str {
        match self {
            Module::Histogram => "Histogram",
            Module::Exposure => "Exposure",
            Module::Focus => "Focus",
            Module::Shooting => "Shooting",
            Module::Screens => "Screens",
            Module::Saving => "Saving",
            Module::LastShot => "Last shot",
        }
    }
}

/// Where a module is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Place {
    Main,
    Second,
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Win {
    Main,
    Second,
}

#[derive(Clone, Copy, Debug)]
enum LayoutAction {
    Move(Place),
    Up,
    Down,
}

const PEAK_COLORS: [(&str, [u8; 4]); 5] = [
    ("Red", [255, 40, 40, 255]),
    ("Yellow", [255, 225, 0, 255]),
    ("Green", [40, 255, 100, 255]),
    ("Cyan", [0, 215, 255, 255]),
    ("White", [255, 255, 255, 255]),
];

pub struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    msg_tx: Sender<Msg>,
    shared: Arc<Shared>,
    prefs: Prefs,

    detected: Vec<DetectedCamera>,
    selected: Option<usize>,
    conn: Conn,
    config: Option<ConfigNode>,

    live: bool,
    live_view: Option<View>,
    review: Option<View>,
    review_name: String,
    /// File of the reviewed picture, when saved on the computer
    review_path: Option<PathBuf>,
    show_review: bool,
    fps: f32,
    last_frame: Option<Instant>,

    seq: Option<SeqProgress>,
    logs: VecDeque<(Level, String, chrono::DateTime<chrono::Local>)>,
    show_log: bool,
    last_saved: Option<PathBuf>,
    saved_count: u32,
    filter: String,
    wifi_found: Vec<(String, String)>,
    scanning: bool,
    zoom: u32,
    sensor: [f32; 2],
    /// Clipping on, thresholds and colours the review mask was built with
    review_mask_params: (bool, u8, u8, [u8; 3], [u8; 3]),
    mode_flash: Option<(String, Instant)>,
    mode: String,
    /// AF point, normalised in the camera's (unrotated) frame
    af_point: Option<Pos2>,
    /// Rotation of the newest shot from its EXIF, degrees clockwise
    shot_rot: Option<u16>,
    /// Latest roll from a Canon body's live-view data, and when it arrived
    canon_roll: Option<(f32, Instant)>,
    held_now: Option<Hold>,
    held_prev: Option<Hold>,
    /// Fullscreen "focus" mode per window: only the main view, no panels
    main_full: bool,
    second_full: bool,
    /// Last fullscreen state reported by each OS window, to follow changes made
    /// outside the app (green button, macOS menu) without fighting the animation.
    os_full: [Option<bool>; 2],
    /// (when, camera) of the last disconnect: a quick reconnect keeps the session folder
    last_disconnect: Option<(Instant, String)>,
    show_layout: bool,
    layout_action: Option<(Module, LayoutAction)>,
    lastshots: crate::lastshots::LastShots,
    /// Display-2 window geometry used when it was opened (kept constant so we
    /// don't fight the user moving/resizing it)
    second_init: Option<(Option<Pos2>, Vec2)>,
    gallery: crate::gallery::Gallery,
    /// Resolved subfolder for this session (relative to the base folder)
    subfolder: PathBuf,
    /// Folder the gallery shows; None = follow the current session folder
    gallery_dir: Option<PathBuf>,
    /// Files of the last shot (RAW+JPEG) and their RapidRAW metadata
    last_shot: Option<(Vec<PathBuf>, crate::rapidraw::Meta)>,
    last_tag_input: String,
    folders: Vec<crate::gallery::FolderInfo>,
    folders_at: Option<Instant>,
    awake: crate::awake::KeepAwake,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut prefs: Prefs = cc.storage.and_then(|s| eframe::get_value(s, "prefs")).unwrap_or_default();
        if std::env::args().any(|a| a == "--display2") {
            prefs.second_window = true;
        }
        Self::build(&cc.egui_ctx, prefs)
    }

    fn build(egui_ctx: &egui::Context, mut prefs: Prefs) -> Self {
        style(egui_ctx);
        for m in Module::ALL {
            if !prefs.layout.iter().any(|(x, _)| *x == m) {
                prefs.layout.push((m, Place::Main));
            }
        }
        let shared = Arc::new(Shared {
            mask: AtomicBool::new(prefs.clip),
            hi: AtomicU8::new(prefs.hi),
            lo: AtomicU8::new(prefs.lo),
            release_macos: AtomicBool::new(prefs.release_macos),
            camera_lcd: AtomicBool::new(prefs.camera_lcd),
            live_frame: std::sync::Mutex::new(None),
            peak: AtomicBool::new(prefs.peak),
            peak_level: AtomicU8::new(prefs.peak_level),
            peak_color: std::sync::atomic::AtomicU32::new(u32::from_be_bytes(PEAK_COLORS[prefs.peak_color.min(4)].1)),
            level: AtomicBool::new(prefs.level),
            clip_hot: std::sync::atomic::AtomicU32::new(0),
            clip_cold: std::sync::atomic::AtomicU32::new(0),
        });
        shared.set_clip_colors(prefs.clip_hot, prefs.clip_cold);
        // Real options are pushed right after construction (see end of new()).
        let save = SaveOptions {
            dir: prefs.out_dir.clone(),
            file_template: prefs.file_template.clone(),
            target: prefs.target,
            seq: prefs.seq,
            session: prefs.session,
        };
        let (tx, rx, msg_tx) = worker::spawn(egui_ctx.clone(), shared.clone(), save);
        let _ = tx.send(Cmd::Detect);
        let mut app = App {
            tx,
            rx,
            msg_tx,
            shared,
            prefs,
            detected: Vec::new(),
            selected: None,
            conn: Conn::Off,
            config: None,
            live: false,
            live_view: None,
            review: None,
            review_name: String::new(),
            review_path: None,
            show_review: false,
            fps: 0.0,
            last_frame: None,
            seq: None,
            logs: VecDeque::new(),
            show_log: false,
            last_saved: None,
            saved_count: 0,
            filter: String::new(),
            wifi_found: Vec::new(),
            scanning: false,
            zoom: 1,
            sensor: [6000.0, 4000.0],
            review_mask_params: (true, 0, 0, imaging::CLIP_HOT, imaging::CLIP_COLD),
            mode_flash: None,
            mode: String::new(),
            af_point: None,
            shot_rot: None,
            canon_roll: None,
            held_now: None,
            held_prev: None,
            main_full: false,
            second_full: false,
            os_full: [None, None],
            last_disconnect: None,
            show_layout: false,
            layout_action: None,
            lastshots: crate::lastshots::LastShots::new(egui_ctx.clone()),
            second_init: None,
            gallery: crate::gallery::Gallery::new(egui_ctx.clone()),
            subfolder: PathBuf::new(),
            gallery_dir: None,
            last_shot: None,
            last_tag_input: String::new(),
            folders: Vec::new(),
            folders_at: None,
            awake: Default::default(),
        };
        app.resolve_subfolder();
        app.push_save();
        app
    }

    fn connected(&self) -> bool {
        matches!(self.conn, Conn::On(_))
    }

    fn cmd(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    fn log(&mut self, l: Level, s: String) {
        self.logs.push_back((l, s, chrono::Local::now()));
        while self.logs.len() > 300 {
            self.logs.pop_front();
        }
    }

    fn set_cfg(&mut self, name: &str, v: Value) {
        if let Some(n) = self.config.as_mut().and_then(|c| c.find_mut(name)) {
            n.value = v.clone(); // optimistic
        }
        self.cmd(Cmd::SetConfig(name.to_string(), v));
    }

    fn cfg(&self, names: &[&str]) -> Option<&ConfigNode> {
        let c = self.config.as_ref()?;
        names.iter().find_map(|n| c.find(n))
    }

    /// Live-view rotation in effect, degrees clockwise.
    fn live_rotation(&self) -> u16 {
        if !self.prefs.rotate_auto {
            return self.prefs.rotate % 360;
        }
        self.sensor_rotation().or(self.shot_rot).unwrap_or(0)
    }

    /// Tilt from the camera's electronic level, in degrees away from the nearest
    /// level position, so portrait framing reads 0 too. Positive = turned clockwise.
    /// Canon: live-view data (patched libgphoto2); Nikon: "orientation2".
    /// None when the camera does not report it.
    fn level_tilt(&self) -> Option<f32> {
        let a = match self.canon_roll {
            Some((r, t)) if t.elapsed() < Duration::from_secs(2) => r,
            _ => {
                let s = self.cfg(&["orientation2"])?.value.as_text();
                s.trim().trim_end_matches('\'').trim().parse().ok()?
            }
        };
        Some(a - 90.0 * (a / 90.0).round())
    }

    /// The camera's orientation sensor, where libgphoto2 exposes one (Nikon,
    /// Canon PowerShot; not Canon EOS), corrected by what the shots taught us.
    fn sensor_rotation(&self) -> Option<u16> {
        let d = sensor_degrees(&self.cfg(&["orientation"])?.value.as_text())?;
        Some(if self.prefs.rotate_flip { (360 - d) % 360 } else { d })
    }

    /// A shot arrived: remember its rotation, and check which way round the
    /// camera's orientation sensor counts (90° vs 270°) against the EXIF.
    fn on_shot_orientation(&mut self, exif: u8) {
        let Some(e) = exif_degrees(exif) else { return };
        self.shot_rot = Some(e);
        if let Some(d) = self.cfg(&["orientation"]).and_then(|n| sensor_degrees(&n.value.as_text()))
            && matches!(d, 90 | 270)
            && matches!(e, 90 | 270)
        {
            self.prefs.rotate_flip = d != e;
        }
    }

    /// Turn the live view by `step` degrees clockwise. Switches to manual rotation.
    fn rotate_live(&mut self, step: u16) {
        self.prefs.rotate = (self.live_rotation() + step) % 360;
        self.prefs.rotate_auto = false;
    }

    /// The camera's current exposure mode (from the mode dial on most bodies).
    fn exp_mode(&self) -> (ExpMode, String) {
        // The worker knows which mode setting actually follows the dial on this body.
        if !self.mode.is_empty() {
            return (classify_mode(&self.mode), self.mode.clone());
        }
        let Some(n) = self.cfg(worker::MODE_KEYS) else {
            return (ExpMode::Unknown, String::new());
        };
        let name = n.value.as_text();
        (classify_mode(&name), name)
    }

    fn push_save(&self) {
        self.cmd(Cmd::Save(SaveOptions {
            dir: self.save_dir(),
            file_template: self.prefs.file_template.clone(),
            target: self.prefs.target,
            seq: self.prefs.seq,
            session: self.prefs.session,
        }));
    }

    /// Where pictures go right now: base folder + this session's subfolder.
    fn save_dir(&self) -> PathBuf {
        if self.prefs.use_subfolder { self.prefs.out_dir.join(&self.subfolder) } else { self.prefs.out_dir.clone() }
    }

    fn naming_ctx(&self, seq: u32) -> crate::naming::Ctx {
        let txt = |k: &[&str]| self.cfg(k).map(|n| n.value.as_text()).unwrap_or_default();
        crate::naming::Ctx {
            now: chrono::Local::now(),
            seq,
            frame: 1,
            session: self.prefs.session,
            camera: if let Conn::On(m) = &self.conn { m.clone() } else { "Camera".into() },
            mode: self.mode.clone(),
            iso: txt(&["iso", "isospeed"]),
            shutter: txt(&["shutterspeed", "shutterspeed2", "exptime"]),
            aperture: txt(&["aperture", "f-number"]),
        }
    }

    fn gallery_target(&self) -> PathBuf {
        self.gallery_dir.clone().unwrap_or_else(|| self.save_dir())
    }

    /// Evaluate the folder template (at session start, or when it's edited).
    fn resolve_subfolder(&mut self) {
        self.subfolder = crate::naming::folder(&self.prefs.folder_template, &self.naming_ctx(self.prefs.seq));
        self.gallery.set_dir(&self.gallery_target());
    }

    /// Reconnected within the same session: keep the current folder.
    fn resolve_subfolder_keep(&mut self) {
        if self.subfolder.as_os_str().is_empty() {
            self.resolve_subfolder();
        }
        self.push_save();
    }

    fn new_session(&mut self) {
        self.prefs.session += 1;
        self.resolve_subfolder();
        self.push_save();
    }

    fn sync_shared(&self) {
        self.shared.mask.store(self.prefs.clip, Ordering::Relaxed);
        self.shared.hi.store(self.prefs.hi, Ordering::Relaxed);
        self.shared.lo.store(self.prefs.lo, Ordering::Relaxed);
        self.shared.release_macos.store(self.prefs.release_macos, Ordering::Relaxed);
        self.shared.camera_lcd.store(self.prefs.camera_lcd, Ordering::Relaxed);
        self.shared.set_clip_colors(self.prefs.clip_hot, self.prefs.clip_cold);
        self.shared.level.store(self.prefs.level && self.live, Ordering::Relaxed);
        self.shared.peak.store(self.prefs.peak && self.live, Ordering::Relaxed);
        self.shared.peak_level.store(self.prefs.peak_level, Ordering::Relaxed);
        self.shared
            .peak_color
            .store(u32::from_be_bytes(PEAK_COLORS[self.prefs.peak_color.min(4)].1), Ordering::Relaxed);
    }

    fn shoot(&mut self) {
        if !self.connected() || self.seq.is_some() {
            return;
        }
        let p = &self.prefs;
        let shot = match p.shot {
            ShotKind::Normal => Shot::Normal,
            ShotKind::Bulb => Shot::Bulb(Duration::from_secs_f64(p.bulb_secs.max(0.5))),
            ShotKind::Hdr => Shot::Bracket(BracketSpec {
                shots: p.hdr_shots,
                step: p.hdr_step,
                cap: p.hdr_cap,
                gap: Duration::from_secs_f64(p.hdr_gap),
                merge: p.hdr_merge,
                merge_full: p.hdr_merge_full,
            }),
        };
        let s = match p.mode {
            ShootMode::Single => Sequence { delay: Duration::ZERO, count: 1, interval: Duration::ZERO, shot },
            ShootMode::Timer => {
                Sequence { delay: Duration::from_secs_f64(p.delay_secs), count: 1, interval: Duration::ZERO, shot }
            }
            ShootMode::Interval => Sequence {
                delay: Duration::from_secs_f64(p.delay_secs),
                count: p.count,
                interval: Duration::from_secs_f64(p.interval_secs),
                shot,
            },
        };
        self.cmd(Cmd::Shoot(s));
        // Assume running until the worker says otherwise, so a double-press can't queue twice
        self.seq = Some(SeqProgress { taken: 0, count: 1, next_at: None, bulb: None, bracket: None });
    }

    // ---- messages --------------------------------------------------------------

    fn pump(&mut self, ctx: &egui::Context) {
        // Live view: only the newest frame matters (single-slot mailbox, never a queue)
        if let Some(f) = self.shared.take_live_frame()
            && self.live
        {
            let now = Instant::now();
            if let Some(t) = self.last_frame {
                let dt = (now - t).as_secs_f32().max(1e-3);
                self.fps = self.fps * 0.85 + (1.0 / dt) * 0.15;
            }
            self.last_frame = Some(now);
            upload(ctx, &mut self.live_view, "live", f);
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Detected(list) => {
                    if self.selected.is_some_and(|i| i >= list.len()) {
                        self.selected = None;
                    }
                    if list.is_empty() {
                        self.log(Level::Info, "No USB camera detected".into());
                    }
                    self.detected = list;
                }
                Msg::Connecting => self.conn = Conn::Connecting,
                Msg::Counter(n) => self.prefs.seq = self.prefs.seq.max(n),
                Msg::Connected(m) => {
                    // A reconnect of the same camera shortly after a drop (cable, Wi-Fi)
                    // continues the session folder instead of starting a new one.
                    let resume = self
                        .last_disconnect
                        .take()
                        .is_some_and(|(t, cam)| cam == m && t.elapsed() < Duration::from_secs(30 * 60));
                    self.conn = Conn::On(m);
                    if resume {
                        self.resolve_subfolder_keep();
                    } else {
                        self.new_session();
                        self.shot_rot = None;
                    }
                    self.live = false;
                    self.zoom = 1;
                }
                Msg::Disconnected(reason) => {
                    if let Conn::On(m) = &self.conn {
                        self.last_disconnect = Some((Instant::now(), m.clone()));
                    }
                    self.conn = Conn::Off;
                    self.zoom = 1;
                    self.mode.clear();
                    self.af_point = None;
                    self.config = None;
                    self.live = false;
                    self.seq = None;
                    if let Some(r) = reason {
                        self.log(Level::Error, r);
                    }
                }
                Msg::Config(c) => self.config = Some(c),
                Msg::Patch(name, v) => {
                    if let Some(n) = self.config.as_mut().and_then(|c| c.find_mut(&name)) {
                        n.value = v;
                    }
                }
                Msg::ShotOrientation(o) => self.on_shot_orientation(o),
                Msg::LevelRoll(r) => self.canon_roll = Some((r, Instant::now())),
                Msg::Mode(m) => self.mode = m,
                Msg::ModeChanged(m) => self.mode_flash = Some((m, Instant::now())),
                Msg::LiveStopped => {
                    self.live = false;
                    self.zoom = 1;
                }
                Msg::Review(f, name, path) => {
                    let p = &self.prefs;
                    self.review_mask_params = (true, p.hi, p.lo, p.clip_hot, p.clip_cold);
                    upload(ctx, &mut self.review, "review", *f);
                    self.review_name = name;
                    self.review_path = path;
                    if !self.live {
                        self.show_review = true;
                    }
                }
                Msg::Saved(p) => {
                    self.gallery.invalidate();
                    self.lastshots.invalidate();
                    let files = crate::rapidraw::siblings(&p);
                    let meta = crate::rapidraw::read_group(&files);
                    self.last_shot = Some((files, meta));
                    self.saved_count += 1;
                    self.log(Level::Info, format!("Saved {}", p.display()));
                    self.last_saved = Some(p);
                }
                Msg::Seq(s) => self.seq = s,
                Msg::WifiFound(list) => {
                    self.scanning = false;
                    if list.is_empty() {
                        self.log(
                            Level::Warn,
                            "No camera answered on the network. Enter the camera's IP manually (shown in its Wi-Fi menu).".into(),
                        );
                    } else {
                        if let Some((ip, _)) = list.first() {
                            self.prefs.wifi_ip = ip.clone();
                        }
                        self.log(Level::Info, format!("Found {} device(s) on the network", list.len()));
                    }
                    self.wifi_found = list;
                }
                Msg::Log(l, s) => self.log(l, s),
            }
        }

        // Re-compute the review clipping mask when thresholds or colours change
        if let Some(r) = &mut self.review {
            let p = &self.prefs;
            let want = (p.clip, p.hi, p.lo, p.clip_hot, p.clip_cold);
            if want.0 && want != self.review_mask_params {
                self.review_mask_params = want;
                let colors = [want.3, want.4].map(|[r, g, b]| Color32::from_rgb(r, g, b));
                let a = imaging::analyze(&r.rgb, Some(colors), want.1, want.2);
                if let Some(m) = a.mask {
                    r.mask = Some(ctx.load_texture("review-mask", m, TextureOptions::LINEAR));
                }
                r.clip = (a.clip_hi, a.clip_lo);
            }
        }
    }
}

/// libgphoto2's orientation readout ("0'", "90'", "180'", "270'") in degrees.
fn sensor_degrees(s: &str) -> Option<u16> {
    let d: u16 = s.trim().strip_suffix('\'')?.trim().parse().ok()?;
    matches!(d, 0 | 90 | 180 | 270).then_some(d)
}

/// Clockwise rotation an EXIF orientation asks for; mirrored values are ignored.
fn exif_degrees(o: u8) -> Option<u16> {
    match o {
        1 => Some(0),
        6 => Some(90),
        3 => Some(180),
        8 => Some(270),
        _ => None,
    }
}

fn upload(ctx: &egui::Context, slot: &mut Option<View>, name: &str, f: worker::Frame) {
    let a = f.analyzed;
    let size = a.image.size;
    match slot {
        Some(v) if v.size == size => {
            v.tex.set(a.image, TextureOptions::LINEAR);
            match (a.mask, &mut v.mask) {
                (Some(m), Some(t)) => t.set(m, TextureOptions::LINEAR),
                (Some(m), None) => v.mask = Some(ctx.load_texture(format!("{name}-mask"), m, TextureOptions::LINEAR)),
                (None, _) => v.mask = None,
            }
            match (a.peak, &mut v.peak) {
                (Some(m), Some(t)) => t.set(m, TextureOptions::NEAREST),
                (Some(m), None) => v.peak = Some(ctx.load_texture(format!("{name}-peak"), m, TextureOptions::NEAREST)),
                (None, _) => v.peak = None,
            }
            v.hist = a.hist;
            v.clip = (a.clip_hi, a.clip_lo);
            v.rgb = f.rgb;
        }
        _ => {
            *slot = Some(View {
                tex: ctx.load_texture(name, a.image, TextureOptions::LINEAR),
                mask: a.mask.map(|m| ctx.load_texture(format!("{name}-mask"), m, TextureOptions::LINEAR)),
                size,
                hist: a.hist,
                clip: (a.clip_hi, a.clip_lo),
                rgb: f.rgb,
                peak: a.peak.map(|m| ctx.load_texture(format!("{name}-peak"), m, TextureOptions::NEAREST)),
            })
        }
    }
}

// ---------------------------------------------------------------------------
// eframe glue
// ---------------------------------------------------------------------------

impl eframe::App for App {
    /// Opaque: the windows are transparent only where an HDR picture shows through.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        tag_windows_display_p3();
        self.pump(ctx);
        self.sync_shared();
        let errs: Vec<String> = std::mem::take(&mut self.gallery.errors)
            .into_iter()
            .chain(std::mem::take(&mut self.lastshots.errors))
            .collect();
        for e in errs {
            self.log(Level::Error, e);
        }
        let dir = self.save_dir();
        self.lastshots.set_dir(&dir);
        self.awake.set(self.prefs.keep_awake && self.connected());
        if self.seq.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let _hdr = crate::hdrview::FrameGuard(ctx.clone());
        let os_full = ctx.input(|i| i.viewport().fullscreen);
        self.follow_os_fullscreen(Win::Main, os_full);
        self.shortcuts(&ctx, Win::Main);

        if self.main_full {
            // Fullscreen focus mode: just the picture
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(Margin::same(0)))
                .show(ui, |ui| {
                    let tab = self.prefs.main_tab;
                    self.show_view(ui, tab, self.prefs.main_n, Win::Main);
                    self.fullscreen_overlay(ui, Win::Main);
                });
        } else {
            egui::Panel::top("top")
                .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 8)))
                .show(ui, |ui| self.top_bar(ui));

            egui::Panel::bottom("status")
                .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 5)))
                .show(ui, |ui| self.status_bar(ui));

            if self.modules_in(Place::Main).next().is_some() {
                self.side_panel(ui, Place::Main);
            }

            if self.prefs.show_all {
                egui::Panel::left("all")
                    .resizable(true)
                    .default_size(330.0)
                    .size_range(260.0..=600.0)
                    .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::same(10)))
                    .show(ui, |ui| self.all_settings(ui));
            }

            egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(0))).show(
                ui,
                |ui| {
                    egui::Panel::bottom("viewbar")
                        .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(10, 8)))
                        .show_separator_line(false)
                        .show(ui, |ui| self.view_bar(ui));
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(10)))
                        .show(ui, |ui| {
                            let tab = self.prefs.main_tab;
                            self.show_view(ui, tab, self.prefs.main_n, Win::Main);
                        });
                },
            );
        }

        if self.show_log {
            self.log_window(&ctx);
        }
        if self.show_layout {
            self.layout_window(&ctx);
        }
        self.second_window(&ctx);
        if let Some((m, a)) = self.layout_action.take() {
            self.apply_layout(m, a);
        }
        self.apply_holds(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "prefs", &self.prefs);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.tx.send(Cmd::Quit);
        // Give the worker a moment to close the session cleanly (lowers the mirror etc.)
        std::thread::sleep(Duration::from_millis(300));
    }
}

// ---------------------------------------------------------------------------
// UI sections
// ---------------------------------------------------------------------------

impl App {
    fn shortcuts(&mut self, ctx: &egui::Context, win: Win) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let (space, esc, l, g, c, r, p, f, o, v) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::L),
                i.key_pressed(Key::G),
                i.key_pressed(Key::C),
                i.key_pressed(Key::R),
                i.key_pressed(Key::P) && !i.modifiers.shift, // Shift+P = RapidRAW "pick"
                i.key_pressed(Key::F),
                i.key_pressed(Key::O).then_some(if i.modifiers.shift { 270 } else { 90 }),
                i.key_pressed(Key::V),
            )
        });
        let full = match win {
            Win::Main => self.main_full,
            Win::Second => self.second_full,
        };
        if f || (esc && full) {
            self.set_fullscreen(ctx, win, !full);
            if esc {
                return; // Esc only leaves fullscreen
            }
        }
        let tab = match win {
            Win::Main => Some(self.prefs.main_tab),
            Win::Second => self.prefs.second_tab,
        };
        // RapidRAW keys rate / label the last shot while in live view
        // (in the gallery they act on the picture shown there)
        if tab == Some(Tab::Live)
            && let Some(a) = crate::gallery::meta_key(ctx)
            && let Some((_, m)) = &self.last_shot
        {
            let m = a.apply(m);
            self.set_last_meta(m);
        }
        if esc && matches!(self.conn, Conn::Connecting) {
            self.cmd(Cmd::CancelConnect);
            self.conn = Conn::Off;
        }
        if p {
            self.prefs.peak ^= true;
        }
        if space {
            self.shoot();
        }
        // Esc closes the gallery's large view first (handled there); only otherwise
        // does it stop a running sequence.
        let gallery_open = tab == Some(Tab::Gallery) && self.gallery.is_viewing();
        if esc && self.seq.is_some() && !gallery_open {
            self.cmd(Cmd::Stop);
        }
        if l && self.connected() {
            if win == Win::Main && self.prefs.main_tab != Tab::Live {
                self.prefs.main_tab = Tab::Live;
                if !self.live {
                    self.toggle_live();
                }
            } else {
                self.toggle_live();
            }
        }
        if g {
            self.prefs.grid ^= true;
        }
        if v {
            self.prefs.level ^= true;
        }
        if let Some(step) = o {
            self.rotate_live(step);
        }
        if c {
            self.prefs.clip ^= true;
        }
        if r && self.review.is_some() {
            self.show_review ^= true;
        }
    }

    fn set_last_meta(&mut self, m: crate::rapidraw::Meta) {
        let Some((files, _)) = self.last_shot.clone() else { return };
        match crate::rapidraw::write_group(&files, &m) {
            Ok(()) => {
                self.last_shot = Some((files.clone(), crate::rapidraw::read_group(&files)));
                self.gallery.invalidate();
            }
            Err(e) => self.log(Level::Error, format!("Could not save RapidRAW data: {e}")),
        }
    }

    // ---- layout ------------------------------------------------------------------

    // ---- views ---------------------------------------------------------------------

    /// A button that reports press and release separately (for hold-to-focus).
    fn hold_button(&mut self, ui: &mut egui::Ui, label: String, hold: Hold, small: bool) -> egui::Response {
        let mut b = egui::Button::new(label);
        if small {
            b = b.small();
        }
        let held = self.held_prev.as_ref() == Some(&hold);
        let r = ui.add(b.selected(held));
        if r.is_pointer_button_down_on() {
            self.held_now = Some(hold);
        }
        r
    }

    /// Turn this frame's button state into press/release commands.
    fn apply_holds(&mut self, ctx: &egui::Context) {
        let now = self.held_now.take();
        if now != self.held_prev {
            match &self.held_prev {
                Some(Hold::Af) => self.cmd(Cmd::AfRelease),
                Some(Hold::Mf(_)) => self.cmd(Cmd::FocusHold(None)),
                None => {}
            }
            match &now {
                Some(Hold::Af) => self.cmd(Cmd::AfPress),
                Some(Hold::Mf(s)) => self.cmd(Cmd::FocusHold(Some(s.clone()))),
                None => {}
            }
            self.held_prev = now;
        }
        if self.held_prev.is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    fn toggle_live(&mut self) {
        self.live = !self.live;
        self.cmd(Cmd::LiveView(self.live));
        if self.live {
            self.show_review = false;
        } else {
            self.fps = 0.0;
            self.last_frame = None;
            self.zoom = 1; // the camera leaves its zoom when live view ends
        }
    }

    // ---- viewer ------------------------------------------------------------------

    // ---- side panel --------------------------------------------------------------
}

// ---------------------------------------------------------------------------
// Controls
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------
