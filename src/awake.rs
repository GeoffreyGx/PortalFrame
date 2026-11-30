//! Keep the computer (and its display) awake while tethered, so long interval or
//! bulb sequences aren't interrupted by sleep.

#[derive(Default)]
pub struct KeepAwake {
    on: bool,
    #[cfg(unix)]
    child: Option<std::process::Child>,
}

impl KeepAwake {
    pub fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if on { self.start() } else { self.stop() }
    }

    #[cfg(target_os = "macos")]
    fn start(&mut self) {
        // -d display, -i idle system sleep; -w: exit automatically if we crash
        self.child = std::process::Command::new("caffeinate")
            .args(["-d", "-i", "-w", &std::process::id().to_string()])
            .spawn()
            .ok();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn start(&mut self) {
        // systemd-inhibit holds the lock for as long as the child runs
        self.child = std::process::Command::new("systemd-inhibit")
            .args([
                "--what=idle:sleep",
                "--who=PortalFrame",
                "--why=Tethered shooting",
                "--mode=block",
                "sleep",
                "infinity",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok();
    }

    #[cfg(unix)]
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    #[cfg(windows)]
    fn start(&mut self) {
        // ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED (stays until reset)
        unsafe { SetThreadExecutionState(0x8000_0000 | 0x1 | 0x2) };
    }

    #[cfg(windows)]
    fn stop(&mut self) {
        unsafe { SetThreadExecutionState(0x8000_0000) };
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::KeepAwake;

    #[test]
    fn caffeinate_starts_and_stops() {
        let mut k = KeepAwake::default();
        k.set(true);
        let pid = k.child.as_ref().expect("caffeinate should start").id();
        assert!(std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().unwrap().success());
        k.set(false);
        assert!(k.child.is_none());
        let alive = std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().unwrap().success();
        assert!(!alive, "caffeinate still running after stop");
    }
}
