//! Small helpers: durations, opening folders.

pub(super) fn open_path(p: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(p).spawn();
}

pub(super) fn fmt_dur(s: f64) -> String {
    let t = s.round() as u64;
    if s < 60.0 {
        if (s - s.round()).abs() > 0.05 { format!("{s:.1}s") } else { format!("{t}s") }
    } else if t < 3600 {
        format!("{}:{:02}", t / 60, t % 60)
    } else {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    }
}

pub(super) fn fmt_dur_precise(s: f64) -> String {
    if s < 60.0 { format!("{s:.1}s") } else { fmt_dur(s) }
}

pub(super) fn parse_dur(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('s');
    let parts: Vec<&str> = s.split(':').collect();
    let mut total = 0.0;
    for p in &parts {
        total = total * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    Some(total)
}
