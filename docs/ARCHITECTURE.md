# Architecture

GlassDock is a single-process, single-threaded Rust dock that supports both **Wayland** and **X11 /
XWayland**. At startup it detects the desktop environment and display backend (`GLASSDOCK_BACKEND=auto`),
selects the right window tracker, and renders everything itself with OpenGL ES 3 through EGL.

```mermaid
flowchart LR
    subgraph Display["Wayland / X11 Display Server"]
        C["Compositor / WM<br/>(Hyprland · KWin · GNOME · wlroots · X11)"]
        W["Window & IPC State<br/>(Hyprland IPC · Plasma/wlr toplevel · EWMH · GNOME bridge)"]
    end
    subgraph GlassDock
        M["model.rs + wm.rs + x11_wm.rs<br/>desktop entries, windows, pinned"]
        O["core.rs + dock.rs<br/>shared controller, layout, animations"]
        R["gfx.rs<br/>EGL + GLES 3 + glass shader"]
        K["capture.rs / x11_dock.rs<br/>screencopy / X11 capture to RGBA"]
        X["raster.rs<br/>icons and text"]
        A["wayland_dock.rs / x11_dock.rs<br/>display backend event loop"]
    end
    C -- "layer-shell / X11 window, pointer, scale" --> A
    C -- "wlr-screencopy / X11 backdrop" --> K
    W -- "window & accent updates" --> M
    A -- "focus, minimize, close" --> W
    M --> O
    K --> R
    X --> R
    O --> R
    A --> O
    R -- "wl_egl_window / X11 ARGB visual" --> C
```

## Modules

| File | Responsibility |
| --- | --- |
| `src/main.rs` | CLI dispatch (`dock`, `settings`), `--version`, single-instance detection, backend selection. |
| `src/desktop.rs` | Desktop environment detection (`DesktopEnv`), Wayland `zwlr_layer_shell_v1` probing vs X11/XWayland fallback, universal `+` app picker launcher, multi-DE accent helpers. |
| `src/core.rs` | Display-agnostic `DockCore`, `ViewCore`, and `CoreActions`: coordinates layout, hover/previews, menus, drag-and-drop, usage tracking, and control socket commands across Wayland and X11. |
| `src/dock.rs` | Pure layout and animation maths, with no Wayland/X11/GL in it, which is why it has unit tests. Slot positions, the magnification bell, exponential smoothing, reveal and hide timers, hit testing and the input region. |
| `src/wayland_dock.rs` | Wayland backend (`calloop` event loop, `wlr-layer-shell` per output, fractional scale + viewport, pointer/touch input, KWin blur integration, `wlr-screencopy`, `hyprland-toplevel-export-v1`). |
| `src/wm.rs` | Unified Wayland window snapshot/action traits plus `zwlr_foreign_toplevel_manager_v1`, `org_kde_plasma_window_management`, and `ext_foreign_toplevel_list_v1` trackers. |
| `src/x11_dock.rs` | X11 / XWayland backend (`calloop` fd source on XCB connection, RandR monitors, XSHAPE click-through input region, `_NET_WM_STRUT_PARTIAL`, `_XROOTPMAP_ID`/root backdrop capture, XComposite thumbnails, `_KDE_NET_WM_BLUR_BEHIND_REGION`). |
| `src/x11_wm.rs` | EWMH (`_NET_CLIENT_LIST`, `_NET_ACTIVE_WINDOW`, `_NET_WM_STATE`), WM focus/minimize/close, XComposite pixmap capture, and cursor shapes. |
| `src/x11_egl.rs` | Minimal runtime loader (`libloading`) for `libX11.so.6` (`XOpenDisplay`, 32-bit ARGB visual matching) so EGL attaches cleanly with zero C build-time `-dev` headers. |
| `src/gnome_bridge.rs` | Client for the optional `glassdock-bridge@glassdock.local` GNOME Shell extension socket (`$XDG_RUNTIME_DIR/glassdock-gnome.sock`). |
| `src/gfx.rs` | EGL context shared by every output (Wayland & X11), GLSL programs (`shape`, `tex`, `glass`), mipmapped backdrop textures, and hot-swapping of the glass shader. |
| `src/capture.rs` | Memfd-backed `wl_shm` buffers for `wlr-screencopy`, pixel-format conversion to RGBA, mean luminance. |
| `src/raster.rs` | CPU rasterisation (`resvg`, `tiny-skia`, `skrifa`) of SVG and PNG icons and text for labels and menus across DE icon themes. |
| `src/model.rs` | Desktop model: `.desktop` entries, icon theme lookup, Hyprland IPC client (`j/clients`, event stream), pinned-apps persistence and first-run seed, hybrid-GPU Mesa EGL guard. |
| `src/accent.rs` & `src/effects.rs` | Cross-desktop accent detection (Hyprland border gradient, XDG Desktop Portal, KDE `kdeglobals`, GNOME `gsettings`, GTK CSS) and Hyprland `dock-effects.conf` synchronization. |
| `src/preview.rs` | Window preview popup layout and thumbnail management. |
| `src/config.rs` | `settings.json` (load, clamp, atomic save), config and state directories, client side of the control socket. |
| `src/usage.rs` | App usage history behind the recommended apps: frecency scoring, persistence, one-time import from GNOME Shell's app history. |
| `src/settings.rs` & `src/settings_x11.rs` | Native settings window (`glassdock settings`), drawn with the same GL renderer (`xdg_toplevel` on Wayland or CSD 32-bit ARGB window on X11). |
| `src/i18n.rs` | UI strings (English and Spanish). |
| `shaders/` | `glass.vert` and `glass.frag`, embedded into the binary and hot-loadable at runtime. |

## One surface per monitor

- **Wayland:** each output gets a transparent `wlr-layer-shell` surface on the `top` layer, anchored
  to one edge (`position`: `bottom`, `top`, `left`, `right`), with an exclusive zone of `-1` when
  `auto_hide` is enabled (or `78` px when docked visibly). Fractional scale (`wp-fractional-scale`)
  and `wp-viewporter` keep rendering sharp on scaled monitors.
- **X11 / XWayland:** each RandR monitor gets an undecorated 32-bit ARGB `_NET_WM_WINDOW_TYPE_DOCK`
  window (`_NET_WM_STATE_ABOVE`, `_NET_WM_STATE_STICKY`, pinned to all desktops), reserving
  `_NET_WM_STRUT_PARTIAL` when `auto_hide` is `false`.

Its size is fixed, big enough for the fully magnified dock plus the shadow. Nothing is ever resized
while animating.

### Dock position

`dock.rs` always lays the dock out horizontally with its screen edge at the bottom of the surface
(an "abstract" space: `a` along the dock, `c` across it). `Layout::pos` says which real edge that is,
and only the surface/coordinate helpers map between the two (`map_pt`, `map_rect`, `map_vec`):
pointer positions in, drawing rectangles and the input region out, the capture rectangle and the
anchor/size. Left and right docks therefore reuse the magnification, drag, hit-testing and animation
code unchanged; the glass shader picks its long axis from the panel's aspect ratio.

### The input-region trick

A fixed, mostly transparent surface would swallow clicks meant for the windows beneath it. GlassDock
therefore trims the input region (`wl_surface.set_input_region` on Wayland, XSHAPE `Shape::INPUT` on
X11) to only the rectangle the dock currently occupies:

- hidden: a **4 px thick hot zone** at the screen edge, centred under the dock's resting position and a little wider than it,
- visible: the dock capsule, grown by the magnification overshoot,
- menu open: the dock plus the menu.

When the pointer enters the hot zone the dock reveals; when it leaves for longer than
`HIDE_DELAY` (450 ms) it hides again.

## Drag to reorder

A left press on an icon only records a `Press`; the click acts on release. If the pointer travels
more than `DRAG_THRESHOLD` (6 px) while a pinned icon is held, `Layout::begin_drag` starts a drag:
magnification and the name pill switch off, the dragged slot becomes the gap, and the icon is drawn
last under the pointer. `Layout::drag_to` computes which resting cell the icon is over and moves the
slot there; the displaced icons get a decaying `shift` offset so they glide instead of jumping.
On release `end_drag` returns the new order of the draggable slots, `Pinned::set_order` saves it,
and the dock rebuilds. Compositor window events that arrive mid-drag are deferred until the drop.

## Recommended apps

`refresh()` compares the open windows reported by the active window tracker with the ones it has seen:
each new window gives its app a point in `Usage`. The ranked list, minus pinned and running apps, is
appended to the entries as `recommended` entries, which `rebuild_slots_for` places after a divider.

## Frame loop

GlassDock never draws on a timer. On Wayland it asks for a `wl_surface.frame` callback only while
something is animating (a spring has not settled, a bounce is running, the reveal is in progress);
on X11 it schedules the next redraw at the active display's refresh cadence until animations settle.
The loop steps `Layout::step(dt, ...)`, draws, swaps buffers and, when everything has settled, stops
requesting redraws and sleeps in `epoll`: **0 % CPU when idle**.

Smoothing is frame-rate independent: `value += (target - value) * (1 - exp(-dt * k))` with
`K_SCALE = 24`, `K_REVEAL = 13`, `K_LABEL = 16`.

## Magnification

The pointer position is first mapped back onto the *resting* layout, so the bell is computed from
where the icons would be without zoom. That keeps the effect stable: icons moving under the pointer
do not feed back into the bell.

```
scale(i) = 1 + (ZOOM - 1) * 0.5 * (1 + cos(pi * d))      for d = |pointer - rest(i)| / ZOOM_RANGE < 1
         = 1                                              otherwise
```

with `ZOOM = 1.78` and `ZOOM_RANGE = 2.7 * (ICON + GAP)`. Slot widths follow the scales, so the
capsule widens around the icons.

## Backdrop capture & glass modes

The glass shader (`u_live`) supports three backdrop modes depending on configuration and desktop
capabilities:

1. **Refracted snapshot (`u_live = 0.0`, when `live_glass` is `false`):** right before revealing while
   hidden, the dock captures the screen region behind the panel (`zwlr_screencopy_manager_v1` on
   wlroots/Hyprland, or `_XROOTPMAP_ID` / root window capture on X11), uploads it as a **mipmapped**
   texture (mips give the frost a cheap, smooth blur), and computes its mean luminance.
2. **Compositor live blur veil (`u_live = 1.0`):** used when `live_glass` is `true` and real
   compositor blur is active behind the dock (Hyprland with `glassdock-live` or KDE Plasma KWin
   blur). The compositor blurs moving windows underneath while GlassDock draws specular rims and
   adaptive tinting cleanly over it.
3. **Standalone frosted glass (`u_live = 2.0`):** used on compositors without `wlr-screencopy` or
   compositor blur (for example GNOME Wayland / XWayland or bare X11 WMs), rendering multi-layered
   luminous frosted glass directly in the shader.

## The glass shader

`shaders/glass.frag` receives a quad that covers the capsule plus its shadow margin. For each pixel
it:

1. evaluates a signed distance to a rounded capsule (`u_panel`, `u_radius`);
2. outside the shape, returns an analytic soft shadow;
3. inside, computes how deep the pixel is into the **bevel**, and displaces the backdrop sample
   along the inward normal with a mirror fold so the rim bends the image like a thick glass edge;
4. samples red, green and blue at slightly different displacements (**dispersion**);
5. mixes in a mip-blurred sample (**frost**) and tints toward white or dark depending on `u_lum`;
6. adds a **key light** (top-left), a weaker **counter light** (bottom-right), a Fresnel-like rim
   glow and the pointer's hover highlight;
7. returns **premultiplied alpha**.

All the look constants are authored in logical pixels and multiplied by `u_scale`, so the material
looks the same at 1.0x and 1.6x. The uniform contract is documented at the top of the file.

If the shader fails to compile, `gfx.rs` falls back to a simple translucent capsule instead of
crashing.

## GPU selection

On hybrid Intel/AMD + NVIDIA laptops the default EGL vendor can be the proprietary NVIDIA driver,
which would wake the discrete GPU for a dock. Unless `__EGL_VENDOR_LIBRARY_FILENAMES` or
`GLASSDOCK_GPU=default` is already set, GlassDock checks `/sys/class/drm` and points EGL at Mesa's
vendor file only when both an integrated GPU and a discrete NVIDIA GPU are present, keeping the
dGPU asleep while working normally on NVIDIA-only desktops.

## Control socket

`$XDG_RUNTIME_DIR/glassdock.sock` is a Unix socket registered in the same event loop. A command is a
single line (`reveal`, `hide`, `hover`, `menu`, `refresh`, `add`, `shader`, `dump`, `quit`) and the
reply is plain text or JSON. `glassdockctl` is a thin client; see its `--help`.

## Process supervision

`scripts/glassdock-launch` takes a lock, starts the binary and restarts it when it exits with a
non-zero status, with a 5 s back-off if it died within 3 s. Exit code 0 (`glassdockctl quit`, or the
compositor going away) ends the loop.
