# Troubleshooting

Start with the basics:

```bash
glassdockctl dump | python3 -m json.tool    # is it running? which outputs, scale, slots?
GLASSDOCK_DEBUG=1 glassdock                  # run in the foreground with logging (quit the launcher first)
journalctl -t glassdock -n 50                # messages from glassdock-launch (crashes, restarts)
```

## The dock does not appear

- `glassdock-launch: neither WAYLAND_DISPLAY nor DISPLAY is set`: start it from inside your graphical session
  (`exec-once`, XDG autostart, or a terminal in your desktop), not from a TTY or over SSH.
- `cannot find the glassdock binary`: run `./scripts/install.sh`, or set `GLASSDOCK_BIN`.
- Nothing happens and `glassdockctl dump` says there is no socket: check `pgrep -a glassdock`. If the
  launcher is running but the dock keeps dying, `journalctl -t glassdock` shows the exit codes and
  the dock's stderr shows the reason.
- `no views` or an empty `dump`: GlassDock only creates a surface for outputs that exist. Check
  `hyprctl monitors` (Hyprland) or `xrandr --listmonitors` (X11 / XWayland), and verify that
  `GLASSDOCK_OUTPUTS` (if set) contains real output names.
- It is there but hidden: that is the default. Push the pointer against the screen edge the dock is on (the bottom by default), in the middle of the screen where the dock sits, or run
  `glassdockctl reveal all`.
- **Fullscreen windows hide it.** The dock sits on the `top` layer, below fullscreen windows. That is
  intended.

## "EGL" or "GLES" errors on start

GlassDock needs OpenGL ES 3.0 through EGL.

- Install your distribution's EGL and display runtime packages (`libegl1`, `libwayland-egl1`, `libx11-6` on
  Debian/Ubuntu/Mint, `libglvnd`, `wayland`, `libx11` on Arch, `mesa-libEGL`, `libX11` on Fedora).
- On a machine with only a proprietary GPU driver, GlassDock uses the system default EGL vendor automatically (if needed, set `__EGL_VENDOR_LIBRARY_FILENAMES` explicitly).

## The glass looks flat, translucent, or has no refraction

On compositors without `wlr-screencopy` (such as GNOME Wayland / XWayland or KDE Plasma), GlassDock
uses compositor blur (`u_live = 1.0`, KWin blur on Plasma) or standalone frosted glass (`u_live = 2.0`)
automatically. On wlroots / Hyprland with `live_glass: false`, or on X11, a fallback capsule means the
shader failed to compile or backdrop capture failed. Run `GLASSDOCK_DEBUG=1 glassdock` and look for
`shader` or `capture` lines; on wlroots compositors check `wayland-info | grep screencopy` lists
`zwlr_screencopy_manager_v1`. On bare X11 WMs without a compositor (`i3`, `Openbox`, `bspwm`), run
a compositor such as `picom` so 32-bit ARGB transparency blends properly.

## A dark halo around the dock (Hyprland)

You have a hand-written `layerrule = blur` that matches the dock without `ignore_alpha`. Remove it
or restrict it so it does not match the `glassdock` namespace, and use the *Compositor blur behind the
dock* switch in Settings instead. See [CONFIGURATION.md](CONFIGURATION.md#hyprland-layer-rules).

## Gray background behind the dock on white pages

Same cause as above, or a stale build: the current shader uses a luminance-adaptive shadow that stays
neutral over white. Rebuild and reinstall.

## The cursor turns white (or pixelated) over the dock

On Wayland, seen on hybrid Intel and NVIDIA laptops when Hyprland uses software cursors. Use hardware
cursors in `hyprland.conf`:

```ini
cursor {
    no_hardware_cursors = 0
}
```

(`0` means hardware cursors are enabled. If the cursor then disappears on your NVIDIA setup, try `1`
and report it.) The dock asks for the default arrow cursor via `wp-cursor-shape` (Wayland) or
standard cursor shapes (X11); compositors that do not implement `wp-cursor-shape` keep whatever
cursor the previous surface set.

## One of the monitors has a frozen or missing dock

- Hot-plugged monitors get a dock as soon as the compositor / RandR announces them. If one does not,
  run `glassdockctl refresh`, then `glassdockctl dump` to see which outputs the dock knows.
- On Hyprland, monitor order changing between sessions is a layout matter; pin the positions as shown
  in [CONFIGURATION.md](CONFIGURATION.md#hyprland-monitor-layout).

## The settings window opens tiled (Hyprland / tiling WMs)

The window asks the compositor for a fixed size, which normally makes it float. If your tiling layout
tiles it anyway on Hyprland, add a rule (Hyprland 0.53 syntax):

```ini
windowrule {
    name = glassdock-settings
    match:class = ^glassdock-settings$
    float = on
    center = on
}
```

## No recommended apps appear

They are apps you used **and closed** that are not pinned. A new install has no history, so the
section stays empty until you have opened a few apps (on a machine with GNOME, its app history seeds
it the first time). Check that "Show recommended apps" is on in the settings, and that
`~/.local/state/glassdock/usage.json` exists.

## Dragging does nothing

Only pinned apps can be dragged, and the press has to travel a few pixels before it becomes a drag.
Running apps that are not pinned can be pinned from their right-click menu first.

## The `+` button does nothing

GlassDock looks for `rofi`, `fuzzel`, `wofi`, `zenity`, `kdialog`, or `dmenu`. Install one of them
(`sudo apt install zenity` or `rofi`, `sudo pacman -S zenity`, ...).

## Apps do not launch from the dock

GlassDock launches `.desktop` entries with `gio launch`. Install GLib's command-line tools
(`libglib2.0-bin` on Debian and Ubuntu, `glib2` on Arch) and check that the entry runs from a
terminal: `gio launch /usr/share/applications/kitty.desktop`.

## An XWayland app looks blurry next to the dock

That is XWayland scaling and not the dock. Use the application's native Wayland mode (for example
Electron apps: `--ozone-platform=wayland`) or set `xwayland { force_zero_scaling = true }` in
Hyprland and scale the app yourself.

## The discrete NVIDIA GPU wakes up

GlassDock sets the EGL vendor to Mesa unless `__EGL_VENDOR_LIBRARY_FILENAMES` is already defined.
Check that nothing in your session defines it for the dock, and that Mesa's file exists at
`/usr/share/glvnd/egl_vendor.d/50_mesa.json`. To see what holds the GPU:

```bash
cat /sys/bus/pci/devices/*/power_state 2>/dev/null
nvidia-smi --query-compute-apps=pid,name --format=csv
```

## Reporting a bug

Please open an issue with the bug-report template and include:

- your desktop environment / compositor, session type (`echo "$XDG_CURRENT_DESKTOP $XDG_SESSION_TYPE"`),
  `glassdock --version`, GPU/driver, and monitors (`hyprctl monitors` or `xrandr --listmonitors`),
- the output of `glassdockctl dump`,
- logs from `GLASSDOCK_DEBUG=1`,
- a screenshot if it is a visual problem.
