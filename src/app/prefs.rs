//! User preferences, saved between sessions.

use super::*;

// ---------------------------------------------------------------------------
// Preferences (persisted)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShootMode {
    Single,
    Timer,
    Interval,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShotKind {
    Normal,
    Bulb,
    Hdr,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistMode {
    Rgb,
    Luma,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub out_dir: PathBuf,
    /// File-name template (see naming.rs)
    pub file_template: String,
    pub use_subfolder: bool,
    pub folder_template: String,
    /// Shot counter for {seq}
    pub seq: u32,
    /// Session counter for {session}
    pub session: u32,
    pub peak: bool,
    pub peak_level: u8,
    pub peak_color: usize,
    pub target: SaveTarget,
    pub wifi: bool,
    pub wifi_ip: String,
    pub grid: bool,
    pub clip: bool,
    pub hi: u8,
    pub lo: u8,
    /// Clipping-overlay colours: blown highlights, crushed shadows
    pub clip_hot: [u8; 3],
    pub clip_cold: [u8; 3],
    pub hist: HistMode,
    pub mode: ShootMode,
    pub shot: ShotKind,
    pub bulb_secs: f64,
    pub hdr_shots: u32,
    pub hdr_step: f64,
    /// Longest exposure allowed in a bracket (seconds); None = camera maximum
    pub hdr_cap: Option<f64>,
    pub hdr_gap: f64,
    pub hdr_merge: bool,
    pub hdr_merge_full: bool,
    pub delay_secs: f64,
    pub count: u32,
    pub interval_secs: f64,
    pub release_macos: bool,
    pub show_all: bool,
    pub camera_lcd: bool,
    pub keep_awake: bool,
    /// Live-view rotation set by hand, degrees clockwise (0, 90, 180, 270)
    pub rotate: u16,
    /// Rotate live view to follow the camera (orientation sensor, else the last shot)
    pub rotate_auto: bool,
    /// The camera's orientation sensor turned out to count the other way round
    /// (learned by comparing it with the EXIF orientation of a shot)
    pub rotate_flip: bool,
    /// Small electronic-level overlay in the top-right corner of live view
    pub level: bool,
    /// Module order and placement
    pub layout: Vec<(Module, Place)>,
    pub main_tab: Tab,
    pub main_n: usize,
    pub second_window: bool,
    /// None = controls only
    pub second_tab: Option<Tab>,
    pub second_n: usize,
    /// Display-2 window: x, y, width, height
    pub second_rect: Option<[f32; 4]>,
}

impl Default for Prefs {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Prefs {
            out_dir: home.join("Pictures").join("PortalFrame"),
            file_template: "PF_{yyyy}{mm}{dd}-{HH}{MM}{SS}_{seq}".into(),
            use_subfolder: true,
            folder_template: "{date}_S{session:2}".into(),
            seq: 0,
            session: 0,
            peak: false,
            peak_level: 50,
            peak_color: 0,
            target: SaveTarget::Computer,
            wifi: false,
            wifi_ip: "192.168.1.2".into(),
            grid: false,
            clip: true,
            hi: 250,
            lo: 4,
            clip_hot: crate::imaging::CLIP_HOT,
            clip_cold: crate::imaging::CLIP_COLD,
            hist: HistMode::Rgb,
            mode: ShootMode::Single,
            shot: ShotKind::Normal,
            bulb_secs: 30.0,
            hdr_shots: 3,
            hdr_step: 2.0,
            hdr_cap: None,
            hdr_gap: 0.5,
            hdr_merge: true,
            hdr_merge_full: true,
            delay_secs: 5.0,
            count: 10,
            interval_secs: 10.0,
            release_macos: true,
            show_all: false,
            camera_lcd: false,
            keep_awake: true,
            rotate: 0,
            rotate_auto: false,
            rotate_flip: false,
            level: false,
            layout: Module::ALL.iter().map(|m| (*m, Place::Main)).collect(),
            main_tab: Tab::Live,
            main_n: 4,
            second_window: false,
            second_tab: Some(Tab::LastShots),
            second_n: 4,
            second_rect: None,
        }
    }
}
