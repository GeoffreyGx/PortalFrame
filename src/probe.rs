//! `portalframe --probe [camera-ip]`: a terminal diagnostic that prints everything
//! the camera reports while you turn dials, to see which settings follow the body.

use crate::gp::{Camera, ConfigNode, Event, WidgetKind};
use crate::worker::MODE_KEYS;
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
    let cam = match cam {
        Ok(c) => c,
        Err(e) => {
            println!(
                "Could not connect: {e}\n(Close the PortalFrame window first; only one program can use the camera.)"
            );
            return;
        }
    };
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
