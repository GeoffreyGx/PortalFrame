#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod appicon;
mod awake;
mod bracket;
mod gallery;
mod gp;
mod hdr;
mod icons;
mod imaging;
mod lastshots;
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
            .with_icon(app::icon()),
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
