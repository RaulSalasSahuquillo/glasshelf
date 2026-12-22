//! User settings (`settings.json`), shared by the dock and the settings window.
//!
//! The settings window writes the file and tells the running dock to reload it through the
//! control socket. The dock also notices a changed file by itself (it polls the modification
//! time), so a hand edit works too.
use serde::Serialize;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const ZOOM_MIN: f32 = 1.25;
pub const ZOOM_MAX: f32 = 5.0;
pub const ZOOM_DEFAULT: f32 = 1.78;
pub const BG_OPACITY_MIN: f32 = 0.0;
pub const BG_OPACITY_MAX: f32 = 1.0;
pub const BG_OPACITY_DEFAULT: f32 = 0.55;
pub const RECOMMENDED_MIN: u32 = 1;
pub const RECOMMENDED_MAX: u32 = 5;
pub const RECOMMENDED_DEFAULT: u32 = 3;

/// Visual layout style of the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DockStyle {
    #[default]
    Dock,
    Taskbar,
}

impl DockStyle {
    pub const ALL: [DockStyle; 2] = [DockStyle::Dock, DockStyle::Taskbar];

    /// The value stored in `settings.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            DockStyle::Dock => "dock",
            DockStyle::Taskbar => "taskbar",
        }
    }

    /// Parses the stored value (case-insensitive); anything else is `None`.
    pub fn parse(s: &str) -> Option<DockStyle> {
        DockStyle::ALL
            .into_iter()
            .find(|st| st.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// The screen edge the dock sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Position {
    pub const ALL: [Position; 4] = [Position::Bottom, Position::Top, Position::Left, Position::Right];

    /// The value stored in `settings.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            Position::Bottom => "bottom",
            Position::Top => "top",
            Position::Left => "left",
            Position::Right => "right",
        }
    }

    /// Parses the stored value (case-insensitive); anything else is `None`.
    pub fn parse(s: &str) -> Option<Position> {
        Position::ALL
            .into_iter()
            .find(|p| p.as_str().eq_ignore_ascii_case(s.trim()))
    }

    /// The dock runs along the screen's vertical axis (left or right edge).
    pub fn is_vertical(self) -> bool {
        matches!(self, Position::Left | Position::Right)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Settings {
    /// Screen edge the dock sits on: `bottom` (default), `top`, `left` or `right`.
    pub position: Position,
    /// Visual style: `dock` (floating rounded capsule) or `taskbar` (compact edge-to-edge bar).
    pub dock_style: DockStyle,
    /// Show the glass outline/border when `dock_style` is `taskbar`.
    pub taskbar_outline: bool,
    /// Show the soft cursor-following light/glow on the glass when hovering over the dock.
    pub hover_glow: bool,
    /// Background glass opacity (`BG_OPACITY_MIN..=BG_OPACITY_MAX`).
    pub bg_opacity: f32,
    /// Show an application menu launcher button inside the bar.
    pub show_app_menu: bool,
    /// Show the current time and date in the bar.
    pub show_clock: bool,
    /// Show battery percentage and charging status in the bar.
    pub show_battery: bool,
    /// Show Wi-Fi signal strength or wired network status in the bar.
    pub show_wifi: bool,
    /// The dock hides and slides in when the pointer touches its screen edge. When off, it stays
    /// visible and reserves its space on the screen (windows are not placed under it).
    pub auto_hide: bool,
    /// The glass shows the backdrop live (Hyprland blurs it every frame) instead of refracting a
    /// snapshot taken when the dock appears. Needs the `glassdock` blur layer rule in Hyprland.
    pub live_glass: bool,
    /// Icons grow under the pointer.
    pub magnification: bool,
    /// Peak icon scale of the magnification (`ZOOM_MIN..=ZOOM_MAX`).
    pub zoom: f32,
    /// Show live window thumbnails when hovering over an open app in the dock.
    pub window_preview: bool,
    /// The outline (edge ring) of the glass takes the desktop accent colour: Hyprland's active
    /// window border (`general:col.active_border`), so it follows themes and wallpaper sync.
    pub outline_system: bool,
    /// Show recently and frequently used apps that are closed and not pinned.
    pub recommended: bool,
    /// How many recommended apps at most (`RECOMMENDED_MIN..=RECOMMENDED_MAX`).
    pub recommended_count: u32,
    /// Hyprland's own blur (with its shadow) behind the dock. Applied through the rule file
    /// `~/.config/hypr/dock-effects.conf`, see `effects.rs`.
    pub blur_dock: bool,
    /// Hyprland's blur behind the 3D overview (`overview3d` layer). Same mechanism.
    pub blur_overview: bool,
    /// Optional explicit UI language (`"en"` or `"es"`). `None` follows the system locale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// Normalizes a configured language tag to `"en"` or `"es"`, returning `None` for `"auto"` or
/// unrecognized values.
pub fn normalize_language(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s == "en" || s.starts_with("en_") || s.starts_with("en-") {
        Some("en".to_string())
    } else if s == "es" || s.starts_with("es_") || s.starts_with("es-") {
        Some("es".to_string())
    } else {
        None
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            position: Position::Bottom,
            dock_style: DockStyle::Dock,
            taskbar_outline: true,
            hover_glow: true,
            bg_opacity: BG_OPACITY_DEFAULT,
            show_app_menu: false,
            show_clock: false,
            show_battery: false,
            show_wifi: false,
            auto_hide: true,
            live_glass: true,
            magnification: true,
            zoom: ZOOM_DEFAULT,
            window_preview: true,
            outline_system: false,
            recommended: true,
            recommended_count: RECOMMENDED_DEFAULT,
            blur_dock: false,
            blur_overview: false,
            language: None,
        }
    }
}

impl Settings {
    /// `$GLASSDOCK_SETTINGS`, otherwise `$XDG_CONFIG_HOME/glassdock/settings.json`.
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("GLASSDOCK_SETTINGS").filter(|p| !p.is_empty()) {
            return PathBuf::from(p);
        }
        config_dir().join("settings.json")
    }

    /// Returns true when at least one system status widget (clock, battery, Wi-Fi) is enabled.
    pub fn any_status_widget(&self) -> bool {
        self.show_clock || self.show_battery || self.show_wifi
    }

    /// Forces every value into its valid range (NaN and infinities fall back to the default).
    pub fn clamp(&mut self) {
        if !self.bg_opacity.is_finite() {
            self.bg_opacity = BG_OPACITY_DEFAULT;
        }
        self.bg_opacity = self.bg_opacity.clamp(BG_OPACITY_MIN, BG_OPACITY_MAX);
        if !self.zoom.is_finite() {
            self.zoom = ZOOM_DEFAULT;
        }
        self.zoom = self.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        self.recommended_count = self.recommended_count.clamp(RECOMMENDED_MIN, RECOMMENDED_MAX);
        self.language = self.language.as_deref().and_then(normalize_language);
    }

    /// Loads the settings; a missing or corrupt file gives the defaults. Never fails.
    pub fn load() -> Settings {
        Settings::load_from(&Settings::path())
    }

    /// Reads each key on its own: a value of the wrong type (or a missing key) only affects
    /// that setting, which keeps its default.
    pub fn load_from(path: &Path) -> Settings {
        let mut s = Settings::default();
        let value = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if let Some(o) = value.as_ref().and_then(|v| v.as_object()) {
            if let Some(p) = o.get("position").and_then(|v| v.as_str()).and_then(Position::parse) {
                s.position = p;
            }
            if let Some(st) = o.get("dock_style").and_then(|v| v.as_str()).and_then(DockStyle::parse) {
                s.dock_style = st;
            }
            if let Some(b) = o.get("taskbar_outline").and_then(|v| v.as_bool()) {
                s.taskbar_outline = b;
            }
            if let Some(b) = o.get("hover_glow").and_then(|v| v.as_bool()) {
                s.hover_glow = b;
            }
            if let Some(op) = o.get("bg_opacity").and_then(|v| v.as_f64()) {
                s.bg_opacity = op as f32;
            }
            if let Some(b) = o.get("show_app_menu").and_then(|v| v.as_bool()) {
                s.show_app_menu = b;
            }
            if let Some(b) = o.get("show_clock").and_then(|v| v.as_bool()) {
                s.show_clock = b;
            }
            if let Some(b) = o.get("show_battery").and_then(|v| v.as_bool()) {
                s.show_battery = b;
            }
            if let Some(b) = o.get("show_wifi").and_then(|v| v.as_bool()) {
                s.show_wifi = b;
            }
            if let Some(b) = o.get("auto_hide").and_then(|v| v.as_bool()) {
                s.auto_hide = b;
            }
            if let Some(b) = o.get("live_glass").and_then(|v| v.as_bool()) {
                s.live_glass = b;
            }
            if let Some(b) = o.get("magnification").and_then(|v| v.as_bool()) {
                s.magnification = b;
            }
            if let Some(z) = o.get("zoom").and_then(|v| v.as_f64()) {
                s.zoom = z as f32;
            }
            if let Some(b) = o.get("window_preview").and_then(|v| v.as_bool()) {
                s.window_preview = b;
            }
            if let Some(b) = o.get("outline_system").and_then(|v| v.as_bool()) {
                s.outline_system = b;
            }
            if let Some(b) = o.get("recommended").and_then(|v| v.as_bool()) {
                s.recommended = b;
            }
            if let Some(n) = o.get("recommended_count").and_then(|v| v.as_u64()) {
                s.recommended_count = n.min(u32::MAX as u64) as u32;
            }
            if let Some(b) = o.get("blur_dock").and_then(|v| v.as_bool()) {
                s.blur_dock = b;
            }
            if let Some(b) = o.get("blur_overview").and_then(|v| v.as_bool()) {
                s.blur_overview = b;
            }
            if let Some(l) = o.get("language").and_then(|v| v.as_str()) {
                s.language = normalize_language(l);
            }
        }
        s.clamp();
        s
    }

    /// Writes the file atomically (temporary file + rename).
    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Settings::path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let mut s = self.clone();
        s.clamp();
        // Write through a symlink (dotfile managers) instead of replacing it with a plain file.
        let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let path = resolved.as_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(&s).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json + "\n")?;
        std::fs::rename(&tmp, path)
    }

    /// Modification time of the file, to detect external changes cheaply.
    pub fn stamp() -> Option<SystemTime> {
        std::fs::metadata(Settings::path()).and_then(|m| m.modified()).ok()
    }
}

/// `$XDG_CONFIG_HOME/glassdock` (default `~/.config/glassdock`).
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join(".config"));
    base.join("glassdock")
}

/// `$XDG_STATE_HOME/glassdock` (default `~/.local/state/glassdock`): data the dock writes itself.
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join(".local/state"));
    base.join("glassdock")
}

/// Control socket of the running dock: `$GLASSDOCK_SOCKET`, otherwise
/// `$XDG_RUNTIME_DIR/glassdock.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("GLASSDOCK_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let rt = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    rt.join("glassdock.sock")
}

/// Sends one command line (e.g. `"reload"`) to the running dock. Best effort: returns the reply,
/// or `None` if no dock is listening.
pub fn ctl(command: &str) -> Option<String> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    let mut s = UnixStream::connect(socket_path()).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(800))).ok()?;
    s.write_all(command.as_bytes()).ok()?;
    s.shutdown(std::net::Shutdown::Write).ok()?;
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir()
            .join("glassdock-tests")
            .join(format!("config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn defaults_when_missing_or_corrupt() {
        let d = tmp("defaults");
        assert_eq!(Settings::load_from(&d.join("none.json")), Settings::default());
        std::fs::write(d.join("bad.json"), "{ nope").unwrap();
        assert_eq!(Settings::load_from(&d.join("bad.json")), Settings::default());
    }

    #[test]
    fn a_wrong_type_only_affects_its_own_key() {
        let d = tmp("types");
        std::fs::write(
            d.join("s.json"),
            r#"{ "zoom": "big", "recommended": false, "recommended_count": 4, "magnification": 1 }"#,
        )
        .unwrap();
        let s = Settings::load_from(&d.join("s.json"));
        assert_eq!(s.zoom, ZOOM_DEFAULT, "wrong type: default");
        assert!(s.magnification, "wrong type: default");
        assert!(!s.recommended, "valid keys still apply");
        assert_eq!(s.recommended_count, 4);
        std::fs::write(d.join("arr.json"), "[1,2]").unwrap();
        assert_eq!(Settings::load_from(&d.join("arr.json")), Settings::default());
    }

    #[test]
    fn saving_through_a_symlink_keeps_the_link() {
        let d = tmp("symlink");
        let real = d.join("real.json");
        std::fs::write(&real, "{}").unwrap();
        let link = d.join("settings.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        Settings {
            zoom: 1.5,
            ..Settings::default()
        }
        .save_to(&link)
        .unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(Settings::load_from(&real).zoom, 1.5);
    }

    #[test]
    fn outline_option_defaults_off_and_reads_the_key() {
        let d = tmp("outline");
        assert!(!Settings::default().outline_system);
        std::fs::write(d.join("a.json"), r#"{ "zoom": 2.0 }"#).unwrap();
        assert!(
            !Settings::load_from(&d.join("a.json")).outline_system,
            "absent key: off"
        );
        std::fs::write(d.join("b.json"), r#"{ "outline_system": true }"#).unwrap();
        assert!(Settings::load_from(&d.join("b.json")).outline_system);
        std::fs::write(d.join("c.json"), r#"{ "outline_system": "yes" }"#).unwrap();
        assert!(
            !Settings::load_from(&d.join("c.json")).outline_system,
            "wrong type: default"
        );
    }

    #[test]
    fn position_defaults_to_bottom_and_reads_the_key() {
        let d = tmp("position");
        assert_eq!(Settings::default().position, Position::Bottom);
        std::fs::write(d.join("a.json"), r#"{ "zoom": 2.0 }"#).unwrap();
        assert_eq!(
            Settings::load_from(&d.join("a.json")).position,
            Position::Bottom,
            "absent key"
        );
        for (txt, want) in [
            ("top", Position::Top),
            ("left", Position::Left),
            ("Right", Position::Right),
        ] {
            std::fs::write(d.join("b.json"), format!(r#"{{ "position": "{txt}" }}"#)).unwrap();
            assert_eq!(Settings::load_from(&d.join("b.json")).position, want);
        }
        std::fs::write(d.join("c.json"), r#"{ "position": "middle" }"#).unwrap();
        assert_eq!(
            Settings::load_from(&d.join("c.json")).position,
            Position::Bottom,
            "unknown value"
        );
        std::fs::write(d.join("d.json"), r#"{ "position": 3 }"#).unwrap();
        assert_eq!(
            Settings::load_from(&d.join("d.json")).position,
            Position::Bottom,
            "wrong type"
        );
        let p = d.join("e.json");
        Settings {
            position: Position::Left,
            ..Settings::default()
        }
        .save_to(&p)
        .unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("\"position\": \"left\""));
    }

    #[test]
    fn compositor_blur_options_default_off_and_read_their_keys() {
        let d = tmp("blur");
        assert!(!Settings::default().blur_dock && !Settings::default().blur_overview);
        std::fs::write(d.join("a.json"), r#"{ "blur_dock": true, "blur_overview": "yes" }"#).unwrap();
        let s = Settings::load_from(&d.join("a.json"));
        assert!(s.blur_dock, "valid key");
        assert!(!s.blur_overview, "wrong type: default");
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let d = tmp("partial");
        std::fs::write(d.join("s.json"), r#"{ "recommended": false }"#).unwrap();
        let s = Settings::load_from(&d.join("s.json"));
        assert!(!s.recommended);
        assert!(s.magnification);
        assert!(s.auto_hide, "auto-hide stays on when the file does not mention it");
        assert_eq!(s.recommended_count, RECOMMENDED_DEFAULT);
    }

    #[test]
    fn values_are_clamped() {
        let d = tmp("clamp");
        std::fs::write(d.join("s.json"), r#"{ "zoom": 9.0, "recommended_count": 99 }"#).unwrap();
        let s = Settings::load_from(&d.join("s.json"));
        assert_eq!(s.zoom, ZOOM_MAX);
        assert_eq!(s.recommended_count, RECOMMENDED_MAX);
        let mut s = Settings {
            zoom: f32::NAN,
            recommended_count: 0,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(s.zoom, ZOOM_DEFAULT);
        assert_eq!(s.recommended_count, RECOMMENDED_MIN);
    }

    #[test]
    fn save_and_load_roundtrip_is_atomic() {
        let d = tmp("roundtrip");
        let p = d.join("sub").join("s.json");
        let s = Settings {
            position: Position::Right,
            dock_style: DockStyle::Taskbar,
            taskbar_outline: false,
            hover_glow: false,
            bg_opacity: 0.72,
            show_app_menu: true,
            show_clock: true,
            show_battery: true,
            show_wifi: true,
            auto_hide: false,
            live_glass: false,
            magnification: false,
            zoom: 1.5,
            window_preview: false,
            outline_system: true,
            recommended: false,
            recommended_count: 2,
            blur_dock: true,
            blur_overview: true,
            language: Some("es".into()),
        };
        s.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p), s);
        assert!(!p.with_extension("json.tmp").exists());
    }

    #[test]
    fn dock_style_opacity_and_widgets_parse_and_clamp() {
        let d = tmp("widgets");
        let def = Settings::default();
        assert_eq!(def.dock_style, DockStyle::Dock);
        assert!(def.taskbar_outline);
        assert!(def.hover_glow);
        assert_eq!(def.bg_opacity, BG_OPACITY_DEFAULT);
        assert!(!def.show_app_menu);
        assert!(!def.any_status_widget());

        std::fs::write(
            d.join("a.json"),
            r#"{ "dock_style": "Taskbar", "taskbar_outline": false, "hover_glow": false, "bg_opacity": 1.8, "show_app_menu": true, "show_clock": true, "show_battery": "yes", "show_wifi": true }"#,
        )
        .unwrap();
        let s = Settings::load_from(&d.join("a.json"));
        assert_eq!(s.dock_style, DockStyle::Taskbar);
        assert!(!s.taskbar_outline);
        assert!(!s.hover_glow);
        assert_eq!(s.bg_opacity, BG_OPACITY_MAX);
        assert!(s.show_app_menu);
        assert!(s.show_clock);
        assert!(!s.show_battery, "wrong type keeps default");
        assert!(s.show_wifi);
        assert!(s.any_status_widget());

        std::fs::write(
            d.join("b.json"),
            r#"{ "dock_style": "invalid", "taskbar_outline": "no", "hover_glow": "no", "bg_opacity": -0.5 }"#,
        )
        .unwrap();
        let s2 = Settings::load_from(&d.join("b.json"));
        assert_eq!(s2.dock_style, DockStyle::Dock);
        assert!(s2.taskbar_outline, "wrong type keeps default");
        assert!(s2.hover_glow, "wrong type keeps default");
        assert_eq!(s2.bg_opacity, BG_OPACITY_MIN);

        let mut s3 = Settings {
            bg_opacity: f32::NAN,
            ..Settings::default()
        };
        s3.clamp();
        assert_eq!(s3.bg_opacity, BG_OPACITY_DEFAULT);

        let p = d.join("c.json");
        Settings {
            dock_style: DockStyle::Taskbar,
            ..Settings::default()
        }
        .save_to(&p)
        .unwrap();
        assert!(std::fs::read_to_string(&p)
            .unwrap()
            .contains("\"dock_style\": \"taskbar\""));
    }

    #[test]
    fn language_defaults_to_none_and_reads_valid_keys() {
        let d = tmp("language");
        assert_eq!(Settings::default().language, None);
        std::fs::write(d.join("a.json"), r#"{ "zoom": 2.0 }"#).unwrap();
        assert_eq!(Settings::load_from(&d.join("a.json")).language, None);
        for (raw, want) in [
            ("en", Some("en")),
            ("EN_US", Some("en")),
            ("es", Some("es")),
            ("es_ES.UTF-8", Some("es")),
            ("auto", None),
            ("fr", None),
        ] {
            std::fs::write(d.join("b.json"), format!(r#"{{ "language": "{raw}" }}"#)).unwrap();
            assert_eq!(Settings::load_from(&d.join("b.json")).language.as_deref(), want);
        }
        std::fs::write(d.join("c.json"), r#"{ "language": 42 }"#).unwrap();
        assert_eq!(Settings::load_from(&d.join("c.json")).language, None);
        let p = d.join("omitted.json");
        Settings::default().save_to(&p).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("\"language\""));
    }

    #[test]
    fn window_preview_defaults_on_and_reads_the_key() {
        let d = tmp("preview");
        assert!(Settings::default().window_preview);
        std::fs::write(d.join("a.json"), r#"{ "zoom": 2.0 }"#).unwrap();
        assert!(Settings::load_from(&d.join("a.json")).window_preview, "absent key: on");
        std::fs::write(d.join("b.json"), r#"{ "window_preview": false }"#).unwrap();
        assert!(!Settings::load_from(&d.join("b.json")).window_preview);
        std::fs::write(d.join("c.json"), r#"{ "window_preview": "no" }"#).unwrap();
        assert!(
            Settings::load_from(&d.join("c.json")).window_preview,
            "wrong type: default"
        );
    }
}
