//! UI tests: layout logic, Display 2 rendering, side-panel width stability.

use super::*;
use crate::gp::{ConfigNode, Value, WidgetKind};

fn radio(name: &str, label: &str, value: &str, choices: &[&str]) -> ConfigNode {
    ConfigNode {
        name: name.into(),
        label: label.into(),
        kind: WidgetKind::Radio,
        readonly: false,
        value: Value::Text(value.into()),
        choices: choices.iter().map(|c| c.to_string()).collect(),
        range: (0.0, 0.0, 0.0),
        children: vec![],
    }
}

#[test]
fn layout_moves_and_reorders() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, Prefs::default());
    let order = |app: &App, p: Place| app.modules_in(p).collect::<Vec<_>>();
    assert_eq!(order(&app, Place::Main).len(), Module::ALL.len());

    app.apply_layout(Module::Shooting, LayoutAction::Move(Place::Second));
    assert!(app.prefs.second_window, "moving a module to Display 2 opens it");
    assert_eq!(order(&app, Place::Second), [Module::Shooting]);
    assert!(!order(&app, Place::Main).contains(&Module::Shooting));

    // Up/Down only swaps with neighbours in the same place
    app.apply_layout(Module::Histogram, LayoutAction::Up); // already first: no-op
    assert_eq!(order(&app, Place::Main)[0], Module::Histogram);
    app.apply_layout(Module::Histogram, LayoutAction::Down);
    assert_eq!(&order(&app, Place::Main)[..2], [Module::Exposure, Module::Histogram]);
    app.apply_layout(Module::Focus, LayoutAction::Down); // jumps over Shooting (on Display 2)
    assert_eq!(&order(&app, Place::Main)[2..4], [Module::Screens, Module::Focus]);

    app.apply_layout(Module::Saving, LayoutAction::Move(Place::Hidden));
    assert!(!order(&app, Place::Main).contains(&Module::Saving));

    app.preset("single");
    assert_eq!(order(&app, Place::Main).len(), Module::ALL.len());
    assert!(!app.prefs.second_window);
}

/// Render Display 2 (embedded in tests) with every module and the last-shots grid.
#[test]
fn display_two_renders() {
    let dir = std::env::temp_dir().join(format!("pf-d2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..5 {
        let px = vec![(i * 40) as u8; 64 * 48 * 3];
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 80)
            .encode(&px, 64, 48, image::ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(dir.join(format!("S_{i:04}.JPG")), jpg).unwrap();
    }
    let ctx = egui::Context::default();
    let prefs = Prefs { out_dir: dir.clone(), use_subfolder: false, ..Default::default() };
    let mut app = App::build(&ctx, prefs);
    app.lastshots.set_dir(&dir);
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
        ..Default::default()
    };
    for (preset, tab, n) in
        [("controls-there", None, 4), ("big-view", Some(Tab::LastShots), 8), ("split", Some(Tab::LastShots), 1)]
    {
        app.preset(preset);
        app.prefs.second_tab = tab;
        app.prefs.second_n = n;
        for _ in 0..4 {
            let mut out = ctx.run_ui(input(), |ui| {
                let c = ui.ctx().clone();
                app.second_window(&c);
                app.layout_window(&c);
            });
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(30)); // let thumbnails load
        }
        assert!(app.prefs.second_window, "{preset}: Display 2 should stay open");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression: the side panel used to widen a little every frame (text fields sized
/// "available width minus a guess") until it hit its maximum and couldn't be shrunk.
#[test]
fn side_panel_width_is_stable() {
    let ctx = egui::Context::default();
    let prefs = Prefs {
        out_dir: PathBuf::from(
            "/Users/someone/Pictures/A very long folder name for testing/and another level/PortalFrame",
        ),
        folder_template: "{yyyy}/{mm}-{dd} {camera} long session folder name {session:3}".into(),
        file_template: "{camera}_{date}_{time}_{iso}_{shutter}_{aperture}_{seq:6}".into(),
        shot: ShotKind::Hdr,
        hdr_shots: 9,
        ..Default::default()
    };
    let mut app = App::build(&ctx, prefs);
    // Pretend a camera is connected so the Exposure / Focus cards render too
    app.conn = Conn::On("Canon EOS 760D".into());
    app.mode = "Manual".into();
    let shutters: Vec<&str> = ["30", "15", "1", "1/125", "1/4000"].to_vec();
    app.config = Some(ConfigNode {
        name: "main".into(),
        label: "Camera and Driver Configuration".into(),
        kind: WidgetKind::Window,
        readonly: false,
        value: Value::None,
        choices: vec![],
        range: (0.0, 0.0, 0.0),
        children: vec![
            radio("shutterspeed", "Shutter", "1/125", &shutters),
            radio("aperture", "Aperture", "5.6", &["3.5", "5.6", "22"]),
            radio(
                "imageformat",
                "Image format",
                "RAW + Large Fine JPEG",
                &["Large Fine JPEG", "RAW + Large Fine JPEG"],
            ),
            radio(
                "picturestyle",
                "Picture style",
                "User defined 3 (very long)",
                &["Standard", "User defined 3 (very long)"],
            ),
            radio("focusmode", "Focus", "One Shot", &["One Shot", "AI Servo", "AI Focus"]),
            radio("afmethod", "AF", "LiveMulti", &["LiveFace", "LiveMulti", "Live"]),
            radio("output", "Out", "PC", &["TFT", "PC", "TFT + PC"]),
        ],
    });
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1360.0, 860.0))),
        ..Default::default()
    };
    let mut widths = Vec::new();
    for _ in 0..30 {
        let mut out = ctx.run_ui(input(), |ui| {
            widths.push(app.side_panel(ui, Place::Main));
        });
        out.textures_delta.clear();
    }
    let first = widths[2];
    let last = *widths.last().unwrap();
    assert!((last - first).abs() < 1.0, "side panel width drifted: {first} -> {last} ({widths:?})");
    assert!(last <= 360.0, "side panel grew beyond its default width: {last}");
}

#[test]
fn fullscreen_is_not_undone_by_the_os_animation() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, Prefs::default());
    app.follow_os_fullscreen(Win::Main, Some(false)); // windowed
    app.set_fullscreen(&ctx, Win::Main, true); // user presses F
    // macOS still reports "windowed" while it animates: must not revert
    app.follow_os_fullscreen(Win::Main, Some(false));
    assert!(app.main_full);
    app.follow_os_fullscreen(Win::Main, Some(true)); // animation done
    assert!(app.main_full);
    // User leaves fullscreen with the green button: follow it
    app.follow_os_fullscreen(Win::Main, Some(false));
    assert!(!app.main_full);
}

#[test]
fn quick_reconnect_keeps_the_session_folder() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, Prefs::default());
    let send = |app: &App, m: Msg| app.msg_tx.send(m).unwrap();
    send(&app, Msg::Connected("Canon EOS 760D".into()));
    app.pump(&ctx);
    let session = app.prefs.session;
    // Cable wiggle: same camera back within minutes
    send(&app, Msg::Disconnected(Some("Camera lost".into())));
    send(&app, Msg::Connected("Canon EOS 760D".into()));
    app.pump(&ctx);
    assert_eq!(app.prefs.session, session, "same camera, quick reconnect: same folder");
    // A different camera starts a new session
    send(&app, Msg::Disconnected(None));
    send(&app, Msg::Connected("Nikon Z6".into()));
    app.pump(&ctx);
    assert_eq!(app.prefs.session, session + 1);
}

#[test]
fn rotation_maps_points_and_back() {
    let p = Pos2::new(0.2, 0.7);
    // Corners turn clockwise: top-left lands top-right at 90°
    assert_eq!(rotate_norm(Pos2::new(0.0, 0.0), 90), Pos2::new(1.0, 0.0));
    assert_eq!(rotate_norm(Pos2::new(0.0, 0.0), 270), Pos2::new(0.0, 1.0));
    for d in [0u16, 90, 180, 270] {
        let back = rotate_norm(rotate_norm(p, d), (360 - d) % 360);
        assert!((back - p).length() < 1e-6, "{d}° does not round-trip");
    }
    assert_eq!(sensor_degrees("90'"), Some(90));
    assert_eq!(sensor_degrees("0'"), Some(0));
    assert_eq!(sensor_degrees("Unknown value 0x0004"), None);
    assert_eq!(sensor_degrees("45'"), None);
    assert_eq!(exif_degrees(6), Some(90));
    assert_eq!(exif_degrees(2), None); // mirrored
}

#[test]
fn auto_rotation_follows_sensor_then_shots() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, Prefs::default());
    app.prefs.rotate = 180;
    assert_eq!(app.live_rotation(), 180, "manual rotation");
    app.rotate_live(90);
    assert_eq!((app.prefs.rotate, app.live_rotation()), (270, 270));

    // Auto without a sensor (Canon EOS): follows the last shot's EXIF
    app.prefs.rotate_auto = true;
    assert_eq!(app.live_rotation(), 0, "no information yet");
    app.on_shot_orientation(8);
    assert_eq!(app.live_rotation(), 270);
    // Rotating by hand leaves auto mode, starting from what is shown
    app.rotate_live(90);
    assert!(!app.prefs.rotate_auto);
    assert_eq!(app.live_rotation(), 0);

    // With a sensor: it wins, and a disagreeing shot flips its direction
    app.prefs.rotate_auto = true;
    let mut sensor = radio("orientation", "Camera Orientation", "90'", &[]);
    sensor.kind = WidgetKind::Text;
    let mut root = radio("main", "main", "", &[]);
    root.children = vec![sensor];
    app.config = Some(root);
    assert_eq!(app.live_rotation(), 90);
    app.on_shot_orientation(8); // the shot says 270°
    assert!(app.prefs.rotate_flip);
    assert_eq!(app.live_rotation(), 270);
    app.on_shot_orientation(6); // agrees again
    assert_eq!(app.live_rotation(), 90);
}

#[test]
fn level_reads_tilt_from_nearest_level_position() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, Prefs::default());
    assert_eq!(app.level_tilt(), None, "no camera data: overlay says so");
    let set = |app: &mut App, v: &str| {
        let mut n = radio("orientation2", "Camera Orientation", v, &[]);
        n.kind = WidgetKind::Text;
        let mut root = radio("main", "main", "", &[]);
        root.children = vec![n];
        app.config = Some(root);
    };
    for (v, want) in [("3'", 3.0), ("-2'", -2.0), ("358'", -2.0), ("92'", 2.0), ("268'", -2.0), ("0'", 0.0)] {
        set(&mut app, v);
        assert_eq!(app.level_tilt(), Some(want), "{v}");
    }
    // A fresh Canon reading wins over the Nikon setting
    app.canon_roll = Some((-3.5, Instant::now()));
    assert_eq!(app.level_tilt(), Some(-3.5));
    app.canon_roll = Some((-3.5, Instant::now() - Duration::from_secs(5)));
    assert_eq!(app.level_tilt(), Some(0.0), "stale Canon reading ignored");
}

#[test]
fn clip_colours_reach_the_worker_and_the_review_mask() {
    let ctx = egui::Context::default();
    let app = App::build(&ctx, Prefs { clip_hot: [10, 200, 30], ..Default::default() });
    let [hot, cold] = app.shared.clip_colors();
    assert_eq!(hot, Color32::from_rgb(10, 200, 30));
    assert_eq!(cold, Color32::from_rgb(40, 120, 255));
}
