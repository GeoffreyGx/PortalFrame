//! HDR pictures on HDR-capable screens. egui draws in SDR, so an HDR picture is shown
//! by macOS itself: a Core Animation layer with the extended-range image sits *behind*
//! the window's OpenGL view, and egui leaves a transparent hole where the picture goes.
//! Everything egui draws after the hole (badges, grid, clipping, menus, dialogs) still
//! lands on top, translucent overlays included.
//!
//! Usage, per window and frame: `picture()` where a picture would be painted (true =
//! shown in HDR, don't paint the SDR texture), then `end_frame()` after the window's UI
//! (or hold a `FrameGuard`).
//! Elsewhere (other OSes, SDR screens, SDR pictures) `picture()` returns false.

use eframe::egui::{self, Rect};
use std::path::Path;

/// Show the picture at `path` in HDR in `rect`, if it is HDR and this window's screen
/// can show it. Returns false while it is being checked or decoded, and for SDR.
pub fn picture(ui: &egui::Ui, path: &Path, rect: Rect) -> bool {
    imp::picture(ui, path, rect)
}

/// Sync this window's HDR layers with the pictures requested during its frame.
pub fn end_frame(ctx: &egui::Context) {
    imp::end_frame(ctx)
}

/// Calls `end_frame` when dropped: hold it for the whole of a window's UI code, so
/// early returns are covered too.
pub struct FrameGuard(pub egui::Context);

impl Drop for FrameGuard {
    fn drop(&mut self) {
        end_frame(&self.0);
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    pub fn picture(_: &egui::Ui, _: &Path, _: Rect) -> bool {
        false
    }
    pub fn end_frame(_: &egui::Context) {}
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::macimg::{self, HdrImage};
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSWindow};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
    use objc2_quartz_core::{CADynamicRangeHigh, CALayer, CATransaction, kCAGravityResize};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// Decoded pictures kept (each up to a few tens of MB as half floats)
    const CACHE: usize = 12;

    enum Entry {
        Pending,
        Sdr,
        Hdr(HdrImage),
    }

    #[derive(Default)]
    struct Window {
        /// Screen has HDR headroom (checked each frame in `end_frame`)
        capable: bool,
        /// Pictures asked for this frame: (cache key, rect in points)
        wanted: Vec<((PathBuf, u32), Rect)>,
        layers: Vec<Retained<CALayer>>,
        /// What each layer currently shows
        showing: Vec<Option<(PathBuf, u32)>>,
    }

    struct State {
        cache: HashMap<(PathBuf, u32), Entry>,
        order: Vec<(PathBuf, u32)>,
        windows: HashMap<egui::ViewportId, Window>,
        tx: Sender<((PathBuf, u32), Option<HdrImage>)>,
        rx: Receiver<((PathBuf, u32), Option<HdrImage>)>,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new({
            let (tx, rx) = channel();
            State { cache: HashMap::new(), order: Vec::new(), windows: HashMap::new(), tx, rx }
        });
    }

    /// Only these can hold HDR (RAW previews are SDR)
    fn may_be_hdr(path: &Path) -> bool {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        ["jpg", "jpeg"].contains(&ext.as_str()) || macimg::EXTRA_EXT.contains(&ext.as_str())
    }

    pub fn picture(ui: &egui::Ui, path: &Path, rect: Rect) -> bool {
        if !may_be_hdr(path) || rect.width() < 2.0 || rect.height() < 2.0 {
            return false;
        }
        let ctx = ui.ctx().clone();
        let vp = ctx.viewport_id();
        // Decode size: the on-screen size, in 512 px steps
        let px = (rect.width().max(rect.height()) * ctx.pixels_per_point()).ceil() as u32;
        let size = px.div_ceil(512).clamp(1, 8) * 512;
        let key = (path.to_path_buf(), size);
        let show = STATE.with_borrow_mut(|s| {
            while let Ok((k, img)) = s.rx.try_recv() {
                s.cache.insert(k, img.map_or(Entry::Sdr, Entry::Hdr));
            }
            let w = s.windows.entry(vp).or_default();
            let capable = w.capable;
            match s.cache.get(&key) {
                Some(Entry::Hdr(_)) if capable => {
                    s.windows.get_mut(&vp).unwrap().wanted.push((key.clone(), rect));
                    true
                }
                Some(_) => false,
                None => {
                    if capable {
                        s.cache.insert(key.clone(), Entry::Pending);
                        s.order.push(key.clone());
                        if s.order.len() > CACHE {
                            let old = s.order.remove(0);
                            s.cache.remove(&old);
                        }
                        let tx = s.tx.clone();
                        let ctx = ctx.clone();
                        let k = key.clone();
                        let _ = std::thread::Builder::new().name("hdr-decode".into()).spawn(move || {
                            let img = std::fs::read(&k.0).ok().and_then(|b| macimg::decode_hdr(&b, k.1));
                            let _ = tx.send((k, img));
                            ctx.request_repaint();
                        });
                    }
                    false
                }
            }
        });
        if show {
            punch_hole(ui, rect);
        }
        show
    }

    /// Clear `rect` of the GL frame to fully transparent, at this point of the draw order.
    fn punch_hole(ui: &egui::Ui, rect: Rect) {
        use eframe::glow::HasContext as _;
        let cb = eframe::egui_glow::CallbackFn::new(|info, painter| {
            let v = info.viewport_in_pixels();
            let gl = painter.gl();
            unsafe {
                gl.enable(eframe::glow::SCISSOR_TEST);
                gl.scissor(v.left_px, v.from_bottom_px, v.width_px, v.height_px);
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear(eframe::glow::COLOR_BUFFER_BIT);
            }
        });
        ui.painter().add(egui::PaintCallback { rect, callback: std::sync::Arc::new(cb) });
    }

    /// The NSWindow showing this viewport, found by its title.
    fn ns_window(mtm: MainThreadMarker, title: &str) -> Option<Retained<NSWindow>> {
        NSApplication::sharedApplication(mtm).windows().iter().find(|w| w.title().to_string() == title)
    }

    pub fn end_frame(ctx: &egui::Context) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let vp = ctx.viewport_id();
        let title = ctx.input(|i| i.viewport().title.clone()).unwrap_or_default();
        let window = ns_window(mtm, &title);
        STATE.with_borrow_mut(|s| {
            let State { cache, windows, .. } = s;
            let w = windows.entry(vp).or_default();
            let wanted = std::mem::take(&mut w.wanted);
            let capable = window
                .as_ref()
                .and_then(|win| win.screen())
                .is_some_and(|scr| scr.maximumPotentialExtendedDynamicRangeColorComponentValue() > 1.0);
            if capable != w.capable {
                w.capable = capable;
                ctx.request_repaint(); // pictures re-decide on the next frame
            }
            let Some(window) = window else { return };
            let Some(view) = window.contentView() else { return };
            let Some(sup) = (unsafe { view.superview() }) else { return };
            let (Some(view_layer), Some(sup_layer)) = (view.layer(), sup.layer()) else { return };
            let height = view.bounds().size.height;
            let flipped = view.isFlipped();
            CATransaction::begin();
            CATransaction::setDisableActions(true); // no implicit animations
            for (i, (key, rect)) in wanted.iter().enumerate() {
                if w.layers.len() <= i {
                    let layer = CALayer::new();
                    layer.setContentsGravity(unsafe { kCAGravityResize });
                    layer.setPreferredDynamicRange(unsafe { CADynamicRangeHigh });
                    sup_layer.insertSublayer_below(&layer, Some(&view_layer));
                    w.layers.push(layer);
                    w.showing.push(None);
                }
                let layer = &w.layers[i];
                let y = if flipped { rect.min.y as f64 } else { height - rect.max.y as f64 };
                let in_view = NSRect::new(
                    NSPoint::new(rect.min.x as f64, y),
                    NSSize::new(rect.width() as f64, rect.height() as f64),
                );
                let r = view.convertRect_toView(in_view, Some(&sup));
                layer.setFrame(CGRect::new(
                    CGPoint::new(r.origin.x, r.origin.y),
                    CGSize::new(r.size.width, r.size.height),
                ));
                if w.showing[i].as_ref() != Some(key)
                    && let Some(Entry::Hdr(img)) = cache.get(key)
                {
                    let obj: &objc2::runtime::AnyObject = unsafe { &*(&*img.image as *const _ as *const _) };
                    unsafe { layer.setContents(Some(obj)) };
                    w.showing[i] = Some(key.clone());
                }
                layer.setHidden(false);
            }
            for layer in &w.layers[wanted.len()..] {
                layer.setHidden(true);
            }
            CATransaction::commit();
        });
    }
}
