//! Desktop environment detection, display backend selection (Wayland vs X11),
//! universal app picker (`rofi` / `wofi` / `fuzzel` / `zenity` / `kdialog` / `dmenu`),
//! and cross-desktop system accent colour detection.
use crate::accent::{self, Gradient};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use wayland_client::{protocol::wl_registry, Connection, Dispatch, QueueHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopEnv {
    Hyprland,
    Kde,
    Gnome,
    Cinnamon,
    Mate,
    Xfce,
    Sway,
    Wlroots,
    Other,
}

impl DesktopEnv {
    pub fn as_str(self) -> &'static str {
        match self {
            DesktopEnv::Hyprland => "hyprland",
            DesktopEnv::Kde => "kde",
            DesktopEnv::Gnome => "gnome",
            DesktopEnv::Cinnamon => "cinnamon",
            DesktopEnv::Mate => "mate",
            DesktopEnv::Xfce => "xfce",
            DesktopEnv::Sway => "sway",
            DesktopEnv::Wlroots => "wlroots",
            DesktopEnv::Other => "other",
        }
    }
}

pub fn parse_desktop_env(
    xdg_current_desktop: Option<&str>,
    desktop_session: Option<&str>,
    has_hypr: bool,
    has_sway: bool,
) -> DesktopEnv {
    if has_hypr {
        return DesktopEnv::Hyprland;
    }
    if has_sway {
        return DesktopEnv::Sway;
    }
    let mut combined = String::new();
    if let Some(v) = xdg_current_desktop {
        combined.push_str(v);
        combined.push(':');
    }
    if let Some(v) = desktop_session {
        combined.push_str(v);
    }
    let lower = combined.to_ascii_lowercase();
    if lower.contains("hyprland") {
        DesktopEnv::Hyprland
    } else if lower.contains("kde") || lower.contains("plasma") {
        DesktopEnv::Kde
    } else if lower.contains("cinnamon") {
        DesktopEnv::Cinnamon
    } else if lower.contains("mate") {
        DesktopEnv::Mate
    } else if lower.contains("xfce") {
        DesktopEnv::Xfce
    } else if lower.contains("gnome") || lower.contains("ubuntu") || lower.contains("budgie") {
        DesktopEnv::Gnome
    } else if lower.contains("sway") {
        DesktopEnv::Sway
    } else if lower.contains("wlroots")
        || lower.contains("river")
        || lower.contains("labwc")
        || lower.contains("wayfire")
        || lower.contains("niri")
        || lower.contains("cosmic")
    {
        DesktopEnv::Wlroots
    } else {
        DesktopEnv::Other
    }
}

pub fn detect_desktop_env() -> DesktopEnv {
    let has_hypr = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty());
    let has_sway = std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty());
    let xdg = std::env::var("XDG_CURRENT_DESKTOP").ok();
    let sess = std::env::var("DESKTOP_SESSION").ok();
    parse_desktop_env(xdg.as_deref(), sess.as_deref(), has_hypr, has_sway)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayBackend {
    Wayland,
    X11,
}

impl DisplayBackend {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            DisplayBackend::Wayland => "wayland",
            DisplayBackend::X11 => "x11",
        }
    }
}

#[derive(Default)]
struct LayerShellProbe {
    has_layer_shell: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for LayerShellProbe {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { interface, .. } = event {
            if interface == "zwlr_layer_shell_v1" {
                state.has_layer_shell = true;
            }
        }
    }
}

fn wayland_has_layer_shell() -> bool {
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let mut queue = conn.new_event_queue::<LayerShellProbe>();
    let qh = queue.handle();
    let display = conn.display();
    let _registry = display.get_registry(&qh, ());
    let mut probe = LayerShellProbe::default();
    if queue.roundtrip(&mut probe).is_err() {
        return false;
    }
    probe.has_layer_shell
}

pub fn forced_backend() -> Option<DisplayBackend> {
    let v = std::env::var("GLASSDOCK_BACKEND").ok()?;
    match v.trim().to_ascii_lowercase().as_str() {
        "wayland" | "wl" => Some(DisplayBackend::Wayland),
        "x11" | "xorg" | "x" => Some(DisplayBackend::X11),
        _ => None,
    }
}

/// Picks the display backend for the dock itself (`wlr-layer-shell` on Wayland when supported,
/// otherwise X11 / XWayland when `DISPLAY` is available).
pub fn select_dock_backend() -> DisplayBackend {
    if let Some(forced) = forced_backend() {
        return forced;
    }
    let has_wl = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if has_wl {
        if wayland_has_layer_shell() {
            return DisplayBackend::Wayland;
        }
        if has_x11 {
            return DisplayBackend::X11;
        }
        return DisplayBackend::Wayland;
    }
    if has_x11 {
        DisplayBackend::X11
    } else {
        DisplayBackend::Wayland
    }
}

/// Picks the display backend for the settings window (`xdg-shell` works on all Wayland
/// compositors, including GNOME Wayland).
pub fn select_settings_backend() -> DisplayBackend {
    if let Some(forced) = forced_backend() {
        return forced;
    }
    let has_wl = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if has_wl {
        DisplayBackend::Wayland
    } else if has_x11 {
        DisplayBackend::X11
    } else {
        DisplayBackend::Wayland
    }
}

// ---------------------------------------------------------------------------------------------
// Universal app picker
// ---------------------------------------------------------------------------------------------

pub fn parse_picker_index(stdout: &str, len: usize) -> Option<usize> {
    let idx = stdout.trim().parse::<usize>().ok()?;
    (idx < len).then_some(idx)
}

pub fn parse_picker_name(stdout: &str, apps: &[(String, String, String)]) -> Option<String> {
    let chosen = stdout.lines().next()?.trim();
    if chosen.is_empty() {
        return None;
    }
    apps.iter()
        .find(|(_, name, _)| name == chosen)
        .or_else(|| apps.iter().find(|(_, name, _)| name.eq_ignore_ascii_case(chosen)))
        .map(|(id, _, _)| id.clone())
}

fn run_picker_stdin(prog: &str, args: &[&str], input: &[u8]) -> Option<Result<String, ()>> {
    let mut child = match Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Err(())),
    };
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(input);
    }
    match child.wait_with_output() {
        Ok(out) if out.status.success() => Some(Ok(String::from_utf8_lossy(&out.stdout).into_owned())),
        Ok(_) => Some(Err(())),
        Err(_) => Some(Err(())),
    }
}

/// Shows an application picker using whichever graphical selector is installed (`rofi`, `wofi`,
/// `fuzzel`, `zenity`, `kdialog`, `dmenu`) and returns the chosen `.desktop` id.
pub fn pick_app(apps: &[(String, String, String)], prompt: &str) -> Option<String> {
    if apps.is_empty() {
        return None;
    }
    // 1. rofi (supports icons + numeric index)
    let mut rofi_in = Vec::new();
    for (i, (_, name, icon)) in apps.iter().enumerate() {
        rofi_in.extend_from_slice(name.as_bytes());
        if !icon.is_empty() {
            rofi_in.push(0);
            rofi_in.extend_from_slice(b"icon\x1f");
            rofi_in.extend_from_slice(icon.as_bytes());
        }
        if i + 1 < apps.len() {
            rofi_in.push(b'\n');
        }
    }
    if let Some(res) = run_picker_stdin(
        "rofi",
        &["-dmenu", "-i", "-format", "i", "-show-icons", "-p", prompt],
        &rofi_in,
    ) {
        return res
            .ok()
            .and_then(|s| parse_picker_index(&s, apps.len()))
            .map(|i| apps[i].0.clone());
    }

    let names_in: Vec<u8> = apps
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();

    // 2. fuzzel (supports numeric index via --index)
    if let Some(res) = run_picker_stdin("fuzzel", &["--dmenu", "-p", prompt, "--index"], &names_in) {
        return res
            .ok()
            .and_then(|s| parse_picker_index(&s, apps.len()))
            .map(|i| apps[i].0.clone());
    }

    // 3. wofi
    if let Some(res) = run_picker_stdin("wofi", &["--dmenu", "-i", "-p", prompt], &names_in) {
        return res.ok().and_then(|s| parse_picker_name(&s, apps));
    }

    // 4. zenity (GNOME, Cinnamon, MATE, XFCE, Ubuntu, Mint, Fedora)
    if let Some(res) = run_picker_stdin(
        "zenity",
        &[
            "--list",
            &format!("--title={prompt}"),
            "--column=App",
            "--hide-header",
            "--width=420",
            "--height=520",
        ],
        &names_in,
    ) {
        return res.ok().and_then(|s| parse_picker_name(&s, apps));
    }

    // 5. kdialog (KDE Plasma)
    let mut kd_args: Vec<String> = vec!["--title".into(), prompt.into(), "--menu".into(), prompt.into()];
    for (i, (_, name, _)) in apps.iter().enumerate() {
        kd_args.push(i.to_string());
        kd_args.push(name.clone());
    }
    match Command::new("kdialog")
        .args(&kd_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout);
            return parse_picker_index(&s, apps.len()).map(|i| apps[i].0.clone());
        }
        Ok(_) => return None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }

    // 6. dmenu
    if let Some(res) = run_picker_stdin("dmenu", &["-i", "-p", prompt], &names_in) {
        return res.ok().and_then(|s| parse_picker_name(&s, apps));
    }

    None
}

// ---------------------------------------------------------------------------------------------
// Cross-desktop system accent colour detection
// ---------------------------------------------------------------------------------------------

pub fn run_cmd_timeout(prog: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.take(4096).read_to_string(&mut out).ok()?;
    Some(out)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// Parses XDG Desktop Portal `org.freedesktop.appearance accent-color` gdbus output,
/// e.g. `(<(0.207843, 0.517647, 0.894118)>,)` or `(<<((0.2, 0.5, 0.9))>>,)` or `(0.2, 0.5, 0.9)`.
pub fn parse_portal_accent(text: &str) -> Option<Gradient> {
    // Strip wrapping parens/chevrons/quotes and split by comma.
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_digit() || c == '.' || c == ',' || c == '-' || c == 'e' || c == 'E' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let vals: Vec<f32> = cleaned
        .split(',')
        .filter_map(|part| part.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0)
        .collect();
    if vals.len() < 3 {
        return None;
    }
    let c = [vals[0], vals[1], vals[2]];
    Some(Gradient { a: c, b: c })
}

fn parse_rgb_triplet(v: &str) -> Option<[f32; 3]> {
    let parts: Vec<f32> = v
        .split(',')
        .filter_map(|p| p.trim().parse::<u8>().ok())
        .map(|b| b as f32 / 255.0)
        .collect();
    if parts.len() >= 3 {
        Some([parts[0], parts[1], parts[2]])
    } else {
        None
    }
}

/// Parses `~/.config/kdeglobals` for `[General] AccentColor=R,G,B` or `[Colors:Selection] BackgroundNormal=R,G,B`.
pub fn parse_kdeglobals_accent(text: &str) -> Option<Gradient> {
    let mut section = String::new();
    let mut general_accent = None;
    let mut selection_bg = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            section = s.trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if section == "General" && k == "AccentColor" {
                general_accent = parse_rgb_triplet(v);
            } else if section == "Colors:Selection" && k == "BackgroundNormal" {
                selection_bg = parse_rgb_triplet(v);
            }
        }
    }
    let c = general_accent.or(selection_bg)?;
    Some(Gradient { a: c, b: c })
}

/// Maps GNOME 47+ `org.gnome.desktop.interface accent-color` enum names to RGB.
pub fn parse_gnome_accent_name(text: &str) -> Option<Gradient> {
    let name = text.trim().trim_matches('\'').trim_matches('"').to_ascii_lowercase();
    let c = match name.as_str() {
        "blue" => [0.208, 0.518, 0.894],
        "teal" => [0.129, 0.565, 0.643],
        "green" => [0.227, 0.580, 0.290],
        "yellow" => [0.784, 0.533, 0.000],
        "orange" => [0.902, 0.380, 0.000],
        "red" => [0.902, 0.176, 0.259],
        "pink" => [0.835, 0.380, 0.600],
        "purple" => [0.569, 0.255, 0.675],
        "slate" => [0.435, 0.514, 0.588],
        _ => return None,
    };
    Some(Gradient { a: c, b: c })
}

fn parse_hex_color(s: &str) -> Option<[f32; 3]> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    ])
}

/// Parses `@define-color accent_bg_color #rrggbb;` or `@define-color theme_selected_bg_color #rrggbb;`
/// from GTK 3/4 `gtk.css`.
pub fn parse_gtk_css_accent(text: &str) -> Option<Gradient> {
    for target in ["accent_bg_color", "theme_selected_bg_color", "accent_color"] {
        for raw in text.lines() {
            let line = raw.trim();
            if !line.starts_with("@define-color") {
                continue;
            }
            let rest = line.trim_start_matches("@define-color").trim();
            if let Some(after) = rest.strip_prefix(target) {
                if after.starts_with(char::is_whitespace) {
                    let val = after.trim().trim_end_matches(';').trim();
                    if let Some(c) = parse_hex_color(val) {
                        return Some(Gradient { a: c, b: c });
                    }
                }
            }
        }
    }
    None
}

/// Detects the desktop accent colour across Hyprland, XDG Desktop Portal, KDE, GNOME and GTK.
pub fn detect_accent(hypr_text: Option<&str>) -> Option<Gradient> {
    if let Some(t) = hypr_text {
        if let Some(g) = accent::parse_gradient(t) {
            return Some(g);
        }
    }
    if let Some(out) = run_cmd_timeout(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Settings.Read",
            "org.freedesktop.appearance",
            "accent-color",
        ],
        Duration::from_millis(300),
    ) {
        if let Some(g) = parse_portal_accent(&out) {
            return Some(g);
        }
    }
    if let Some(home) = home_dir() {
        let kde = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("kdeglobals");
        if let Ok(txt) = fs::read_to_string(kde) {
            if let Some(g) = parse_kdeglobals_accent(&txt) {
                return Some(g);
            }
        }
    }
    if let Some(out) = run_cmd_timeout(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "accent-color"],
        Duration::from_millis(250),
    ) {
        if let Some(g) = parse_gnome_accent_name(&out) {
            return Some(g);
        }
    }
    if let Some(home) = home_dir() {
        for rel in [".config/gtk-4.0/gtk.css", ".config/gtk-3.0/gtk.css"] {
            if let Ok(txt) = fs::read_to_string(home.join(rel)) {
                if let Some(g) = parse_gtk_css_accent(&txt) {
                    return Some(g);
                }
            }
        }
    }
    None
}

fn program_in_path(prog: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &std::path::Path| {
        fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    if prog.contains('/') {
        return is_exec(std::path::Path::new(prog));
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|d| is_exec(&d.join(prog)))
}

fn try_spawn_launcher(cmd: &[&str]) -> bool {
    let Some(prog) = cmd.first() else {
        return false;
    };
    if !program_in_path(prog) {
        return false;
    }
    let owned: Vec<String> = cmd.iter().map(|s| (*s).to_string()).collect();
    crate::model::spawn_detached(&owned).is_ok()
}

/// Opens the user's application menu / launcher according to `GLASSDOCK_APP_MENU_CMD`, the active
/// desktop environment, or the first installed standalone launcher. Returns `false` if none was
/// available so the caller can fall back to `pick_app`.
pub fn open_app_menu(de: DesktopEnv) -> bool {
    if let Ok(raw) = std::env::var("GLASSDOCK_APP_MENU_CMD") {
        let args = crate::model::split_exec(raw.trim());
        if !args.is_empty() && crate::model::spawn_detached(&args).is_ok() {
            return true;
        }
    }

    match de {
        DesktopEnv::Kde => {
            if try_spawn_launcher(&[
                "gdbus",
                "call",
                "--session",
                "--dest",
                "org.kde.plasmashell",
                "--object-path",
                "/PlasmaShell",
                "--method",
                "org.kde.PlasmaShell.activateLauncherMenu",
            ]) {
                return true;
            }
        }
        DesktopEnv::Xfce => {
            for cmd in [
                &["xfce4-popup-whiskermenu"][..],
                &["xfce4-popup-applicationsmenu"][..],
                &["xfce4-appfinder"][..],
            ] {
                if try_spawn_launcher(cmd) {
                    return true;
                }
            }
        }
        DesktopEnv::Cinnamon => {
            if try_spawn_launcher(&[
                "gdbus",
                "call",
                "--session",
                "--dest",
                "org.Cinnamon",
                "--object-path",
                "/org/Cinnamon",
                "--method",
                "org.Cinnamon.ShowOverview",
            ]) {
                return true;
            }
        }
        DesktopEnv::Gnome
            if try_spawn_launcher(&[
                "gdbus",
                "call",
                "--session",
                "--dest",
                "org.gnome.Shell",
                "--object-path",
                "/org/gnome/Shell",
                "--method",
                "org.freedesktop.DBus.Properties.Set",
                "org.gnome.Shell",
                "OverviewActive",
                "<true>",
            ]) =>
        {
            return true;
        }
        _ => {}
    }

    for cmd in [
        &["rofi", "-show", "drun", "-show-icons"][..],
        &["wofi", "--show", "drun"][..],
        &["fuzzel"][..],
        &["walker"][..],
        &["nwg-drawer"][..],
        &["xfce4-appfinder"][..],
        &["ulauncher-toggle"][..],
    ] {
        if try_spawn_launcher(cmd) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_env_detection_handles_major_environments() {
        assert_eq!(
            parse_desktop_env(Some("GNOME"), None, true, false),
            DesktopEnv::Hyprland
        );
        assert_eq!(parse_desktop_env(Some("sway"), None, false, true), DesktopEnv::Sway);
        assert_eq!(parse_desktop_env(Some("KDE"), None, false, false), DesktopEnv::Kde);
        assert_eq!(
            parse_desktop_env(Some("ubuntu:GNOME"), None, false, false),
            DesktopEnv::Gnome
        );
        assert_eq!(
            parse_desktop_env(Some("X-Cinnamon"), None, false, false),
            DesktopEnv::Cinnamon
        );
        assert_eq!(parse_desktop_env(Some("MATE"), None, false, false), DesktopEnv::Mate);
        assert_eq!(parse_desktop_env(Some("XFCE"), None, false, false), DesktopEnv::Xfce);
        assert_eq!(parse_desktop_env(Some("niri"), None, false, false), DesktopEnv::Wlroots);
        assert_eq!(parse_desktop_env(None, Some("plasma"), false, false), DesktopEnv::Kde);
        assert_eq!(parse_desktop_env(None, None, false, false), DesktopEnv::Other);
    }

    #[test]
    fn picker_parsers_match_index_and_name() {
        let apps = vec![
            ("firefox.desktop".into(), "Firefox".into(), "firefox".into()),
            ("kitty.desktop".into(), "kitty".into(), "kitty".into()),
        ];
        assert_eq!(parse_picker_index("1\n", apps.len()), Some(1));
        assert_eq!(parse_picker_index("2\n", apps.len()), None);
        assert_eq!(parse_picker_index("abc", apps.len()), None);
        assert_eq!(
            parse_picker_name("Firefox\n", &apps).as_deref(),
            Some("firefox.desktop")
        );
        assert_eq!(parse_picker_name("KITTY", &apps).as_deref(), Some("kitty.desktop"));
        assert_eq!(parse_picker_name("", &apps), None);
    }

    #[test]
    fn portal_kde_gnome_and_gtk_accent_parsers_work() {
        let g = parse_portal_accent("(<(0.207843, 0.517647, 0.894118)>,)").unwrap();
        assert!((g.a[0] - 0.207843).abs() < 1e-4);
        assert!((g.a[2] - 0.894118).abs() < 1e-4);
        assert!(parse_portal_accent("()").is_none());

        let k = parse_kdeglobals_accent(
            "[General]\nAccentColor=61,174,233\n[Colors:Selection]\nBackgroundNormal=10,20,30\n",
        )
        .unwrap();
        assert!((k.a[0] - 61.0 / 255.0).abs() < 1e-4);
        let k2 = parse_kdeglobals_accent("[Colors:Selection]\nBackgroundNormal=255,128,0\n").unwrap();
        assert_eq!(k2.a[0], 1.0);
        assert!(parse_kdeglobals_accent("[Icons]\nTheme=breeze\n").is_none());

        assert!(parse_gnome_accent_name("'purple'\n").is_some());
        assert!(parse_gnome_accent_name("'unknown'").is_none());

        let css = "@define-color accent_bg_color #3584e4;\n";
        let gcss = parse_gtk_css_accent(css).unwrap();
        assert!((gcss.a[0] - 0x35 as f32 / 255.0).abs() < 1e-4);
        assert!(parse_gtk_css_accent("@define-color foo #112233;").is_none());
    }
}
