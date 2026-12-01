//! "Last shots" view: the newest 1, 4 or 8 pictures of the current session folder,
//! big, side by side (e.g. fullscreen on a second display while shooting).

use crate::gallery::{self, Entry, MetaAction};
use crate::rapidraw;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Images are kept for the newest this-many pictures (covers 8 + a few new ones).
const KEEP: usize = 16;

pub struct LastShots {
    dir: PathBuf,
    entries: Vec<Entry>,
    watch: gallery::DirWatch,
    tex: HashMap<PathBuf, TextureHandle>,
    requested: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    tx: Sender<PathBuf>,
    rx: Receiver<(PathBuf, Option<ColorImage>)>,
    pub errors: Vec<String>,
}

impl LastShots {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, req_rx) = std::sync::mpsc::channel::<PathBuf>();
        let (res_tx, rx) = std::sync::mpsc::channel();
        let req_rx = Arc::new(Mutex::new(req_rx));
        for i in 0..2 {
            let (req_rx, res_tx, ctx) = (req_rx.clone(), res_tx.clone(), ctx.clone());
            let _ = std::thread::Builder::new().name(format!("lastshots-{i}")).spawn(move || {
                loop {
                    let Ok(p) = req_rx.lock().unwrap().recv() else { return };
                    let img = gallery::load_image(&p, 2048);
                    if res_tx.send((p, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        LastShots {
            dir: PathBuf::new(),
            entries: Vec::new(),
            watch: gallery::DirWatch::default(),
            tex: HashMap::new(),
            requested: HashSet::new(),
            failed: HashSet::new(),
            tx,
            rx,
            errors: Vec::new(),
        }
    }

    pub fn set_dir(&mut self, dir: &Path) {
        if self.dir != dir {
            self.dir = dir.to_path_buf();
            self.entries.clear();
            self.watch = gallery::DirWatch::default();
        }
    }

    /// A new picture was saved: rescan right away.
    pub fn invalidate(&mut self) {
        self.watch.invalidate();
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.watch.due(&self.dir) {
            self.entries = gallery::scan(&self.dir);
            self.entries.truncate(KEEP);
            // Forget images that dropped out of the newest KEEP
            let keep: HashSet<&PathBuf> = self.entries.iter().map(|e| &e.show).collect();
            self.tex.retain(|p, _| keep.contains(p));
            self.requested.retain(|p| keep.contains(p));
        }
        while let Ok((p, img)) = self.rx.try_recv() {
            match img {
                Some(img) => {
                    let t = ctx.load_texture(format!("last:{}", p.display()), img, TextureOptions::LINEAR);
                    self.tex.insert(p, t);
                }
                None => {
                    self.failed.insert(p);
                }
            }
        }
    }

    fn texture(&mut self, p: &Path) -> Option<TextureHandle> {
        if !self.tex.contains_key(p) && !self.failed.contains(p) && self.requested.insert(p.to_path_buf()) {
            let _ = self.tx.send(p.to_path_buf());
        }
        self.tex.get(p).cloned()
    }

    /// Draw the newest `n` shots filling `ui`.
    pub fn show(&mut self, ui: &mut egui::Ui, n: usize, accent: Color32, dim: Color32) {
        self.refresh(ui.ctx());
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let painter = ui.painter_at(area);
        let (cols, rows) = grid_for(n, area.width() / area.height().max(1.0));
        let gap = 6.0;
        let cell = Vec2::new(
            (area.width() - gap * (cols as f32 - 1.0)) / cols as f32,
            (area.height() - gap * (rows as f32 - 1.0)) / rows as f32,
        );
        if self.entries.is_empty() {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                format!("No shots yet in\n{}", self.dir.display()),
                FontId::proportional(15.0),
                dim,
            );
            return;
        }

        let mut hovered = None;
        for k in 0..(cols * rows) {
            let (c, r) = (k % cols, k / cols);
            let rect =
                Rect::from_min_size(area.min + Vec2::new(c as f32 * (cell.x + gap), r as f32 * (cell.y + gap)), cell);
            painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(10, 11, 14));
            let Some(e) = self.entries.get(k) else { continue };
            let (show, stem, meta) = (e.show.clone(), e.stem.clone(), e.meta.clone());
            let resp = ui.interact(rect, ui.scope_id().with(("lastshot", k)), Sense::click());
            if resp.hovered() {
                hovered = Some(k);
            }
            match self.texture(&show) {
                Some(t) => {
                    let sz = t.size_vec2();
                    let fit = (rect.width() / sz.x).min(rect.height() / sz.y);
                    let img = Rect::from_center_size(rect.center(), sz * fit);
                    if !crate::hdrview::picture(ui, &show, img) {
                        painter.image(t.id(), img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    if meta.flag == Some(rapidraw::Flag::Reject) {
                        painter.rect_filled(img, CornerRadius::ZERO, Color32::from_black_alpha(140));
                    }
                    gallery::paint_meta_badges(&painter, img, &meta);
                }
                None => {
                    let msg = if self.failed.contains(&show) { "no preview" } else { "loading…" };
                    painter.text(rect.center(), Align2::CENTER_CENTER, msg, FontId::proportional(13.0), dim);
                }
            }
            // Caption
            let label = if k == 0 { format!("NEWEST · {stem}") } else { format!("#{} · {stem}", k + 1) };
            let g = painter.layout_no_wrap(label, FontId::proportional(11.0), Color32::WHITE);
            let br =
                Rect::from_min_size(Pos2::new(rect.left() + 6.0, rect.top() + 6.0), g.size() + Vec2::new(10.0, 6.0));
            painter.rect_filled(br, CornerRadius::same(4), Color32::from_black_alpha(170));
            painter.galley(br.min + Vec2::new(5.0, 3.0), g, Color32::WHITE);
            if k == 0 && n > 1 {
                painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(2.0, accent), egui::StrokeKind::Inside);
            } else if resp.hovered() {
                painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.5, dim), egui::StrokeKind::Inside);
            }
        }

        // RapidRAW keys: rate the picture under the mouse, or the newest one
        if let Some(a) = gallery::meta_key(ui.ctx()) {
            self.apply(hovered.unwrap_or(0), a);
        }
    }

    fn apply(&mut self, i: usize, a: MetaAction) {
        let Some(e) = self.entries.get_mut(i) else { return };
        let m = a.apply(&e.meta);
        match rapidraw::write_group(&e.files, &m) {
            Ok(()) => e.meta = rapidraw::read_group(&e.files),
            Err(err) => self.errors.push(format!("Could not save RapidRAW data for {}: {err}", e.stem)),
        }
    }
}

/// Columns × rows for `n` pictures, matching the area's shape.
pub fn grid_for(n: usize, aspect: f32) -> (usize, usize) {
    match n {
        0 | 1 => (1, 1),
        2..=4 => (2, 2),
        _ => {
            if aspect >= 1.0 {
                (4, 2)
            } else {
                (2, 4)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::grid_for;

    #[test]
    fn grids() {
        assert_eq!(grid_for(1, 1.6), (1, 1));
        assert_eq!(grid_for(4, 1.6), (2, 2));
        assert_eq!(grid_for(8, 1.6), (4, 2)); // landscape display
        assert_eq!(grid_for(8, 0.6), (2, 4)); // portrait display
    }
}
