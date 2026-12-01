//! Modular layout: which module goes where, the Display-2 window, fullscreen.

use super::*;

impl App {
    pub(super) fn modules_in(&self, place: Place) -> impl Iterator<Item = Module> + '_ {
        self.prefs.layout.iter().filter(move |(_, p)| *p == place).map(|(m, _)| *m)
    }

    pub(super) fn place_of(&self, m: Module) -> Place {
        self.prefs.layout.iter().find(|(x, _)| *x == m).map(|(_, p)| *p).unwrap_or(Place::Main)
    }

    pub(super) fn apply_layout(&mut self, m: Module, a: LayoutAction) {
        let Some(i) = self.prefs.layout.iter().position(|(x, _)| *x == m) else { return };
        match a {
            LayoutAction::Move(p) => {
                self.prefs.layout[i].1 = p;
                if p == Place::Second {
                    self.prefs.second_window = true;
                }
            }
            LayoutAction::Up | LayoutAction::Down => {
                // Swap with the neighbour shown in the same place
                let place = self.prefs.layout[i].1;
                let same: Vec<usize> =
                    (0..self.prefs.layout.len()).filter(|j| self.prefs.layout[*j].1 == place).collect();
                let k = same.iter().position(|j| *j == i).unwrap();
                let other = match a {
                    LayoutAction::Up if k > 0 => Some(same[k - 1]),
                    LayoutAction::Down if k + 1 < same.len() => Some(same[k + 1]),
                    _ => None,
                };
                if let Some(o) = other {
                    self.prefs.layout.swap(i, o);
                }
            }
        }
    }

    pub(super) fn preset(&mut self, name: &str) {
        let set = |l: &mut Vec<(Module, Place)>, m: Module, p: Place| {
            if let Some(x) = l.iter_mut().find(|(x, _)| *x == m) {
                x.1 = p;
            }
        };
        match name {
            "single" => {
                for (_, p) in self.prefs.layout.iter_mut() {
                    *p = Place::Main;
                }
                self.prefs.second_window = false;
            }
            "big-view" => {
                for (_, p) in self.prefs.layout.iter_mut() {
                    *p = Place::Main;
                }
                self.prefs.second_window = true;
                self.prefs.second_tab = Some(Tab::LastShots);
            }
            "split" => {
                for m in Module::ALL {
                    let p = match m {
                        Module::Histogram | Module::Shooting | Module::LastShot => Place::Second,
                        _ => Place::Main,
                    };
                    set(&mut self.prefs.layout, m, p);
                }
                self.prefs.second_window = true;
                self.prefs.second_tab = Some(Tab::Live);
            }
            "controls-there" => {
                for (_, p) in self.prefs.layout.iter_mut() {
                    *p = Place::Second;
                }
                self.prefs.second_window = true;
                self.prefs.second_tab = None;
            }
            _ => {}
        }
    }

    pub(super) fn layout_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new("Layout").open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
            ui.label(RichText::new("Presets").color(DIM));
            ui.horizontal_wrapped(|ui| {
                if ui.button("One window").clicked() {
                    self.preset("single");
                }
                if ui.button("Controls here · last shots on Display 2").clicked() {
                    self.preset("big-view");
                }
                if ui.button("Split controls · live view on Display 2").clicked() {
                    self.preset("split");
                }
                if ui.button("All controls on Display 2").clicked() {
                    self.preset("controls-there");
                }
            });
            ui.separator();
            ui.checkbox(&mut self.prefs.second_window, "Display 2 window");
            ui.add_enabled_ui(self.prefs.second_window, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Display 2 shows").color(DIM));
                    for (t, label) in [(Some(Tab::Live), "Live view"), (Some(Tab::LastShots), "Last shots"), (Some(Tab::Gallery), "Gallery"), (None, "Controls only")] {
                        ui.selectable_value(&mut self.prefs.second_tab, t, label);
                    }
                });
            });
            ui.label(
                RichText::new("Drag the Display 2 window onto your other screen, then press F there for fullscreen. Its position is remembered.")
                    .size(11.0)
                    .color(DIM),
            );
            ui.separator();
            ui.label(RichText::new("Modules (top to bottom)").color(DIM));
            egui::Grid::new("layout_grid").num_columns(3).spacing([12.0, 4.0]).striped(true).show(ui, |ui| {
                for (m, place) in self.prefs.layout.clone() {
                    ui.label(m.title());
                    ui.horizontal(|ui| {
                        for (p, label) in [(Place::Main, "Main"), (Place::Second, "Display 2"), (Place::Hidden, "Hidden")] {
                            if ui.selectable_label(place == p, label).clicked() {
                                self.layout_action = Some((m, LayoutAction::Move(p)));
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button(icons::ARROW_UP).on_hover_text("Move up").clicked() {
                            self.layout_action = Some((m, LayoutAction::Up));
                        }
                        if ui.small_button(icons::ARROW_DOWN).on_hover_text("Move down").clicked() {
                            self.layout_action = Some((m, LayoutAction::Down));
                        }
                    });
                    ui.end_row();
                }
            });
        });
        self.show_layout &= open;
    }

    pub(super) fn show_view(&mut self, ui: &mut egui::Ui, tab: Tab, n: usize, win: Win) {
        match tab {
            Tab::Live => self.viewer(ui),
            Tab::LastShots => self.lastshots.show(ui, n, ACCENT, DIM),
            Tab::Gallery => {
                // The gallery keeps one state (open picture, scroll), so show it in one window only
                // (the main window wins if both want it)
                let other = win == Win::Second && self.prefs.main_tab == Tab::Gallery;
                if other {
                    let r = ui.available_rect_before_wrap();
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "The gallery is open in the main window",
                        FontId::proportional(14.0),
                        DIM,
                    );
                } else {
                    self.gallery.set_dir(&self.gallery_target());
                    self.gallery.show(ui, ACCENT, DIM);
                }
            }
        }
    }

    /// Follow fullscreen changes made outside the app (macOS green button, menu). Only
    /// *changes* of the OS state count: right after we ask for fullscreen the OS still
    /// reports "windowed" during its animation, which must not undo our request.
    pub(super) fn follow_os_fullscreen(&mut self, win: Win, os: Option<bool>) {
        let i = win as usize;
        if let (Some(now), Some(before)) = (os, self.os_full[i])
            && now != before
        {
            match win {
                Win::Main => self.main_full = now,
                Win::Second => self.second_full = now,
            }
        }
        if os.is_some() {
            self.os_full[i] = os;
        }
    }

    pub(super) fn set_fullscreen(&mut self, ctx: &egui::Context, win: Win, on: bool) {
        match win {
            Win::Main => {
                self.main_full = on;
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Fullscreen(on));
            }
            Win::Second => {
                self.second_full = on;
                ctx.send_viewport_cmd_to(second_viewport(), egui::ViewportCommand::Fullscreen(on));
            }
        }
    }

    /// In fullscreen: a small exit button that appears when the mouse moves.
    pub(super) fn fullscreen_overlay(&mut self, ui: &mut egui::Ui, win: Win) {
        let recent = ui.input(|i| i.pointer.time_since_last_movement() < 2.0);
        if !recent {
            return;
        }
        let area = ui.max_rect();
        let r = Rect::from_min_size(Pos2::new(area.right() - 170.0, area.top() + 12.0), Vec2::new(158.0, 30.0));
        let resp = ui.put(
            r,
            egui::Button::new(RichText::new(format!("{} Exit fullscreen (F)", icons::X)).color(TEXT))
                .fill(Color32::from_black_alpha(190)),
        );
        if resp.clicked() {
            self.set_fullscreen(&ui.ctx().clone(), win, false);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    pub(super) fn n_selector(ui: &mut egui::Ui, n: &mut usize) {
        for k in [1usize, 4, 8] {
            ui.selectable_value(n, k, k.to_string())
                .on_hover_text(format!("Show the last {k} shot{}", if k > 1 { "s" } else { "" }));
        }
    }

    /// The Display-2 window (an OS window you can move to another screen).
    pub(super) fn second_window(&mut self, ctx: &egui::Context) {
        if !self.prefs.second_window {
            self.second_init = None;
            self.second_full = false;
            return;
        }
        let (pos, size) = *self.second_init.get_or_insert_with(|| match self.prefs.second_rect {
            Some([x, y, w, h]) => (Some(Pos2::new(x, y)), Vec2::new(w.max(480.0), h.max(320.0))),
            None => (None, Vec2::new(1280.0, 800.0)),
        });
        let mut b = egui::ViewportBuilder::default()
            .with_title("PortalFrame · Display 2")
            .with_inner_size(size)
            .with_min_inner_size([480.0, 320.0])
            .with_icon(icon())
            .with_transparent(cfg!(target_os = "macos")); // HDR pictures, see hdrview
        if let Some(p) = pos {
            b = b.with_position(p);
        }
        ctx.show_viewport_immediate(second_viewport(), b, |ui, _class| {
            let ctx = ui.ctx().clone();
            let _hdr = crate::hdrview::FrameGuard(ctx.clone());
            let (close, outer, inner, full) = ctx.input(|i| {
                let v = i.viewport();
                (v.close_requested(), v.outer_rect, v.inner_rect, v.fullscreen)
            });
            if close {
                self.prefs.second_window = false;
            }
            if let (Some(o), Some(inn), Some(false)) = (outer, inner, full) {
                self.prefs.second_rect = Some([o.min.x, o.min.y, inn.width(), inn.height()]);
            }
            self.follow_os_fullscreen(Win::Second, full);
            self.shortcuts(&ctx, Win::Second);

            if self.second_full {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(Margin::same(0)))
                    .show(ui, |ui| {
                        match self.prefs.second_tab {
                            Some(t) => self.show_view(ui, t, self.prefs.second_n, Win::Second),
                            None => self.module_columns(ui, Place::Second),
                        }
                        self.fullscreen_overlay(ui, Win::Second);
                    });
                return;
            }

            egui::Panel::top("second_top")
                .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 7)))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        paint_logo(ui.painter(), r.center(), 9.0);
                        ui.label(RichText::new("Display 2").strong());
                        ui.separator();
                        for (t, label) in [
                            (Some(Tab::Live), format!("{} Live view", icons::CAMERA)),
                            (Some(Tab::LastShots), format!("{} Last shots", icons::STACK)),
                            (Some(Tab::Gallery), format!("{} Gallery", icons::IMAGE)),
                            (None, "Controls only".to_string()),
                        ] {
                            ui.selectable_value(&mut self.prefs.second_tab, t, label);
                        }
                        if self.prefs.second_tab == Some(Tab::LastShots) {
                            ui.separator();
                            Self::n_selector(ui, &mut self.prefs.second_n);
                        }
                        if self.prefs.second_tab == Some(Tab::Live) && self.connected() {
                            ui.separator();
                            let txt = RichText::new(format!(
                                "{} LIVE",
                                if self.live { icons::RECORD } else { icons::CIRCLE }
                            ))
                            .strong()
                            .color(if self.live { BAD } else { TEXT });
                            if ui.add(egui::Button::new(txt).selected(self.live)).clicked() {
                                self.toggle_live();
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(format!("{} Fullscreen (F)", icons::ARROW_SQUARE_OUT)).clicked() {
                                self.set_fullscreen(&ctx, Win::Second, true);
                            }
                            if ui.button("Layout…").clicked() {
                                self.show_layout = true;
                            }
                        });
                    });
                });

            match self.prefs.second_tab {
                Some(t) => {
                    if self.modules_in(Place::Second).next().is_some() {
                        self.side_panel(ui, Place::Second);
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(8)))
                        .show(ui, |ui| self.show_view(ui, t, self.prefs.second_n, Win::Second));
                }
                None => {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(10)))
                        .show(ui, |ui| self.module_columns(ui, Place::Second));
                }
            }
        });
    }

    /// Modules laid out in as many columns as fit (Display 2 "controls only").
    pub(super) fn module_columns(&mut self, ui: &mut egui::Ui, place: Place) {
        let mods: Vec<Module> = self.modules_in(place).collect();
        if mods.is_empty() {
            let r = ui.available_rect_before_wrap();
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                format!("No modules here yet: use a card's {} menu or Layout… to move some.", icons::CARET_DOWN),
                FontId::proportional(14.0),
                DIM,
            );
            return;
        }
        let ncols = ((ui.available_width() / 360.0).floor() as usize).clamp(1, 4).min(mods.len());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.columns(ncols, |cols| {
                for (i, m) in mods.iter().enumerate() {
                    let col = &mut cols[i % ncols];
                    col.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    self.module(col, *m);
                }
            });
        });
    }

    /// The right-hand panel. Returns its width (used by the layout regression test).
    pub(super) fn side_panel(&mut self, ui: &mut egui::Ui, place: Place) -> f32 {
        let id = if place == Place::Second { "side_second" } else { "side" };
        egui::Panel::right(id)
            .resizable(true)
            .default_size(350.0)
            .size_range(300.0..=520.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::same(10)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    // Content must never be wider than the panel, or the panel grows to fit it
                    // and can't be dragged narrower again: wrap text instead of extending.
                    ui.set_max_width(ui.available_width());
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    let mods: Vec<Module> = self.modules_in(place).collect();
                    for m in mods {
                        self.module(ui, m);
                    }
                });
            })
            .response
            .rect
            .width()
    }
}

pub(super) fn second_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("portalframe-display-2")
}
