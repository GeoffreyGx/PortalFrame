//! The live-view / review viewer and the histogram.

use super::*;

impl App {
    pub(super) fn viewer(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(avail, Sense::click());
        let painter = ui.painter_at(avail);
        painter.rect_filled(avail, CornerRadius::same(8), Color32::from_rgb(8, 9, 11));

        let reviewing = self.show_review && self.review.is_some();
        let view = if reviewing {
            self.review.as_ref()
        } else if self.live {
            self.live_view.as_ref()
        } else {
            None
        };

        let Some(v) = view else {
            // Placeholder
            let c = avail.center();
            paint_logo(&painter, c - Vec2::new(0.0, 40.0), 34.0);
            let (title, sub) = match &self.conn {
                Conn::Off => ("No camera connected", "Connect over USB or Wi-Fi from the top bar"),
                Conn::Connecting => ("Connecting…", "Opening a session with the camera"),
                Conn::On(_) => ("Live view is off", "Press  L  or the LIVE button to start, Space to shoot"),
            };
            painter.text(c + Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, title, FontId::proportional(20.0), TEXT);
            painter.text(c + Vec2::new(0.0, 42.0), Align2::CENTER_CENTER, sub, FontId::proportional(13.0), DIM);
            self.paint_mode_flash(ui, &painter, avail);
            return;
        };

        // Fit image. Shots are already upright (EXIF); only live view is rotated.
        let rot = if reviewing { 0 } else { self.live_rotation() };
        let [w, h] = if rot % 180 == 90 { [v.size[1], v.size[0]] } else { v.size };
        let aspect = w as f32 / h.max(1) as f32;
        let mut size = avail.size();
        if size.x / size.y > aspect {
            size.x = size.y * aspect;
        } else {
            size.y = size.x / aspect;
        }
        let rect = Rect::from_center_size(avail.center(), size);
        let hdr = reviewing && self.review_path.as_deref().is_some_and(|p| crate::hdrview::picture(ui, p, rect));
        if !hdr {
            paint_rotated(&painter, v.tex.id(), rect, rot, Color32::WHITE);
        }

        if self.prefs.clip
            && let Some(m) = &v.mask
        {
            let t = ui.input(|i| i.time) as f32;
            let a = 0.45 + 0.4 * (t * 5.0).sin().abs();
            paint_rotated(&painter, m.id(), rect, rot, Color32::from_white_alpha((a * 255.0) as u8));
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        if self.prefs.peak
            && !reviewing
            && let Some(pk) = &v.peak
        {
            paint_rotated(&painter, pk.id(), rect, rot, Color32::WHITE);
        }

        if self.prefs.grid {
            let s = Stroke::new(1.0, Color32::from_white_alpha(70));
            for i in 1..3 {
                let x = rect.left() + rect.width() * i as f32 / 3.0;
                let y = rect.top() + rect.height() * i as f32 / 3.0;
                painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], s);
                painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], s);
            }
        }

        if self.prefs.level && !reviewing {
            self.paint_level(&painter, rect);
        }

        // Badge
        let badge = if reviewing {
            format!("REVIEW · {}", self.review_name)
        } else if rot != 0 {
            format!("{} LIVE · {} {rot}°", icons::RECORD, icons::ARROW_CLOCKWISE)
        } else {
            format!("{} LIVE", icons::RECORD)
        };
        let bpos = rect.left_top() + Vec2::new(10.0, 10.0);
        let galley = painter.layout_no_wrap(badge, FontId::proportional(12.0), if reviewing { TEXT } else { BAD });
        let br = Rect::from_min_size(bpos, galley.size() + Vec2::new(14.0, 8.0));
        painter.rect_filled(br, CornerRadius::same(5), Color32::from_black_alpha(170));
        painter.galley(bpos + Vec2::new(7.0, 4.0), galley, TEXT);

        // Exposure readout
        let readout = ["shutterspeed", "aperture", "iso", "exposurecompensation"]
            .iter()
            .zip(["", "f/", "ISO ", "EV "])
            .filter_map(|(k, p)| {
                let alts: &[&str] = match *k {
                    "aperture" => &["aperture", "f-number"],
                    "shutterspeed" => &["shutterspeed", "shutterspeed2"],
                    _ => std::slice::from_ref(k),
                };
                self.cfg(alts).map(|n| {
                    let v = n.value.as_text();
                    if *k == "aperture" && v.starts_with('f') { v } else { format!("{p}{v}") }
                })
            })
            .collect::<Vec<_>>()
            .join("   ");
        if !readout.is_empty() {
            let galley = painter.layout_no_wrap(readout, FontId::monospace(13.0), TEXT);
            let pos = Pos2::new(rect.center().x - galley.size().x / 2.0, rect.bottom() - galley.size().y - 16.0);
            let br = Rect::from_min_size(pos - Vec2::new(10.0, 5.0), galley.size() + Vec2::new(20.0, 10.0));
            painter.rect_filled(br, CornerRadius::same(6), Color32::from_black_alpha(160));
            painter.galley(pos, galley, TEXT);
        }

        // Click = move the AF point / zoom window (Canon), double-click = move + focus
        if !reviewing && self.cfg(&["eoszoomposition"]).is_some() {
            let clicked = resp.clicked() || resp.double_clicked();
            if let Some(p) = resp.interact_pointer_pos().filter(|_| clicked)
                && rect.contains(p)
            {
                let shown = Pos2::new((p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height());
                // Back into the camera's own (unrotated) frame
                let f = rotate_norm(shown, (360 - rot) % 360);
                let x = (f.x * self.sensor[0]) as i32;
                let y = (f.y * self.sensor[1]) as i32;
                self.set_cfg("eoszoomposition", Value::Text(format!("{x},{y}")));
                self.af_point = Some(f);
                if resp.double_clicked() && self.cfg(&["autofocusdrive"]).is_some() {
                    self.cmd(Cmd::Autofocus);
                }
            }
            resp.on_hover_cursor(egui::CursorIcon::Crosshair)
                .on_hover_text("Click: move AF point · Double-click: move + autofocus");
        }
        if let (Some(f), false) = (self.af_point, reviewing) {
            let f = rotate_norm(f, rot);
            let c = Pos2::new(rect.left() + f.x * rect.width(), rect.top() + f.y * rect.height());
            let half = rect.width() * 0.04;
            let len = half * 0.45;
            let st = Stroke::new(2.0, ACCENT);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = c + Vec2::new(sx * half, sy * half);
                painter.line_segment([corner, corner - Vec2::new(sx * len, 0.0)], st);
                painter.line_segment([corner, corner - Vec2::new(0.0, sy * len)], st);
            }
        }
        // Last, so it sits on top of the picture
        self.paint_mode_flash(ui, &painter, avail);
    }

    /// Small electronic level in the top-right corner of the picture: a horizon
    /// line that tilts with the camera against fixed level marks, and the angle.
    fn paint_level(&self, painter: &egui::Painter, area: Rect) {
        let size = Vec2::new(118.0, 64.0);
        let r = Rect::from_min_size(Pos2::new(area.right() - size.x - 10.0, area.top() + 10.0), size);
        painter.rect_filled(r, CornerRadius::same(6), Color32::from_black_alpha(170));
        let Some(tilt) = self.level_tilt() else {
            painter.text(r.center(), Align2::CENTER_CENTER, "No level data", FontId::proportional(11.0), DIM);
            return;
        };
        let level = tilt.abs() < 0.5;
        let col = if level { Color32::from_rgb(80, 220, 110) } else { TEXT };
        let c = r.center() - Vec2::new(0.0, 8.0);
        let half = 40.0;
        // Fixed level marks at both ends
        let mark = Stroke::new(2.0, Color32::from_white_alpha(90));
        for sx in [-1.0, 1.0] {
            let x = c.x + sx * (half + 6.0);
            painter.line_segment([Pos2::new(x - 4.0, c.y), Pos2::new(x + 4.0, c.y)], mark);
        }
        // The horizon turns opposite to the camera, as it would in the frame
        let a = (-tilt).clamp(-45.0, 45.0).to_radians();
        let d = Vec2::new(a.cos(), a.sin()) * half;
        painter.line_segment([c - d, c + d], Stroke::new(2.5, col));
        painter.circle_filled(c, 2.5, col);
        painter.text(
            Pos2::new(r.center().x, r.bottom() - 11.0),
            Align2::CENTER_CENTER,
            format!("{tilt:+.0}°"),
            FontId::monospace(12.0),
            col,
        );
    }

    /// Big "AV" pill over the viewer for a moment after the mode dial turns.
    pub(super) fn paint_mode_flash(&mut self, ui: &egui::Ui, painter: &egui::Painter, area: Rect) {
        let Some((mode, t)) = &self.mode_flash else { return };
        let age = t.elapsed().as_secs_f32();
        const DUR: f32 = 1.6;
        if age > DUR {
            self.mode_flash = None;
            return;
        }
        let fade = if age < DUR - 0.4 { 1.0 } else { (DUR - age) / 0.4 };
        let text = format!("{}  {}", icons::APERTURE, mode_label(mode));
        let galley = painter.layout_no_wrap(text, FontId::proportional(30.0), TEXT.gamma_multiply(fade));
        let size = galley.size() + Vec2::new(44.0, 22.0);
        let r = Rect::from_center_size(area.center() - Vec2::new(0.0, area.height() * 0.25), size);
        painter.rect_filled(r, CornerRadius::same(16), Color32::from_black_alpha((190.0 * fade) as u8));
        painter.rect_stroke(
            r,
            CornerRadius::same(16),
            Stroke::new(1.5, ACCENT.gamma_multiply(fade)),
            egui::StrokeKind::Inside,
        );
        painter.galley(r.center() - galley.size() / 2.0, galley, TEXT);
        ui.ctx().request_repaint();
    }
}

/// Where a normalised point of an image lands once the image is turned `deg`
/// degrees clockwise (0, 90, 180 or 270).
pub(super) fn rotate_norm(p: Pos2, deg: u16) -> Pos2 {
    match deg % 360 {
        90 => Pos2::new(1.0 - p.y, p.x),
        180 => Pos2::new(1.0 - p.x, 1.0 - p.y),
        270 => Pos2::new(p.y, 1.0 - p.x),
        _ => p,
    }
}

/// Draw a texture into `rect`, turned `deg` degrees clockwise.
fn paint_rotated(p: &egui::Painter, tex: egui::TextureId, rect: Rect, deg: u16, tint: Color32) {
    let mut mesh = egui::Mesh::with_texture(tex);
    let back = (360 - deg % 360) % 360;
    for (pos, n) in [
        (rect.left_top(), Pos2::new(0.0, 0.0)),
        (rect.right_top(), Pos2::new(1.0, 0.0)),
        (rect.right_bottom(), Pos2::new(1.0, 1.0)),
        (rect.left_bottom(), Pos2::new(0.0, 1.0)),
    ] {
        mesh.vertices.push(egui::epaint::Vertex { pos, uv: rotate_norm(n, back), color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}

pub(super) fn draw_histogram(p: &egui::Painter, rect: Rect, h: Option<&Histogram>, mode: HistMode) {
    p.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(14, 15, 19));
    // quarter lines
    for i in 1..4 {
        let x = rect.left() + rect.width() * i as f32 / 4.0;
        p.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, Color32::from_white_alpha(10)),
        );
    }
    let Some(h) = h else {
        p.text(rect.center(), Align2::CENTER_CENTER, "no image", FontId::proportional(12.0), DIM);
        return;
    };
    let chans: Vec<(&[u32; 256], Color32)> = match mode {
        HistMode::Rgb => vec![
            (&h.r, Color32::from_rgba_unmultiplied(255, 70, 70, 120)),
            (&h.g, Color32::from_rgba_unmultiplied(70, 230, 90, 120)),
            (&h.b, Color32::from_rgba_unmultiplied(70, 130, 255, 120)),
        ],
        HistMode::Luma => vec![(&h.l, Color32::from_rgba_unmultiplied(225, 228, 235, 170))],
    };
    // Scale by the tallest non-extreme bin so clipping spikes don't flatten everything
    let max = chans.iter().flat_map(|(c, _)| c[2..254].iter()).copied().max().unwrap_or(1).max(1) as f32;
    let inner = rect.shrink(2.0);
    let bw = inner.width() / 256.0;
    for (c, col) in chans {
        let mut mesh = egui::Mesh::default();
        for (i, &v) in c.iter().enumerate() {
            let hgt = ((v as f32 / max).sqrt().min(1.0)) * inner.height();
            if hgt < 0.5 {
                continue;
            }
            let x0 = inner.left() + i as f32 * bw;
            let r = Rect::from_min_max(Pos2::new(x0, inner.bottom() - hgt), Pos2::new(x0 + bw + 0.3, inner.bottom()));
            mesh.add_colored_rect(r, col);
        }
        p.add(egui::Shape::mesh(mesh));
    }
    // Clipping warnings at the edges
    let total = h.total.max(1) as f32;
    let blown = [h.r[255], h.g[255], h.b[255]].into_iter().max().unwrap_or(0) as f32 / total;
    let crushed = h.l[0] as f32 / total;
    if blown > 0.002 {
        p.rect_filled(
            Rect::from_min_max(Pos2::new(rect.right() - 4.0, rect.top()), rect.right_bottom()),
            CornerRadius::ZERO,
            BAD,
        );
    }
    if crushed > 0.002 {
        p.rect_filled(
            Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + 4.0, rect.bottom())),
            CornerRadius::ZERO,
            Color32::from_rgb(70, 130, 255),
        );
    }
}
