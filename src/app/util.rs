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

/// Tag every window of the app (main and Display 2) as Display P3, matching what
/// `colour::display_space` converts pictures to; macOS then matches it to each screen.
/// Also gives back the standard window background: the windows are created
/// transparent for the HDR view (see `hdrview`), which would leave the title bar
/// see-through; the background is painted beneath the HDR layers, so they still show.
/// Cheap enough to call every frame, so windows opened later are covered too.
#[cfg(target_os = "macos")]
pub(crate) fn tag_windows_display_p3() {
    use objc2_app_kit::{NSApplication, NSColor, NSColorSpace};
    use objc2_foundation::MainThreadMarker;
    if std::env::var_os("PORTALFRAME_NO_P3").is_some() {
        return; // diagnostics: compare with the untagged window
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    let p3 = NSColorSpace::displayP3ColorSpace();
    let bg = NSColor::windowBackgroundColor();
    for w in NSApplication::sharedApplication(mtm).windows().iter() {
        if w.colorSpace().as_deref() != Some(&*p3) {
            w.setColorSpace(Some(&p3));
        }
        if w.backgroundColor() != bg {
            w.setBackgroundColor(Some(&bg));
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn tag_windows_display_p3() {}
