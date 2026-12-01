//! `portalframe --probe [camera-ip]`: a terminal diagnostic that prints everything
//! the camera reports while you turn dials, to see which settings follow the body.

use crate::gp::{Camera, ConfigNode, Event, WidgetKind};
use crate::worker::{LEVEL_START, LEVEL_STOP, MODE_KEYS};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn leaves(n: &ConfigNode, out: &mut BTreeMap<String, String>) {
    for c in &n.children {
        match c.kind {
            WidgetKind::Window | WidgetKind::Section => leaves(c, out),
            WidgetKind::Button => {}
            _ => {
                out.insert(c.name.clone(), c.value.as_text());
            }
        }
    }
}

pub fn run(ip: Option<String>) {
    let Some(cam) = connect(ip) else { return };
    probe_mode(cam);
}

fn connect(ip: Option<String>) -> Option<Camera> {
    #[cfg(target_os = "macos")]
    if ip.is_none() {
        let _ = std::process::Command::new("killall")
            .args(["-9", "ptpcamerad"])
            .stderr(std::process::Stdio::null())
            .status();
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("PortalFrame probe: connecting…");
    let cam = match &ip {
        Some(ip) => Camera::open(Some("PTP/IP Camera"), Some(&format!("ptpip:{}", ip.trim_start_matches("ptpip:")))),
        None => Camera::open(None, None),
    };
    match cam {
        Ok(c) => Some(c),
        Err(e) => {
            println!(
                "Could not connect: {e}\n(Close the PortalFrame window first; only one program can use the camera.)"
            );
            None
        }
    }
}

fn probe_mode(cam: Camera) {
    let cfg = match cam.config() {
        Ok(c) => c,
        Err(e) => return println!("Could not read settings: {e}"),
    };
    let mut prev = BTreeMap::new();
    leaves(&cfg, &mut prev);
    println!("Model: {}", prev.get("cameramodel").or(prev.get("model")).cloned().unwrap_or_default());
    println!("Mode-related settings:");
    for k in MODE_KEYS {
        if let Some(n) = cfg.find(k) {
            println!(
                "  {k:<22} = {:<12} ({:?}, readonly={}, {} choices)",
                n.value.as_text(),
                n.kind,
                n.readonly,
                n.choices.len()
            );
        }
    }
    println!("\n>>> Turn the MODE DIAL now (e.g. M -> Av -> Tv -> P -> M), pausing 2 s on each. Watching for 45 s…\n");

    let start = Instant::now();
    let t0 = || format!("{:5.1}s", start.elapsed().as_secs_f32());
    let mut last_full = Instant::now();
    let mut last_single = Instant::now();
    let mut single: BTreeMap<&str, String> = BTreeMap::new();
    while start.elapsed() < Duration::from_secs(45) {
        match cam.wait_event(200) {
            Ok(Event::Unknown(s)) if !s.is_empty() => println!("{} event: {s}", t0()),
            Ok(Event::FileAdded(p)) => println!("{} event: file added {}/{}", t0(), p.folder, p.name),
            Ok(Event::CaptureComplete) => println!("{} event: capture complete", t0()),
            Err(e) => println!("{} event error: {e}", t0()),
            _ => {}
        }
        if last_single.elapsed() > Duration::from_millis(700) {
            last_single = Instant::now();
            for k in MODE_KEYS {
                match cam.get_config(k) {
                    Ok(n) => {
                        let v = n.value.as_text();
                        if single.get(k) != Some(&v) {
                            println!("{} single-read {k} = {v}", t0());
                            single.insert(k, v);
                        }
                    }
                    Err(e) if e.code != -2 && !single.contains_key(k) => {
                        println!("{} single-read {k}: {e}", t0());
                        single.insert(k, String::from("<err>"));
                    }
                    Err(_) => {}
                }
            }
        }
        if last_full.elapsed() > Duration::from_secs(2) {
            last_full = Instant::now();
            match cam.config() {
                Ok(c) => {
                    let mut now = BTreeMap::new();
                    leaves(&c, &mut now);
                    for (k, v) in &now {
                        if prev.get(k) != Some(v) {
                            println!(
                                "{} full-read CHANGED {k}: {:?} -> {v:?}",
                                t0(),
                                prev.get(k).cloned().unwrap_or_default()
                            );
                        }
                    }
                    prev = now;
                }
                Err(e) => println!("{} full-read error: {e}", t0()),
            }
        }
    }
    println!("\nDone. Copy everything above into the chat.");
}

/// `portalframe --probe-level [camera-ip]`: asks a Canon EOS body for its electronic
/// level (PTP 0x913E, the request EOS Utility sends) and prints the extra data that
/// comes back while the camera is tilted. Needs the patched libgphoto2
/// (scripts/build-libgphoto2.sh), which exposes the non-image blocks of each
/// live-view frame and undecoded EOS events as the "pfeosextra" setting.
/// Phase 1 runs live view without the request (baseline), phase 2 with it.
pub fn run_level(ip: Option<String>) {
    use std::collections::BTreeMap;
    let Some(cam) = connect(ip) else { return };
    let _ = cam.capture_preview();
    if cam.get_config("pfeosextra").is_err() {
        println!(
            "This libgphoto2 does not have PortalFrame's patch (no \"pfeosextra\" setting).\n\
             Run ./scripts/build-libgphoto2.sh, then cargo build, and try again."
        );
        return;
    }
    // EOS Utility keeps the camera screen on; do the same in case it matters
    let _ = cam.set_config("output", &crate::gp::Value::Text("TFT + PC".into()));

    let start = Instant::now();
    let t = || format!("{:5.1}s", start.elapsed().as_secs_f32());
    let mut seen: BTreeMap<(u8, String), usize> = BTreeMap::new(); // (phase, "evf 8"/"evt c1a0") -> count
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    let mut requested = false;
    let mut frames = 0;
    println!("\nPhase 1 (8 s): live view WITHOUT the level request. Keep the camera still.\n");
    while start.elapsed() < Duration::from_secs(33) {
        if !requested && start.elapsed() > Duration::from_secs(8) {
            requested = true;
            match cam.set_config("opcode", &crate::gp::Value::Text(LEVEL_START.into())) {
                Ok(()) => println!("{} level request (0x913E) accepted", t()),
                Err(e) => println!("{} level request (0x913E) refused: {e}", t()),
            }
            println!("\nPhase 2 (25 s): TILT the camera slowly left/right, then forward/back.\n");
        }
        if cam.capture_preview().is_ok() {
            frames += 1;
        }
        let _ = cam.wait_event(10);
        let phase = if requested { 2 } else { 1 };
        let Ok(n) = cam.get_config("pfeosextra") else { continue };
        let text = n.value.as_text();
        let (evf, evt) = text.split_once('|').unwrap_or((&text, ""));
        let items = evf
            .trim()
            .strip_prefix("evf")
            .unwrap_or("")
            .split_whitespace()
            .map(|b| ("evf", b))
            .chain(evt.trim().strip_prefix("evt").unwrap_or("").split_whitespace().map(|b| ("evt", b)));
        for (kind, item) in items {
            let Some((code, hex)) = item.split_once(':') else { continue };
            let key = format!("{kind} {code}");
            *seen.entry((phase, key.clone())).or_default() += 1;
            // Live-view blocks repeat every frame: print only when the bytes change
            if kind == "evt" || last.get(&key).map(String::as_str) != Some(hex) {
                println!("{} {key} ({} bytes): {hex}", t(), hex.len() / 2);
                last.insert(key, hex.to_string());
            }
        }
    }
    let _ = cam.set_config("opcode", &crate::gp::Value::Text(LEVEL_STOP.into()));
    let _ = cam.set_config("output", &crate::gp::Value::Text("PC".into()));
    println!("\nLive-view frames: {frames}");
    for ((phase, key), count) in &seen {
        println!("  phase {phase}: {key} x{count}");
    }
    println!("Done. Copy everything above into the chat.");
}
