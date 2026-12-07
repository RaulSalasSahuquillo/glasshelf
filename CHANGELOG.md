# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project
adheres to [Semantic Versioning](https://semver.org/).

## [0.9.0] - 2026-12-07

### Added
- **Universal Linux desktop & display server support (Wayland + X11)**:
  - **Automatic backend selection** (`GLASSDOCK_BACKEND=auto|wayland|x11`): uses native
    `wlr-layer-shell` on Wayland compositors that advertise it (Hyprland, KDE Plasma Wayland,
    Sway, River, Labwc, Wayfire, Niri, COSMIC) and automatically runs on the X11 / XWayland
    backend everywhere else (GNOME Wayland/X11, KDE Plasma X11, Cinnamon, MATE, XFCE, Budgie,
    LXQt, i3, bspwm, Openbox, AwesomeWM).
  - **Pure-Rust X11 dock & settings window** (`x11rb` + runtime `libX11.so.6` via `libloading` for
    EGL — zero C `-dev` build dependencies): 32-bit ARGB transparency, RandR multi-monitor
    placement and hotplug, XSHAPE click-through input region, `_NET_WM_STRUT_PARTIAL` work-area
    reservation, EWMH window list/focus/minimize/close, XComposite live window hover thumbnails,
    and `_XROOTPMAP_ID` / root backdrop capture.
  - **KDE Plasma Wayland & X11 integration**: `org_kde_plasma_window_management` and
    `org_kde_kwin_blur_manager` (Wayland) plus `_KDE_NET_WM_BLUR_BEHIND_REGION` (X11).
  - **wlroots / Wayland window management**: `zwlr_foreign_toplevel_manager_v1` (with read-only
    `ext_foreign_toplevel_list_v1` fallback).
  - **Optional GNOME Shell Wayland Window Bridge extension**
    (`share/gnome-shell/extensions/glassdock-bridge@glassdock.local`, GNOME 45–49, installable
    with `./scripts/install.sh --gnome-extension`) for full native Wayland window tracking and
    focus/minimize/close on GNOME Wayland.
  - **Standalone frosted Liquid Glass shader mode**: when neither `wlr-screencopy` nor compositor
    blur is available, GlassDock renders a rich frosted translucent glass capsule with full
    specular rim lighting, hover spotlight, drop shadow, and accent outline.
  - **Universal app picker** for `+`: automatically uses `rofi`, `fuzzel`, `wofi`, `zenity`,
    `kdialog`, or `dmenu` depending on what is installed.
  - **Multi-DE icon theme and accent colour detection**: reads icon themes and accent colours
    across Hyprland, XDG Desktop Portal, KDE (`kdeglobals`), GNOME (`gsettings` / GTK CSS),
    Cinnamon, MATE, and XFCE (`xsettings.xml`).
  - **XDG Autostart support** (`./scripts/install.sh --autostart` writes
    `~/.config/autostart/glassdock.desktop` on standard desktops and `exec-once` on Hyprland).

### Changed
- **Hybrid-GPU EGL safety**: Mesa iGPU forcing now activates only when both an Intel/AMD GPU and
  an NVIDIA GPU are present in `/sys/class/drm`, with automatic fallback if EGL initialization
  fails on single-GPU NVIDIA X11 setups.
- Expanded first-run `SEED_CATEGORIES` with GNOME, KDE, Cinnamon, MATE, and XFCE default apps.
- `glassdock-launch` now starts on either `WAYLAND_DISPLAY` or `DISPLAY`.

## [0.8.0] - 2026-12-05

### Added
- Window hover previews: hovering an open app in the dock shows live rounded thumbnails of its
  windows via `hyprland-toplevel-export-v1` (across any workspace), with click-to-focus and a
  per-window `×` close button. Toggled in the settings window (`"window_preview"` in `settings.json`)
  and accessible via `glassdockctl preview`.
- Compositor blur toggles for the dock and the 3D overview (`"blur_dock"`, `"blur_overview"`),
  written atomically to `~/.config/hypr/dock-effects.conf`.
- Outline accent colour option (`"outline_system"`): tints the glass rim along Hyprland's active
  window border gradient (`general:col.active_border`), with `glassdockctl color` live refresh.
- Automatic `.desktop` and icon-theme hot detection without restarting the dock.
- Hide automatically (`"auto_hide"`) and Live glass (`"live_glass"`) toggles, plus zoom up to 5x.
- Precompiled release packaging (`scripts/package-release.sh`) with multi-size `hicolor` PNG + SVG
  app icons so "GlassDock Settings" registers as a desktop app immediately after `./install.sh`.
- Dock position: bottom (default), top, left or right, chosen in the settings window
  (`"position"` in `settings.json`) and applied live. Side docks lay the icons out vertically;
  magnification, labels, menus, drag and the glass all follow the edge.
- Drag a pinned icon to reorder the dock: the other icons glide aside and the new order is saved.
- Recommended apps: closed, unpinned apps you used recently or often appear after a divider
  (ranked by frecency, stored in `~/.local/state/glassdock/usage.json`, seeded once from GNOME
  Shell's app history when present). Right-click one to keep it or remove it from the suggestions.
- `glassdock settings`: a liquid-glass settings window (also installed as "GlassDock Settings" in
  launchers) with magnification, zoom level and the recommended-apps options, stored in
  `~/.config/glassdock/settings.json`. The dock reloads it live (`glassdockctl reload`).
- `GLASSDOCK_SETTINGS`, `GLASSDOCK_USAGE`, `GLASSDOCK_NAMESPACE` and `GLASSDOCK_SOCKET`.
- Right-click the `+` button, or any icon, for "Dock settings...".

### Changed
- A left click on an icon acts when the button is released, so a press can become a drag.

### Fixed
- Removed a thin concentric line drawn inside the glass bevel.
- The `+` button is now centred on the row of icons instead of sitting on the bottom line.
- Apps with `DBusActivatable=true` (for example Files/Nautilus) opened no window on the first
  click: they are now started through their `Exec` line, like a launcher menu does.

## [0.1.0] - 2026-11-07

First public version.

### Added
- Floating capsule dock for Hyprland, rendered with OpenGL ES 3 on a `wlr-layer-shell` surface.
- "Liquid Glass" shader: lensed bevel that refracts a snapshot of the backdrop, chromatic
  dispersion, specular rim lights, frost, adaptive tint for bright backdrops and an analytic shadow.
- macOS-style parabolic magnification, name pill, launch bounce and running-app indicators.
- Auto-hide with a hot zone at the bottom edge, a 0.45 s hide delay and zero CPU while idle.
- Right-click context menu drawn by the dock: new window, desktop actions, minimize, close,
  move left/right, pin/unpin. `+` button to pin more apps (rofi picker).
- One surface per monitor in a single process, hot-plug aware, fractional-scale aware
  (`wp-fractional-scale` + `wp-viewporter`).
- Backdrop capture through `wlr-screencopy`; the Intel/Mesa GPU is forced for EGL so a discrete
  NVIDIA GPU can stay asleep.
- Pinned apps stored in `~/.config/glassdock/pinned.json`, with a generic first-run seed.
- English and Spanish UI strings (picked from the locale).
- `glassdock-launch` (supervisor), `glassdockctl` (control socket) and an installer/uninstaller.
