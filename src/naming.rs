//! File and folder name templates, e.g. `PF_{date}_{seq}` or `{yyyy}/{mm}-{dd} Session {session}`.

use chrono::{DateTime, Datelike, Local, Timelike};

/// Everything a template can refer to.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub now: DateTime<Local>,
    /// Running shot counter (persists across sessions)
    pub seq: u32,
    /// Index within the current timer/interval sequence (1-based)
    pub frame: u32,
    /// Session number (increments on each connection / "New folder")
    pub session: u32,
    pub camera: String,
    pub mode: String,
    pub iso: String,
    pub shutter: String,
    pub aperture: String,
}

impl Ctx {
    #[cfg(test)]
    pub fn sample() -> Self {
        Ctx {
            now: Local::now(),
            seq: 42,
            frame: 3,
            session: 7,
            camera: "Canon EOS 760D".into(),
            mode: "Manual".into(),
            iso: "400".into(),
            shutter: "1/125".into(),
            aperture: "5.6".into(),
        }
    }
}

/// (token, description) for the UI's token menu.
pub const TOKENS: &[(&str, &str)] = &[
    ("{date}", "2026-11-30"),
    ("{time}", "21-56-10"),
    ("{yyyy}", "year"),
    ("{yy}", "2-digit year"),
    ("{mm}", "month"),
    ("{dd}", "day"),
    ("{HH}", "hour"),
    ("{MM}", "minute"),
    ("{SS}", "second"),
    ("{seq}", "shot counter, 0001…"),
    ("{frame}", "number in the timer/interval sequence"),
    ("{session}", "session number"),
    ("{camera}", "camera model"),
    ("{mode}", "exposure mode"),
    ("{iso}", "ISO"),
    ("{shutter}", "shutter speed"),
    ("{aperture}", "aperture"),
];

/// Expand `{token}` / `{token:N}` (N = zero-pad width). Unknown tokens are kept as-is.
pub fn render(template: &str, c: &Ctx) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inner = &after[..close];
        let (name, width) = match inner.split_once(':') {
            Some((n, w)) => (n, w.parse::<usize>().ok()),
            None => (inner, None),
        };
        let num = |v: u32, default: usize| format!("{:0w$}", v, w = width.unwrap_or(default));
        let n = &c.now;
        let val = match name {
            "date" => Some(n.format("%Y-%m-%d").to_string()),
            "time" => Some(n.format("%H-%M-%S").to_string()),
            "yyyy" => Some(format!("{:04}", n.year())),
            "yy" => Some(format!("{:02}", n.year() % 100)),
            "mm" => Some(format!("{:02}", n.month())),
            "dd" => Some(format!("{:02}", n.day())),
            "HH" => Some(format!("{:02}", n.hour())),
            "MM" => Some(format!("{:02}", n.minute())),
            "SS" => Some(format!("{:02}", n.second())),
            "seq" => Some(num(c.seq, 4)),
            "frame" => Some(num(c.frame, 3)),
            "session" => Some(num(c.session, 3)),
            "camera" => Some(c.camera.replace(' ', "-")),
            "mode" => Some(c.mode.clone()),
            "iso" => Some(c.iso.clone()),
            "shutter" => Some(c.shutter.replace('/', "-")),
            "aperture" => Some(c.aperture.trim_start_matches('f').trim_start_matches('/').to_string()),
            _ => None,
        };
        match val {
            Some(v) => out.push_str(&v),
            None => {
                out.push('{');
                out.push_str(inner);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Make one path component safe on every OS.
pub fn clean_component(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() { '-' } else { ch }
        })
        .collect();
    let s = s.trim().trim_matches('.').trim().to_string();
    if s.is_empty() || s == ".." { String::new() } else { s }
}

/// A file stem (no extension) from a template.
pub fn file_stem(template: &str, c: &Ctx) -> String {
    let s = clean_component(&render(template, c));
    if s.is_empty() { format!("IMG_{:04}", c.seq) } else { s }
}

/// A relative folder path from a template; `/` separates sub-folders.
pub fn folder(template: &str, c: &Ctx) -> std::path::PathBuf {
    render(template, c).split(['/', '\\']).map(clean_component).filter(|p| !p.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn ctx() -> Ctx {
        Ctx { now: Local.with_ymd_and_hms(2026, 11, 30, 21, 5, 9).unwrap(), ..Ctx::sample() }
    }

    #[test]
    fn renders_tokens() {
        let c = ctx();
        assert_eq!(render("PF_{yyyy}{mm}{dd}-{HH}{MM}{SS}_{seq}", &c), "PF_20261130-210509_0042");
        assert_eq!(render("{date} {time}", &c), "2026-11-30 21-05-09");
        assert_eq!(render("{seq:6}_{frame}_{session:2}", &c), "000042_003_07");
        assert_eq!(render("{camera}_{iso}_{shutter}_f{aperture}", &c), "Canon-EOS-760D_400_1-125_f5.6");
    }

    #[test]
    fn keeps_unknown_and_broken_tokens() {
        let c = ctx();
        assert_eq!(render("a{nope}b", &c), "a{nope}b");
        assert_eq!(render("a{seq", &c), "a{seq");
    }

    #[test]
    fn sanitizes() {
        let c = ctx();
        assert_eq!(file_stem("x:y*z?", &c), "x-y-z-");
        assert_eq!(file_stem("   ", &c), "IMG_0042");
        assert_eq!(
            folder("{yyyy}/{mm}-{dd}/../Session {session}", &c),
            std::path::PathBuf::from("2026/11-30/Session 007")
        );
        assert_eq!(folder("", &c), std::path::PathBuf::new());
    }
}
