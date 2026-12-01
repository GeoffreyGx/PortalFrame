//! Toolbars: top bar (connection), status bar + log, view bar, gallery bar.

use super::*;

impl App {
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Logo
            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            paint_logo(ui.painter(), r.center(), 10.0);
            ui.label(RichText::new("PortalFrame").strong().size(16.0).color(TEXT));
            ui.add_space(16.0);

            let busy = matches!(self.conn, Conn::Connecting);
            ui.add_enabled_ui(!self.connected() && !busy, |ui| {
                ui.selectable_value(&mut self.prefs.wifi, false, format!("{} USB", icons::USB));
                ui.selectable_value(&mut self.prefs.wifi, true, format!("{} Wi-Fi", icons::WIFI));
                ui.add_space(6.0);
                if self.prefs.wifi {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.prefs.wifi_ip).desired_width(130.0).hint_text("camera IP"),
                    );
                    if !self.wifi_found.is_empty() {
                        egui::ComboBox::from_id_salt("found").selected_text("Found…").width(80.0).show_ui(ui, |ui| {
                            for (ip, desc) in &self.wifi_found {
                                if ui.selectable_label(*ip == self.prefs.wifi_ip, format!("{ip}  {desc}")).clicked() {
                                    self.prefs.wifi_ip = ip.clone();
                                }
                            }
                        });
                    }
                    if self.scanning {
                        ui.spinner();
                    } else if ui
                        .button("Scan")
                        .on_hover_text("Look for cameras announcing themselves on the network (UPnP/SSDP)")
                        .clicked()
                    {
                        self.scanning = true;
                        worker::discover_wifi(self.msg_tx.clone(), ui.ctx().clone());
                    }
                } else {
                    let label = match self.selected.and_then(|i| self.detected.get(i)) {
                        Some(d) => format!("{}  ({})", d.model, d.port),
                        None if self.detected.is_empty() => "Auto-detect".to_string(),
                        None => format!("Auto  ·  {}", self.detected[0].model),
                    };
                    egui::ComboBox::from_id_salt("cams").selected_text(label).width(260.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.selected, None, "Auto-detect (first camera)");
                        for (i, d) in self.detected.iter().enumerate() {
                            ui.selectable_value(&mut self.selected, Some(i), format!("{}  ({})", d.model, d.port));
                        }
                    });
                    if ui.button(icons::REFRESH).on_hover_text("Re-scan USB").clicked() {
                        self.cmd(Cmd::Detect);
                    }
                }
            });

            ui.add_space(6.0);
            match &self.conn {
                Conn::Off => {
                    if accent_button(ui, "Connect", 90.0).clicked() {
                        let t = if self.prefs.wifi {
                            ConnectTarget::Wifi(self.prefs.wifi_ip.clone())
                        } else {
                            match self.selected.and_then(|i| self.detected.get(i)) {
                                Some(d) => ConnectTarget::Port(d.clone()),
                                None => ConnectTarget::Auto,
                            }
                        };
                        self.cmd(Cmd::Connect(t));
                        self.conn = Conn::Connecting;
                    }
                }
                Conn::Connecting => {
                    ui.spinner();
                    ui.label(RichText::new("Connecting…").color(DIM));
                    if ui.button(format!("{} Cancel", icons::X)).on_hover_text("Stop trying (Esc)").clicked() {
                        self.cmd(Cmd::CancelConnect);
                        self.conn = Conn::Off;
                    }
                }
                Conn::On(_) => {
                    if ui.button("Disconnect").clicked() {
                        self.cmd(Cmd::Disconnect);
                    }
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Layout…").on_hover_text("Arrange modules across the main window and Display 2").clicked()
                {
                    self.show_layout ^= true;
                }
                let d2 = if self.prefs.second_window { "Close Display 2" } else { "Display 2" };
                if ui.button(d2).on_hover_text("A second window for another screen").clicked() {
                    self.prefs.second_window ^= true;
                }
                ui.separator();
                if let Conn::On(model) = &self.conn {
                    let model = model.clone();
                    chip(ui, &model, GOOD);
                    if let Some(b) = self.cfg(&["batterylevel"]) {
                        ui.label(RichText::new(format!("{} {}", icons::BATTERY, b.value.as_text())).color(DIM));
                    }
                    if let Some(s) = self.cfg(&["availableshots"]) {
                        ui.label(RichText::new(format!("{} {}", icons::CARDS, s.value.as_text())).color(DIM))
                            .on_hover_text("Shots remaining on card");
                    }
                    if let Some(l) = self.cfg(&["lensname"]) {
                        let t = l.value.as_text();
                        if !t.is_empty() {
                            ui.label(RichText::new(t).color(DIM));
                        }
                    }
                } else {
                    chip(ui, "No camera", DIM);
                }
            });
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .small_button(format!("{} Log", if self.show_log { icons::CARET_DOWN } else { icons::CARET_RIGHT }))
                .clicked()
            {
                self.show_log ^= true;
            }
            if let Some((l, s, _)) = self.logs.back() {
                let c = match l {
                    Level::Info => DIM,
                    Level::Warn => ACCENT,
                    Level::Error => BAD,
                };
                ui.add(egui::Label::new(RichText::new(s).color(c).size(12.0)).truncate());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Space shoot · L live · P peaking · G grid · C clipping · R review · Esc stop")
                        .size(11.0)
                        .color(LINE.gamma_multiply(2.2)),
                );
                if self.live {
                    ui.label(RichText::new(format!("{:.0} fps", self.fps)).size(12.0).color(DIM));
                }
                if let Some(p) = &self.last_saved {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if ui
                        .link(RichText::new(format!("{} saved · last: {name}", self.saved_count)).size(12.0))
                        .on_hover_text("Open the folder pictures are saved to")
                        .clicked()
                    {
                        open_path(&self.save_dir());
                    }
                }
            });
        });
    }

    pub(super) fn log_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new("Log")
            .open(&mut open)
            .default_size([560.0, 300.0])
            .anchor(Align2::LEFT_BOTTOM, [12.0, -40.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for (l, s, t) in &self.logs {
                        let c = match l {
                            Level::Info => TEXT,
                            Level::Warn => ACCENT,
                            Level::Error => BAD,
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(t.format("%H:%M:%S").to_string()).monospace().color(DIM));
                            ui.label(RichText::new(s).color(c));
                        });
                    }
                });
            });
        self.show_log &= open;
    }

    pub(super) fn view_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.selectable_value(&mut self.prefs.main_tab, Tab::Live, format!("{} Live view", icons::CAMERA));
            ui.selectable_value(&mut self.prefs.main_tab, Tab::LastShots, format!("{} Last shots", icons::STACK));
            let n = self.gallery.len();
            let gal =
                if n > 0 { format!("{} Gallery ({n})", icons::IMAGE) } else { format!("{} Gallery", icons::IMAGE) };
            if ui.selectable_value(&mut self.prefs.main_tab, Tab::Gallery, gal).clicked() {
                self.gallery.set_dir(&self.gallery_target());
                self.gallery.invalidate();
                self.folders_at = None;
            }
            ui.separator();
            if ui.button(icons::ARROW_SQUARE_OUT).on_hover_text("Fullscreen (F)").clicked() {
                let ctx = ui.ctx().clone();
                self.set_fullscreen(&ctx, Win::Main, true);
            }
            if self.prefs.main_tab == Tab::Gallery {
                self.gallery_bar(ui);
                return;
            }
            if self.prefs.main_tab == Tab::LastShots {
                ui.label(RichText::new("Show").color(DIM));
                Self::n_selector(ui, &mut self.prefs.main_n);
                ui.label(RichText::new("· 0-5 rate the hovered (or newest) shot").size(11.0).color(DIM));
                return;
            }
            let on = self.connected();
            ui.add_enabled_ui(on, |ui| {
                let live_txt = RichText::new(format!("{} LIVE", if self.live { icons::RECORD } else { icons::CIRCLE }))
                    .strong()
                    .color(if self.live { BAD } else { TEXT });
                if ui.add(egui::Button::new(live_txt).min_size(Vec2::new(74.0, 28.0)).selected(self.live)).clicked() {
                    self.toggle_live();
                }
            });
            if self.review.is_some() {
                let txt = if self.show_review { "Showing last shot" } else { "Last shot" };
                if ui.add(egui::Button::new(txt).selected(self.show_review).min_size(Vec2::new(0.0, 28.0))).clicked() {
                    self.show_review ^= true;
                }
            }
            ui.separator();
            ui.toggle_value(&mut self.prefs.grid, format!("{} Grid", icons::GRID));
            ui.toggle_value(&mut self.prefs.level, "Level")
                .on_hover_text("Electronic level overlay, top right of the live view (V)");
            ui.toggle_value(&mut self.prefs.clip, format!("{} Clipping", icons::CIRCLE_HALF))
                .on_hover_text("Blink over-exposed and crushed areas (C). Colours: Histogram card");
            ui.toggle_value(&mut self.prefs.peak, format!("{} Peaking", icons::CROSSHAIR))
                .on_hover_text("Focus peaking: colour the edges that are in focus (P)");
            ui.menu_button(icons::CARET_DOWN, |ui| {
                ui.label(RichText::new("Focus peaking").strong());
                ui.add(egui::Slider::new(&mut self.prefs.peak_level, 0..=100).text("sensitivity"));
                ui.horizontal(|ui| {
                    for (i, (name, c)) in PEAK_COLORS.iter().enumerate() {
                        let col = Color32::from_rgb(c[0], c[1], c[2]);
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                        ui.painter().circle_filled(r.center(), 8.0, col);
                        if self.prefs.peak_color == i {
                            ui.painter().circle_stroke(r.center(), 10.0, Stroke::new(2.0, TEXT));
                        }
                        if resp.on_hover_text(*name).clicked() {
                            self.prefs.peak_color = i;
                        }
                    }
                });
            });

            // Live-view rotation
            ui.separator();
            let rot = self.live_rotation();
            let label = if self.prefs.rotate_auto {
                format!("{} Auto {rot}°", icons::ARROW_CLOCKWISE)
            } else {
                format!("{} {rot}°", icons::ARROW_CLOCKWISE)
            };
            if ui
                .button(label)
                .on_hover_text("Rotate live view 90° clockwise (O, Shift+O counter-clockwise)")
                .clicked()
            {
                self.rotate_live(90);
            }
            ui.menu_button(icons::CARET_DOWN, |ui| {
                ui.label(RichText::new("Live view rotation").strong());
                ui.checkbox(&mut self.prefs.rotate_auto, "Auto-rotate").on_hover_text(
                    "Follow the camera's orientation sensor, or the orientation of the last shot on cameras without one (Canon EOS)",
                );
                let src = if !self.prefs.rotate_auto {
                    "Set by hand"
                } else if self.sensor_rotation().is_some() {
                    "Following the camera's orientation sensor"
                } else if self.shot_rot.is_some() {
                    "Following the last shot"
                } else {
                    "Take a shot to pick up the camera's orientation"
                };
                ui.label(RichText::new(src).size(12.0).color(DIM));
                ui.horizontal(|ui| {
                    for d in [0u16, 90, 180, 270] {
                        if ui.selectable_label(!self.prefs.rotate_auto && rot == d, format!("{d}°")).clicked() {
                            self.prefs.rotate = d;
                            self.prefs.rotate_auto = false;
                        }
                    }
                });
            });

            // Zoom (Canon EOS)
            if self.cfg(&["eoszoom"]).is_some() && self.live {
                ui.separator();
                ui.label(RichText::new("Zoom").color(DIM));
                for z in [1u32, 5, 10] {
                    if ui.selectable_label(self.zoom == z, format!("{z}×")).clicked() {
                        self.zoom = z;
                        self.set_cfg("eoszoom", Value::Text(z.to_string()));
                    }
                }
            }

            // Focus
            if on {
                if self.cfg(&["autofocusdrive"]).is_some() {
                    ui.separator();
                    self.hold_button(ui, "AF".into(), Hold::Af, false)
                        .on_hover_text("Click: autofocus once. Hold: keep focusing (tracks in Continuous AF)");
                }
                if let Some(mf) = self.cfg(&["manualfocusdrive"]).cloned() {
                    let steps = [
                        (format!("{}{}", icons::CARET_DOUBLE_LEFT, icons::CARET_LEFT), "Near 3"),
                        (icons::CARET_DOUBLE_LEFT.to_string(), "Near 2"),
                        (icons::CARET_LEFT.to_string(), "Near 1"),
                        (icons::CARET_RIGHT.to_string(), "Far 1"),
                        (icons::CARET_DOUBLE_RIGHT.to_string(), "Far 2"),
                        (format!("{}{}", icons::CARET_RIGHT, icons::CARET_DOUBLE_RIGHT), "Far 3"),
                    ];
                    ui.label(RichText::new("MF").color(DIM))
                        .on_hover_text("Lens must be in AF; drives the focus motor. Use 5×/10× zoom to judge.");
                    for (lbl, v) in steps {
                        if mf.choices.iter().any(|c| c == v) {
                            self.hold_button(ui, lbl, Hold::Mf(v.into()), true)
                                .on_hover_text(format!("{v}: click for one step, hold to keep driving"));
                        }
                    }
                }
            }
        });
    }

    /// Gallery toolbar: folder picker, thumbnail size, open in Finder.
    pub(super) fn gallery_bar(&mut self, ui: &mut egui::Ui) {
        let base = self.prefs.out_dir.clone();
        // Walking the folder tree is cheap but not free: refresh every 10 s
        if self.folders_at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            self.folders = crate::gallery::image_folders(&base, 3);
            self.folders_at = Some(Instant::now());
        }
        let rel = |p: &std::path::Path| -> String {
            match p.strip_prefix(&base) {
                Ok(r) if r.as_os_str().is_empty() => "(base folder)".to_string(),
                Ok(r) => r.display().to_string(),
                Err(_) => p.display().to_string(),
            }
        };
        let current = self.save_dir();
        let selected = match &self.gallery_dir {
            None => format!("{} Current session", icons::RECORD),
            Some(p) => rel(p),
        };
        let mut pick: Option<Option<PathBuf>> = None;
        ui.label(RichText::new("Folder").color(DIM));
        egui::ComboBox::from_id_salt("gallery_folder").selected_text(selected).width(240.0).height(420.0).show_ui(
            ui,
            |ui| {
                if ui
                    .selectable_label(
                        self.gallery_dir.is_none(),
                        format!("{} Current session  ({})", icons::RECORD, rel(&current)),
                    )
                    .clicked()
                {
                    pick = Some(None);
                }
                ui.separator();
                for f in &self.folders {
                    let label = format!("{}   ·  {}", rel(&f.path), f.count);
                    if ui.selectable_label(self.gallery_dir.as_ref() == Some(&f.path), label).clicked() {
                        pick = Some(Some(f.path.clone()));
                    }
                }
                if self.folders.is_empty() {
                    ui.label(RichText::new("No pictures in the base folder yet").color(DIM));
                }
                ui.separator();
                if ui.button(format!("{} Browse…", icons::FOLDER_OPEN)).clicked() {
                    let start = self.gallery_target();
                    if let Some(d) = rfd::FileDialog::new().set_directory(&start).pick_folder() {
                        pick = Some(Some(d));
                    }
                }
            },
        );
        if let Some(p) = pick {
            // Choosing the session folder itself = follow the session again
            self.gallery_dir = p.filter(|p| *p != current);
            self.gallery.set_dir(&self.gallery_target());
        }
        if self.gallery_dir.is_some()
            && ui
                .button(format!("{} Current", icons::RECORD))
                .on_hover_text("Back to the current session folder")
                .clicked()
        {
            self.gallery_dir = None;
            self.gallery.set_dir(&self.gallery_target());
        }
        if ui.button(icons::ARROW_SQUARE_OUT).on_hover_text("Open this folder").clicked() {
            open_path(&self.gallery_target());
        }
        ui.separator();
        ui.label(RichText::new("Size").color(DIM));
        ui.add(egui::Slider::new(&mut self.gallery.thumb_size, 110.0..=360.0).show_value(false));
    }
}
