//! HDR bracket planning: which camera values to use for each frame.
//! Pure logic (no camera access) so it can be unit-tested.

/// Parse a shutter-speed choice into seconds ("1/125", "0.3", "30", "2.5s").
/// Returns None for non-numeric entries like "bulb" or "auto".
pub fn shutter_secs(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('s').trim();
    let v = if let Some((a, b)) = s.split_once('/') {
        a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?
    } else {
        s.parse::<f64>().ok()?
    };
    (v.is_finite() && v > 0.0).then_some(v)
}

/// Parse an exposure-compensation choice ("-1.6", "+2", "0.3", "1 2/3").
pub fn ev_value(s: &str) -> Option<f64> {
    let s = s.trim().trim_start_matches('+');
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    // "1 2/3" / "-1 1/3"
    let (whole, frac) = s.split_once(' ')?;
    let w: f64 = whole.parse().ok()?;
    let (a, b) = frac.split_once('/')?;
    let f = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    Some(if w < 0.0 { w - f } else { w + f })
}

/// EV offsets for `n` frames spaced `step` apart, centred on 0 (darkest first).
pub fn offsets(n: u32, step: f64) -> Vec<f64> {
    let n = n.max(1);
    let mid = (n - 1) as f64 / 2.0;
    (0..n).map(|i| (i as f64 - mid) * step).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Camera value to set (exact choice string).
    pub value: String,
    /// Offset actually achieved, in EV relative to the base exposure.
    pub ev: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub frames: Vec<Frame>,
    /// How many requested frames collapsed into duplicates (range or cap reached).
    pub dropped: usize,
}

fn finish(frames: Vec<Frame>, requested: usize) -> Plan {
    let mut out: Vec<Frame> = Vec::new();
    for f in frames {
        if !out.iter().any(|o| o.value == f.value) {
            out.push(f);
        }
    }
    let dropped = requested - out.len();
    Plan { frames: out, dropped }
}

/// Bracket by shutter speed (Manual mode). `cap` = longest exposure allowed, in seconds.
pub fn plan_shutter(choices: &[String], current: &str, n: u32, step: f64, cap: Option<f64>) -> Result<Plan, String> {
    let base =
        shutter_secs(current).ok_or_else(|| format!("Set a normal shutter speed first (current: {current})."))?;
    let usable: Vec<(f64, &String)> = choices
        .iter()
        .filter_map(|c| shutter_secs(c).map(|s| (s, c)))
        .filter(|(s, _)| cap.is_none_or(|cap| *s <= cap * 1.0001))
        .collect();
    if usable.is_empty() {
        return Err("No shutter speeds available under the exposure cap.".into());
    }
    let offs = offsets(n, step);
    let frames = offs
        .iter()
        .map(|ev| {
            let target = base * 2f64.powf(*ev);
            let (secs, v) = usable
                .iter()
                .min_by(|a, b| {
                    let da = (a.0 / target).log2().abs();
                    let db = (b.0 / target).log2().abs();
                    da.total_cmp(&db)
                })
                .unwrap();
            Frame { value: (*v).clone(), ev: (secs / base).log2() }
        })
        .collect();
    Ok(finish(frames, offs.len()))
}

/// Bracket with exposure compensation (P / Tv / Av modes: the camera adjusts exposure).
pub fn plan_ec(choices: &[String], current: &str, n: u32, step: f64) -> Result<Plan, String> {
    let base = ev_value(current).unwrap_or(0.0);
    let usable: Vec<(f64, &String)> = choices.iter().filter_map(|c| ev_value(c).map(|v| (v, c))).collect();
    if usable.is_empty() {
        return Err("The camera offers no exposure-compensation values.".into());
    }
    let offs = offsets(n, step);
    let frames = offs
        .iter()
        .map(|ev| {
            let target = base + ev;
            let (v, s) = usable.iter().min_by(|a, b| (a.0 - target).abs().total_cmp(&(b.0 - target).abs())).unwrap();
            Frame { value: (*s).clone(), ev: v - base }
        })
        .collect();
    Ok(finish(frames, offs.len()))
}

/// Exposure mode family, independent of brand naming.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExpMode {
    Manual,
    Bulb,
    Shutter,
    Aperture,
    Program,
    Auto,
    Unknown,
}

pub fn classify_mode(s: &str) -> ExpMode {
    let l = s.trim().to_lowercase();
    match l.as_str() {
        "manual" | "m" | "manual mode" => ExpMode::Manual,
        "bulb" | "b" => ExpMode::Bulb,
        "tv" | "s" | "shutter priority" => ExpMode::Shutter,
        "av" | "a" | "aperture priority" => ExpMode::Aperture,
        "p" | "program" | "program ae" => ExpMode::Program,
        _ => {
            const AUTO: &[&str] = &[
                "auto",
                "green",
                "portrait",
                "landscape",
                "sports",
                "closeup",
                "night",
                "flash off",
                "scn",
                "food",
                "creative",
                "effect",
                "hdr",
                "miniature",
                "grainy",
                "soft focus",
                "panning",
                "dep",
                "movie",
                "toy",
                "scene",
                "intelligent",
            ];
            if AUTO.iter().any(|k| l.contains(k)) { ExpMode::Auto } else { ExpMode::Unknown }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon_shutters() -> Vec<String> {
        // As reported by libgphoto2 for EOS bodies
        "bulb 30 25 20 15 13 10 8 6 5 4 3.2 2.5 2 1.6 1.3 1 0.8 0.6 0.5 0.4 0.3 1/4 1/5 1/6 1/8 1/10 1/13 1/15 1/20 \
         1/25 1/30 1/40 1/50 1/60 1/80 1/100 1/125 1/160 1/200 1/250 1/320 1/400 1/500 1/640 1/800 1/1000 1/1250 \
         1/1600 1/2000 1/2500 1/3200 1/4000"
            .split_whitespace()
            .map(String::from)
            .collect()
    }

    #[test]
    fn parses_values() {
        assert_eq!(shutter_secs("1/125"), Some(0.008));
        assert_eq!(shutter_secs("2.5"), Some(2.5));
        assert_eq!(shutter_secs("30s"), Some(30.0));
        assert_eq!(shutter_secs("bulb"), None);
        assert_eq!(ev_value("-1.6"), Some(-1.6));
        assert_eq!(ev_value("+2"), Some(2.0));
        assert!((ev_value("-1 2/3").unwrap() + 5.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn offsets_are_centred() {
        assert_eq!(offsets(3, 2.0), vec![-2.0, 0.0, 2.0]);
        assert_eq!(offsets(4, 1.0), vec![-1.5, -0.5, 0.5, 1.5]);
    }

    #[test]
    fn shutter_bracket_5_by_1ev() {
        let p = plan_shutter(&canon_shutters(), "1/125", 5, 1.0, None).unwrap();
        let v: Vec<&str> = p.frames.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(v, ["1/500", "1/250", "1/125", "1/60", "1/30"]);
        assert_eq!(p.dropped, 0);
    }

    #[test]
    fn cap_limits_longest_exposure() {
        // Base 1/4 s, ±2 EV in 5 frames would reach 1 s; cap at 1/2 s
        let p = plan_shutter(&canon_shutters(), "1/4", 5, 1.0, Some(0.5)).unwrap();
        let v: Vec<&str> = p.frames.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(v, ["1/15", "1/8", "1/4", "0.5"]);
        assert_eq!(p.dropped, 1);
    }

    #[test]
    fn bulb_is_rejected_as_base() {
        assert!(plan_shutter(&canon_shutters(), "bulb", 3, 1.0, None).is_err());
    }

    #[test]
    fn ec_bracket_clamps_to_range() {
        let ec: Vec<String> = ["-2", "-1.6", "-1.3", "-1", "-0.6", "-0.3", "0", "0.3", "0.6", "1", "1.3", "1.6", "2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let p = plan_ec(&ec, "1", 3, 2.0).unwrap();
        let v: Vec<&str> = p.frames.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(v, ["-1", "1", "2"]); // +3 clamps to +2
        assert!((p.frames[2].ev - 1.0).abs() < 1e-9);
    }
}
