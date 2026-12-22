# Configuration

GlassDock is configured in its settings window (stored in `settings.json`), with a few environment
variables and the pinned-apps JSON.

## Environment variables

Set them for the dock process before `glassdock-launch` starts — for example in `~/.profile`, by
editing the `Exec=` line in `~/.config/autostart/glassdock.desktop` (with `env VAR=val ...`), or on
Hyprland with `env = NAME,value` placed **before** `exec-once = glassdock-launch` in
`hyprland.conf`.

| Variable | Default | Meaning |
| --- | --- | --- |
| `GLASSDOCK_BACKEND` | `auto` | Display backend: `auto` (Wayland `wlr-layer-shell` when available, otherwise X11 / XWayland), `wayland`, or `x11`. |
| `GLASSDOCK_OUTPUTS` | all outputs | Comma-separated output names (`hyprctl monitors`, `xrandr --listmonitors`) on which to show the dock. Outputs that are not listed get no dock. |
| `GLASSDOCK_SETTINGS` | `$XDG_CONFIG_HOME/glassdock/settings.json` | Settings file (see below). |
| `GLASSDOCK_USAGE` | `$XDG_STATE_HOME/glassdock/usage.json` (`~/.local/state/...`) | App usage history behind the recommended apps. |
| `GLASSDOCK_NAMESPACE` | `glassdock` | Layer-shell namespace of the dock. Change it if a compositor rule you already have matches another name. |
| `GLASSDOCK_SOCKET` | `$XDG_RUNTIME_DIR/glassdock.sock` | Control socket used by `glassdockctl` and by the settings window to tell the dock to reload. |
| `GLASSDOCK_PINNED` | `$XDG_CONFIG_HOME/glassdock/pinned.json` (`~/.config/glassdock/pinned.json`) | Path of the pinned-apps file. |
| `GLASSDOCK_LANG` | derived from `LC_ALL`, `LC_MESSAGES`, `LANG` | `en` or `es`. Only the dock's own menu text is translated; app names come from `.desktop` files. |
| `GLASSDOCK_APP_MENU_CMD` | auto-detected launcher | Command executed when clicking the optional app menu button (e.g. `"rofi -show drun"`). |
| `GLASSDOCK_DEBUG` | unset | Any value turns on verbose logging of outputs, input and capture events on stderr. |
| `GLASSDOCK_BIN` | next to `glassdock-launch`, then `$PATH` | Which binary `glassdock-launch` runs. |
| `__EGL_VENDOR_LIBRARY_FILENAMES` | Mesa on hybrid Intel/AMD + NVIDIA systems | Standard glvnd variable. Set it yourself to choose another GPU; GlassDock only forces Mesa automatically when both an iGPU and a discrete NVIDIA GPU are detected. |

Example (shell / autostart or `hyprland.conf`):

```ini
# Shell / XDG autostart:
# GLASSDOCK_OUTPUTS=eDP-1,DP-1 GLASSDOCK_LANG=en glassdock-launch

# Or in hyprland.conf:
env = GLASSDOCK_OUTPUTS,eDP-1,DP-1
env = GLASSDOCK_LANG,en
exec-once = glassdock-launch
```

## Settings

`~/.config/glassdock/settings.json` is written by the settings window (`glassdock settings`) and
can be edited by hand. Every key is optional, missing or invalid values fall back to the default,
and numbers are clamped to their range:

```json
{
  "position": "bottom",
  "dock_style": "dock",
  "taskbar_outline": true,
  "hover_glow": true,
  "bg_opacity": 0.55,
  "show_app_menu": false,
  "show_clock": false,
  "show_battery": false,
  "show_wifi": false,
  "auto_hide": true,
  "live_glass": true,
  "magnification": true,
  "zoom": 1.78,
  "recommended": true,
  "recommended_count": 3
}
```

| Key | Default | Range | Meaning |
| --- | --- | --- | --- |
| `position` | `"bottom"` | `bottom`, `top`, `left`, `right` | Screen edge the dock sits on (centred along it; icons run vertically for `left`/`right`). Applied live; a missing or unknown value means `bottom`. |
| `dock_style` | `"dock"` | `dock`, `taskbar` | Visual style: floating rounded capsule (`dock`) or compact edge-to-edge Windows 11-style bar (`taskbar`, 40 px thick). |
| `taskbar_outline` | `true` | | Show the glass border/outline around the compact bar (`dock_style: "taskbar"`). Set to `false` for a completely borderless bar. |
| `hover_glow` | `true` | | Show the soft light/glow on the glass that follows the cursor over the dock. |
| `bg_opacity` | `0.55` | 0.0 to 1.0 | Opacity of the glass background veil (0.0 is fully transparent; 1.0 is solid). |
| `show_app_menu` | `false` | | Show an application menu launcher button inside the dock/taskbar. |
| `show_clock` | `false` | | Show the current local time and date in the status tray. |
| `show_battery` | `false` | | Show battery percentage and charging indicator (read from `/sys/class/power_supply`). |
| `show_wifi` | `false` | | Show Wi-Fi signal strength bars or wired network status (read from `/proc/net/wireless` and `/sys/class/net`). |
| `auto_hide` | `true` | | Hide the dock until the pointer touches its screen edge. `false` keeps it visible and reserves its thickness (78 px for `dock`, 40 px for `taskbar`) on that edge so windows are not placed under it. |
| `live_glass` | `true` | | Uses live compositor blur where supported (Hyprland with the `glassdock-live` layer rule, or KDE Plasma KWin blur automatically) or standalone frosted glass on other desktops, so moving content stays clean behind the dock. `false`: refracted snapshot (`wlr-screencopy` on wlroots/Hyprland or X11 capture), captured whenever the dock appears. On Hyprland, a smaller `decoration:blur:size` (e.g. 4 with 2 passes) keeps more detail visible. |
| `magnification` | `true` | | Icons grow under the pointer. |
| `zoom` | `1.78` | 1.25 to 5.0 | Peak magnification. A lower value also makes the dock surface shorter. |
| `window_preview` | `true` | | Show live window thumbnails when hovering over an open app in the dock. |
| `recommended` | `true` | | Show the recommended apps after the divider. |
| `recommended_count` | `3` | 1 to 5 | How many of them. |
| `language` | omitted (auto) | `"en"`, `"es"`, or omitted | UI language for the dock and settings window (`GLASSDOCK_LANG` still takes precedence; set by the installer or `glassdock set-lang en|es|auto`). |

The running dock notices a changed file within two seconds; `glassdockctl reload` applies it at
once (the settings window does that for you).

### Recommended apps and the usage history

Recommended apps are closed apps that are not pinned, ranked by "frecency": every window an app
opens adds one point, and points halve every seven days. The history is
`~/.local/state/glassdock/usage.json` (desktop-entry ids, a score and a timestamp; no titles, no
paths). Use *Clear usage history* in the settings window to start over (it empties the file). If the
file does not exist yet and GNOME Shell's `~/.local/share/gnome-shell/application_state` does, it is
used once as the starting point, so on such a machine deleting the file by hand imports GNOME's
history again instead of starting empty.

## Pinned apps

`~/.config/glassdock/pinned.json` is a JSON array of desktop-entry ids, in dock order:

```json
[
  "kitty.desktop",
  "firefox.desktop",
  "org.gnome.Nautilus.desktop",
  "code.desktop"
]
```

- Ids are the file names under `/usr/share/applications`, `~/.local/share/applications` and the
  Flatpak and Snap export directories.
- Entries that are not installed are skipped, not deleted.
- If the file does not exist, GlassDock **seeds** it in memory with the first *installed* app of
  each common category (terminal, browser, file manager, editor, ...). It is only written when you
  change something from the dock.
- A corrupt file is not touched at start-up: the dock runs with the seed. If you then change the
  pinned apps from the dock, the old file is first copied to `pinned.json.bak`.
- You normally never edit the file by hand: drag icons to reorder them, and use the right-click menu
  (pin, unpin) and the `+` button.

## Hyprland: monitor layout

With `monitor = ,preferred,auto,1`, Hyprland places external monitors in the order it detects them,
which can change from one session to the next, so the pointer may suddenly cross to a different
screen. Pin the positions in `hyprland.conf`:

```ini
monitor = eDP-1,    preferred, 0x0,    1.6
monitor = HDMI-A-1, preferred, 1600x0, 1
monitor = DP-1,     preferred, 3520x0, 1
```

The x offsets are in *logical* pixels: the width of a 2560 px panel at scale 1.6 is 1600. Monitor
names come from `hyprctl monitors`.

## Hyprland: minimize

Standard Wayland and EWMH desktops (KDE Plasma, GNOME, Cinnamon, MATE, XFCE, Sway, etc.) use native
window minimization. Hyprland has no built-in minimize, so the dock's menu moves windows to the
special workspace `minimized`. To do the same from the keyboard in `hyprland.conf`:

```ini
bind = SUPER,       H, movetoworkspacesilent, special:minimized
bind = SUPER SHIFT, H, togglespecialworkspace, minimized
```

## Hyprland: layer rules

Do **not** apply a hand-written `layerrule = blur` to the `glassdock` namespace. Compositor blur is
applied under the whole layer surface, including its transparent shadow margin, and shows up as a
dark halo around the dock. Use the *Compositor blur behind the dock* switch in Settings instead (or
`blur = on` with `ignore_alpha = 0.2`), which manages `~/.config/hypr/dock-effects.conf` safely.

## Appearance constants

Sizes and timings are constants in `src/dock.rs` (`ICON`, `GAP`, `ZOOM`, `ZOOM_RANGE`,
`HIDE_DELAY`, `K_SCALE`, `K_REVEAL`, `K_LABEL`) and the material is in `shaders/glass.frag`
(`BEVEL`, `FOLD`, `DISP`, ...). They are compiled in. To experiment with the shader without
rebuilding:

```bash
glassdockctl shader /path/to/glassdock/shaders
```

The dock recompiles `glass.vert` and `glass.frag` from that directory and keeps the previous
shader if the new one does not compile.
