//! The module cards (Histogram, Exposure, Focus, Shooting, Screens, Saving,
//! Last shot) and the camera-setting controls they use.

use super::*;

impl App {
    /// Draw one module card.
    pub(super) fn module(&mut self, ui: &mut egui::Ui, m: Module) {
        match m {
            Module::Histogram => card(
                ui,
                m,
                |ui, this: &mut App| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut this.prefs.hist, HistMode::Rgb, "RGB");
                        ui.selectable_value(&mut this.prefs.hist, HistMode::Luma, "Luma");
                    });
                    let showing_review = this.show_review && this.review.is_some();
                    let v = if showing_review {
                        this.review.as_ref()
                    } else {
                        this.live_view.as_ref().filter(|_| this.live)
                    };
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 110.0), Sense::hover());
                    draw_histogram(ui.painter(), rect, v.map(|v| &v.hist), this.prefs.hist);
                    if let Some(v) = v {
                        ui.horizontal(|ui| {
                            let hi =
                                RichText::new(format!("{} {:.1}% blown", icons::ARROW_UP, v.clip.0 * 100.0)).size(12.0);
                            let lo = RichText::new(format!("{} {:.1}% crushed", icons::ARROW_DOWN, v.clip.1 * 100.0))
                                .size(12.0);
                            ui.label(if v.clip.0 > 0.01 { hi.color(BAD) } else { hi.color(DIM) });
                            ui.label(if v.clip.1 > 0.05 {
                                lo.color(Color32::from_rgb(90, 150, 255))
                            } else {
                                lo.color(DIM)
                            });
                        });
                    }
                    ui.collapsing(RichText::new("Clipping thresholds & colours").size(12.0).color(DIM), |ui| {
                        ui.horizontal(|ui| {
                            ui.color_edit_button_srgb(&mut this.prefs.clip_hot).on_hover_text("Highlight colour");
                            ui.add(egui::Slider::new(&mut this.prefs.hi, 200..=255).text("highlights ≥"));
                        });
                        ui.horizontal(|ui| {
                            ui.color_edit_button_srgb(&mut this.prefs.clip_cold).on_hover_text("Shadow colour");
                            ui.add(egui::Slider::new(&mut this.prefs.lo, 0..=40).text("shadows ≤"));
                        });
                        if (this.prefs.clip_hot, this.prefs.clip_cold) != (imaging::CLIP_HOT, imaging::CLIP_COLD)
                            && ui.small_button("Default colours").clicked()
                        {
                            this.prefs.clip_hot = imaging::CLIP_HOT;
                            this.prefs.clip_cold = imaging::CLIP_COLD;
                        }
                    });
                },
                self,
            ),

            Module::Exposure => card(
                ui,
                m,
                |ui, this: &mut App| {
                    if this.config.is_none() {
                        ui.label(RichText::new("Connect a camera to see its settings.").color(DIM));
                        return;
                    }
                    let mut acts: Vec<(String, Value)> = Vec::new();
                    let (mode, mode_name) = this.exp_mode();
                    if mode == ExpMode::Auto {
                        ui.label(
                    RichText::new(format!(
                        "{} In {mode_name} mode the camera picks most settings. Turn the dial to P, Tv, Av or M for full control.",
                        icons::WARNING
                    ))
                    .size(11.0)
                    .color(ACCENT),
                );
                    }
                    egui::Grid::new("quick").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        for (label, names) in QUICK {
                            if let Some(n) = this.cfg(names) {
                                ui.label(RichText::new(*label).color(DIM));
                                if *label == "Mode" {
                                    ui.label(RichText::new(mode_label(&mode_name)).strong())
                                        .on_hover_text("Follows the camera's mode dial");
                                    ui.end_row();
                                    continue;
                                }
                                match lock_reason(label, mode, &mode_name) {
                                    Some(why) => {
                                        ui.label(
                                            RichText::new(format!("{}  {}", icons::LOCK, n.value.as_text())).color(DIM),
                                        )
                                        .on_hover_text(why);
                                    }
                                    None => quick_control(ui, n, &mut acts),
                                }
                                ui.end_row();
                            }
                        }
                    });
                    for (n, v) in acts {
                        this.set_cfg(&n, v);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let lbl = if this.prefs.show_all { "Hide all settings" } else { "All camera settings…" };
                        if ui.button(lbl).clicked() {
                            this.prefs.show_all ^= true;
                        }
                        if ui.button(icons::REFRESH).on_hover_text("Re-read settings from the camera").clicked() {
                            this.cmd(Cmd::RefreshConfig);
                        }
                    });
                },
                self,
            ),

            Module::Focus => card(ui, m, |ui, this: &mut App| this.focus(ui), self),
            Module::Shooting => card(ui, m, |ui, this: &mut App| this.shooting(ui), self),

            Module::Screens => card(
                ui,
                m,
                |ui, this: &mut App| {
                    let has_output = this
                        .cfg(&["output"])
                        .is_some_and(|n| n.choices.iter().any(|c| c.eq_ignore_ascii_case("TFT + PC")));
                    ui.add_enabled(
                has_output || this.config.is_none(),
                egui::Checkbox::new(&mut this.prefs.camera_lcd, "Keep camera screen on during live view"),
            )
            .on_hover_text(if has_output || this.config.is_none() {
                "Show live view on the camera's LCD as well as here (like EOS Utility). Uses a bit more battery."
            } else {
                "This camera doesn't let the computer choose where live view is shown."
            });
                    let computer = if cfg!(target_os = "macos") { "Mac" } else { "computer" };
                    ui.checkbox(&mut this.prefs.keep_awake, format!("Keep this {computer} awake while connected"))
                .on_hover_text("Stops the display and system from sleeping during tethered sessions, so timelapses and long exposures aren't interrupted.");
                },
                self,
            ),

            Module::Saving => card(
                ui,
                m,
                |ui, this: &mut App| {
                    let before = (
                        this.prefs.target,
                        this.prefs.out_dir.clone(),
                        this.prefs.file_template.clone(),
                        this.prefs.use_subfolder,
                        this.prefs.folder_template.clone(),
                    );
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut this.prefs.target,
                            SaveTarget::Computer,
                            format!("{} Computer", icons::LAPTOP),
                        );
                        ui.selectable_value(&mut this.prefs.target, SaveTarget::Card, format!("{} Card", icons::CARDS));
                        ui.selectable_value(&mut this.prefs.target, SaveTarget::Both, "Both");
                    });
                    if this.prefs.target != SaveTarget::Card {
                        // Each row: buttons laid out from the right first, then the text field takes
                        // exactly the remaining width (so the panel never grows to fit it).
                        ui.label(RichText::new("Folder").size(12.0).color(DIM));
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(icons::ARROW_SQUARE_OUT).on_hover_text("Open folder").clicked() {
                                    let _ = std::fs::create_dir_all(&this.prefs.out_dir);
                                    open_path(&this.prefs.out_dir);
                                }
                                if ui.button(icons::FOLDER_OPEN).on_hover_text("Choose folder").clicked()
                                    && let Some(d) =
                                        rfd::FileDialog::new().set_directory(&this.prefs.out_dir).pick_folder()
                                {
                                    this.prefs.out_dir = d;
                                }
                                let mut s = this.prefs.out_dir.display().to_string();
                                let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(ui.available_width()));
                                if r.changed() {
                                    this.prefs.out_dir = PathBuf::from(s);
                                }
                            });
                        });
                        // Subfolder
                        ui.checkbox(
                            &mut this.prefs.use_subfolder,
                            RichText::new("Subfolder per session").size(12.0).color(DIM),
                        );
                        ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(this.prefs.use_subfolder, egui::Button::new(icons::FOLDER_OPEN))
                            .on_hover_text("Start a new session folder now")
                            .clicked()
                        {
                            this.new_session();
                        }
                        ui.add_enabled_ui(this.prefs.use_subfolder, |ui| {
                            token_menu(ui, &mut this.prefs.folder_template, "folder_tokens");
                        });
                        ui.add_enabled(
                            this.prefs.use_subfolder,
                            egui::TextEdit::singleline(&mut this.prefs.folder_template).desired_width(ui.available_width()),
                        )
                        .on_hover_text("Evaluated when a session starts (each connection or 'New folder'). Use / for nested folders.");
                    });
                });
                        // File name
                        ui.label(RichText::new("File name").size(12.0).color(DIM));
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                token_menu(ui, &mut this.prefs.file_template, "file_tokens");
                                ui.add(
                                    egui::TextEdit::singleline(&mut this.prefs.file_template)
                                        .desired_width(ui.available_width()),
                                )
                                .on_hover_text("RAW+JPEG pairs share the name; HDR frames get _1of3_-2.0EV added.");
                            });
                        });
                        let ctx = this.naming_ctx(this.prefs.seq + 1);
                        let preview = format!("{}.CR2", crate::naming::file_stem(&this.prefs.file_template, &ctx));
                        let shown = if this.prefs.use_subfolder {
                            format!("{} {}/{preview}", icons::ARROW_RIGHT, this.subfolder.display())
                        } else {
                            format!("{} {preview}", icons::ARROW_RIGHT)
                        };
                        // Long paths are cut with "…" instead of widening the panel; hover shows all of it.
                        ui.add(egui::Label::new(RichText::new(&shown).monospace().size(11.0).color(TEXT)).truncate())
                            .on_hover_text(this.save_dir().join(&preview).display().to_string());
                    }
                    let hint = match this.prefs.target {
                        SaveTarget::Computer => {
                            "Images go straight to the computer (camera RAM), not the card. Set Image format to RAW + JPEG to get both."
                        }
                        SaveTarget::Card => "Images stay on the SD card; JPEGs are still previewed here.",
                        SaveTarget::Both => "Written to the SD card and downloaded to the computer.",
                    };
                    ui.label(RichText::new(hint).size(11.0).color(DIM));
                    let after = (
                        this.prefs.target,
                        this.prefs.out_dir.clone(),
                        this.prefs.file_template.clone(),
                        this.prefs.use_subfolder,
                        this.prefs.folder_template.clone(),
                    );
                    if before != after {
                        if before.3 != after.3 || before.4 != after.4 || before.1 != after.1 {
                            this.resolve_subfolder();
                        }
                        this.push_save();
                    }

                    #[cfg(target_os = "macos")]
            ui.checkbox(&mut this.prefs.release_macos, RichText::new("Free camera from macOS Photos/Image Capture").size(12.0))
                .on_hover_text("Stops the system 'ptpcamerad' daemon before connecting over USB, otherwise macOS keeps the camera busy.");
                },
                self,
            ),

            Module::LastShot => {
                if let Some(r) = &self.review {
                    let tex = r.tex.id();
                    let aspect = r.size[0] as f32 / r.size[1].max(1) as f32;
                    let name = self.review_name.clone();
                    card(
                        ui,
                        m,
                        |ui, this: &mut App| {
                            let w = ui.available_width();
                            let resp = ui.add(
                                egui::Image::new((tex, Vec2::new(w, w / aspect)))
                                    .corner_radius(CornerRadius::same(6))
                                    .sense(Sense::click()),
                            );
                            if resp.on_hover_text("Click to view large (R)").clicked() {
                                this.show_review = true;
                            }
                            ui.label(RichText::new(name).size(11.0).color(DIM));
                            if let Some((_, m)) = this.last_shot.clone() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if let Some(n) =
                                        crate::gallery::meta_editor(ui, &m, &mut this.last_tag_input, ACCENT, DIM)
                                    {
                                        this.set_last_meta(n);
                                    }
                                });
                                ui.label(
                                    RichText::new(
                                        "Saved for RapidRAW · keys 0-5 rate, Shift+0-5 label, Shift+P pick, X reject",
                                    )
                                    .size(10.5)
                                    .color(DIM),
                                );
                            }
                        },
                        self,
                    );
                } else {
                    card(
                        ui,
                        m,
                        |ui, _: &mut App| {
                            ui.label(RichText::new("No shot yet").color(DIM));
                        },
                        self,
                    );
                }
            }
        }
    }

    pub(super) fn shooting(&mut self, ui: &mut egui::Ui) {
        let running = self.seq.is_some();
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.prefs.mode, ShootMode::Single, "Single");
                ui.selectable_value(&mut self.prefs.mode, ShootMode::Timer, format!("{} Timer", icons::TIMER));
                ui.selectable_value(&mut self.prefs.mode, ShootMode::Interval, format!("{} Interval", icons::REPEAT));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Shot").color(DIM));
                ui.selectable_value(&mut self.prefs.shot, ShotKind::Normal, "Normal");
                ui.selectable_value(&mut self.prefs.shot, ShotKind::Bulb, format!("{} Bulb", icons::APERTURE));
                ui.selectable_value(&mut self.prefs.shot, ShotKind::Hdr, format!("{} HDR", icons::STACK));
            });
            ui.add_space(2.0);
            egui::Grid::new("shoot").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                if self.prefs.shot == ShotKind::Bulb {
                    ui.label(RichText::new("Length").color(DIM));
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.bulb_secs)
                            .range(1.0..=36000.0)
                            .speed(0.5)
                            .custom_formatter(|v, _| fmt_dur(v))
                            .custom_parser(parse_dur),
                    )
                    .on_hover_text("Exposure length (type 90, 1:30 or 1:02:00)");
                    ui.end_row();
                }
                if self.prefs.shot == ShotKind::Hdr {
                    self.hdr_settings(ui);
                }

                if self.prefs.mode != ShootMode::Single {
                    ui.label(
                        RichText::new(if self.prefs.mode == ShootMode::Timer { "Delay" } else { "Start delay" })
                            .color(DIM),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.delay_secs)
                            .range(0.0..=86400.0)
                            .speed(0.2)
                            .custom_formatter(|v, _| fmt_dur(v))
                            .custom_parser(parse_dur),
                    );
                    ui.end_row();
                }
                if self.prefs.mode == ShootMode::Interval {
                    ui.label(RichText::new("Every").color(DIM));
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.interval_secs)
                            .range(0.5..=86400.0)
                            .speed(0.2)
                            .custom_formatter(|v, _| fmt_dur(v))
                            .custom_parser(parse_dur),
                    );
                    ui.end_row();
                    ui.label(RichText::new("Shots").color(DIM));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.prefs.count).range(0..=100000).speed(0.3));
                        ui.label(
                            RichText::new(if self.prefs.count == 0 {
                                format!("{} until stopped", icons::INFINITY)
                            } else {
                                String::new()
                            })
                            .size(11.0)
                            .color(DIM),
                        );
                    });
                    ui.end_row();
                }
            });
            let (mode, mode_name) = self.exp_mode();
            if self.prefs.shot == ShotKind::Hdr {
                self.hdr_preview(ui);
            }
            if self.prefs.shot == ShotKind::Bulb && !matches!(mode, ExpMode::Manual | ExpMode::Bulb | ExpMode::Unknown)
            {
                ui.label(
                    RichText::new(format!(
                        "{} Bulb needs the mode dial on M (camera is in {mode_name}).",
                        icons::WARNING
                    ))
                    .size(11.0)
                    .color(ACCENT),
                );
            }
            if self.prefs.mode == ShootMode::Interval
                && self.prefs.shot == ShotKind::Bulb
                && self.prefs.interval_secs < self.prefs.bulb_secs + 2.0
            {
                ui.label(
                    RichText::new(format!(
                        "{} Interval is shorter than the exposure + save time; shots will be skipped.",
                        icons::WARNING
                    ))
                    .size(11.0)
                    .color(ACCENT),
                );
            }
            if self.prefs.mode == ShootMode::Interval && self.prefs.count > 0 {
                let total = self.prefs.delay_secs
                    + self.prefs.interval_secs * (self.prefs.count.saturating_sub(1)) as f64
                    + if self.prefs.shot == ShotKind::Bulb { self.prefs.bulb_secs } else { 0.0 };
                ui.label(RichText::new(format!("Total ≈ {}", fmt_dur(total))).size(11.0).color(DIM));
            }
        });

        ui.add_space(8.0);
        if let Some(s) = self.seq.clone() {
            let now = Instant::now();
            if let Some((start, end)) = s.bulb {
                let total = (end - start).as_secs_f64();
                let done = now.saturating_duration_since(start).as_secs_f64().min(total);
                ui.label(RichText::new(format!("Exposing  {} / {}", fmt_dur(done), fmt_dur(total))).color(ACCENT));
                ui.add(egui::ProgressBar::new((done / total.max(0.001)) as f32).fill(ACCENT));
            } else if let Some((i, n)) = s.bracket {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(format!("HDR frame {i} of {n}")).color(ACCENT).size(16.0));
                });
                ui.add(egui::ProgressBar::new((i - 1) as f32 / n as f32).fill(ACCENT));
            } else if let Some(t) = s.next_at {
                let left = t.saturating_duration_since(now).as_secs_f64();
                ui.label(RichText::new(format!("Next shot in {}", fmt_dur_precise(left))).color(ACCENT).size(16.0));
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Capturing…").color(ACCENT));
                });
            }
            if s.count != 1 {
                let of = if s.count == 0 { icons::INFINITY.to_string() } else { s.count.to_string() };
                ui.label(RichText::new(format!("Shot {} of {of}", s.taken + 1)).color(DIM));
                if s.count > 0 {
                    ui.add(egui::ProgressBar::new(s.taken as f32 / s.count as f32).desired_height(4.0));
                }
            }
            ui.add_space(4.0);
            let b = egui::Button::new(
                RichText::new(format!("{}  STOP", icons::STOP)).strong().size(16.0).color(Color32::WHITE),
            )
            .fill(BAD)
            .min_size(Vec2::new(ui.available_width(), 46.0))
            .corner_radius(CornerRadius::same(10));
            if ui.add(b).clicked() {
                self.cmd(Cmd::Stop);
            }
        } else {
            let label = match (self.prefs.mode, self.prefs.shot) {
                (ShootMode::Single, ShotKind::Normal) => format!("{}  CAPTURE", icons::CAMERA),
                (ShootMode::Single, ShotKind::Bulb) => {
                    format!("{}  BULB {}", icons::APERTURE, fmt_dur(self.prefs.bulb_secs))
                }
                (ShootMode::Single, ShotKind::Hdr) => format!("{}  HDR × {}", icons::STACK, self.prefs.hdr_shots),
                (ShootMode::Timer, _) => format!("{}  SHOOT IN {}", icons::TIMER, fmt_dur(self.prefs.delay_secs)),
                (ShootMode::Interval, _) => format!("{}  START INTERVAL", icons::REPEAT),
            };
            let on = self.connected();
            let b = egui::Button::new(RichText::new(label).strong().size(16.0).color(if on {
                Color32::BLACK
            } else {
                DIM
            }))
            .fill(if on { ACCENT } else { CARD })
            .min_size(Vec2::new(ui.available_width(), 46.0))
            .corner_radius(CornerRadius::same(10));
            if ui.add_enabled(on, b).on_hover_text("Space").clicked() {
                self.shoot();
            }
        }
    }

    pub(super) fn focus(&mut self, ui: &mut egui::Ui) {
        if self.config.is_none() {
            ui.label(RichText::new("Connect a camera to control focus.").color(DIM));
            return;
        }
        let mut acts: Vec<(String, Value)> = Vec::new();

        // AF operation: single vs continuous (applies to viewfinder and live view shooting)
        if let Some(n) = self.cfg(&["focusmode", "focusmode2"]).cloned() {
            let cur = n.value.as_text();
            ui.label(RichText::new("AF operation").color(DIM));
            if is_manual_focus(&cur) {
                ui.label(
                    RichText::new(format!("{} Lens is on MF: slide the lens's AF/MF switch to AF.", icons::LOCK))
                        .size(12.0)
                        .color(ACCENT),
                );
            } else {
                ui.horizontal(|ui| {
                    let opts = [
                        (
                            "Single",
                            &["One Shot", "AF-S", "Single-Servo AF", "S-AF", "Single"][..],
                            "Focus once and lock: still subjects (One Shot / AF-S)",
                        ),
                        (
                            "Continuous",
                            &["AI Servo", "AF-C", "Continuous-Servo AF", "C-AF", "Continuous"][..],
                            "Keep refocusing while the shutter is half-pressed: moving subjects (AI Servo / AF-C)",
                        ),
                        (
                            "Auto",
                            &["AI Focus", "AF-A"][..],
                            "Camera switches from Single to Continuous if the subject moves (AI Focus / AF-A)",
                        ),
                    ];
                    for (label, names, tip) in opts {
                        if let Some(c) = find_choice(&n.choices, names) {
                            let r = ui
                                .add_enabled(!n.readonly, egui::Button::selectable(c == cur, label))
                                .on_hover_text(tip);
                            if r.clicked() && c != cur {
                                acts.push((n.name.clone(), Value::Text(c)));
                            }
                        }
                    }
                });
            }
            ui.add_space(4.0);
        }

        // Live-view AF method: face / zone / single point
        if let Some(n) = self.cfg(&["afmethod"]).cloned() {
            let cur = n.value.as_text();
            ui.label(RichText::new("Live view AF area").color(DIM));
            ui.horizontal_wrapped(|ui| {
                let opts = [
                    ("Face tracking", &["LiveFace"][..], "Finds and follows faces (Face+Tracking)"),
                    ("Zone", &["LiveZone", "LiveMulti", "FlexibleZoneAF1", "LiveZoneLargeH"][..], "Focuses on the closest subject inside a zone (FlexiZone-Multi / Zone AF). Click the image to pick the zone."),
                    ("Single point", &["Live", "LiveSingleExpandCross", "LiveSpotAF"][..], "One small AF point you place by clicking the image (FlexiZone-Single)"),
                    ("Quick", &["Quick"][..], "Phase-detect AF with the mirror (briefly interrupts live view)"),
                ];
                for (label, names, tip) in opts {
                    if let Some(c) = find_choice(&n.choices, names)
                        && ui.add(egui::Button::selectable(c == cur, label)).on_hover_text(tip).clicked() && c != cur {
                            acts.push((n.name.clone(), Value::Text(c)));
                        }
                }
            });
            ui.add_space(4.0);
        }

        // Continuous AF in live view (keeps the lens focusing between shots)
        if let Some(n) = self.cfg(&["continuousaf"]).cloned() {
            let on = match &n.value {
                Value::Int(i) => *i != 0,
                v => v.as_text().eq_ignore_ascii_case("on"),
            };
            let mut b = on;
            let r =
                ui.add_enabled(!n.readonly, egui::Checkbox::new(&mut b, "Continuous AF in live view")).on_hover_text(
                    "The lens keeps focusing on the AF area all the time, so shots fire faster (uses more battery).",
                );
            if r.changed() {
                let v = if n.kind == WidgetKind::Toggle {
                    Value::Int(b as i32)
                } else {
                    Value::Text(
                        find_choice(&n.choices, &[if b { "On" } else { "Off" }])
                            .unwrap_or_else(|| if b { "On" } else { "Off" }.into()),
                    )
                };
                acts.push((n.name.clone(), v));
            }
        }

        ui.horizontal(|ui| {
            if self.cfg(&["autofocusdrive"]).is_some() {
                self.hold_button(ui, format!("{} Focus now", icons::CROSSHAIR), Hold::Af, false)
                    .on_hover_text("Click: autofocus once. Hold: keep focusing until you let go");
            }
            if self.cfg(&["cancelautofocus"]).is_some() && ui.button("Cancel AF").clicked() {
                self.cmd(Cmd::SetConfig("cancelautofocus".into(), Value::Int(1)));
            }
        });
        if self.cfg(&["eoszoomposition"]).is_some() {
            ui.label(
                RichText::new("Click the live view to place the AF point/zone, double-click to place and focus.")
                    .size(11.0)
                    .color(DIM),
            );
        }
        for (n, v) in acts {
            self.set_cfg(&n, v);
        }
    }

    /// Shutter speeds the camera offers, longest first (for the HDR exposure cap).
    pub(super) fn shutter_options(&self) -> Vec<(f64, String)> {
        let mut v: Vec<(f64, String)> = self
            .cfg(&["shutterspeed", "shutterspeed2"])
            .map(|n| n.choices.iter().filter_map(|c| crate::bracket::shutter_secs(c).map(|s| (s, c.clone()))).collect())
            .unwrap_or_default();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v
    }

    pub(super) fn hdr_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Frames").color(DIM));
        ui.add(egui::DragValue::new(&mut self.prefs.hdr_shots).range(2..=9).speed(0.05))
            .on_hover_text("Number of exposures in the bracket (3, 5 or 7 are typical)");
        ui.end_row();

        ui.label(RichText::new("Spacing").color(DIM));
        ui.add(
            egui::DragValue::new(&mut self.prefs.hdr_step)
                .range(1.0 / 3.0..=3.0)
                .speed(0.02)
                .custom_formatter(|v, _| format!("{v:.1} EV"))
                .custom_parser(|s| s.trim().trim_end_matches("EV").trim().parse().ok()),
        )
        .on_hover_text("Exposure difference between neighbouring frames");
        ui.end_row();

        ui.label(RichText::new("Longest").color(DIM)).on_hover_text("Exposure cap: no frame will be longer than this");
        let opts = self.shutter_options();
        let cur_label = match self.prefs.hdr_cap {
            None => "No cap".to_string(),
            Some(c) => opts
                .iter()
                .find(|(s, _)| (s - c).abs() < 1e-6)
                .map(|(_, l)| shutter_label(l))
                .unwrap_or_else(|| format!("{c}s")),
        };
        egui::ComboBox::from_id_salt("hdrcap").selected_text(cur_label).width(110.0).height(320.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.prefs.hdr_cap, None, "No cap");
            for (secs, l) in &opts {
                ui.selectable_value(&mut self.prefs.hdr_cap, Some(*secs), shutter_label(l));
            }
        });
        ui.end_row();

        ui.label(RichText::new("Pause").color(DIM));
        ui.add(
            egui::DragValue::new(&mut self.prefs.hdr_gap)
                .range(0.0..=60.0)
                .speed(0.05)
                .custom_formatter(|v, _| fmt_dur(v))
                .custom_parser(parse_dur),
        )
        .on_hover_text("Wait between frames: lets vibrations settle and the camera save");
        ui.end_row();

        ui.label(RichText::new("Auto-merge").color(DIM));
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.prefs.hdr_merge, "").on_hover_text(
                "Blend the bracket into one image on the computer (exposure fusion). Needs JPEG frames; use a tripod.",
            );
            ui.add_enabled_ui(self.prefs.hdr_merge, |ui| {
                ui.selectable_value(&mut self.prefs.hdr_merge_full, true, "Full res");
                ui.selectable_value(&mut self.prefs.hdr_merge_full, false, "Fast")
                    .on_hover_text("Merge at 3000 px: quicker, less memory");
            });
        });
        ui.end_row();
    }

    /// Show the exposures the next bracket will use, computed from the camera's real values.
    pub(super) fn hdr_preview(&self, ui: &mut egui::Ui) {
        use crate::bracket as br;
        let (mode, _) = self.exp_mode();
        let p = &self.prefs;
        let plan = match mode {
            ExpMode::Auto | ExpMode::Bulb => Err("Set the mode dial to M (or P / Tv / Av) for HDR.".to_string()),
            ExpMode::Manual => self
                .cfg(&["shutterspeed", "shutterspeed2"])
                .map(|n| br::plan_shutter(&n.choices, &n.value.as_text(), p.hdr_shots, p.hdr_step, p.hdr_cap))
                .unwrap_or_else(|| Err("No shutter speed control".into())),
            _ => self
                .cfg(&["exposurecompensation"])
                .map(|n| br::plan_ec(&n.choices, &n.value.as_text(), p.hdr_shots, p.hdr_step))
                .unwrap_or_else(|| Err("No exposure compensation control".into())),
        };
        if self.config.is_none() {
            return;
        }
        match plan {
            Ok(plan) => {
                let txt = if mode == ExpMode::Manual {
                    plan.frames.iter().map(|f| shutter_label(&f.value)).collect::<Vec<_>>().join(" · ")
                } else {
                    plan.frames.iter().map(|f| format!("{:+.1}", f.ev)).collect::<Vec<_>>().join(" · ") + " EV"
                };
                ui.label(RichText::new(txt).monospace().size(12.0).color(TEXT));
                if plan.dropped > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{} {} frame(s) dropped: the exposure cap or camera range is reached.",
                            icons::WARNING,
                            plan.dropped
                        ))
                        .size(11.0)
                        .color(ACCENT),
                    );
                }
                if mode != ExpMode::Manual {
                    ui.label(
                        RichText::new(
                            "Not in M: bracketing via exposure compensation; the exposure cap applies in M only.",
                        )
                        .size(11.0)
                        .color(DIM),
                    );
                }
            }
            Err(e) => {
                ui.label(RichText::new(format!("{} {e}", icons::WARNING)).size(11.0).color(ACCENT));
            }
        }
        if p.hdr_merge {
            let fmt = self.cfg(&["imageformat", "imagequality"]).map(|n| n.value.as_text()).unwrap_or_default();
            let raw_only = fmt.to_uppercase().contains("RAW") && !fmt.contains('+');
            if raw_only {
                ui.label(
                    RichText::new(format!("{} Auto-merge needs JPEGs: choose RAW + JPEG.", icons::WARNING))
                        .size(11.0)
                        .color(ACCENT),
                );
            }
        }
    }

    pub(super) fn all_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("All camera settings").strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button(icons::X).clicked() {
                    self.prefs.show_all = false;
                }
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(format!("{} filter…", icons::SEARCH))
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        let Some(root) = self.config.clone() else {
            ui.label(RichText::new("Not connected").color(DIM));
            return;
        };
        let f = self.filter.to_lowercase();
        let mut acts = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for section in &root.children {
                let leaves: Vec<&ConfigNode> = flatten(section)
                    .into_iter()
                    .filter(|n| {
                        f.is_empty() || n.label.to_lowercase().contains(&f) || n.name.to_lowercase().contains(&f)
                    })
                    .collect();
                if leaves.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(RichText::new(&section.label).strong())
                    .id_salt(&section.name)
                    .default_open(!f.is_empty() || section.name == "capturesettings" || section.name == "imgsettings")
                    .show(ui, |ui| {
                        egui::Grid::new(("g", &section.name)).num_columns(2).spacing([8.0, 4.0]).striped(true).show(
                            ui,
                            |ui| {
                                for n in leaves {
                                    ui.label(RichText::new(&n.label).color(DIM)).on_hover_text(&n.name);
                                    generic_control(ui, n, &mut acts);
                                    ui.end_row();
                                }
                            },
                        );
                    });
            }
        });
        for (n, v) in acts {
            self.set_cfg(&n, v);
        }
    }
}

pub(super) fn card(ui: &mut egui::Ui, m: Module, body: impl FnOnce(&mut egui::Ui, &mut App), app: &mut App) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0, LINE))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(m.title().to_uppercase()).size(11.0).strong().color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.push_id(("card_menu", m), |ui| {
                        ui.menu_button(RichText::new(icons::CARET_DOWN).size(11.0).color(DIM), |ui| {
                            let here = app.place_of(m);
                            let (to, label) = if here == Place::Second {
                                (Place::Main, "Move to main window")
                            } else {
                                (Place::Second, "Move to Display 2")
                            };
                            if ui.button(label).clicked() {
                                app.layout_action = Some((m, LayoutAction::Move(to)));
                                ui.close();
                            }
                            if ui.button(format!("{} Move up", icons::ARROW_UP)).clicked() {
                                app.layout_action = Some((m, LayoutAction::Up));
                                ui.close();
                            }
                            if ui.button(format!("{} Move down", icons::ARROW_DOWN)).clicked() {
                                app.layout_action = Some((m, LayoutAction::Down));
                                ui.close();
                            }
                            if ui.button("Hide").clicked() {
                                app.layout_action = Some((m, LayoutAction::Move(Place::Hidden)));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Layout…").clicked() {
                                app.show_layout = true;
                                ui.close();
                            }
                        });
                    });
                });
            });
            ui.add_space(4.0);
            body(ui, app);
        });
    ui.add_space(8.0);
}

/// Friendly name for a mode value ("AV" -> "Av · Aperture priority").
pub(super) fn mode_label(m: &str) -> String {
    match classify_mode(m) {
        ExpMode::Manual => "M · Manual".into(),
        ExpMode::Bulb => "B · Bulb".into(),
        ExpMode::Shutter => "Tv · Shutter priority".into(),
        ExpMode::Aperture => "Av · Aperture priority".into(),
        ExpMode::Program => "P · Program".into(),
        _ => m.to_string(),
    }
}

/// Settings the camera won't accept in the current mode (it answers "busy").
pub(super) fn lock_reason(label: &str, mode: ExpMode, mode_name: &str) -> Option<String> {
    use ExpMode::*;
    match (label, mode) {
        ("Shutter", Aperture | Program | Auto) => {
            Some(format!("Chosen by the camera in {mode_name} mode. Turn the mode dial to M or Tv to set it."))
        }
        ("Aperture", Shutter | Program | Auto) => {
            Some(format!("Chosen by the camera in {mode_name} mode. Turn the mode dial to M or Av to set it."))
        }
        _ => None,
    }
}

/// Common settings shown in the Exposure card, with per-brand alternative names.
pub(super) const QUICK: &[(&str, &[&str])] = &[
    ("Mode", &["autoexposuremodedial", "autoexposuremode", "expprogram", "exposureprogram"]),
    ("Shutter", &["shutterspeed", "shutterspeed2", "exptime"]),
    ("Aperture", &["aperture", "f-number"]),
    ("ISO", &["iso", "isospeed"]),
    ("Exp. comp.", &["exposurecompensation"]),
    ("White bal.", &["whitebalance"]),
    ("Color temp", &["colortemperature"]),
    ("Image format", &["imageformat", "imagequality"]),
    ("Picture style", &["picturestyle", "colormodel"]),
    ("Metering", &["meteringmode", "exposuremetermode"]),
    ("Drive", &["drivemode", "capturemode"]),
    ("Focus", &["focusmode", "focusmode2"]),
];

pub(super) fn quick_control(ui: &mut egui::Ui, n: &ConfigNode, acts: &mut Vec<(String, Value)>) {
    match n.kind {
        WidgetKind::Radio | WidgetKind::Menu if !n.readonly && !n.choices.is_empty() => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let cur = n.value.as_text();
                let idx = n.choices.iter().position(|c| *c == cur);
                if ui.add_enabled(idx.is_some_and(|i| i > 0), egui::Button::new(icons::CARET_LEFT).small()).clicked() {
                    acts.push((n.name.clone(), Value::Text(n.choices[idx.unwrap() - 1].clone())));
                }
                // Fill the column, leaving room for the "next" button
                let w = (ui.available_width() - 34.0).clamp(80.0, 180.0);
                egui::ComboBox::from_id_salt(("q", &n.name))
                    .selected_text(RichText::new(&cur).strong())
                    .width(w)
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for c in &n.choices {
                            if ui.selectable_label(*c == cur, c).clicked() && *c != cur {
                                acts.push((n.name.clone(), Value::Text(c.clone())));
                            }
                        }
                    });
                if ui
                    .add_enabled(
                        idx.is_some_and(|i| i + 1 < n.choices.len()),
                        egui::Button::new(icons::CARET_RIGHT).small(),
                    )
                    .clicked()
                {
                    acts.push((n.name.clone(), Value::Text(n.choices[idx.unwrap() + 1].clone())));
                }
            });
        }
        _ => generic_control(ui, n, acts),
    }
}

pub(super) fn generic_control(ui: &mut egui::Ui, n: &ConfigNode, acts: &mut Vec<(String, Value)>) {
    if n.readonly {
        ui.label(RichText::new(n.value.as_text()).color(TEXT));
        return;
    }
    match n.kind {
        WidgetKind::Radio | WidgetKind::Menu => {
            let cur = n.value.as_text();
            egui::ComboBox::from_id_salt(("g", &n.name)).selected_text(&cur).width(170.0).height(360.0).show_ui(
                ui,
                |ui| {
                    for c in &n.choices {
                        if ui.selectable_label(*c == cur, c).clicked() && *c != cur {
                            acts.push((n.name.clone(), Value::Text(c.clone())));
                        }
                    }
                },
            );
        }
        WidgetKind::Toggle => {
            let mut b = matches!(n.value, Value::Int(i) if i != 0);
            if ui.checkbox(&mut b, "").changed() {
                acts.push((n.name.clone(), Value::Int(b as i32)));
            }
        }
        WidgetKind::Range => {
            let (min, max, step) = n.range;
            // Keep the value being dragged locally; the camera's value would otherwise
            // snap the slider back every frame.
            let id = ui.make_persistent_id(("range", &n.name));
            let cam = if let Value::Float(f) = n.value { f } else { min };
            let mut v = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(cam);
            let r = ui.add(egui::Slider::new(&mut v, min..=max.max(min)).step_by(step.max(0.0) as f64));
            if r.dragged() {
                ui.data_mut(|d| d.insert_temp(id, v));
            } else {
                ui.data_mut(|d| d.remove::<f32>(id));
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                acts.push((n.name.clone(), Value::Float(v)));
            }
        }
        WidgetKind::Text => {
            let id = ui.make_persistent_id(("txt", &n.name));
            let mut s = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| n.value.as_text());
            let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(170.0));
            if r.has_focus() || r.changed() {
                ui.data_mut(|d| d.insert_temp(id, s.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
                if ui.input(|i| i.key_pressed(Key::Enter)) && s != n.value.as_text() {
                    acts.push((n.name.clone(), Value::Text(s)));
                }
            }
        }
        WidgetKind::Date => {
            let ts = if let Value::Int(i) = n.value { i } else { 0 };
            let txt = chrono::DateTime::from_timestamp(ts as i64, 0)
                .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(txt);
                if ui.small_button("Sync to PC").clicked() {
                    acts.push((n.name.clone(), Value::Int(chrono::Local::now().timestamp() as i32)));
                }
            });
        }
        _ => {
            ui.label(RichText::new("—").color(DIM));
        }
    }
}

/// "{…}" menu that appends a template token.
pub(super) fn token_menu(ui: &mut egui::Ui, template: &mut String, id: &str) {
    ui.push_id(id, |ui| {
        ui.menu_button("{…}", |ui| {
            ui.label(RichText::new("Insert").strong());
            for (tok, desc) in crate::naming::TOKENS {
                if ui.button(format!("{tok}   {desc}")).clicked() {
                    template.push_str(tok);
                    ui.close();
                }
            }
            ui.label(RichText::new("{seq:6} = 6-digit padding").size(11.0).color(DIM));
        })
        .response
        .on_hover_text("Insert a token");
    });
}

pub(super) fn is_manual_focus(v: &str) -> bool {
    let l = v.to_lowercase();
    l == "manual" || l == "mf" || l.starts_with("manual")
}

/// First camera choice matching one of `names` (case-insensitive).
pub(super) fn find_choice(choices: &[String], names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| choices.iter().find(|c| c.eq_ignore_ascii_case(n)).cloned())
}

/// "30" -> 30", "0.5" -> 0.5", "1/125" stays.
pub(super) fn shutter_label(v: &str) -> String {
    if v.contains('/') || v.parse::<f64>().is_err() { v.to_string() } else { format!("{v}\"") }
}

pub(super) fn flatten(n: &ConfigNode) -> Vec<&ConfigNode> {
    let mut out = Vec::new();
    for c in &n.children {
        if worker::is_container(c) {
            out.extend(flatten(c));
        } else if c.kind != WidgetKind::Button {
            out.push(c);
        }
    }
    out
}
