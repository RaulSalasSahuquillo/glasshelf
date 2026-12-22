//! GlassDock: a universal liquid-glass dock for Linux (Wayland & X11) with macOS-style
//! magnification (GLES 3). Single process, one surface per monitor, 0 % CPU when idle.
// `as_chunks` is too recent to require from users building with an older stable toolchain.
#![allow(clippy::chunks_exact_to_as_chunks)]
mod accent;
mod capture;
mod config;
mod core;
mod desktop;
mod dock;
mod effects;
mod gfx;
mod gnome_bridge;
mod i18n;
mod model;
mod preview;
mod raster;
mod settings;
mod settings_x11;
mod sysinfo;
mod usage;
mod wayland_dock;
mod wm;
mod x11_dock;
mod x11_egl;
mod x11_wm;

use anyhow::Result;

const HELP: &str = "\
GlassDock - a universal liquid-glass dock for Linux (Wayland & X11)

USAGE:
    glassdock                       run the dock
    glassdock settings              open the settings window
    glassdock set-lang en|es|auto   persist the UI language in settings.json
    glassdock --help | --version

The dock is configured in the settings window (settings.json: position, auto-hide, zoom...) and
through environment variables:
    GLASSDOCK_BACKEND   display backend: auto (default), wayland, or x11
    GLASSDOCK_OUTPUTS   comma-separated monitor names to show the dock on (default: all)
    GLASSDOCK_PINNED    path of the pinned-apps JSON (default: ~/.config/glassdock/pinned.json)
    GLASSDOCK_LANG      language override: en or es (overrides settings.json and system locale)
    GLASSDOCK_SETTINGS  path of settings.json (default: ~/.config/glassdock/settings.json)
    GLASSDOCK_USAGE     path of the app usage history (default: ~/.local/state/glassdock/usage.json)
    GLASSDOCK_NAMESPACE layer-shell / WM class namespace (default: glassdock)
    GLASSDOCK_SOCKET    control socket path (default: $XDG_RUNTIME_DIR/glassdock.sock)
    GLASSDOCK_DEBUG     log input and capture events to stderr

Run it through `glassdock-launch` to keep it alive, and control it with `glassdockctl`.
";

fn main() -> Result<()> {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("glassdock {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "settings" => return settings::run(),
            "set-lang" => return set_lang(std::env::args().nth(2).as_deref()),
            other => {
                eprintln!("glassdock: unknown argument '{other}' (try --help)");
                std::process::exit(2);
            }
        }
    }

    // Keep a discrete NVIDIA GPU asleep on hybrid-GPU laptops; leave single-GPU systems untouched.
    model::force_mesa_egl();

    match desktop::select_dock_backend() {
        desktop::DisplayBackend::Wayland => {
            if desktop::forced_backend().is_none() {
                match wayland_dock::run() {
                    Ok(()) => return Ok(()),
                    Err(e) if std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) => {
                        eprintln!("glassdock: Wayland backend unavailable ({e}), falling back to X11");
                        return x11_dock::run();
                    }
                    Err(e) => return Err(e),
                }
            }
            wayland_dock::run()
        }
        desktop::DisplayBackend::X11 => x11_dock::run(),
    }
}

fn parse_lang_arg(raw: &str) -> Option<Option<String>> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "en" | "english" => Some(Some("en".to_string())),
        "es" | "español" | "espanol" | "spanish" => Some(Some("es".to_string())),
        "auto" => Some(None),
        _ => None,
    }
}

fn set_lang(arg: Option<&str>) -> Result<()> {
    let Some(chosen) = arg.and_then(parse_lang_arg) else {
        eprintln!("usage: glassdock set-lang <en|es|auto>");
        std::process::exit(2);
    };
    let mut settings = config::Settings::load();
    settings.language = chosen;
    settings.save()?;
    let _ = config::ctl("reload");
    Ok(())
}
