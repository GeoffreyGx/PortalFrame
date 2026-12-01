//! Shooting: timer/interval sequences, single capture, bulb, HDR brackets, saving.

use super::*;
use std::path::Path;

impl Worker {
    // ---- sequences -------------------------------------------------------------------

    /// Returns true while a bulb exposure is running (caller skips live view/polling).
    pub(super) fn tick_sequence(&mut self) -> bool {
        let now = Instant::now();
        let Some(s) = self.s.seq.as_ref() else { return false };

        if let Some((_, end)) = s.bulb_end {
            if now >= end {
                self.bulb_release();
                self.collect_after_bulb();
                self.after_shot();
                return false;
            }
            std::thread::sleep((end - now).min(Duration::from_millis(50)));
            return true;
        }

        if now < s.next_at {
            if !self.s.live {
                std::thread::sleep((s.next_at - now).min(Duration::from_millis(20))); // don't spin
            }
            return false;
        }

        let shot = s.spec.shot.clone();
        self.report_seq(true);
        match shot {
            Shot::Bulb(d) => {
                if !self.bulb_press() {
                    self.end_sequence(None);
                    return false;
                }
                let start = Instant::now();
                if let Some(s) = self.s.seq.as_mut() {
                    s.bulb_end = Some((start, start + d));
                }
                self.report_seq(true);
                return true;
            }
            Shot::Normal => {
                self.single_shot();
                self.after_shot();
            }
            Shot::Bracket(b) => {
                if self.bracket_shot(&b) {
                    self.after_shot();
                } else if self.s.seq.is_some() {
                    self.end_sequence(None);
                }
            }
        }
        false
    }

    fn after_shot(&mut self) {
        let Some(s) = self.s.seq.as_mut() else { return };
        s.taken += 1;
        s.bulb_end = None;
        if s.spec.count != 0 && s.taken >= s.spec.count {
            let n = s.taken;
            self.end_sequence((n > 1).then(|| format!("Sequence finished: {n} shots")).as_deref());
            return;
        }
        // Schedule from the previous slot (no drift); skip slots that were missed.
        let now = Instant::now();
        let iv = s.spec.interval.max(Duration::from_millis(100));
        s.next_at += iv;
        while s.next_at < now {
            s.next_at += iv;
        }
        self.report_seq(false);
    }

    /// The single way a sequence ends: stop/finish/failure/disconnect. Releases a
    /// running bulb and puts back the shutter speed bulb mode replaced.
    pub(super) fn end_sequence(&mut self, note: Option<&str>) {
        let bulb_open = self.s.seq.as_ref().is_some_and(|s| s.bulb_end.is_some());
        self.s.seq = None;
        if bulb_open {
            self.bulb_release();
        }
        if let Some((key, value)) = self.s.restore_shutter.take() {
            self.set(key, Value::Text(value));
            self.cfg_dirty = true;
        }
        self.send(Msg::Seq(None));
        if let Some(n) = note {
            self.log(Level::Info, n);
        }
    }

    pub(super) fn report_seq(&self, busy: bool) {
        if let Some(s) = &self.s.seq {
            self.send(Msg::Seq(Some(SeqProgress {
                taken: s.taken,
                count: s.spec.count,
                next_at: (!busy).then_some(s.next_at),
                bulb: s.bulb_end,
                bracket: None,
            })));
        }
    }

    /// Drain commands during a blocking operation. Returns true on Stop/Quit; other
    /// commands are kept for the main loop.
    fn stop_requested(&mut self) -> bool {
        let mut stop = false;
        while let Ok(c) = self.rx.try_recv() {
            match c {
                Cmd::Stop => stop = true,
                Cmd::Quit => {
                    stop = true;
                    self.deferred.push(Cmd::Quit);
                }
                other => self.deferred.push(other),
            }
        }
        stop
    }

    /// Sleep in small slices so Stop stays responsive. Returns true if stopped.
    fn wait_or_stop(&mut self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stop_requested() {
                return true;
            }
            std::thread::sleep((end - Instant::now()).min(Duration::from_millis(50)));
        }
        self.stop_requested()
    }

    // ---- capture -----------------------------------------------------------------------

    fn expected_files(&self) -> usize {
        // RAW+JPEG formats contain a "+" on every brand ("RAW + Large Fine JPEG", "NEF+Fine")
        if self.value_of(&["imageformat", "imagequality"]).contains('+') { 2 } else { 1 }
    }

    fn single_shot(&mut self) {
        if let Some(files) = self.capture_files() {
            let stem = self.next_stem();
            self.handle_files(files, &stem);
        }
    }

    /// Trigger one exposure and collect every file it produces (RAW + JPEG).
    fn capture_files(&mut self) -> Option<Vec<CamPath>> {
        if self.s.af.take().is_some() {
            self.release_af(); // the lens keeps its focus
        }
        self.s.focus_hold = None;
        let expected = self.expected_files();
        let mut attempt = 0;
        let first = loop {
            let cam = self.cam.as_ref()?;
            match cam.capture() {
                Ok(p) => break p,
                Err(e) if e.is_busy() && attempt < 5 => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(e) => {
                    self.log(
                        Level::Error,
                        format!(
                            "Capture failed: {e}. (Autofocus could not lock? Try MF, or check the card / battery.)"
                        ),
                    );
                    self.fail("capture", &e);
                    return None;
                }
            }
        };
        // The capture's own file, plus files announced as events (RAW+JPEG's second
        // file). Earlier stray files stay queued for poll_events.
        let mut files = vec![first];
        let deadline = Instant::now() + Duration::from_secs(8);
        while files.len() < expected && Instant::now() < deadline {
            match self.next_event(500) {
                Ok(Event::FileAdded(p)) => {
                    self.s.pending_files.retain(|q| *q != p);
                    if !files.contains(&p) {
                        files.push(p);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Some(files)
    }

    /// File name for the next shot, from the user's template.
    pub(super) fn next_stem(&mut self) -> String {
        self.shot_no += 1;
        self.send(Msg::Counter(self.shot_no));
        let ctx = crate::naming::Ctx {
            now: chrono::Local::now(),
            seq: self.shot_no,
            frame: self.s.seq.as_ref().map(|s| s.taken + 1).unwrap_or(1),
            session: self.save.session,
            camera: self.cam.as_ref().map(|c| c.model.clone()).unwrap_or_default(),
            mode: self.s.mode.clone(),
            iso: self.value_of(&["iso", "isospeed"]),
            shutter: self.value_of(&["shutterspeed", "shutterspeed2", "exptime"]),
            aperture: self.value_of(&["aperture", "f-number"]),
        };
        crate::naming::file_stem(&self.save.file_template, &ctx)
    }

    // ---- bulb ---------------------------------------------------------------------------

    fn bulb_press(&mut self) -> bool {
        // Switch the shutter speed to Bulb if the camera offers it, remembering the old value.
        if let Some(key) = ["shutterspeed", "shutterspeed2"].into_iter().find(|k| self.has(k)) {
            let n = self.node(key).cloned().unwrap();
            match n.choices.iter().find(|c| c.eq_ignore_ascii_case("bulb")) {
                Some(b) if !n.value.as_text().eq_ignore_ascii_case("bulb") => {
                    if self.set(key, Value::Text(b.clone())) {
                        if self.s.restore_shutter.is_none() {
                            self.s.restore_shutter = Some((key, n.value.as_text()));
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
                Some(_) => {}
                None if !n.choices.is_empty() => {
                    self.log(
                        Level::Warn,
                        "Bulb is not offered by the camera right now — on Canon set the mode dial to M (or B).",
                    );
                }
                None => {}
            }
        }
        let ok = if self.has("eosremoterelease") {
            self.set("eosremoterelease", Value::Text("Press Full".into()))
        } else if self.has("bulb") {
            self.set("bulb", Value::Int(1))
        } else {
            self.log(Level::Error, "This camera does not expose a remote bulb control through libgphoto2.");
            false
        };
        if ok {
            self.log(Level::Info, "Bulb exposure started");
        }
        ok
    }

    fn bulb_release(&mut self) {
        if self.has("eosremoterelease") {
            self.set("eosremoterelease", Value::Text("Release Full".into()));
        } else if self.has("bulb") {
            self.set("bulb", Value::Int(0));
        }
    }

    fn collect_after_bulb(&mut self) {
        let expected = self.expected_files();
        // Long-exposure noise reduction can take as long as the exposure itself.
        let extra = match self.s.seq.as_ref().map(|s| &s.spec.shot) {
            Some(Shot::Bulb(d)) => *d,
            _ => Duration::ZERO,
        };
        let deadline = Instant::now() + Duration::from_secs(20) + extra;
        let mut files: Vec<CamPath> = Vec::new();
        let mut got_last = None::<Instant>;
        while Instant::now() < deadline {
            if self.stop_requested() {
                self.end_sequence(Some("Sequence stopped"));
                break;
            }
            match self.next_event(250) {
                Ok(Event::FileAdded(p)) => {
                    self.s.pending_files.retain(|q| *q != p);
                    if !files.contains(&p) {
                        files.push(p);
                        got_last = Some(Instant::now());
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
            if files.len() >= expected || got_last.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
                break;
            }
        }
        if files.is_empty() {
            self.log(Level::Warn, "Bulb finished but the camera sent no file yet (still processing? It will be downloaded when it arrives).");
        } else {
            let stem = self.next_stem();
            self.handle_files(files, &stem);
        }
    }

    // ---- HDR bracketing -------------------------------------------------------------------

    /// Shoot one HDR bracket. Returns false if it could not start or was stopped.
    fn bracket_shot(&mut self, b: &BracketSpec) -> bool {
        use crate::bracket::{self as br, ExpMode};

        // Manual: vary the shutter speed (aperture & ISO fixed — best for HDR).
        // P / Tv / Av: vary exposure compensation and let the camera adjust.
        let mode = br::classify_mode(&self.s.mode);
        let shutter_key = ["shutterspeed", "shutterspeed2"].into_iter().find(|k| self.has(k));
        let ec_key = self.has("exposurecompensation").then_some("exposurecompensation");
        let (key, plan) = match (mode, shutter_key, ec_key) {
            (ExpMode::Bulb, ..) => {
                self.log(Level::Error, "HDR doesn't work in Bulb mode: set the dial to M and pick a shutter speed.");
                return false;
            }
            (ExpMode::Auto, ..) => {
                self.log(
                    Level::Error,
                    "HDR needs P, Tv, Av or M: in auto/scene modes the camera ignores exposure changes.",
                );
                return false;
            }
            (ExpMode::Manual, Some(k), _) | (ExpMode::Unknown, Some(k), None) => {
                let n = self.node(k).cloned().unwrap();
                (k, br::plan_shutter(&n.choices, &n.value.as_text(), b.shots, b.step, b.cap))
            }
            (_, _, Some(k)) => {
                let n = self.node(k).cloned().unwrap();
                (k, br::plan_ec(&n.choices, &n.value.as_text(), b.shots, b.step))
            }
            _ => {
                self.log(Level::Error, "This camera exposes neither shutter speed nor exposure compensation.");
                return false;
            }
        };
        let plan = match plan {
            Ok(p) => p,
            Err(e) => {
                self.log(Level::Error, format!("HDR: {e}"));
                return false;
            }
        };
        if plan.dropped > 0 {
            self.log(
                Level::Warn,
                format!(
                    "HDR: only {} distinct exposures possible ({} hit the exposure cap or the camera's range).",
                    plan.frames.len(),
                    plan.dropped
                ),
            );
        }
        let original = self.value_of(&[key]);
        let stem = self.next_stem();
        let n = plan.frames.len() as u32;
        self.log(
            Level::Info,
            format!("HDR bracket: {}", plan.frames.iter().map(|f| f.value.as_str()).collect::<Vec<_>>().join(" · ")),
        );

        let mut jpegs: Vec<Vec<u8>> = Vec::new();
        let mut complete = true;
        for (i, f) in plan.frames.iter().enumerate() {
            if let Some(s) = &self.s.seq {
                self.send(Msg::Seq(Some(SeqProgress {
                    taken: s.taken,
                    count: s.spec.count,
                    next_at: None,
                    bulb: None,
                    bracket: Some((i as u32 + 1, n)),
                })));
            }
            // Let the new value settle before firing
            if !self.set(key, Value::Text(f.value.clone())) || self.wait_or_stop(Duration::from_millis(120)) {
                complete = false;
                break;
            }
            let Some(files) = self.capture_files() else {
                complete = false;
                break;
            };
            if let Some(j) = self.handle_files(files, &format!("{stem}_{}of{n}_{:+.1}EV", i + 1, f.ev)) {
                jpegs.push(j);
            }
            if i + 1 < plan.frames.len() && self.wait_or_stop(b.gap) {
                complete = false;
                break;
            }
        }
        // Always put the camera back where it was
        if !original.is_empty() {
            self.set(key, Value::Text(original));
        }
        self.refresh_now = true;

        if !complete {
            self.log(Level::Warn, "HDR bracket interrupted");
            return false;
        }
        if b.merge {
            if jpegs.len() < 2 {
                self.log(Level::Warn, "HDR auto-merge needs JPEGs: set Image format to RAW + JPEG (or JPEG).");
            } else {
                self.spawn_merge(jpegs, stem, b.merge_full);
            }
        }
        true
    }

    fn spawn_merge(&self, jpegs: Vec<Vec<u8>>, stem: String, full: bool) {
        let tx = self.tx.clone();
        let ui = self.ui.clone();
        let dir = self.save.dir.clone();
        let (hi, lo) = (self.shared.hi.load(Ordering::Relaxed), self.shared.lo.load(Ordering::Relaxed));
        let colors = self.shared.clip_colors();
        self.log(Level::Info, format!("Merging {} frames into HDR…", jpegs.len()));
        let _ = std::thread::Builder::new().name("hdr-merge".into()).spawn(move || {
            let send = |m: Msg| {
                let _ = tx.send(m);
                ui.request_repaint();
            };
            let t = Instant::now();
            let result =
                crate::hdr::fuse_jpegs(&jpegs, if full { None } else { Some(3000) }).and_then(|(jpg, w, h)| {
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let path = unique_path(&dir, &format!("{stem}_HDR"), "JPG");
                    std::fs::write(&path, &jpg).map_err(|e| format!("writing {}: {e}", path.display()))?;
                    Ok((jpg, path, w, h))
                });
            match result {
                Ok((jpg, path, w, h)) => {
                    send(Msg::Log(Level::Info, format!("HDR merged ({w}×{h}) in {:.1}s", t.elapsed().as_secs_f32())));
                    send(Msg::Saved(path.clone()));
                    if let Ok(rgb) = imaging::decode_jpeg(&jpg, Some(2048)) {
                        let a = imaging::analyze(&rgb, Some(colors), hi, lo);
                        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                        send(Msg::Review(Box::new(Frame { rgb, analyzed: a }), name, Some(path.clone())));
                    }
                }
                Err(e) => send(Msg::Log(Level::Error, format!("HDR merge failed: {e}"))),
            }
        });
    }

    // ---- saving ---------------------------------------------------------------------------

    /// Download, save and preview the files of one exposure. Returns the JPEG, if any.
    pub(super) fn handle_files(&mut self, files: Vec<CamPath>, base: &str) -> Option<Vec<u8>> {
        let target = self.save.target;
        let dir = self.save.dir.clone();
        if target != SaveTarget::Card
            && let Err(e) = std::fs::create_dir_all(&dir)
        {
            self.log(Level::Error, format!("Cannot create {}: {e}", dir.display()));
            return None;
        }
        let delete_after = target == SaveTarget::Computer && self.shots_in_ram();
        let mut review: Option<(Vec<u8>, String, Option<std::path::PathBuf>)> = None;
        let mut orientation: Option<u8> = None;
        for p in files {
            let ext = Path::new(&p.name)
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "BIN".into());
            let is_jpeg = ext == "JPG" || ext == "JPEG";
            if target == SaveTarget::Card {
                self.log(Level::Info, format!("Saved on card: {}/{}", p.folder, p.name));
                if !is_jpeg {
                    continue; // JPEGs are still downloaded for the preview
                }
            }
            let Some(cam) = &self.cam else { return None };
            let data = match cam.download(&p) {
                Ok(d) => d,
                Err(e) => {
                    self.log(Level::Error, format!("Download of {} failed: {e}", p.name));
                    continue;
                }
            };
            if delete_after {
                // Shots captured to the camera's RAM must be removed or it fills up
                let _ = cam.delete(&p);
            }
            let mut saved = None;
            if target != SaveTarget::Card {
                let path = unique_path(&dir, base, &ext);
                match std::fs::write(&path, &data) {
                    Ok(()) => {
                        saved = Some(path.clone());
                        self.send(Msg::Saved(path))
                    }
                    Err(e) => self.log(Level::Error, format!("Writing {} failed: {e}", path.display())),
                }
            }
            let o = if is_jpeg { imaging::jpeg_orientation(&data) } else { imaging::tiff_orientation(&data) };
            orientation = orientation.or(o);
            if is_jpeg {
                review = Some((data, p.name.clone(), saved));
            }
        }
        if let Some(o) = orientation {
            self.send(Msg::ShotOrientation(o));
        }
        let (data, name, saved) = review?;
        if let Ok(rgb) = imaging::decode_jpeg(&data, Some(2048)) {
            let a = imaging::analyze(
                &rgb,
                Some(self.shared.clip_colors()),
                self.shared.hi.load(Ordering::Relaxed),
                self.shared.lo.load(Ordering::Relaxed),
            );
            self.send(Msg::Review(Box::new(Frame { rgb, analyzed: a }), name, saved));
        }
        Some(data)
    }
}

/// `dir/base.ext`, or `dir/base-1.ext`, `-2`… if taken.
pub(super) fn unique_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let p = dir.join(format!("{base}.{ext}"));
    if !p.exists() {
        return p;
    }
    (1..).map(|i| dir.join(format!("{base}-{i}.{ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::unique_path;

    #[test]
    fn unique_paths_never_overwrite() {
        let d = std::env::temp_dir().join(format!("pf-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = unique_path(&d, "X", "JPG");
        std::fs::write(&a, b"1").unwrap();
        let b = unique_path(&d, "X", "JPG");
        assert_ne!(a, b);
        assert!(b.ends_with("X-1.JPG"));
        assert!(unique_path(&d, "X", "CR2").ends_with("X.CR2"), "RAW+JPEG pairs share the base name");
        let _ = std::fs::remove_dir_all(&d);
    }
}
