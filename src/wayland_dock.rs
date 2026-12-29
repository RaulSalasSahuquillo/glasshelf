//! Wayland dock backend (`wlr-layer-shell`, GLES 3 over `wl_egl_window`).
//!
//! Supports Hyprland (IPC + `wlr-screencopy` + `hyprland-toplevel-export-v1` + `dock-effects.conf`),
//! KDE Plasma Wayland (`org_kde_plasma_window_management` + `org_kde_kwin_blur_manager`),
//! and wlroots/other compositors (`zwlr_foreign_toplevel_manager_v1`, `ext_foreign_toplevel_list_v1`).
use crate::capture;
use crate::config::{self, Position};
use crate::core::{along_len, dbg_log, namespace, CoreActions, DockCore, ViewCore};
use crate::desktop;
use crate::dock::map_rect;
use crate::effects;
use crate::gfx;
use crate::model;
use crate::preview::{
    self,
    proto::{
        hyprland_toplevel_export_frame_v1::{self, HyprlandToplevelExportFrameV1},
        hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1,
    },
};
use crate::wm::{CursorShape, ExtToplevelTracker, PlasmaWindowTracker, WlrToplevelTracker, WmAction, WmSnapshot};
use anyhow::{anyhow, Result};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            self,
            generic::Generic,
            timer::{TimeoutAction, Timer},
            EventLoop, Interest, LoopHandle, Mode, PostAction,
        },
        calloop_wayland_source::WaylandSource,
        protocols::{
            ext::foreign_toplevel_list::v1::client::{
                ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
                ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
            },
            wp::{
                cursor_shape::v1::client::{
                    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
                    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
                },
                fractional_scale::v1::client::{
                    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
                },
                viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
            },
        },
        protocols_wlr::{
            foreign_toplevel::v1::client::{
                zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
                zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
            },
            screencopy::v1::client::{
                zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
                zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
};
use std::collections::HashSet;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::{
    delegate_noop, event_created_child,
    globals::registry_queue_init,
    protocol::{wl_buffer, wl_output, wl_pointer, wl_seat, wl_shm, wl_shm_pool, wl_surface},
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols_plasma::{
    blur::client::{org_kde_kwin_blur::OrgKdeKwinBlur, org_kde_kwin_blur_manager::OrgKdeKwinBlurManager},
    plasma_window_management::client::{
        org_kde_plasma_window::{self, OrgKdePlasmaWindow},
        org_kde_plasma_window_management::{self, OrgKdePlasmaWindowManagement},
    },
};

struct WlView {
    output: wl_output::WlOutput,
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    _frac: Option<WpFractionalScaleV1>,
    egl_win: *mut c_void,
    egl_surf: Option<khronos_egl::Surface>,
    int_scale: i32,
    frame_pending: bool,
    kwin_blur: Option<OrgKdeKwinBlur>,
    kwin_blur_sig: Option<(i32, i32, i32, i32)>,
}

#[derive(Clone, Copy)]
struct ViewId(usize);

struct CapState {
    fmt: Option<wl_shm::Format>,
    w: u32,
    h: u32,
    stride: u32,
    y_invert: bool,
    buf: Option<(capture::ShmBuf, wl_buffer::WlBuffer, wl_shm_pool::WlShmPool)>,
}

struct CaptureData {
    view: usize,
    st: Mutex<CapState>,
}

struct WinCaptureData {
    address: String,
    st: Mutex<CapState>,
}

struct WaylandApp {
    core: DockCore,
    wl_views: Vec<WlView>,
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    qh: QueueHandle<WaylandApp>,
    loop_handle: LoopHandle<'static, WaylandApp>,
    egl: gfx::EglCtx,
    shm: wl_shm::WlShm,
    screencopy: Option<ZwlrScreencopyManagerV1>,
    toplevel_export: Option<HyprlandToplevelExportManagerV1>,
    frac_mgr: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    cursor_mgr: Option<WpCursorShapeManagerV1>,
    cursor_dev: Option<WpCursorShapeDeviceV1>,
    pointer: Option<wl_pointer::WlPointer>,
    wl_seat: Option<wl_seat::WlSeat>,
    cursor_serial: u32,
    // Compositor window trackers
    hypr: Option<model::Hypr>,
    parser: model::EventParser,
    /// When the event stream was last (re)connected; paces the reconnections.
    hypr_connected_at: Instant,
    wlr_toplevel_mgr: Option<ZwlrForeignToplevelManagerV1>,
    wlr_tracker: WlrToplevelTracker,
    plasma_wm: Option<OrgKdePlasmaWindowManagement>,
    plasma_tracker: PlasmaWindowTracker,
    ext_toplevel_mgr: Option<ExtForeignToplevelListV1>,
    ext_tracker: ExtToplevelTracker,
    kwin_blur_mgr: Option<OrgKdeKwinBlurManager>,
    // Timers / IPC
    refresh_scheduled: bool,
    effects_pending: bool,
    effects_reloaded: Option<Instant>,
    add_tx: calloop::channel::Sender<Option<String>>,
}

fn anchor_for(pos: Position) -> Anchor {
    match pos {
        Position::Bottom => Anchor::BOTTOM,
        Position::Top => Anchor::TOP,
        Position::Left => Anchor::LEFT,
        Position::Right => Anchor::RIGHT,
    }
}

pub fn run() -> Result<()> {
    let conn = Connection::connect_to_env().map_err(|e| anyhow!("no Wayland connection: {e}"))?;
    let (globals, event_queue) = registry_queue_init::<WaylandApp>(&conn).map_err(|e| anyhow!("registry: {e}"))?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<WaylandApp> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();

    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| anyhow!("wl_compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| anyhow!("wlr-layer-shell: {e}"))?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| anyhow!("wl_shm: {e}"))?;
    let screencopy = globals.bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=3, ()).ok();
    let toplevel_export = globals
        .bind::<HyprlandToplevelExportManagerV1, _, _>(&qh, 1..=2, ())
        .ok();
    let frac_mgr = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ()).ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
    let cursor_mgr = globals.bind::<WpCursorShapeManagerV1, _, _>(&qh, 1..=2, ()).ok();

    let wlr_toplevel_mgr = globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, ()).ok();
    let plasma_wm = globals.bind::<OrgKdePlasmaWindowManagement, _, _>(&qh, 1..=16, ()).ok();
    let ext_toplevel_mgr = globals.bind::<ExtForeignToplevelListV1, _, _>(&qh, 1..=1, ()).ok();
    let kwin_blur_mgr = globals.bind::<OrgKdeKwinBlurManager, _, _>(&qh, 1..=1, ()).ok();

    if screencopy.is_none() {
        dbg_log("wlr-screencopy not available; using frosted live glass mode");
    }

    let wl_display = conn.backend().display_ptr() as *mut c_void;
    let egl = match unsafe { gfx::EglCtx::new(wl_display) } {
        Ok(e) => e,
        Err(first_err) => {
            if model::unforce_mesa_egl() {
                unsafe { gfx::EglCtx::new(wl_display)? }
            } else {
                return Err(first_err);
            }
        }
    };

    let hypr = model::Hypr::new();
    let (add_tx, add_rx) = calloop::channel::channel::<Option<String>>();

    let mut app = WaylandApp {
        core: DockCore::new("wayland"),
        wl_views: vec![],
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        qh: qh.clone(),
        loop_handle: loop_handle.clone(),
        egl,
        shm,
        screencopy,
        toplevel_export,
        frac_mgr,
        viewporter,
        cursor_mgr,
        cursor_dev: None,
        pointer: None,
        wl_seat: None,
        cursor_serial: 0,
        hypr,
        parser: model::EventParser::new(),
        hypr_connected_at: Instant::now(),
        wlr_toplevel_mgr,
        wlr_tracker: WlrToplevelTracker::default(),
        plasma_wm,
        plasma_tracker: PlasmaWindowTracker::default(),
        ext_toplevel_mgr,
        ext_tracker: ExtToplevelTracker::default(),
        kwin_blur_mgr,
        refresh_scheduled: false,
        effects_pending: false,
        effects_reloaded: None,
        add_tx,
    };

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| anyhow!("calloop wayland: {e}"))?;

    // Hyprland events (windows, workspaces, monitors)
    if app.hypr.is_some() {
        if let Err(e) = app.connect_hypr_events() {
            eprintln!("no Hyprland event stream: {e}");
        }
    }

    // Reload pinned.json, settings.json and newly installed .desktop / icons if changed on disk
    loop_handle
        .insert_source(
            Timer::from_duration(Duration::from_secs(2)),
            |_, _, app: &mut WaylandApp| {
                let cstamp = model::Catalog::stamp();
                if cstamp != app.core.catalog_stamp {
                    let egl = &app.egl;
                    let surfs: Vec<Option<khronos_egl::Surface>> = app.wl_views.iter().map(|w| w.egl_surf).collect();
                    app.core.reload_catalog(&mut || make_any_current(egl, &surfs));
                    app.refresh();
                }
                if app.core.pinned.reload_if_changed() {
                    app.refresh();
                }
                let stamp = config::Settings::stamp();
                if stamp != app.core.settings_stamp {
                    let hypr_txt = app.hypr.as_ref().and_then(|h| h.active_border_text());
                    let mut actions = CoreActions::default();
                    app.core.reload_settings(hypr_txt.as_deref(), &mut actions);
                    app.process_actions(actions);
                }
                if app.core.refresh_sys_status() {
                    for vi in 0..app.core.views.len() {
                        app.request_redraw(vi);
                    }
                }
                TimeoutAction::ToDuration(Duration::from_secs(2))
            },
        )
        .map_err(|e| anyhow!("timer: {e}"))?;

    // Result of the "add app" picker
    loop_handle
        .insert_source(add_rx, |ev, _, app: &mut WaylandApp| {
            if let calloop::channel::Event::Msg(res) = ev {
                let mut actions = CoreActions::default();
                app.core.apply_add_result(res, &mut actions);
                app.process_actions(actions);
            }
        })
        .map_err(|e| anyhow!("channel: {e}"))?;

    // Control socket (glassdockctl)
    {
        let path = config::socket_path();
        let _ = std::fs::remove_file(&path);
        if let Ok(listener) = UnixListener::bind(&path) {
            let _ = listener.set_nonblocking(true);
            let src = Generic::new(listener, Interest::READ, Mode::Level);
            loop_handle
                .insert_source(src, |_, l, app: &mut WaylandApp| {
                    while let Ok((mut s, _)) = unsafe { l.get_mut() }.accept() {
                        let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
                        let mut line = String::new();
                        let mut b = [0u8; 256];
                        if let Ok(n) = s.read(&mut b) {
                            line.push_str(&String::from_utf8_lossy(&b[..n]));
                        }
                        let hypr_txt = app.hypr.as_ref().and_then(|h| h.active_border_text());
                        let mut actions = CoreActions::default();
                        let reply = {
                            let egl = &app.egl;
                            let surfs: Vec<Option<khronos_egl::Surface>> =
                                app.wl_views.iter().map(|w| w.egl_surf).collect();
                            app.core.on_ctl(
                                line.trim(),
                                hypr_txt.as_deref(),
                                &mut || make_any_current(egl, &surfs),
                                &mut actions,
                            )
                        };
                        app.process_actions(actions);
                        let _ = s.write_all(reply.as_bytes());
                    }
                    Ok(PostAction::Continue)
                })
                .map_err(|e| anyhow!("control socket: {e}"))?;
        }
    }

    {
        let hypr_txt = app.hypr.as_ref().and_then(|h| h.active_border_text());
        let mut actions = CoreActions::default();
        app.core.sync_accent(hypr_txt.as_deref(), true, false, &mut actions);
    }
    app.refresh();
    app.sync_effects();
    let ended = event_loop.run(None, &mut app, |app| {
        if app.core.quit {
            std::process::exit(0);
        }
    });
    if let Err(e) = ended {
        // The dock was already running, so falling back to X11 would be wrong: exit cleanly if the
        // compositor is gone, otherwise fail so that glassdock-launch starts a fresh instance.
        let gone = app
            .hypr
            .as_ref()
            .is_some_and(|h| h.event_stream().is_err_and(|e| model::compositor_gone(&e)));
        eprintln!("glassdock: Wayland connection lost: {e}");
        std::process::exit(if gone { 0 } else { 1 });
    }
    Ok(())
}

fn make_any_current(egl: &gfx::EglCtx, surfs: &[Option<khronos_egl::Surface>]) -> bool {
    for s in surfs.iter().flatten() {
        if egl.make_current(*s).is_ok() {
            return true;
        }
    }
    false
}

impl WaylandApp {
    fn view_idx_by_surface(&self, s: &wl_surface::WlSurface) -> Option<usize> {
        self.wl_views.iter().position(|v| v.layer.wl_surface() == s)
    }

    fn make_current(&self, vi: usize) -> bool {
        match self.wl_views.get(vi).and_then(|w| w.egl_surf) {
            Some(s) => self.egl.make_current(s).is_ok(),
            None => false,
        }
    }

    fn output_names(&self) -> Vec<(wl_output::WlOutput, String)> {
        self.wl_views
            .iter()
            .zip(self.core.views.iter())
            .map(|(wl, c)| (wl.output.clone(), c.name.clone()))
            .collect()
    }

    fn wm_snapshot(&self) -> WmSnapshot {
        if let Some(h) = &self.hypr {
            if let Some(w) = h.try_clients() {
                let active = h.active_window_address();
                let mons = h.monitors();
                let mut empty = HashSet::new();
                for v in &self.core.views {
                    if let Some(m) = mons.iter().find(|m| m.name == v.name) {
                        if h.workspace_window_count(m.active_workspace_id) == 0
                            && (m.special_workspace_id == 0 || h.workspace_window_count(m.special_workspace_id) == 0)
                        {
                            empty.insert(v.name.clone());
                        }
                    }
                }
                return WmSnapshot {
                    windows: w,
                    active,
                    empty_monitors: empty,
                    queried: true,
                };
            }
            return WmSnapshot::default();
        }
        let outs = self.output_names();
        if self.wlr_toplevel_mgr.is_some() {
            return self.wlr_tracker.snapshot(&outs);
        }
        if self.plasma_wm.is_some() {
            return self.plasma_tracker.snapshot(&outs);
        }
        if self.ext_toplevel_mgr.is_some() {
            return self.ext_tracker.snapshot(&outs);
        }
        WmSnapshot::default()
    }

    fn perform_wm_action(&self, action: &WmAction) {
        let addr = match action {
            WmAction::Focus(a) | WmAction::Minimize(a) | WmAction::Close(a) => a.as_str(),
        };
        if addr.starts_with("0x") {
            if let Some(h) = &self.hypr {
                match action {
                    WmAction::Focus(a) => {
                        h.focus_window(a);
                    }
                    WmAction::Minimize(a) => {
                        h.minimize_window(a);
                    }
                    WmAction::Close(a) => {
                        h.close_window(a);
                    }
                }
            }
        } else if addr.starts_with("wlr:") {
            self.wlr_tracker.perform(action, self.wl_seat.as_ref());
        } else if addr.starts_with("kde:") {
            self.plasma_tracker.perform(action);
        }
    }

    fn schedule_refresh(&mut self) {
        if self.refresh_scheduled {
            return;
        }
        self.refresh_scheduled = true;
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(80)),
            |_, _, app: &mut WaylandApp| {
                app.refresh();
                TimeoutAction::Drop
            },
        );
    }

    fn refresh(&mut self) {
        self.refresh_scheduled = false;
        let snap = self.wm_snapshot();
        let mut actions = CoreActions::default();
        {
            let egl = &self.egl;
            let surfs: Vec<Option<khronos_egl::Surface>> = self.wl_views.iter().map(|w| w.egl_surf).collect();
            self.core
                .refresh(snap, &mut || make_any_current(egl, &surfs), &mut actions);
        }
        for vi in actions.resized_views.drain(..) {
            if let (Some(c), Some(wl)) = (self.core.views.get(vi), self.wl_views.get(vi)) {
                let (sw, sh) = c.layout.screen_size();
                wl.layer.set_size(sw as u32, sh as u32);
                wl.layer.commit();
            }
        }
        self.process_actions(actions);
    }

    fn process_actions(&mut self, mut actions: CoreActions) {
        for a in &actions.wm_actions {
            self.perform_wm_action(a);
        }
        if let Some(shape) = actions.cursor {
            self.set_cursor(shape);
        }
        if actions.reposition_all {
            let pos = self.core.settings.position;
            let zone = self.core.exclusive_zone();
            for vi in 0..self.core.views.len() {
                let (sw, sh) = self.core.views[vi].layout.screen_size();
                let wl = &self.wl_views[vi];
                wl.layer.set_anchor(anchor_for(pos));
                wl.layer.set_size(sw as u32, sh as u32);
                wl.layer.set_exclusive_zone(zone);
                wl.layer.commit();
                if self.core.views[vi].configured {
                    if let Err(e) = self.ensure_egl(vi) {
                        eprintln!("EGL: {e}");
                    }
                }
            }
        } else if actions.exclusive_zone_changed {
            let zone = self.core.exclusive_zone();
            for wl in &self.wl_views {
                wl.layer.set_exclusive_zone(zone);
                wl.layer.commit();
            }
        }
        if actions.sync_effects {
            self.sync_effects();
        }
        if actions.open_app_menu && !desktop::open_app_menu(self.core.desktop_env) {
            let apps: Vec<(String, String, String)> = self
                .core
                .catalog
                .visible()
                .into_iter()
                .map(|a| (a.id.clone(), a.name.replace('\n', " "), a.icon.clone()))
                .collect();
            let catalog = self.core.catalog.clone();
            let prompt = crate::i18n::tr(crate::i18n::Msg::Applications).to_string();
            std::thread::spawn(move || {
                if let Some(id) = desktop::pick_app(&apps, &prompt) {
                    if let Some(app) = catalog.get(&id) {
                        model::launch(app, None);
                    }
                }
            });
        }
        if let Some((apps, prompt)) = actions.spawn_add_picker.take() {
            let tx = self.add_tx.clone();
            std::thread::spawn(move || {
                let res = desktop::pick_app(&apps, &prompt);
                let _ = tx.send(res);
            });
        }
        if let Some((vi, dur)) = actions.menu_close_timer {
            let _ = self
                .loop_handle
                .insert_source(Timer::from_duration(dur), move |_, _, app: &mut WaylandApp| {
                    if let Some(v) = app.core.views.get_mut(vi) {
                        if v.menu_close_at.is_some_and(|t| Instant::now() >= t) && v.layout.pointer.is_none() {
                            v.menu = None;
                            v.menu_close_at = None;
                        }
                    }
                    let mut a2 = CoreActions::default();
                    app.core.menu_released(&mut a2);
                    app.process_actions(a2);
                    TimeoutAction::Drop
                });
        }
        for addr in actions.need_thumbs {
            self.request_window_thumb(&addr);
        }
        for d in actions.wake_after {
            self.schedule_wake(d);
        }
        if actions.refresh_requested {
            self.refresh();
        }
        if actions.redraw_all {
            for vi in 0..self.core.views.len() {
                self.request_redraw(vi);
            }
        } else {
            for vi in actions.redraw_views {
                self.request_redraw(vi);
            }
        }
    }

    fn ensure_view_for(&mut self, output: &wl_output::WlOutput) {
        if self.wl_views.iter().any(|v| &v.output == output) {
            return;
        }
        let Some(info) = self.output_state.info(output) else {
            dbg_log("output without info yet");
            return;
        };
        dbg_log(&format!(
            "output id={} name={:?} logical_size={:?} scale={}",
            info.id, info.name, info.logical_size, info.scale_factor
        ));
        let Some(name) = info.name.clone() else { return };
        if !self.core.accepts_output(&name) {
            return;
        }
        let out_size = info.logical_size.unwrap_or((1600, 1000));
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface.clone(),
            Layer::Top,
            Some(namespace()),
            Some(output),
        );
        layer.set_anchor(anchor_for(self.core.settings.position));
        layer.set_exclusive_zone(self.core.exclusive_zone());
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);

        let snap = self.wm_snapshot();
        let is_empty = snap.empty_monitors.contains(&name);
        let view_core = self
            .core
            .make_view_core(name, out_size, info.scale_factor.max(1) as f32, is_empty);
        let (sw, sh) = view_core.layout.screen_size();
        layer.set_size(sw as u32, sh as u32);
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&surface, &self.qh, ()));
        let frac = self
            .frac_mgr
            .as_ref()
            .map(|m| m.get_fractional_scale(&surface, &self.qh, ViewId(self.core.views.len())));
        layer.commit();

        self.core.views.push(view_core);
        self.wl_views.push(WlView {
            output: output.clone(),
            layer,
            viewport,
            _frac: frac,
            egl_win: std::ptr::null_mut(),
            egl_surf: None,
            int_scale: info.scale_factor.max(1),
            frame_pending: false,
            kwin_blur: None,
            kwin_blur_sig: None,
        });
    }

    fn remove_view_for(&mut self, output: &wl_output::WlOutput) {
        if let Some(i) = self.wl_views.iter().position(|v| &v.output == output) {
            let c = self.core.views.remove(i);
            let wl = self.wl_views.remove(i);
            self.destroy_view(c, wl);
        }
    }

    fn destroy_view(&mut self, mut c: ViewCore, mut wl: WlView) {
        let egl = &self.egl;
        let surf = wl.egl_surf;
        self.core
            .release_view_gl(&mut c, &mut || surf.is_some_and(|s| egl.make_current(s).is_ok()));
        if let Some(b) = wl.kwin_blur.take() {
            b.release();
        }
        if let Some(s) = wl.egl_surf {
            self.egl.destroy_surface(s);
        }
        if !wl.egl_win.is_null() {
            unsafe {
                wayland_sys::ffi_dispatch!(
                    wayland_sys::egl::wayland_egl_handle(),
                    wl_egl_window_destroy,
                    wl.egl_win as *mut _
                );
            }
        }
    }

    fn ensure_egl(&mut self, vi: usize) -> Result<()> {
        let (w, h, scale, int_scale, has_vp) = {
            let c = &self.core.views[vi];
            let wl = &self.wl_views[vi];
            let (w, h) = c.layout.screen_size();
            (w, h, c.scale, wl.int_scale, wl.viewport.is_some())
        };
        let (bw, bh) = if has_vp {
            ((w * scale).round() as i32, (h * scale).round() as i32)
        } else {
            (w as i32 * int_scale, h as i32 * int_scale)
        };
        {
            let wl = &self.wl_views[vi];
            if let Some(vp) = &wl.viewport {
                vp.set_destination(w as i32, h as i32);
            } else {
                wl.layer.wl_surface().set_buffer_scale(int_scale);
            }
        }
        if self.wl_views[vi].egl_win.is_null() {
            let proxy = self.wl_views[vi].layer.wl_surface().id().as_ptr();
            let win = unsafe {
                wayland_sys::ffi_dispatch!(
                    wayland_sys::egl::wayland_egl_handle(),
                    wl_egl_window_create,
                    proxy,
                    bw,
                    bh
                )
            };
            if win.is_null() {
                return Err(anyhow!("wl_egl_window_create failed"));
            }
            let surf = unsafe { self.egl.create_surface(win as *mut c_void)? };
            self.wl_views[vi].egl_win = win as *mut c_void;
            self.wl_views[vi].egl_surf = Some(surf);
            self.core.views[vi].buf = (bw, bh);
            self.egl.make_current(surf)?;
            self.egl.set_swap_interval0();
            if self.core.gfx.is_none() {
                let egl = &self.egl;
                let gl = unsafe { glow::Context::from_loader_function(|n| egl.proc_address(n)) };
                self.core.init_gfx_if_needed(gl)?;
                let surfs: Vec<Option<khronos_egl::Surface>> = self.wl_views.iter().map(|w| w.egl_surf).collect();
                self.core.sync_icons(&mut || make_any_current(egl, &surfs));
            }
        } else if self.core.views[vi].buf != (bw, bh) {
            unsafe {
                wayland_sys::ffi_dispatch!(
                    wayland_sys::egl::wayland_egl_handle(),
                    wl_egl_window_resize,
                    self.wl_views[vi].egl_win as *mut _,
                    bw,
                    bh,
                    0,
                    0
                );
            }
            self.core.views[vi].buf = (bw, bh);
            self.core.views[vi].backdrop_stale = true;
        }
        Ok(())
    }

    fn sync_effects(&mut self) {
        if self.effects_pending || self.hypr.is_none() {
            return;
        }
        let wanted = effects::render(
            &namespace(),
            self.core.settings.blur_dock,
            self.core.settings.blur_overview,
        );
        let disk = std::fs::read_to_string(effects::conf_path()).ok();
        if effects::plan(disk.as_deref(), &wanted) == effects::Plan::Nothing {
            return;
        }
        self.effects_pending = true;
        let mut wait = effects::DEBOUNCE;
        if let Some(t) = self.effects_reloaded {
            wait = wait.max(effects::MIN_RELOAD_GAP.saturating_sub(t.elapsed()));
        }
        let _ = self
            .loop_handle
            .insert_source(Timer::from_duration(wait), |_, _, app: &mut WaylandApp| {
                app.apply_effects();
                TimeoutAction::Drop
            });
    }

    fn apply_effects(&mut self) {
        self.effects_pending = false;
        let wanted = effects::render(
            &namespace(),
            self.core.settings.blur_dock,
            self.core.settings.blur_overview,
        );
        let path = effects::conf_path();
        let disk = std::fs::read_to_string(&path).ok();
        let plan = effects::plan(disk.as_deref(), &wanted);
        if plan == effects::Plan::Nothing {
            return;
        }
        if let Err(e) = effects::write_atomic(&path, &wanted) {
            eprintln!("glassdock: cannot write {}: {e}", path.display());
            return;
        }
        if plan == effects::Plan::WriteAndReload {
            if let Some(h) = self.hypr.clone() {
                self.effects_reloaded = Some(Instant::now());
                dbg_log("effects: reload Hyprland");
                std::thread::spawn(move || {
                    let _ = h.request("/reload");
                });
            }
        }
    }

    fn update_kwin_blur(&mut self, vi: usize) {
        let Some(mgr) = self.kwin_blur_mgr.as_ref() else {
            return;
        };
        let c = &mut self.core.views[vi];
        let wl = &mut self.wl_views[vi];
        let surface = wl.layer.wl_surface();
        if self.core.settings.blur_dock && self.core.settings.bg_opacity > 0.02 && c.layout.reveal >= 0.02 {
            let pg = c.layout.panel_geom();
            let r = map_rect(c.layout.pos, [pg.left, pg.top, pg.width, pg.height], c.layout.h);
            let rect = (
                r[0].round() as i32,
                r[1].round() as i32,
                r[2].round().max(1.0) as i32,
                r[3].round().max(1.0) as i32,
            );
            if wl.kwin_blur_sig != Some(rect) {
                let blur = wl.kwin_blur.get_or_insert_with(|| mgr.create(surface, &self.qh, ()));
                if let Ok(reg) = Region::new(&self.compositor) {
                    reg.add(rect.0, rect.1, rect.2, rect.3);
                    blur.set_region(Some(reg.wl_region()));
                    blur.commit();
                }
                wl.kwin_blur_sig = Some(rect);
            }
        } else if wl.kwin_blur_sig.is_some() {
            if let Some(blur) = wl.kwin_blur.take() {
                blur.release();
            }
            mgr.unset(surface);
            wl.kwin_blur_sig = None;
        }
    }

    fn request_window_thumb(&mut self, address: &str) {
        let Some(mgr) = self.toplevel_export.as_ref() else {
            return;
        };
        if !self.core.thumb_should_request(address) {
            return;
        }
        let Some(handle) = preview::toplevel_handle(address) else {
            return;
        };
        self.core.thumbs_in_flight.insert(address.to_string());
        let data = WinCaptureData {
            address: address.to_string(),
            st: Mutex::new(CapState {
                fmt: None,
                w: 0,
                h: 0,
                stride: 0,
                y_invert: false,
                buf: None,
            }),
        };
        mgr.capture_toplevel(0, handle, &self.qh, data);
    }

    /// Subscribes to Hyprland's event socket (socket2).
    fn connect_hypr_events(&mut self) -> Result<()> {
        let Some(h) = self.hypr.as_ref() else {
            return Ok(());
        };
        let stream = h.event_stream()?;
        self.parser = model::EventParser::new();
        self.hypr_connected_at = Instant::now();
        self.loop_handle
            .insert_source(
                Generic::new(stream, Interest::READ, Mode::Level),
                |_, stream, app: &mut WaylandApp| {
                    let mut buf = [0u8; 8192];
                    loop {
                        match unsafe { stream.get_mut() }.read(&mut buf) {
                            Ok(n) if n > 0 => app.on_hypr_data(&buf[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(PostAction::Continue),
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            Ok(_) | Err(_) => {
                                app.on_hypr_events_lost();
                                return Ok(PostAction::Remove);
                            }
                        }
                    }
                },
            )
            .map_err(|e| anyhow!("event source: {e}"))?;
        Ok(())
    }

    /// The event stream ended. Hyprland also drops subscribers that fall behind, so this does
    /// not mean that the session is over: only quit when its socket no longer accepts anyone.
    fn on_hypr_events_lost(&mut self) {
        if self.hypr_connected_at.elapsed() < Duration::from_secs(1) {
            self.schedule_hypr_reconnect();
        } else {
            self.reconnect_hypr_events();
        }
    }

    fn schedule_hypr_reconnect(&mut self) {
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(500)),
            |_, _, app: &mut WaylandApp| {
                app.reconnect_hypr_events();
                TimeoutAction::Drop
            },
        );
    }

    fn reconnect_hypr_events(&mut self) {
        match self.connect_hypr_events() {
            Ok(()) => {
                eprintln!("Hyprland event stream lost; reconnected");
                // catch up with whatever happened while disconnected
                self.on_hypr_config_reloaded();
                self.schedule_refresh();
            }
            Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(model::compositor_gone) => {
                self.core.quit = true;
            }
            Err(e) => {
                eprintln!("Hyprland event stream lost; retrying: {e}");
                self.schedule_hypr_reconnect();
            }
        }
    }

    fn on_hypr_config_reloaded(&mut self) {
        let hypr_txt = self.hypr.as_ref().and_then(|h| h.active_border_text());
        let mut actions = CoreActions::default();
        self.core.sync_accent(hypr_txt.as_deref(), true, true, &mut actions);
        self.process_actions(actions);
        self.sync_effects();
    }

    fn on_hypr_data(&mut self, data: &[u8]) {
        let names = self.parser.push(data);
        if names.iter().any(|n| n == "configreloaded") {
            self.on_hypr_config_reloaded();
        }
        if names.iter().any(|n| model::EventParser::is_relevant(n)) {
            self.schedule_refresh();
        }
    }

    fn request_redraw(&mut self, vi: usize) {
        if vi >= self.core.views.len() || !self.core.views[vi].configured {
            return;
        }
        if self.wl_views[vi].frame_pending {
            self.core.views[vi].dirty = true;
        } else {
            self.draw(vi);
        }
    }

    fn schedule_wake(&mut self, d: Duration) {
        let _ = self
            .loop_handle
            .insert_source(Timer::from_duration(d), |_, _, app: &mut WaylandApp| {
                for vi in 0..app.core.views.len() {
                    app.request_redraw(vi);
                }
                TimeoutAction::Drop
            });
    }

    fn start_capture(&mut self, vi: usize) {
        let Some(mgr) = self.screencopy.clone() else {
            self.core.views[vi].backdrop_stale = false;
            return;
        };
        let v = &mut self.core.views[vi];
        if v.capturing {
            return;
        }
        v.capturing = true;
        dbg_log(&format!("capture started on {}", v.name));
        let (ow, oh) = v.out_size;
        let (w, h) = (v.layout.screen_size().0 as i32, v.layout.screen_size().1 as i32);
        let (x, y) = match v.layout.pos {
            Position::Bottom => ((ow - w) / 2, oh - h),
            Position::Top => ((ow - w) / 2, 0),
            Position::Left => (0, (oh - h) / 2),
            Position::Right => (ow - w, (oh - h) / 2),
        };
        let data = CaptureData {
            view: vi,
            st: Mutex::new(CapState {
                fmt: None,
                w: 0,
                h: 0,
                stride: 0,
                y_invert: false,
                buf: None,
            }),
        };
        mgr.capture_output_region(0, &self.wl_views[vi].output, x, y, w, h, &self.qh, data);
    }

    fn draw(&mut self, vi: usize) {
        if vi >= self.core.views.len() || !self.core.views[vi].configured || self.core.gfx.is_none() {
            return;
        }
        if !self.make_current(vi) {
            return;
        }
        let now = Instant::now();
        let can_capture = self.screencopy.is_some();
        let mut actions = CoreActions::default();
        let step = self.core.begin_draw(vi, now, can_capture, &mut actions);
        for addr in step.need_thumbs {
            self.request_window_thumb(&addr);
        }
        if step.revealed_for_accent {
            let hypr_txt = self.hypr.as_ref().and_then(|h| h.active_border_text());
            let mut a2 = CoreActions::default();
            self.core.sync_accent(hypr_txt.as_deref(), true, false, &mut a2);
        }
        if step.start_capture {
            self.start_capture(vi);
        }
        if let Some(rects) = step.input_rects {
            if let Ok(r) = Region::new(&self.compositor) {
                for &(x, y, w, h) in &rects {
                    r.add(x, y, w.max(1), h.max(1));
                }
                self.wl_views[vi]
                    .layer
                    .wl_surface()
                    .set_input_region(Some(r.wl_region()));
            }
        }
        let has_compositor_blur = (self.hypr.is_some()
            && (self.core.settings.blur_dock || self.core.settings.live_glass))
            || (self.kwin_blur_mgr.is_some() && self.core.settings.blur_dock);
        self.core.render_view(vi, now, has_compositor_blur);
        self.update_kwin_blur(vi);

        self.core.views[vi].draws += 1;
        self.core.total_draws += 1;
        self.core.views[vi].busy = step.busy;

        let surface = self.wl_views[vi].layer.wl_surface().clone();
        if step.busy || self.core.views[vi].dirty {
            self.core.views[vi].dirty = false;
            self.wl_views[vi].frame_pending = true;
            surface.frame(&self.qh, surface.clone());
        } else {
            self.wl_views[vi].frame_pending = false;
        }
        if let Some(s) = self.wl_views[vi].egl_surf {
            let _ = self.egl.swap(s);
        }
        if let Some(w) = step.hold_wake {
            self.schedule_wake(w);
        }
    }

    fn set_cursor(&self, shape: CursorShape) {
        if let Some(dev) = &self.cursor_dev {
            let s = match shape {
                CursorShape::Default => wp_cursor_shape_device_v1::Shape::Default,
                CursorShape::Pointer => wp_cursor_shape_device_v1::Shape::Pointer,
                CursorShape::Grabbing => wp_cursor_shape_device_v1::Shape::Grabbing,
            };
            dev.set_shape(self.cursor_serial, s);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Wayland handlers
// ---------------------------------------------------------------------------------------------

impl CompositorHandler for WaylandApp {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(vi) = self.view_idx_by_surface(surface) {
            if self.wl_views[vi].viewport.is_none() {
                self.wl_views[vi].int_scale = new_factor.max(1);
                self.core.views[vi].scale = new_factor.max(1) as f32;
                if self.core.views[vi].configured {
                    let _ = self.ensure_egl(vi);
                    self.request_redraw(vi);
                }
            }
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _time: u32) {
        if let Some(vi) = self.view_idx_by_surface(surface) {
            self.wl_views[vi].frame_pending = false;
            if self.core.views[vi].busy || self.core.views[vi].dirty {
                self.draw(vi);
            }
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.ensure_view_for(&output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.ensure_view_for(&output);
        if let Some(info) = self.output_state.info(&output) {
            if let Some(vi) = self.wl_views.iter().position(|v| v.output == output) {
                if let Some(ls) = info.logical_size {
                    if ls != self.core.views[vi].out_size {
                        self.core.views[vi].out_size = ls;
                        self.core.views[vi].layout.max_w = along_len(self.core.views[vi].layout.pos, ls);
                        self.refresh_scheduled = false;
                        self.refresh();
                    }
                }
            }
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.remove_view_for(&output);
    }
}

impl LayerShellHandler for WaylandApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(i) = self
            .wl_views
            .iter()
            .position(|v| v.layer.wl_surface() == layer.wl_surface())
        {
            let c = self.core.views.remove(i);
            let wl = self.wl_views.remove(i);
            self.destroy_view(c, wl);
        }
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _c: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(vi) = self
            .wl_views
            .iter()
            .position(|v| v.layer.wl_surface() == layer.wl_surface())
        else {
            return;
        };
        self.core.views[vi].configured = true;
        if let Err(e) = self.ensure_egl(vi) {
            eprintln!("EGL: {e}");
            return;
        }
        self.core.views[vi].dirty = true;
        self.draw(vi);
    }
}

impl SeatHandler for WaylandApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.wl_seat.is_none() {
            self.wl_seat = Some(seat);
        }
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        dbg_log(&format!("new_capability {cap:?}"));
        if self.wl_seat.is_none() {
            self.wl_seat = Some(seat.clone());
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat_state.get_pointer(qh, &seat) {
                if let Some(m) = &self.cursor_mgr {
                    self.cursor_dev = Some(m.get_pointer(&p, qh, ()));
                }
                self.pointer = Some(p);
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
            self.cursor_dev = None;
            self.core.press = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.wl_seat.as_ref() == Some(&seat) {
            self.wl_seat = None;
        }
    }
}

impl PointerHandler for WaylandApp {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for ev in events {
            let Some(vi) = self.view_idx_by_surface(&ev.surface) else {
                continue;
            };
            let pos = (ev.position.0 as f32, ev.position.1 as f32);
            let mut actions = CoreActions::default();
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    self.cursor_serial = serial;
                    self.core.pointer_enter(vi, pos, &mut actions);
                }
                PointerEventKind::Leave { .. } => {
                    self.core.pointer_leave(vi, &mut actions);
                }
                PointerEventKind::Motion { .. } => {
                    self.core.pointer_motion(vi, pos, &mut actions);
                }
                PointerEventKind::Press { button, .. } => {
                    self.core.pointer_press(vi, pos, button, &mut actions);
                }
                PointerEventKind::Release { button, .. } => {
                    self.core.pointer_release(vi, pos, button, &mut actions);
                }
                _ => {}
            }
            self.process_actions(actions);
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, CaptureData> for WaylandApp {
    #[allow(clippy::collapsible_match)]
    fn event(
        app: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        data: &CaptureData,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        let mut st = data.st.lock().unwrap();
        match event {
            Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(f) = format {
                    if st.fmt.is_none() || f == wl_shm::Format::Xrgb8888 {
                        st.fmt = Some(f);
                        st.w = width;
                        st.h = height;
                        st.stride = stride;
                    }
                }
            }
            Event::Flags { flags } => {
                if let WEnum::Value(f) = flags {
                    st.y_invert = f.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
                }
            }
            Event::BufferDone => {
                let size = (st.stride * st.h) as usize;
                match (st.fmt, capture::alloc(size)) {
                    (Some(fmt), Ok(shm)) => {
                        use std::os::fd::AsFd;
                        let pool = app.shm.create_pool(shm.fd.as_fd(), size as i32, qh, ());
                        let buf = pool.create_buffer(0, st.w as i32, st.h as i32, st.stride as i32, fmt, qh, ());
                        frame.copy(&buf);
                        st.buf = Some((shm, buf, pool));
                    }
                    _ => {
                        frame.destroy();
                        drop(st);
                        let mut actions = CoreActions::default();
                        let egl = &app.egl;
                        let surfs: Vec<Option<khronos_egl::Surface>> =
                            app.wl_views.iter().map(|w| w.egl_surf).collect();
                        app.core.capture_done(
                            data.view,
                            None,
                            &mut |vi| {
                                surfs
                                    .get(vi)
                                    .and_then(|s| *s)
                                    .is_some_and(|s| egl.make_current(s).is_ok())
                            },
                            &mut actions,
                        );
                        app.process_actions(actions);
                    }
                }
            }
            Event::Ready { .. } => {
                let result = st.buf.as_ref().and_then(|(shm, _, _)| {
                    st.fmt
                        .and_then(|f| {
                            capture::to_rgba(
                                f,
                                st.w as usize,
                                st.h as usize,
                                st.stride as usize,
                                &shm.map[..],
                                st.y_invert,
                            )
                        })
                        .map(|px| (px, st.w as i32, st.h as i32))
                });
                if let Some((_, b, p)) = st.buf.take() {
                    b.destroy();
                    p.destroy();
                }
                frame.destroy();
                drop(st);
                let mut actions = CoreActions::default();
                let egl = &app.egl;
                let surfs: Vec<Option<khronos_egl::Surface>> = app.wl_views.iter().map(|w| w.egl_surf).collect();
                app.core.capture_done(
                    data.view,
                    result,
                    &mut |vi| {
                        surfs
                            .get(vi)
                            .and_then(|s| *s)
                            .is_some_and(|s| egl.make_current(s).is_ok())
                    },
                    &mut actions,
                );
                app.process_actions(actions);
            }
            Event::Failed => {
                if let Some((_, b, p)) = st.buf.take() {
                    b.destroy();
                    p.destroy();
                }
                frame.destroy();
                drop(st);
                let mut actions = CoreActions::default();
                let egl = &app.egl;
                let surfs: Vec<Option<khronos_egl::Surface>> = app.wl_views.iter().map(|w| w.egl_surf).collect();
                app.core.capture_done(
                    data.view,
                    None,
                    &mut |vi| {
                        surfs
                            .get(vi)
                            .and_then(|s| *s)
                            .is_some_and(|s| egl.make_current(s).is_ok())
                    },
                    &mut actions,
                );
                app.process_actions(actions);
            }
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ViewId> for WaylandApp {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        data: &ViewId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let vi = data.0;
            if let Some(v) = app.core.views.get_mut(vi) {
                v.scale = scale as f32 / 120.0;
                if v.configured {
                    let _ = app.ensure_egl(vi);
                    app.core.views[vi].backdrop_stale = true;
                    app.request_redraw(vi);
                }
            }
        }
    }
}

impl Dispatch<WpCursorShapeDeviceV1, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeDeviceV1,
        _: wp_cursor_shape_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<HyprlandToplevelExportFrameV1, WinCaptureData> for WaylandApp {
    #[allow(clippy::collapsible_match)]
    fn event(
        app: &mut Self,
        frame: &HyprlandToplevelExportFrameV1,
        event: hyprland_toplevel_export_frame_v1::Event,
        data: &WinCaptureData,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use hyprland_toplevel_export_frame_v1::Event;
        let mut st = data.st.lock().unwrap();
        match event {
            Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(f) = format {
                    if st.fmt.is_none() || f == wl_shm::Format::Xrgb8888 {
                        st.fmt = Some(f);
                        st.w = width;
                        st.h = height;
                        st.stride = stride;
                    }
                }
            }
            Event::Flags { flags } => {
                if let WEnum::Value(f) = flags {
                    st.y_invert = f.contains(hyprland_toplevel_export_frame_v1::Flags::YInvert);
                }
            }
            Event::BufferDone => {
                let size = (st.stride * st.h) as usize;
                match (st.fmt, capture::alloc(size)) {
                    (Some(fmt), Ok(shm)) => {
                        use std::os::fd::AsFd;
                        let pool = app.shm.create_pool(shm.fd.as_fd(), size as i32, qh, ());
                        let buf = pool.create_buffer(0, st.w as i32, st.h as i32, st.stride as i32, fmt, qh, ());
                        frame.copy(&buf, 1);
                        st.buf = Some((shm, buf, pool));
                    }
                    _ => {
                        frame.destroy();
                        drop(st);
                        let mut actions = CoreActions::default();
                        let egl = &app.egl;
                        let surfs: Vec<Option<khronos_egl::Surface>> =
                            app.wl_views.iter().map(|w| w.egl_surf).collect();
                        app.core.thumb_capture_done(
                            &data.address,
                            None,
                            &mut || make_any_current(egl, &surfs),
                            &mut actions,
                        );
                        app.process_actions(actions);
                    }
                }
            }
            Event::Ready { .. } => {
                let result = st.buf.as_ref().and_then(|(shm, _, _)| {
                    st.fmt.and_then(|f| {
                        capture::to_rgba_thumbnail(
                            f,
                            st.w as usize,
                            st.h as usize,
                            st.stride as usize,
                            &shm.map[..],
                            st.y_invert,
                            preview::THUMB_MAX_SIDE,
                        )
                    })
                });
                if let Some((_, b, p)) = st.buf.take() {
                    b.destroy();
                    p.destroy();
                }
                frame.destroy();
                drop(st);
                let mut actions = CoreActions::default();
                let egl = &app.egl;
                let surfs: Vec<Option<khronos_egl::Surface>> = app.wl_views.iter().map(|w| w.egl_surf).collect();
                app.core.thumb_capture_done(
                    &data.address,
                    result,
                    &mut || make_any_current(egl, &surfs),
                    &mut actions,
                );
                app.process_actions(actions);
            }
            Event::Failed => {
                if let Some((_, b, p)) = st.buf.take() {
                    b.destroy();
                    p.destroy();
                }
                frame.destroy();
                drop(st);
                let mut actions = CoreActions::default();
                let egl = &app.egl;
                let surfs: Vec<Option<khronos_egl::Surface>> = app.wl_views.iter().map(|w| w.egl_surf).collect();
                app.core
                    .thumb_capture_done(&data.address, None, &mut || make_any_current(egl, &surfs), &mut actions);
                app.process_actions(actions);
            }
            _ => {}
        }
    }
}

// ---- wlr-foreign-toplevel-management-v1 ----

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for WaylandApp {
    event_created_child!(WaylandApp, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())
    ]);

    fn event(
        app: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            app.wlr_tracker.add(toplevel);
        }
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        match event {
            Event::Title { title } => {
                if let Some(t) = app.wlr_tracker.get_mut(handle) {
                    t.pending_title = Some(title);
                }
            }
            Event::AppId { app_id } => {
                if let Some(t) = app.wlr_tracker.get_mut(handle) {
                    t.pending_app_id = Some(app_id);
                }
            }
            Event::OutputEnter { output } => {
                if let Some(t) = app.wlr_tracker.get_mut(handle) {
                    t.outputs.insert(output.id().protocol_id());
                }
            }
            Event::OutputLeave { output } => {
                if let Some(t) = app.wlr_tracker.get_mut(handle) {
                    t.outputs.remove(&output.id().protocol_id());
                }
            }
            Event::State { state } => {
                let mut activated = false;
                let mut minimized = false;
                for chunk in state.chunks_exact(4) {
                    let v = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    if v == zwlr_foreign_toplevel_handle_v1::State::Activated as u32 {
                        activated = true;
                    } else if v == zwlr_foreign_toplevel_handle_v1::State::Minimized as u32 {
                        minimized = true;
                    }
                }
                if let Some(t) = app.wlr_tracker.get_mut(handle) {
                    t.pending_activated = Some(activated);
                    t.pending_minimized = Some(minimized);
                }
            }
            Event::Done => {
                app.wlr_tracker.commit(handle);
                app.schedule_refresh();
            }
            Event::Closed => {
                app.wlr_tracker.remove(handle);
                handle.destroy();
                app.schedule_refresh();
            }
            _ => {}
        }
    }
}

// ---- org_kde_plasma_window_management ----

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        mgr: &OrgKdePlasmaWindowManagement,
        event: org_kde_plasma_window_management::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use org_kde_plasma_window_management::Event;
        match event {
            Event::Window { id } if mgr.version() < 13 => {
                let w = mgr.get_window(id, qh, ());
                app.plasma_tracker.add(w);
            }
            Event::WindowWithUuid { uuid, .. } if mgr.version() >= 13 => {
                let w = mgr.get_window_by_uuid(uuid, qh, ());
                app.plasma_tracker.add(w);
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        handle: &OrgKdePlasmaWindow,
        event: org_kde_plasma_window::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use org_kde_plasma_window::Event;
        match event {
            Event::TitleChanged { title } => {
                app.plasma_tracker.set_title(handle, title);
                app.schedule_refresh();
            }
            Event::AppIdChanged { app_id } => {
                app.plasma_tracker.set_app_id(handle, app_id);
                app.schedule_refresh();
            }
            Event::StateChanged { flags } => {
                app.plasma_tracker.set_state(handle, flags);
                app.schedule_refresh();
            }
            Event::Geometry { width, height, .. } => {
                app.plasma_tracker.set_geometry(handle, width, height);
            }
            Event::Unmapped => {
                app.plasma_tracker.remove(handle);
                if handle.version() >= 4 {
                    handle.destroy();
                }
                app.schedule_refresh();
            }
            _ => {}
        }
    }
}

// ---- ext-foreign-toplevel-list-v1 ----

impl Dispatch<ExtForeignToplevelListV1, ()> for WaylandApp {
    event_created_child!(WaylandApp, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ())
    ]);

    fn event(
        app: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            app.ext_tracker.add(toplevel);
        }
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        match event {
            Event::Title { title } => {
                if let Some(t) = app.ext_tracker.get_mut(handle) {
                    t.pending_title = Some(title);
                }
            }
            Event::AppId { app_id } => {
                if let Some(t) = app.ext_tracker.get_mut(handle) {
                    t.pending_app_id = Some(app_id);
                }
            }
            Event::Done => {
                app.ext_tracker.commit(handle);
                app.schedule_refresh();
            }
            Event::Closed => {
                app.ext_tracker.remove(handle);
                handle.destroy();
                app.schedule_refresh();
            }
            _ => {}
        }
    }
}

delegate_noop!(WaylandApp: ignore wl_shm::WlShm);
delegate_noop!(WaylandApp: ignore wl_shm_pool::WlShmPool);
delegate_noop!(WaylandApp: ignore wl_buffer::WlBuffer);
delegate_noop!(WaylandApp: ignore ZwlrScreencopyManagerV1);
delegate_noop!(WaylandApp: ignore HyprlandToplevelExportManagerV1);
delegate_noop!(WaylandApp: ignore WpFractionalScaleManagerV1);
delegate_noop!(WaylandApp: ignore WpViewporter);
delegate_noop!(WaylandApp: ignore WpViewport);
delegate_noop!(WaylandApp: ignore WpCursorShapeManagerV1);
delegate_noop!(WaylandApp: ignore OrgKdeKwinBlurManager);
delegate_noop!(WaylandApp: ignore OrgKdeKwinBlur);

delegate_compositor!(WaylandApp);
delegate_output!(WaylandApp);
delegate_seat!(WaylandApp);
delegate_pointer!(WaylandApp);
delegate_layer!(WaylandApp);
delegate_registry!(WaylandApp);

impl ProvidesRegistryState for WaylandApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}
