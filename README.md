<div align="center">

<img src="docs/assets/hero.svg" alt="GlassDock: a universal liquid-glass dock for Linux" width="100%">

<br>


[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/rust-stable-orange.svg)
![Wayland](https://img.shields.io/badge/wayland-layer--shell%20%7C%20xdg--shell-5e81ac.svg)
![X11](https://img.shields.io/badge/x11-EWMH%20%7C%20XComposite-4c566a.svg)

**A universal floating dock for Linux (Wayland & X11) with macOS-style magnification, auto-hide and a
"Liquid Glass" material — working across Hyprland, KDE Plasma, GNOME, Cinnamon, MATE, XFCE, Sway and more.**
One small Rust binary. No GTK, no Qt, no toolkit: it draws itself with OpenGL ES 3.

</div>

---

## Highlights

- **Liquid Glass.** A fragment shader bends a snapshot of the backdrop through a thick bevelled
  capsule, splits colours slightly (chromatic dispersion), frosts the interior, adds key and counter
  specular lights and a soft shadow. The tint adapts to bright or dark backgrounds, so the dock
  stays readable over a white page and still looks like glass over a wallpaper.
- **Magnification** like the macOS dock: a cosine bell of up to 1.78x, the capsule widens with the
  icons, a name pill follows the pointer, apps bounce while they launch.
- **Auto-hide** with a thin hot zone at the edge of the screen (bottom by default; top, left or right in the settings). While the dock is hidden the process does
  not redraw at all: **0 % CPU** when idle.
- **Multi-monitor.** One surface per output inside a single process, hot-plug aware, fractional
  scaling aware (`wp-fractional-scale` + `wp-viewporter`), sharp at 1.0x, 1.6x and everything in between.
- **Drag to reorder.** Grab a pinned icon and move it: the others glide aside to make room, and the
  new order is saved when you drop it.
- **Recommended apps**, like the macOS Dock: a short section after the divider with the apps you
  used recently or often that are closed and not pinned. One click launches them.
- **Floating dock or compact taskbar.** Switch between the classic floating rounded capsule and a
  compact edge-to-edge Windows 11-style bar (`40 px` tall) with centered icons, optional
  borderless look (`taskbar_outline: false`), adjustable background opacity (`0%`–`100%`), and an
  optional cursor glow toggle (`hover_glow`).
- **App menu button & system status widgets.** Optionally enable an application launcher button
  (native DE menus, GNOME bridge, or `rofi`/`wofi`/`fuzzel`/`walker`) plus zero-subprocess clock/date,
  battery, and Wi-Fi/network indicators with hover tooltips.
- **Settings app.** A native-feeling two-tab liquid-glass window (`glassdock settings`, also listed
  in your app launcher) with *Appearance* and *Bar & widgets* tabs in English and Spanish.
- **Real window awareness.** Running apps get an indicator, clicking focuses or launches, the
  right-click menu offers new window, desktop actions, minimize, close, reorder and pin or unpin.
- **Light on resources.** Roughly 0.2 ms of CPU per animated frame and about 80 MB resident for three
  monitors. A discrete NVIDIA GPU is never woken up: EGL is pinned to Mesa and the integrated GPU.
- **Self-contained.** Icons and text are rasterised by the dock itself. Pinned apps live in one JSON
  file. A launcher script restarts the dock if it ever crashes.

## Demo

### Magnification

<img src="docs/assets/magnification.svg" alt="Animation: icons grow along a cosine bell as the pointer sweeps over the dock" width="100%">

Icons under the pointer grow along a smooth cosine bell. The pointer is mapped back onto the resting
layout, so the bell does not jitter while the icons move under it.

### Auto-hide

<img src="docs/assets/autohide.svg" alt="Animation: the dock is hidden, slides in when the pointer touches the bottom edge and hides again" width="100%">

The dock is a transparent surface whose *input region* is cut down to the visible dock (or to a
4 px strip while hidden), so it never steals clicks from windows underneath.

### Drag to reorder, and recommended apps

<img src="docs/assets/reorder.svg" alt="Animation: a pinned icon is lifted and dragged, the others glide aside; the recommended apps section can be switched off in the settings" width="100%">

Only pinned apps can be dragged (running apps that are not pinned can be pinned from their menu). The
recommended apps are never pinned: they come and go with your usage.

### The glass

<img src="docs/assets/glass.svg" alt="Animation: five shader passes turn a screenshot into a lens" width="100%">

The same dock over four different backdrops (rendered by the real shader, no mock-ups):

<table>
  <tr>
    <td><img src="docs/images/glass-colorful.png" alt="Glass over a colourful backdrop"></td>
    <td><img src="docs/images/glass-text.png" alt="Glass over text, which is visibly bent at the rim"></td>
  </tr>
  <tr>
    <td><img src="docs/images/glass-dark.png" alt="Glass over a dark backdrop"></td>
    <td><img src="docs/images/glass-white.png" alt="Glass over a white page, with an adaptive tint and a soft shadow"></td>
  </tr>
</table>

### How a frame is made

<img src="docs/assets/architecture.svg" alt="Diagram: Wayland and X11 window events, backdrop captures and pointer input feed the shared core and GLES 3 renderer, which draws one layer-shell or X11 dock surface per screen" width="100%">

More detail in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Desktop & Distro Compatibility

GlassDock builds with **zero C `-dev` headers** (only a stable Rust toolchain is needed to compile) and picks the right display backend automatically (`GLASSDOCK_BACKEND=auto`):

| Environment | Backend | Window Tracking & Actions | Blur / Glass |
| --- | --- | --- | --- |
| **Hyprland** | Wayland (`wlr-layer-shell`) | Full (Hyprland IPC + `hyprland-toplevel-export-v1` previews) | Real compositor blur (`blur_dock`) + `wlr-screencopy` refraction |
| **KDE Plasma (Wayland)** | Wayland (`wlr-layer-shell`) | Full (`org_kde_plasma_window_management`) | Real KWin blur (`org_kde_kwin_blur_manager`) + frosted glass |
| **KDE Plasma (X11)** | X11 (32-bit ARGB) | Full (EWMH + XComposite thumbnails) | Real KWin blur (`_KDE_NET_WM_BLUR_BEHIND_REGION`) + backdrop capture |
| **Sway, River, Labwc, Wayfire, Niri, COSMIC** | Wayland (`wlr-layer-shell`) | Full (`zwlr_foreign_toplevel_manager_v1`) | `wlr-screencopy` refraction or frosted glass |
| **GNOME (X11)** | X11 (32-bit ARGB) | Full (EWMH + XComposite thumbnails) | Backdrop capture + frosted glass |
| **GNOME (Wayland)** | XWayland (auto-detected) + native Wayland settings | XWayland windows via EWMH; **all native + XWayland windows** with optional `--gnome-extension` | Frosted glass |
| **Cinnamon, MATE, XFCE, Budgie, LXQt** | X11 (32-bit ARGB) | Full (EWMH + XComposite thumbnails) | Backdrop capture + frosted glass |
| **i3, bspwm, Openbox, AwesomeWM** | X11 (32-bit ARGB) | Full (EWMH; thumbnails when a compositor such as picom is running) | Backdrop capture + frosted glass |

## Requirements

| What | Why |
| --- | --- |
| **Linux** (Wayland or X11) | Composited session recommended for transparent glass & shadows (`picom` on bare X11 WMs). |
| **Rust** (stable, 2021 edition) | Only needed when building from source (zero C `-dev` packages required). |
| **EGL + OpenGL ES 3.0** + `libwayland-egl` / `libX11` | Runtime rendering (`libegl1`, `libwayland-egl1`, `libx11-6`). |
| `rofi`, `fuzzel`, `wofi`, `zenity`, `kdialog`, or `dmenu` *(optional)* | Used by the `+` button to pick an app to pin. |
| `gio` from GLib *(optional, preinstalled on most DEs)* | Launches `.desktop` entries (falls back to direct `Exec`). |
| `socat` *(optional)* | Used by `glassdockctl`; Python 3 is the fallback. |

Runtime packages by distribution:

```bash
# Debian / Ubuntu / Linux Mint / Pop!_OS
sudo apt install libegl1 libwayland-egl1 libx11-6 zenity

# Arch Linux / EndeavourOS / CachyOS / Manjaro
sudo pacman -S libglvnd wayland libx11 zenity

# Fedora
sudo dnf install mesa-libEGL wayland-devel libX11 zenity

# openSUSE Tumbleweed / Leap
sudo zypper install libEGL1 libwayland-egl1 libX11-6 zenity
```

## Install

### Option A: Precompiled release (recommended, no Rust required)

Download `glassdock-1.0.0-linux-x86_64.tar.gz` (and `.sha256` to verify) from the
[GitHub Releases](https://github.com/RaulSalasSahuquillo/glassdock/releases/latest) page:

```bash
tar -xzf glassdock-1.0.0-linux-x86_64.tar.gz
cd glassdock-1.0.0-linux-x86_64
./install.sh --autostart
```

### Option B: Build from source

```bash
git clone https://github.com/RaulSalasSahuquillo/glassdock.git
cd glassdock
./scripts/install.sh --autostart
```

The installer starts with a language selection screen (**English** or **Español**) before installing, runs the setup in the chosen language, and installs into `~/.local` (`~/.local/bin`, `~/.local/share/applications`, icons) with GlassDock configured for that language. With `--autostart` it adds an XDG autostart entry (`~/.config/autostart/glassdock.desktop`) on GNOME, KDE Plasma, Cinnamon, MATE, XFCE, etc., or `exec-once = glassdock-launch` in `hyprland.conf` when running on Hyprland.

On **GNOME Wayland**, pass `--gnome-extension` as well if you want native Wayland windows tracked in the dock (GNOME Shell does not implement `wlr-foreign-toplevel`):

```bash
./install.sh --autostart --gnome-extension          # from release archive
# or: ./scripts/install.sh --autostart --gnome-extension   (from source)
gnome-extensions enable glassdock-bridge@glassdock.local
```

Start or restart it immediately from inside your session:

```bash
glassdock-launch --restart &
```

Other installer options: `--lang en|es` (skip the language screen), `--prefix /usr/local`, `--no-build` (source repo), `--hypr-conf <file>`. To change language after installing: `glassdock set-lang en|es|auto`. To remove everything:
`./scripts/uninstall.sh` (or `./uninstall.sh` inside the release archive; add `--purge` to also delete your settings, pinned apps and usage history).

### Try it without installing

```bash
cargo build --release
GLASSDOCK_BIN=target/release/glassdock scripts/glassdock-launch
```

## Usage

| Action | Result |
| --- | --- |
| Push the pointer against the bottom edge, where the dock sits | The dock slides in. It hides 0.45 s after the pointer leaves. |
| Left-click an icon | Focus the app's window (cycling if it has several) or launch it. |
| Drag a pinned icon | Reorder the dock. Drop it where you want it; the order is saved. |
| Right-click an icon | Menu: new window, desktop actions, minimize or close (one or all windows), move left or right, pin or unpin, dock settings. |
| Right-click a recommended icon | Keep it in the dock, or remove it from the recommendations. |
| Click the app menu icon *(optional)* | Open your application launcher (or configured `GLASSDOCK_APP_MENU_CMD`). |
| Click `+` | Pick an installed app to pin (uses `rofi`, `fuzzel`, `wofi`, `zenity`, `kdialog`, or `dmenu`). |
| Right-click `+`, the bar background, or status tray | Open the dock settings. |

Pinned apps are stored in `~/.config/glassdock/pinned.json`. The first run seeds a generic set of
apps that are actually installed on your system; edit the file or use the menu to change it.
See [`config/pinned.example.json`](config/pinned.example.json).

### Recommended apps

After a divider at the right end of the dock, GlassDock suggests up to three apps (up to five in the
settings) that are **closed, not pinned, and that you used recently or often**. Every window that
opens gives its app a point, and points lose half of their value every week, so an app you opened an
hour ago and an app you open every day both rank high. Only desktop-entry ids and timestamps are
stored, in `~/.local/state/glassdock/usage.json`; nothing leaves your machine.

The very first time, if GNOME Shell's app history exists on the machine
(`~/.local/share/gnome-shell/application_state`), GlassDock starts from it so the section is not
empty. It is read once and never written. Turn the section off in the settings, remove one app with
its right-click menu, or clear the history in the settings window.

### Settings

Right-click the `+` button, the taskbar background, or any icon and choose **Dock settings...**, run `glassdock settings`, or
open "GlassDock Settings" from your launcher. The window is organized into two tabs (**Appearance** and **Bar & widgets**) and changes apply immediately.

<p align="center"><img src="docs/images/settings.png" alt="The GlassDock settings window: magnification, zoom level and the recommended apps options" width="460"></p>

| Setting | Default | Tab | |
| --- | --- | --- | --- |
| Dock style | Floating dock | Appearance | Choose between the floating capsule (`"dock"`) and a compact edge-to-edge Windows 11-style bar (`"taskbar"`, 40 px tall) (`"dock_style"`). |
| Compact bar outline | on | Appearance | Show or hide the border, rim light, shadow, and accent ring around the compact bar (`"taskbar_outline"`). |
| Position on screen | bottom | Appearance | Bottom, top, left or right edge (`"position"`). Icons run vertically on the sides and grow away from the edge. |
| Background opacity | 55% | Appearance | Control glass background opacity from `0%` (transparent) to `100%` (solid) (`"bg_opacity"`). |
| Hide automatically | on | Appearance | The dock slides in at its screen edge. Off: it stays visible and windows make room for it. |
| Live glass | on | Appearance | Uses live compositor blur where supported (Hyprland with the `glassdock-live` layer rule from [`config/hyprland.conf.example`](config/hyprland.conf.example), or KDE Plasma KWin blur natively on Wayland and X11) or standalone frosted glass elsewhere, so moving content stays clean behind the dock. Off: lensed refraction of a backdrop snapshot (`wlr-screencopy` on wlroots/Hyprland or X11 capture) taken when the dock appears. |
| Outline follows system colour | off | Appearance | The glass edge takes your desktop's accent colour automatically (Hyprland `general:col.active_border`, XDG Desktop Portal, KDE `kdeglobals`, GNOME 47+ `gsettings`, or GTK CSS), or falls back to the accent picker. Re-read on reveal, config changes and `glassdockctl color`; fades in 250 ms (`"outline_system"`). |
| Magnification | on | Appearance | Icons grow under the pointer (`"magnification"`). |
| Zoom level | 1.78x | Appearance | Peak size of the magnification (1.25x to 5x) (`"zoom"`). |
| Window previews | on | Appearance | Hovering an open app shows live window thumbnails on Hyprland (`hyprland-toplevel-export-v1`) and composited X11 (`XComposite`), or interactive window cards (icon, title, focus, close) on other desktops (`"window_preview"`). |
| Cursor glow | on | Appearance | Soft light/glow on the glass that follows the pointer over the dock (`"hover_glow"`). |
| App menu button | off | Bar & widgets | Show an icon that opens your application menu/launcher (`"show_app_menu"`). |
| Clock & date | off | Bar & widgets | Show the current local time and date in the status tray (`"show_clock"`). |
| Battery level | off | Bar & widgets | Show battery percentage and charging indicator (`"show_battery"`). |
| Wi-Fi & network | off | Bar & widgets | Show wireless signal strength bars, wired Ethernet status, or disconnected indicator (`"show_wifi"`). |
| Show recommended apps | on | Bar & widgets | The section described above (`"recommended"`). |
| Number of recommended apps | 3 | Bar & widgets | 1 to 5 (`"recommended_count"`). |
| Compositor blur behind the dock | off | Bar & widgets | Real compositor blur behind the dock (`"blur_dock"`). Automatically enables KWin blur on KDE Plasma (Wayland & X11) and manages `dock-effects.conf` on Hyprland (see *Compositor effects* below). |
| Blur in the overview (overview3d) | off | Bar & widgets | Hyprland's blur under the optional `overview3d` overlay (`"blur_overview"`). See below. |

**Outline colour, how it works.** With the option on, the dock detects your desktop's accent colour
at start, when the option changes, each time the dock is revealed, and on `glassdockctl color`:
on Hyprland it reads `general:col.active_border` (first and second colour of the gradient, ignoring
alpha, also updated on `configreloaded`); on other desktops it queries the XDG Desktop Portal
(`org.freedesktop.appearance.accent-color`), KDE (`kdeglobals`), GNOME (`org.gnome.desktop.interface`),
or GTK CSS. The ring is tinted smoothly over the panel (along a 45deg gradient when two colours are
available); it replaces part of the white rim light instead of adding a neon line, is slightly
stronger on the lit sides, and dark colours are brightened (preserving hue) so it stays visible on
dark and bright backdrops. Changes fade over 250 ms; nothing polls and nothing redraws while the
dock rests.

**Compositor effects.** On KDE Plasma (Wayland and X11), native KWin blur behind the dock works
automatically with no extra configuration file. On Hyprland, the two last switches (card "Compositor
effects" in the settings window) do not use `hyprctl keyword`: changing layer rules live can abort
Hyprland 0.53 while layer surfaces are mapped. Instead the dock writes the rules into
`~/.config/hypr/dock-effects.conf` (atomically, only when the content changes), and asks Hyprland
for a `reload` after a 600 ms debounce (never more than one every 2 s). Add this line to
`hyprland.conf`, **after** any `layerrule` that sets `blur = off` for `glassdock` (later rules win):

```
source = ~/.config/hypr/dock-effects.conf
```

Because the rules live in a sourced file they survive every later reload (themes, `hyprctl reload`).
The dock checks the file at start and on `configreloaded` (it repairs a deleted file) and only
reloads Hyprland when the file really changed; with both switches off the file holds only comments.
The dock rule is `blur = on` with `ignore_alpha = 0.2`: the glass is blurred but the soft shadow
around it (alpha below that) is left alone, so there is no dark halo. Hyprland has no shadow for
layer surfaces, so there is nothing to add there. The overview rule is `blur = on, ignore_alpha = 0`;
since `overview3d` paints an opaque backdrop, it reads `"blur_overview"` from this same
`settings.json` when it opens and makes that backdrop 80 % opaque so the compositor blur shows
through. Set `GLASSDOCK_EFFECTS_CONF` to use another path (tests).

They live in `~/.config/glassdock/settings.json`, which you can also edit by hand: the dock notices
the change within two seconds (or run `glassdockctl reload`).

### Minimizing

On standard Wayland and EWMH desktops (KDE Plasma, GNOME, Cinnamon, MATE, XFCE, Sway, etc.),
GlassDock uses native window minimization (`minimize` / `unminimize`). Hyprland has no built-in
"minimize", so on Hyprland the menu entry (and the example binds in
[`config/hyprland.conf.example`](config/hyprland.conf.example)) moves a window to `special:minimized`;
clicking its icon in the dock brings it back.

### Controlling a running dock

```bash
glassdockctl reveal eDP-1        # show the dock on one monitor for 4 s
glassdockctl hide all
glassdockctl refresh             # re-read windows and desktop entries
glassdockctl color               # re-read the system accent for the outline option
glassdockctl dump | python3 -m json.tool
glassdockctl quit                # stop the dock (the launcher will not restart it)
```

## Configuration

Behaviour is set in the settings window (stored in `settings.json`, see above). Paths and a few
low-level options are environment variables (export them in your `~/.profile`, your autostart
`.desktop` entry, or `env = NAME,value` in `hyprland.conf`), and the pinned apps live in a JSON file.

| Variable | Default | Meaning |
| --- | --- | --- |
| `GLASSDOCK_BACKEND` | `auto` | Display backend: `auto`, `wayland`, or `x11`. |
| `GLASSDOCK_OUTPUTS` | all monitors | Comma-separated monitor names to show the dock on, e.g. `eDP-1,DP-1`. |
| `GLASSDOCK_PINNED` | `~/.config/glassdock/pinned.json` | Pinned-apps file. |
| `GLASSDOCK_SETTINGS` | `~/.config/glassdock/settings.json` | Settings file. |
| `GLASSDOCK_EFFECTS_CONF` | `~/.config/hypr/dock-effects.conf` | Layer-rule file written for the compositor-effects switches. |
| `GLASSDOCK_USAGE` | `~/.local/state/glassdock/usage.json` | App usage history (recommended apps). |
| `GLASSDOCK_NAMESPACE` | `glassdock` | Layer-shell namespace, for compositor rules. |
| `GLASSDOCK_SOCKET` | `$XDG_RUNTIME_DIR/glassdock.sock` | Control socket (`glassdockctl`, the settings window). |
| `GLASSDOCK_LANG` | from your locale | `en` or `es`, language of the dock's own menus. |
| `GLASSDOCK_APP_MENU_CMD` | auto-detected launcher | Custom command launched when clicking the optional app menu button. |
| `GLASSDOCK_DEBUG` | unset | Log input and capture events to stderr (or `journalctl -t glassdock`). |
| `GLASSDOCK_BIN` | next to the launcher, then `$PATH` | Binary used by `glassdock-launch`. |

The full reference, including desktop-specific tips (such as Hyprland monitor layout and layer rules),
is in [docs/CONFIGURATION.md](docs/CONFIGURATION.md). Common problems (cursor appearance, dark halos,
missing blur or fullscreen hiding) are covered in [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md).

> **Important:** do not add a hand-written Hyprland `layerrule = blur` for the `glassdock` namespace
> (a plain `blur = on` with no `ignore_alpha` paints a dark halo around the dock). Use the
> "Compositor blur behind the dock" switch, which writes the rule with a suitable `ignore_alpha`.

## Performance

Measured on an Intel Iris Xe laptop (hybrid Intel + NVIDIA, Hyprland 0.53, three monitors, one of them
fractionally scaled):

| | |
| --- | --- |
| Idle (dock hidden) | **0 % CPU**, no frame callbacks |
| Animating | ~0.22 ms CPU per frame |
| Glass shader | ~0.12 to 0.4 ms GPU per frame |
| Memory | ~80 MB resident for three monitors |
| Discrete GPU | stays asleep |

## Limitations

Being honest about what this is:

- In snapshot mode (`live_glass: false`), the glass shows a snapshot of what is behind the dock, captured while the dock is hidden (via `wlr-screencopy` on wlroots or root/wallpaper capture on X11). If a video plays behind the dock while it is open, use `live_glass: true`.
- On **GNOME Wayland**, GNOME Shell does not expose Wayland windows to external docks by default; install the included optional bridge extension (`--gnome-extension`) to track/focus/close native Wayland windows, or use an X11 session.
- No keyboard navigation yet. Dragging reorders pinned apps only (it cannot pin an app by dropping
  it on the dock yet).
- The recommended apps need some usage before they appear (except when GNOME's history can seed them).
- The `+` picker uses `rofi`, `fuzzel`, `wofi`, `zenity`, `kdialog`, or `dmenu` (whichever is installed).

## Roadmap

- [ ] Drop an app or window on the dock to pin it, and drag an icon out to unpin
- [ ] Keyboard navigation and a toggle keybind
- [x] Optional vertical (left and right) placement
- [ ] A TOML config file for sizes, zoom and delays
- [ ] Packaging: AUR, `.deb`, Nix flake

## Development

```bash
cargo test                 # unit tests (layout, model, i18n, rasteriser)
cargo build --release
GLASSDOCK_DEBUG=1 target/release/glassdock
glassdockctl shader shaders/   # hot-reload glass.frag while the dock is running
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the workflow and [CHANGELOG.md](CHANGELOG.md) for the
history.

## Acknowledgements

- Apple's Liquid Glass and the macOS Dock are the visual inspiration. GlassDock is an independent
  project and is not affiliated with Apple.
- Built on the Rust Wayland & X11 ecosystem: [smithay-client-toolkit](https://github.com/Smithay/client-toolkit),
  [wayland-rs](https://github.com/Smithay/wayland-rs), [wayland-protocols-plasma](https://github.com/Smithay/wayland-rs),
  [x11rb](https://github.com/psychon/x11rb), [glow](https://github.com/grovesNL/glow),
  and [resvg](https://github.com/linebender/resvg).

## License

[MIT](LICENSE)
