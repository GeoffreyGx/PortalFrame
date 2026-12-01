//! Gallery tab: thumbnails of every picture in the current output folder.
//! RAW files are shown via the full-size JPEG preview the camera embeds in them.

use crate::imaging;
use crate::rapidraw::{self, Flag, Meta};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const JPEG_EXT: &[&str] = &["jpg", "jpeg"];
/// Decoded by the OS (HEIF, AVIF): macOS only
#[cfg(target_os = "macos")]
const OS_EXT: &[&str] = crate::macimg::EXTRA_EXT;
#[cfg(not(target_os = "macos"))]
const OS_EXT: &[&str] = &[];
const RAW_EXT: &[&str] = &["cr2", "cr3", "crw", "nef", "nrw", "arw", "raf", "orf", "rw2", "pef", "dng", "srw"];

/// Decides when a folder needs rescanning: when its modification time changes (a
/// picture added/removed, or RapidRAW replacing a sidecar — it writes atomically),
/// when told to, or every 30 s as a safety net. Checking costs one `stat` per second.
#[derive(Default)]
pub struct DirWatch {
    mtime: Option<SystemTime>,
    last_check: Option<Instant>,
    last_scan: Option<Instant>,
}

impl DirWatch {
    pub fn invalidate(&mut self) {
        self.last_scan = None;
    }

    /// True when `dir` should be rescanned now (and records that it was).
    pub fn due(&mut self, dir: &Path) -> bool {
        let forced = self.last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
        let check = forced || self.last_check.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
        if !check {
            return false;
        }
        self.last_check = Some(Instant::now());
        let mtime = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        if forced || mtime != self.mtime {
            self.mtime = mtime;
            self.last_scan = Some(Instant::now());
            return true;
        }
        false
    }
}

pub struct Entry {
    pub stem: String,
    pub files: Vec<PathBuf>,
    /// File used for the picture (JPEG if there is one)
    pub show: PathBuf,
    pub modified: SystemTime,
    pub kinds: String,
    /// RapidRAW rating / flag / label / tags
    pub meta: Meta,
}

enum Loaded {
    Thumb(PathBuf, Option<ColorImage>),
    Large(PathBuf, Option<ColorImage>),
}

pub struct Gallery {
    dir: PathBuf,
    entries: Vec<Entry>,
    thumbs: HashMap<PathBuf, TextureHandle>,
    requested: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    thumb_tx: Sender<PathBuf>,
    large_tx: Sender<PathBuf>,
    res_rx: Receiver<Loaded>,
    watch: DirWatch,
    open: Option<usize>,
    large: Option<(PathBuf, TextureHandle)>,
    large_requested: Option<PathBuf>,
    pub thumb_size: f32,
    hovered: Option<usize>,
    tag_input: String,
    /// Problems to show in the app log
    pub errors: Vec<String>,
}

impl Gallery {
    pub fn new(ctx: egui::Context) -> Self {
        let (thumb_tx, thumb_rx) = std::sync::mpsc::channel::<PathBuf>();
        let (large_tx, large_rx) = std::sync::mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = std::sync::mpsc::channel();
        let thumb_rx = Arc::new(Mutex::new(thumb_rx));
        for i in 0..2 {
            let rx = thumb_rx.clone();
            let tx = res_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new().name(format!("thumbs-{i}")).spawn(move || {
                loop {
                    let Ok(p) = rx.lock().unwrap().recv() else { return };
                    let img = load_image(&p, 360);
                    if tx.send(Loaded::Thumb(p, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        let _ = std::thread::Builder::new().name("gallery-large".into()).spawn(move || {
            while let Ok(mut p) = large_rx.recv() {
                // Only the latest request matters when flicking through quickly
                while let Ok(newer) = large_rx.try_recv() {
                    p = newer;
                }
                let img = load_image(&p, 2560);
                if res_tx.send(Loaded::Large(p, img)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Gallery {
            dir: PathBuf::new(),
            entries: Vec::new(),
            thumbs: HashMap::new(),
            requested: HashSet::new(),
            failed: HashSet::new(),
            thumb_tx,
            large_tx,
            res_rx,
            watch: DirWatch::default(),
            open: None,
            large: None,
            large_requested: None,
            thumb_size: 180.0,
            hovered: None,
            tag_input: String::new(),
            errors: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn set_dir(&mut self, dir: &Path) {
        if self.dir != dir {
            self.dir = dir.to_path_buf();
            self.entries.clear();
            self.open = None;
            self.watch = DirWatch::default();
            // Thumbnails of other folders would otherwise pile up in GPU memory
            self.thumbs.clear();
            self.requested.clear();
            self.failed.clear();
            self.large = None;
            self.large_requested = None;
        }
    }

    /// A picture is open in the large view (Esc/arrows belong to the gallery).
    pub fn is_viewing(&self) -> bool {
        self.open.is_some()
    }

    /// Rescan soon (a new picture was saved).
    pub fn invalidate(&mut self) {
        self.watch.invalidate();
    }

    fn rescan_if_needed(&mut self) {
        if !self.watch.due(&self.dir) {
            return;
        }
        let open_path = self.open.and_then(|i| self.entries.get(i)).map(|e| e.show.clone());
        self.entries = scan(&self.dir);
        // keep the large view on the same picture after a rescan
        self.open = open_path.and_then(|p| self.entries.iter().position(|e| e.show == p));
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(l) = self.res_rx.try_recv() {
            match l {
                Loaded::Thumb(p, Some(img)) => {
                    let t = ctx.load_texture(format!("thumb:{}", p.display()), img, TextureOptions::LINEAR);
                    self.thumbs.insert(p, t);
                }
                Loaded::Thumb(p, None) => {
                    self.failed.insert(p);
                }
                Loaded::Large(p, Some(img)) => {
                    let t = ctx.load_texture("gallery-large", img, TextureOptions::LINEAR);
                    self.large = Some((p, t));
                }
                Loaded::Large(p, None) => {
                    self.failed.insert(p);
                }
            }
        }
    }

    fn thumb(&mut self, p: &Path) -> Option<&TextureHandle> {
        if !self.thumbs.contains_key(p) && !self.failed.contains(p) && self.requested.insert(p.to_path_buf()) {
            let _ = self.thumb_tx.send(p.to_path_buf());
        }
        self.thumbs.get(p)
    }

    /// Change rating/label/tags of entry `i` and save them to RapidRAW sidecars.
    fn set_meta(&mut self, i: usize, meta: Meta) {
        let Some(e) = self.entries.get_mut(i) else { return };
        match rapidraw::write_group(&e.files, &meta) {
            Ok(()) => e.meta = rapidraw::read_group(&e.files),
            Err(err) => self.errors.push(format!("Could not save RapidRAW data for {}: {err}", e.stem)),
        }
    }

    fn apply(&mut self, i: usize, a: MetaAction) {
        if let Some(e) = self.entries.get(i) {
            let m = a.apply(&e.meta);
            self.set_meta(i, m);
        }
    }

    /// Draw the gallery into `ui`. `accent` colours the selection.
    pub fn show(&mut self, ui: &mut egui::Ui, accent: Color32, dim: Color32) {
        self.rescan_if_needed();
        self.receive(ui.ctx());
        // RapidRAW keys act on the open picture, or the one under the mouse in the grid
        let target = self.open.or(self.hovered);
        if let (Some(i), Some(a)) = (target, meta_key(ui.ctx())) {
            self.apply(i, a);
        }
        if self.open.is_some() {
            self.show_large(ui, accent, dim);
        } else {
            self.show_grid(ui, accent, dim);
        }
    }

    fn show_grid(&mut self, ui: &mut egui::Ui, accent: Color32, dim: Color32) {
        if self.entries.is_empty() {
            let r = ui.available_rect_before_wrap();
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                format!("No pictures yet in\n{}", self.dir.display()),
                FontId::proportional(14.0),
                dim,
            );
            return;
        }
        let s = self.thumb_size;
        let gap = 10.0;
        let tile = Vec2::new(s, s * 0.72 + 20.0);
        let cols = ((ui.available_width() + gap) / (tile.x + gap)).floor().max(1.0) as usize;
        let rows = self.entries.len().div_ceil(cols);
        self.hovered = None;
        // show_rows needs exact row heights: tile height + item spacing
        ui.spacing_mut().item_spacing.y = gap;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, tile.y, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for col in 0..cols {
                        let i = row * cols + col;
                        if i >= self.entries.len() {
                            break;
                        }
                        let (rect, resp) = ui.allocate_exact_size(tile, Sense::click());
                        let img_rect = Rect::from_min_size(rect.min, Vec2::new(s, s * 0.72));
                        let p = ui.painter_at(rect);
                        p.rect_filled(img_rect, CornerRadius::same(6), Color32::from_rgb(18, 19, 24));
                        let show = self.entries[i].show.clone();
                        let failed = self.failed.contains(&show);
                        if let Some(t) = self.thumb(&show) {
                            let sz = t.size_vec2();
                            let fit = (img_rect.width() / sz.x).min(img_rect.height() / sz.y);
                            let r = Rect::from_center_size(img_rect.center(), sz * fit);
                            p.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                        } else {
                            let msg = if failed { "no preview" } else { "…" };
                            p.text(img_rect.center(), Align2::CENTER_CENTER, msg, FontId::proportional(12.0), dim);
                        }
                        let e = &self.entries[i];
                        if e.meta.flag == Some(Flag::Reject) {
                            p.rect_filled(img_rect, CornerRadius::same(6), Color32::from_black_alpha(150));
                        }
                        paint_meta_badges(&p, img_rect, &e.meta);
                        // kind badge
                        let g = p.layout_no_wrap(e.kinds.clone(), FontId::proportional(10.0), Color32::WHITE);
                        let br = Rect::from_min_size(
                            img_rect.left_top() + Vec2::new(5.0, 5.0),
                            g.size() + Vec2::new(8.0, 4.0),
                        );
                        p.rect_filled(br, CornerRadius::same(4), Color32::from_black_alpha(170));
                        p.galley(br.min + Vec2::new(4.0, 2.0), g, Color32::WHITE);
                        // name
                        let name = p.layout(e.stem.clone(), FontId::proportional(11.0), dim, s);
                        p.galley(Pos2::new(rect.left(), img_rect.bottom() + 3.0), name, dim);
                        if resp.hovered() {
                            p.rect_stroke(
                                img_rect,
                                CornerRadius::same(6),
                                Stroke::new(2.0, accent),
                                egui::StrokeKind::Inside,
                            );
                            self.hovered = Some(i);
                        }
                        if resp.clicked() {
                            self.open = Some(i);
                        }
                    }
                });
            }
        });
    }

    fn show_large(&mut self, ui: &mut egui::Ui, accent: Color32, dim: Color32) {
        let n = self.entries.len();
        let Some(i) = self.open.filter(|i| *i < n) else {
            self.open = None;
            return;
        };
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        let (left, right, esc) = ui.input(|inp| {
            (inp.key_pressed(Key::ArrowLeft), inp.key_pressed(Key::ArrowRight), inp.key_pressed(Key::Escape))
        });
        // While typing a tag, arrows move the text cursor and Esc leaves the field
        let (left, right, esc) = (left && !typing, right && !typing, esc && !typing);
        let mut go: Option<usize> = None;
        ui.horizontal(|ui| {
            if ui.button(format!("{} Back", crate::icons::CARET_LEFT)).clicked() || esc {
                self.open = None;
            }
            if ui.add_enabled(i > 0, egui::Button::new(crate::icons::CARET_LEFT)).clicked() || (left && i > 0) {
                go = Some(i - 1);
            }
            ui.label(RichText::new(format!("{} / {n}", i + 1)).color(dim));
            if ui.add_enabled(i + 1 < n, egui::Button::new(crate::icons::CARET_RIGHT)).clicked() || (right && i + 1 < n)
            {
                go = Some(i + 1);
            }
            let e = &self.entries[i];
            ui.label(RichText::new(&e.stem).strong());
            ui.label(RichText::new(&e.kinds).color(accent).size(11.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Show in folder").clicked() {
                    reveal(&e.show);
                }
                for f in e.files.iter().rev() {
                    let ext = f.extension().map(|x| x.to_string_lossy().to_uppercase()).unwrap_or_default();
                    if ui.button(format!("Open {ext}")).on_hover_text("Open in the default app").clicked() {
                        open_file(f);
                    }
                }
            });
        });
        if self.open.is_none() {
            return;
        }
        if let Some(g) = go {
            self.open = Some(g);
            return;
        }
        let current = self.entries[i].meta.clone();
        let mut edit: Option<Meta> = None;
        ui.horizontal_wrapped(|ui| {
            if let Some(m) = meta_editor(ui, &current, &mut self.tag_input, accent, dim) {
                edit = Some(m);
            }
        });
        if let Some(m) = edit {
            self.set_meta(i, m);
        }
        let show = self.entries[i].show.clone();
        let have_large = self.large.as_ref().is_some_and(|(p, _)| *p == show);
        if !have_large && self.large_requested.as_ref() != Some(&show) && !self.failed.contains(&show) {
            self.large_requested = Some(show.clone());
            let _ = self.large_tx.send(show.clone());
        }
        // Preload neighbours' thumbnails
        for j in [i.wrapping_sub(1), i + 1] {
            if let Some(e) = self.entries.get(j) {
                let p = e.show.clone();
                self.thumb(&p);
            }
        }

        let avail = ui.available_rect_before_wrap();
        ui.allocate_rect(avail, Sense::hover());
        let painter = ui.painter_at(avail);
        painter.rect_filled(avail, CornerRadius::same(8), Color32::from_rgb(8, 9, 11));
        let tex =
            if have_large { self.large.as_ref().map(|(_, t)| t.clone()) } else { self.thumbs.get(&show).cloned() };
        match tex {
            Some(t) => {
                let sz = t.size_vec2();
                let fit = (avail.width() / sz.x).min(avail.height() / sz.y);
                let r = Rect::from_center_size(avail.center(), sz * fit);
                if !crate::hdrview::picture(ui, &show, r) {
                    painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                if !have_large && !self.failed.contains(&show) {
                    painter.text(
                        r.right_top() + Vec2::new(-10.0, 10.0),
                        Align2::RIGHT_TOP,
                        "loading…",
                        FontId::proportional(12.0),
                        dim,
                    );
                }
            }
            None => {
                let msg = if self.failed.contains(&show) { "No preview available for this file" } else { "loading…" };
                painter.text(avail.center(), Align2::CENTER_CENTER, msg, FontId::proportional(14.0), dim);
            }
        }
    }
}

pub struct FolderInfo {
    pub path: PathBuf,
    pub count: usize,
    pub newest: SystemTime,
}

/// Folders under `base` (up to `depth` levels, including `base`) that contain pictures.
/// Newest first.
pub fn image_folders(base: &Path, depth: usize) -> Vec<FolderInfo> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<FolderInfo>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut count = 0;
        let mut newest = SystemTime::UNIX_EPOCH;
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                subdirs.push(p);
            } else if is_image(&p) {
                count += 1;
                newest = newest.max(md.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            }
        }
        if count > 0 {
            out.push(FolderInfo { path: dir.to_path_buf(), count, newest });
        }
        if depth > 0 {
            for d in subdirs {
                walk(&d, depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(base, depth, &mut out);
    out.sort_by_key(|f| std::cmp::Reverse(f.newest));
    out
}

pub fn is_image(p: &Path) -> bool {
    let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    JPEG_EXT.contains(&ext.as_str()) || OS_EXT.contains(&ext.as_str()) || RAW_EXT.contains(&ext.as_str())
}

/// List image files in `dir`, grouping RAW + JPEG pairs by file stem. Newest first.
pub fn scan(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut groups: HashMap<String, Vec<(PathBuf, SystemTime)>> = HashMap::new();
    for e in rd.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
        if name.starts_with('.') {
            continue;
        }
        if !is_image(&p) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        groups.entry(stem).or_default().push((p, md.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
    }
    let mut out: Vec<Entry> = groups
        .into_iter()
        .map(|(stem, mut files)| {
            files.sort_by_key(|(p, _)| !is_rendered(p)); // JPEG / HEIF first (shown), RAW after
            let modified = files.iter().map(|f| f.1).max().unwrap_or(SystemTime::UNIX_EPOCH);
            let mut kinds: Vec<String> = files
                .iter()
                .map(|(p, _)| {
                    if is_jpeg(p) {
                        "JPG".into()
                    } else {
                        p.extension().unwrap_or_default().to_string_lossy().to_uppercase()
                    }
                })
                .collect();
            kinds.reverse(); // RAW+JPG
            let files: Vec<PathBuf> = files.into_iter().map(|f| f.0).collect();
            let meta = rapidraw::read_group(&files);
            Entry { stem, show: files[0].clone(), files, modified, kinds: kinds.join("+"), meta }
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.stem.cmp(&a.stem)));
    out
}

fn is_jpeg(p: &Path) -> bool {
    p.extension().is_some_and(|x| JPEG_EXT.contains(&x.to_string_lossy().to_lowercase().as_str()))
}

/// A finished picture (JPEG, HEIF, AVIF) rather than a RAW
fn is_rendered(p: &Path) -> bool {
    is_jpeg(p) || p.extension().is_some_and(|x| OS_EXT.contains(&x.to_string_lossy().to_lowercase().as_str()))
}

pub fn load_image(p: &Path, max: u32) -> Option<ColorImage> {
    #[cfg(target_os = "macos")]
    if is_rendered(p) && !is_jpeg(p) {
        let rgb = crate::macimg::decode_sdr(p, max)?;
        let mut img = ColorImage::from_rgb([rgb.w, rgb.h], &rgb.px);
        crate::colour::to_display(&rgb.space, &mut img);
        return Some(img);
    }
    let data = std::fs::read(p).ok()?;
    let rgb = if is_jpeg(p) {
        imaging::decode_jpeg(&data, Some(max)).ok()?
    } else {
        // RAW: the embedded preview is usually unrotated and untagged; the RAW header
        // has the orientation and the colour space (Adobe RGB when the camera is set so)
        let fallback_space = crate::colour::exif_space(&data);
        imaging::decode_oriented(embedded_jpeg(&data)?, Some(max), imaging::tiff_orientation(&data), fallback_space)
            .ok()?
    };
    let mut img = ColorImage::from_rgb([rgb.w, rgb.h], &rgb.px);
    crate::colour::to_display(&rgb.space, &mut img);
    Some(img)
}

/// Largest complete JPEG stream inside a RAW file (CR2/NEF/ARW/DNG/... all embed one).
pub fn embedded_jpeg(data: &[u8]) -> Option<&[u8]> {
    let mut best: Option<(usize, usize)> = None;
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0xFF
            && data[i + 1] == 0xD8
            && data[i + 2] == 0xFF
            && let Some(end) = jpeg_end(data, i)
        {
            if best.is_none_or(|(s, e)| end - i > e - s) {
                best = Some((i, end));
            }
            i = end; // skip past this stream (and the thumbnails inside it)
            continue;
        }
        i += 1;
    }
    best.filter(|(s, e)| e - s > 2048).map(|(s, e)| &data[s..e])
}

/// Walk JPEG segments from SOI at `start`; return the offset just past EOI.
fn jpeg_end(d: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 2;
    loop {
        if i + 4 > d.len() || d[i] != 0xFF {
            return None;
        }
        let m = d[i + 1];
        match m {
            0xD9 => return Some(i + 2),
            0xFF => i += 1, // fill byte
            0xD0..=0xD7 | 0x01 => i += 2,
            0xDA => {
                // Start of scan: skip header, then entropy-coded data until a real marker
                let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
                i += 2 + len;
                while i + 1 < d.len() {
                    if d[i] == 0xFF {
                        let n = d[i + 1];
                        if n == 0x00 || (0xD0..=0xD7).contains(&n) || n == 0xFF {
                            i += if n == 0xFF { 1 } else { 2 };
                            continue;
                        }
                        break; // next marker (EOI or another scan)
                    }
                    i += 1;
                }
            }
            _ => {
                let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
                if len < 2 {
                    return None;
                }
                i += 2 + len;
            }
        }
    }
}

fn open_file(p: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

fn reveal(p: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_jpeg(w: u32, h: u32) -> Vec<u8> {
        let px = vec![128u8; (w * h * 3) as usize];
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
            .encode(&px, w, h, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    #[test]
    fn finds_largest_embedded_jpeg() {
        // Fake RAW: header, small thumbnail JPEG, junk, big preview JPEG, junk
        let small = tiny_jpeg(16, 16);
        let big = tiny_jpeg(640, 480);
        let mut raw = b"II*\0fake-raw-header".to_vec();
        raw.extend_from_slice(&small);
        raw.extend_from_slice(&[0x12, 0xFF, 0xD8, 0x00, 0x34]); // broken SOI-ish junk
        let big_at = raw.len();
        raw.extend_from_slice(&big);
        raw.extend_from_slice(b"sensor data...");
        let found = embedded_jpeg(&raw).expect("should find preview");
        assert_eq!(found.as_ptr() as usize, raw[big_at..].as_ptr() as usize);
        assert_eq!(found.len(), big.len());
        let img = image::load_from_memory(found).unwrap();
        assert_eq!((img.width(), img.height()), (640, 480));
    }

    #[test]
    fn scan_pairs_raw_and_jpeg() {
        let dir = std::env::temp_dir().join(format!("pf-gallery-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["A_0001.JPG", "A_0001.CR2", "B_0002.CR2", "notes.txt", ".hidden.JPG"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let e = scan(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(e.len(), 2);
        let a = e.iter().find(|x| x.stem == "A_0001").unwrap();
        assert_eq!(a.kinds, "CR2+JPG");
        assert!(a.show.to_string_lossy().ends_with(".JPG"));
        let b = e.iter().find(|x| x.stem == "B_0002").unwrap();
        assert_eq!(b.kinds, "CR2");
    }

    #[test]
    fn rapidraw_keys() {
        let ctx = egui::Context::default();
        let press = |key: Key, shift: bool| {
            let mut got = None;
            let input = egui::RawInput {
                // press + release, like a real keyboard (unreleased keys count as repeats)
                events: [true, false]
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers: if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
                    })
                    .to_vec(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| got = meta_key(ui.ctx()));
            out.textures_delta.clear();
            got
        };
        assert_eq!(press(Key::Num3, false), Some(MetaAction::Rate(3)));
        assert_eq!(press(Key::Num0, false), Some(MetaAction::Rate(0)));
        assert_eq!(press(Key::Num3, true), Some(MetaAction::Color(Some(2))));
        assert_eq!(rapidraw::COLORS[2].0, "green");
        assert_eq!(press(Key::Num0, true), Some(MetaAction::Color(None)));
        assert_eq!(press(Key::P, true), Some(MetaAction::TogglePick));
        assert_eq!(press(Key::P, false), None);
        assert_eq!(press(Key::X, false), Some(MetaAction::ToggleReject));
        assert_eq!(press(Key::U, false), Some(MetaAction::Unflag));
        // Typing in a text field must not rate pictures
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("some text field")));
        assert_eq!(press(Key::Num3, false), None);
    }

    #[test]
    fn finds_image_folders() {
        let base = std::env::temp_dir().join(format!("pf-folders-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (d, f) in [
            ("", "x.JPG"),
            ("2026-11-30_S01", "a.CR2"),
            ("2026-11-30_S01", "a.JPG"),
            ("empty", "notes.txt"),
            ("y/2026/deep", "b.JPG"),
            (".hidden", "c.JPG"),
        ] {
            std::fs::create_dir_all(base.join(d)).unwrap();
            std::fs::write(base.join(d).join(f), b"x").unwrap();
        }
        let f = image_folders(&base, 3);
        let _ = std::fs::remove_dir_all(&base);
        let mut names: Vec<String> =
            f.iter().map(|i| i.path.strip_prefix(&base).unwrap().display().to_string()).collect();
        names.sort();
        assert_eq!(names, ["", "2026-11-30_S01", "y/2026/deep"]);
        assert_eq!(f.iter().find(|i| i.path.ends_with("2026-11-30_S01")).unwrap().count, 2);
    }
}

// ---------------------------------------------------------------------------
// Rating / label / tag editing (shared by the gallery and the "Last shot" card)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetaAction {
    Rate(u8),
    Color(Option<usize>),
    TogglePick,
    ToggleReject,
    Unflag,
}

impl MetaAction {
    pub fn apply(self, m: &Meta) -> Meta {
        let mut m = m.clone();
        match self {
            MetaAction::Rate(r) => m.rating = r,
            MetaAction::Color(c) => m.color = c.map(|i| rapidraw::COLORS[i].0.to_string()),
            MetaAction::TogglePick => m.flag = if m.flag == Some(Flag::Pick) { None } else { Some(Flag::Pick) },
            MetaAction::ToggleReject => m.flag = if m.flag == Some(Flag::Reject) { None } else { Some(Flag::Reject) },
            MetaAction::Unflag => m.flag = None,
        }
        m
    }
}

/// RapidRAW's default keys: 0-5 rating, Shift+0-5 colour label (none, red, yellow,
/// green, blue, purple), Shift+P pick, X reject, U unflag. Ignored while typing.
pub fn meta_key(ctx: &egui::Context) -> Option<MetaAction> {
    if ctx.memory(|m| m.focused().is_some()) {
        return None;
    }
    ctx.input(|i| {
        for ev in &i.events {
            let egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } = ev else { continue };
            // Physical key so Shift+1 is still "1" on every keyboard layout
            let k = physical_key.unwrap_or(*key);
            if modifiers.command || modifiers.alt {
                continue;
            }
            let digit = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5].iter().position(|d| *d == k);
            match (digit, modifiers.shift, k) {
                (Some(0), true, _) => return Some(MetaAction::Color(None)),
                (Some(d), true, _) => return Some(MetaAction::Color(Some(d - 1))),
                (Some(d), false, _) => return Some(MetaAction::Rate(d as u8)),
                (None, true, Key::P) => return Some(MetaAction::TogglePick),
                (None, false, Key::X) => return Some(MetaAction::ToggleReject),
                (None, false, Key::U) => return Some(MetaAction::Unflag),
                _ => {}
            }
        }
        None
    })
}

pub fn label_color(name: &str) -> Option<Color32> {
    rapidraw::COLORS.iter().find(|(n, _)| *n == name).map(|(_, c)| Color32::from_rgb(c[0], c[1], c[2]))
}

/// Five-point star drawn as a triangle fan (a star is star-shaped around its centre).
pub fn paint_star(p: &egui::Painter, c: Pos2, r: f32, fill: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(c, fill);
    for k in 0..=10 {
        let a = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
        let rr = if k % 2 == 0 { r } else { r * 0.45 };
        mesh.colored_vertex(c + Vec2::angled(a) * rr, fill);
    }
    for k in 1..=10 {
        mesh.add_triangle(0, k, k + 1);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Stars, colour dot and flag over a thumbnail.
pub fn paint_meta_badges(p: &egui::Painter, r: Rect, m: &Meta) {
    if m.rating > 0 {
        let size = 6.0;
        let w = m.rating as f32 * (size * 2.0 + 2.0) + 6.0;
        let bg = Rect::from_min_size(Pos2::new(r.left() + 5.0, r.bottom() - 22.0), Vec2::new(w, 17.0));
        p.rect_filled(bg, CornerRadius::same(4), Color32::from_black_alpha(170));
        for k in 0..m.rating {
            let c = Pos2::new(bg.left() + 4.0 + size + k as f32 * (size * 2.0 + 2.0), bg.center().y);
            paint_star(p, c, size, Color32::from_rgb(250, 204, 21));
        }
    }
    let mut x = r.right() - 12.0;
    if let Some(col) = m.color.as_deref().and_then(label_color) {
        p.circle_filled(Pos2::new(x, r.top() + 12.0), 6.0, col);
        p.circle_stroke(Pos2::new(x, r.top() + 12.0), 6.5, Stroke::new(1.0, Color32::from_black_alpha(160)));
        x -= 18.0;
    }
    let flag = match m.flag {
        Some(Flag::Pick) => Some((crate::icons::FLAG, Color32::from_rgb(74, 222, 128))),
        Some(Flag::Reject) => Some((crate::icons::PROHIBIT, Color32::from_rgb(239, 68, 68))),
        None => None,
    };
    if let Some((icon, col)) = flag {
        let c = Pos2::new(x, r.top() + 12.0);
        p.circle_filled(c, 9.0, Color32::from_black_alpha(170));
        p.text(c, Align2::CENTER_CENTER, icon, FontId::proportional(12.0), col);
    }
}

/// Stars, pick/reject, colour labels and tags. Returns the new metadata when changed.
pub fn meta_editor(ui: &mut egui::Ui, m: &Meta, tag_input: &mut String, accent: Color32, dim: Color32) -> Option<Meta> {
    let mut out: Option<Meta> = None;
    // Stars: click to set, click the same star again to clear
    for k in 1..=5u8 {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
        let on = k <= m.rating;
        let col = if on {
            Color32::from_rgb(250, 204, 21)
        } else if resp.hovered() {
            dim
        } else {
            Color32::from_gray(70)
        };
        paint_star(ui.painter(), rect.center(), 8.5, col);
        if resp.on_hover_text(format!("{k} star{} (key {k})", if k > 1 { "s" } else { "" })).clicked() {
            out = Some(MetaAction::Rate(if m.rating == k { 0 } else { k }).apply(m));
        }
    }
    ui.separator();
    let pick = ui
        .add(egui::Button::selectable(
            m.flag == Some(Flag::Pick),
            RichText::new(crate::icons::FLAG).color(Color32::from_rgb(74, 222, 128)),
        ))
        .on_hover_text("Pick (Shift+P)");
    if pick.clicked() {
        out = Some(MetaAction::TogglePick.apply(m));
    }
    let rej = ui
        .add(egui::Button::selectable(
            m.flag == Some(Flag::Reject),
            RichText::new(crate::icons::PROHIBIT).color(Color32::from_rgb(239, 68, 68)),
        ))
        .on_hover_text("Reject (X)");
    if rej.clicked() {
        out = Some(MetaAction::ToggleReject.apply(m));
    }
    ui.separator();
    // Colour labels (none + RapidRAW's five)
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    ui.painter().circle_stroke(rect.center(), 7.0, Stroke::new(1.5, dim));
    ui.painter().line_segment(
        [rect.center() + Vec2::new(-5.0, 5.0), rect.center() + Vec2::new(5.0, -5.0)],
        Stroke::new(1.5, dim),
    );
    if resp.on_hover_text("No colour label (Shift+0)").clicked() {
        out = Some(MetaAction::Color(None).apply(m));
    }
    for (idx, (name, c)) in rapidraw::COLORS.iter().enumerate() {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
        let col = Color32::from_rgb(c[0], c[1], c[2]);
        ui.painter().circle_filled(rect.center(), 7.0, col);
        if m.color.as_deref() == Some(*name) {
            ui.painter().circle_stroke(rect.center(), 9.5, Stroke::new(2.0, accent));
        }
        if resp.on_hover_text(format!("{name} (Shift+{})", idx + 1)).clicked() {
            out = Some(MetaAction::Color(Some(idx)).apply(m));
        }
    }
    ui.separator();
    // Tags
    ui.label(RichText::new(crate::icons::TAG).color(dim));
    for t in &m.tags {
        if ui.small_button(format!("{t}  {}", crate::icons::X)).on_hover_text("Remove tag").clicked() {
            let mut n = m.clone();
            n.tags.retain(|x| x != t);
            out = Some(n);
        }
    }
    for t in &m.auto_tags {
        ui.label(RichText::new(t).size(11.0).color(dim)).on_hover_text("Tag added by RapidRAW (AI)");
    }
    let r = ui.add(egui::TextEdit::singleline(tag_input).hint_text("add tag…").desired_width(110.0));
    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !tag_input.trim().is_empty() {
        let mut n = m.clone();
        // "a, b" adds several
        for t in tag_input.split(',').map(rapidraw::clean_tag).filter(|t| !t.is_empty()) {
            if !n.tags.contains(&t) {
                n.tags.push(t);
            }
        }
        tag_input.clear();
        out = Some(n);
        r.request_focus(); // keep typing tags
    }
    out
}
