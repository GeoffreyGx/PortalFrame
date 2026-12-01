//! Phosphor icon font (MIT, https://phosphoricons.com), bundled so icons render
//! identically on every OS instead of depending on system emoji fonts.
#![allow(dead_code)]

use eframe::egui::{FontData, FontDefinitions, FontFamily};

pub const FONT: &[u8] = include_bytes!("../assets/Phosphor.ttf");

pub const APERTURE: &str = "\u{E00A}";
pub const ARROW_CLOCKWISE: &str = "\u{E036}";
pub const ARROW_DOWN: &str = "\u{E03E}";
pub const ARROW_RIGHT: &str = "\u{E06C}";
pub const ARROW_SQUARE_OUT: &str = "\u{E5DE}";
pub const ARROW_UP: &str = "\u{E08E}";
pub const REFRESH: &str = "\u{E094}";
pub const BATTERY: &str = "\u{E0C2}";
pub const CAMERA: &str = "\u{E10E}";
pub const CARET_DOUBLE_LEFT: &str = "\u{E128}";
pub const CARET_DOUBLE_RIGHT: &str = "\u{E12A}";
pub const CARET_DOWN: &str = "\u{E136}";
pub const CARET_LEFT: &str = "\u{E138}";
pub const CARET_LINE_LEFT: &str = "\u{E132}";
pub const CARET_LINE_RIGHT: &str = "\u{E130}";
pub const CARET_RIGHT: &str = "\u{E13A}";
pub const CIRCLE: &str = "\u{E18A}";
pub const CIRCLE_HALF: &str = "\u{E18C}";
pub const CROSSHAIR: &str = "\u{E1D8}";
pub const FOLDER_OPEN: &str = "\u{E256}";
pub const GRID: &str = "\u{EC8C}";
pub const IMAGE: &str = "\u{E2CA}";
pub const INFINITY: &str = "\u{E634}";
pub const LAPTOP: &str = "\u{E586}";
pub const SEARCH: &str = "\u{E30C}";
pub const PLUGS: &str = "\u{EB56}";
pub const RECORD: &str = "\u{E3EE}";
pub const REPEAT: &str = "\u{E3F6}";
pub const STOP: &str = "\u{E46C}";
pub const TIMER: &str = "\u{E492}";
pub const USB: &str = "\u{E956}";
pub const WARNING: &str = "\u{E4E0}";
pub const WIFI: &str = "\u{E4EA}";
pub const X: &str = "\u{E4F6}";
pub const CARDS: &str = "\u{E0F8}";
pub const LOCK: &str = "\u{E2FA}";
pub const STACK: &str = "\u{E466}";
pub const FLAG: &str = "\u{E244}";
pub const PROHIBIT: &str = "\u{E3DE}";
pub const TAG: &str = "\u{E478}";
pub const STAR: &str = "\u{E46A}";

/// Font definitions with Phosphor as a fallback right after the text font.
pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    f.font_data.insert("phosphor".into(), FontData::from_static(FONT).into());
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = f.families.get_mut(&fam) {
            // Position 1: after the main text font so letters keep their normal shapes.
            list.insert(list.len().min(1), "phosphor".into());
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Context, FontId, RawInput};

    /// Every non-ASCII character used in the UI must exist in the bundled fonts,
    /// otherwise it renders as a box ("tofu").
    #[test]
    fn all_ui_glyphs_exist() {
        let ctx = Context::default();
        ctx.set_fonts(super::fonts());
        let mut out = ctx.run_ui(RawInput::default(), |_| {});
        out.textures_delta.clear();
        // Every source file, so new UI code is covered automatically
        fn walk(dir: &std::path::Path, out: &mut String) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push_str(&std::fs::read_to_string(&p).unwrap());
                }
            }
        }
        let mut src = String::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut src);
        let mut chars: Vec<char> = src.chars().filter(|c| !c.is_ascii()).collect();
        // \u{...} escapes in icons.rs
        for part in src.split("\\u{").skip(1) {
            if let Some(hex) = part.split('}').next()
                && let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            {
                chars.push(c);
            }
        }
        chars.sort();
        chars.dedup();
        let missing: Vec<String> = ctx.fonts_mut(|f| {
            chars
                .iter()
                .filter(|&&c| !f.has_glyph(&FontId::proportional(14.0), c))
                .map(|c| format!("{c} (U+{:04X})", *c as u32))
                .collect()
        });
        assert!(missing.is_empty(), "glyphs missing from fonts: {missing:?}");
        println!("checked {} glyphs", chars.len());
    }
}
