//! Colours, egui style, app icon and small shared widgets.

use super::*;

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

pub(super) const BG: Color32 = Color32::from_rgb(12, 13, 16);
pub(super) const PANEL: Color32 = Color32::from_rgb(20, 22, 27);
pub(super) const CARD: Color32 = Color32::from_rgb(28, 31, 38);
pub(super) const LINE: Color32 = Color32::from_rgb(44, 48, 58);
pub(super) const TEXT: Color32 = Color32::from_rgb(222, 225, 232);
pub(super) const DIM: Color32 = Color32::from_rgb(130, 136, 150);
pub(super) const ACCENT: Color32 = Color32::from_rgb(245, 165, 36);
pub(super) const GOOD: Color32 = Color32::from_rgb(70, 205, 120);
pub(super) const BAD: Color32 = Color32::from_rgb(240, 70, 80);

pub(super) fn accent_button(ui: &mut egui::Ui, text: &str, w: f32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).strong().color(Color32::BLACK))
            .fill(ACCENT)
            .min_size(Vec2::new(w, 26.0))
            .corner_radius(CornerRadius::same(6)),
    )
}

pub(super) fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{} {text}", icons::RECORD)).size(12.0).color(color));
        });
}

/// Six-blade aperture mark.
pub(super) fn paint_logo(p: &egui::Painter, c: Pos2, r: f32) {
    p.circle_stroke(c, r, Stroke::new(r * 0.16, ACCENT));
    for i in 0..6 {
        let a = i as f32 * std::f32::consts::TAU / 6.0;
        let a2 = a + 0.9;
        let p1 = c + Vec2::angled(a) * r * 0.78;
        let p2 = c + Vec2::angled(a2) * r * 0.32;
        p.line_segment([p1, p2], Stroke::new(r * 0.12, ACCENT));
    }
}

pub(super) fn style(ctx: &egui::Context) {
    ctx.set_fonts(icons::fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.extreme_bg_color = Color32::from_rgb(16, 17, 21);
        v.faint_bg_color = Color32::from_rgb(24, 26, 32);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.75);
        v.selection.stroke = Stroke::new(1.0, Color32::BLACK);
        v.hyperlink_color = ACCENT;
        v.window_corner_radius = CornerRadius::same(10);
        v.window_stroke = Stroke::new(1.0, LINE);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(6);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 42, 51);
        v.widgets.inactive.bg_fill = Color32::from_rgb(38, 42, 51);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 57, 69);
        v.widgets.hovered.bg_fill = Color32::from_rgb(52, 57, 69);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));
        v.widgets.active.weak_bg_fill = Color32::from_rgb(62, 68, 82);
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(9.0, 4.0);
        s.spacing.interact_size.y = 24.0;
    });
}

pub fn icon() -> egui::IconData {
    // Procedural app icon: amber aperture ring on dark rounded square.
    let n = 128usize;
    let mut rgba = vec![0u8; n * n * 4];
    let c = n as f32 / 2.0;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let d = (dx * dx + dy * dy).sqrt();
            // rounded square mask
            let q = (dx.abs() - 44.0).max(0.0).hypot((dy.abs() - 44.0).max(0.0));
            let inside = q < 18.0;
            let i = (y * n + x) * 4;
            if !inside {
                continue;
            }
            let (mut r, mut g, mut b) = (20u8, 22u8, 27u8);
            let ang = dy.atan2(dx);
            let blade =
                ((ang * 6.0 / std::f32::consts::TAU).rem_euclid(1.0) - 0.5).abs() < 0.07 && d > 14.0 && d < 36.0;
            if (d > 36.0 && d < 44.0) || blade {
                (r, g, b) = (245, 165, 36);
            }
            rgba[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}
