#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod appicon;
mod awake;
mod bracket;
mod colour;
mod exif;
mod gainmap;
mod gallery;
mod gp;
mod hdr;
mod hdrview;
mod icons;
mod imaging;
mod lastshots;
#[cfg(target_os = "macos")]
mod macimg;
mod naming;
mod probe;
mod rapidraw;
mod worker;

use eframe::egui;

fn main() -> eframe::Result {
    point_to_bundled_drivers();

    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--export-icon") {
        // Writes a macOS .iconset (used by scripts/bundle-macos.sh to build AppIcon.icns)
        let dir = args.get(i + 1).map(std::path::PathBuf::from).unwrap_or_else(|| "AppIcon.iconset".into());
        if let Err(e) = appicon::export(&dir) {
            eprintln!("Icon export failed: {e}");
            std::process::exit(1);
        }
        println!("Wrote {}", dir.display());
        return Ok(());
    }
    if args.iter().any(|a| a == "--colour-check") {
        return colour_check();
    }
    if let Some(i) = args.iter().position(|a| a == "--hdr-check") {
        return hdr_check(args.get(i + 1).map(std::path::PathBuf::from).unwrap_or_default());
    }
    if let Some(i) = args.iter().position(|a| a == "--probe-level") {
        probe::run_level(args.get(i + 1).cloned());
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--probe") {
        probe::run(args.get(i + 1).cloned());
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PortalFrame")
            .with_app_id("portalframe")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([960.0, 620.0])
            .with_icon(app::icon())
            // Lets HDR pictures show through (see hdrview); everything else is opaque
            .with_transparent(cfg!(target_os = "macos")),
        ..Default::default()
    };
    eframe::run_native("PortalFrame", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

/// When shipped as a self-contained bundle, libgphoto2's camera/port drivers
/// live next to the executable. Point libgphoto2 at them before any call.
fn point_to_bundled_drivers() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let candidates = [dir.to_path_buf(), dir.join("../lib"), dir.join("../Resources")];
    for base in candidates {
        let cam = base.join("libgphoto2");
        let io = base.join("libgphoto2_port");
        if cam.is_dir() && io.is_dir() && std::env::var_os("CAMLIBS").is_none() {
            // SAFETY: called at startup before any other thread exists.
            unsafe {
                std::env::set_var("CAMLIBS", &cam);
                std::env::set_var("IOLIBS", &io);
            }
            return;
        }
    }
}

/// `portalframe --colour-check`: a window at (100, 100) filled with sRGB (200, 100, 50),
/// converted and shown exactly like a picture. A screen capture of it tells whether the
/// screen gets colour-matched values (set PORTALFRAME_NO_P3=1 to compare untagged).
fn colour_check() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PortalFrame colour check")
            .with_position([100.0, 100.0])
            .with_inner_size([300.0, 200.0]),
        ..Default::default()
    };
    eframe::run_ui_native("PortalFrame colour check", options, |ui, _frame| {
        app::tag_windows_display_p3();
        let mut img = egui::ColorImage::filled([1, 1], egui::Color32::from_rgb(200, 100, 50));
        colour::to_display(&colour::Space::Srgb, &mut img);
        ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, img.pixels[0]);
    })
}

/// `portalframe --hdr-check <picture>`: show one picture through the HDR path at
/// (100, 100), with a label drawn across it (it must stay on top of the picture).
fn hdr_check(path: std::path::PathBuf) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PortalFrame HDR check")
            .with_position([100.0, 100.0])
            .with_inner_size([640.0, 360.0])
            .with_transparent(true),
        ..Default::default()
    };
    let mut tex: Option<egui::TextureHandle> = None;
    eframe::run_ui_native("PortalFrame HDR check", options, move |ui, _frame| {
        let ctx = ui.ctx().clone();
        let _hdr = hdrview::FrameGuard(ctx.clone());
        app::tag_windows_display_p3();
        let t = tex.get_or_insert_with(|| {
            let img = gallery::load_image(&path, 2048)
                .unwrap_or_else(|| egui::ColorImage::filled([2, 2], egui::Color32::RED));
            ctx.load_texture("check", img, egui::TextureOptions::LINEAR)
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            ui.painter().rect_filled(avail, 0.0, egui::Color32::from_rgb(20, 22, 26));
            let sz = t.size_vec2();
            let fit = (avail.width() / sz.x).min(avail.height() / sz.y);
            let r = egui::Rect::from_center_size(avail.center(), sz * fit);
            let hdr = hdrview::picture(ui, &path, r);
            if !hdr {
                ui.painter().image(
                    t.id(),
                    r,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            let label = if hdr { "HDR" } else { "SDR" };
            let band = egui::Rect::from_center_size(r.center(), egui::vec2(r.width(), 40.0));
            ui.painter().rect_filled(band, 0.0, egui::Color32::from_rgb(0, 160, 0));
            ui.painter().text(
                band.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(24.0),
                egui::Color32::WHITE,
            );
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    })
}
