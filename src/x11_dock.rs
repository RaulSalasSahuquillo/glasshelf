//! X11 / XWayland dock backend (pure-Rust `x11rb` + runtime `libX11` for EGL + GLES 3).
//!
//! Works across GNOME (X11 & Wayland/XWayland), KDE Plasma X11, Cinnamon, MATE, XFCE,
//! Budgie, LXQt, i3, bspwm, Openbox, AwesomeWM, and any EWMH-compliant window manager.
use crate::config::{self, Position};
use crate::core::{dbg_log, CoreActions, DockCore, ViewCore, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::desktop;
use crate::dock::map_rect;
use crate::gfx;
use crate::gnome_bridge::GnomeBridge;
use crate::model;
use crate::preview;
use crate::wm::{CursorShape, WmAction, WmSnapshot};
use crate::x11_egl::XlibDisplay;
use crate::x11_wm::{self, Atoms, Cursors, XMonitor};
use anyhow::{anyhow, Result};
use smithay_client_toolkit::reexports::calloop::{
    self,
    generic::Generic,
    timer::{TimeoutAction, Timer},
    EventLoop, Interest, LoopHandle, Mode, PostAction,
};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

struct XView {
    mon: XMonitor,
    win: u32,
    cmap: u32,
    egl_surf: Option<khronos_egl::Surface>,
    kwin_blur_sig: Option<[u32; 4]>,
    geom: (i32, i32, i32, i32), // physical x, y, w, h
}

struct X11App {
    core: DockCore,
    x_views: Vec<XView>,
    conn: RustConnection,
    screen_num: usize,
    root: u32,
    atoms: Atoms,
    visual_id: u32,
    cursors: Cursors,
    _xlib: XlibDisplay,
    egl: gfx::EglCtx,
    loop_handle: LoopHandle<'static, X11App>,
    gnome: Option<GnomeBridge>,
    scale: f32,
    refresh_scheduled: bool,
    frame_timer_armed: bool,
    add_tx: calloop::channel::Sender<Option<String>>,
}

fn button_to_linux(detail: u8) -> Option<u32> {
    match detail {
        1 => Some(BTN_LEFT),
        2 => Some(BTN_MIDDLE),
        3 => Some(BTN_RIGHT),
        _ => None,
    }
}

fn compute_window_geom(pos: Position, mon: &XMonitor, logical_size: (f32, f32), scale: f32) -> (i32, i32, i32, i32) {
    let bw = ((logical_size.0 * scale).round() as i32).max(2);
    let bh = ((logical_size.1 * scale).round() as i32).max(2);
    let (wx, wy) = match pos {
        Position::Bottom => (mon.x + (mon.w - bw) / 2, mon.y + mon.h - bh),
        Position::Top => (mon.x + (mon.w - bw) / 2, mon.y),
        Position::Left => (mon.x, mon.y + (mon.h - bh) / 2),
        Position::Right => (mon.x + mon.w - bw, mon.y + (mon.h - bh) / 2),
    };
    (wx, wy, bw, bh)
}

pub fn run() -> Result<()> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| anyhow!("no X11 connection: {e}"))?;
    let xlib = XlibDisplay::open()?;
    let screen = conn
        .setup()
        .roots
        .get(screen_num)
        .ok_or_else(|| anyhow!("missing X11 screen"))?
        .clone();
    let root = screen.root;
    let atoms = Atoms::intern(&conn)?;
    let argb32 = x11_wm::find_argb32_visuals(&screen);

    let (egl, visual_id) = match unsafe { gfx::EglCtx::new_x11(xlib.as_ptr(), &argb32) } {
        Ok(res) => res,
        Err(first_err) => {
            if model::unforce_mesa_egl() {
                unsafe { gfx::EglCtx::new_x11(xlib.as_ptr(), &argb32)? }
            } else {
                return Err(first_err);
            }
        }
    };
    let visual_id = if visual_id != 0 {
        visual_id
    } else {
        argb32.first().copied().unwrap_or(screen.root_visual)
    };

    let _ = conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    );
    x11_wm::enable_composite_and_randr(&conn, root);
    let cursors = Cursors::load(&conn);
    let scale = x11_wm::query_scale(&conn, root);
    let _ = conn.flush();

    let mut event_loop: EventLoop<X11App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    let (add_tx, add_rx) = calloop::channel::channel::<Option<String>>();

    let mut gnome = GnomeBridge::connect();
    let gnome_fd = gnome.as_mut().and_then(|g| g.stream_mut().try_clone().ok());

    let mut app = X11App {
        core: DockCore::new("x11"),
        x_views: vec![],
        conn,
        screen_num,
        root,
        atoms,
        visual_id,
        cursors,
        _xlib: xlib,
        egl,
        loop_handle: loop_handle.clone(),
        gnome,
        scale,
        refresh_scheduled: false,
        frame_timer_armed: false,
        add_tx,
    };

    // Watch X11 socket
    {
        let raw_fd = app.conn.stream().as_raw_fd();
        // SAFETY: `app.conn` lives inside `X11App` for the entire lifetime of the event loop.
        let bfd = unsafe { BorrowedFd::borrow_raw(raw_fd) };
        let src = Generic::new(bfd, Interest::READ, Mode::Level);
        loop_handle
            .insert_source(src, |_, _, app: &mut X11App| {
                app.drain_x11_events();
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow!("x11 event source: {e}"))?;
    }

    // Watch optional GNOME Shell bridge socket
    if let Some(stream) = gnome_fd {
        let src = Generic::new(stream, Interest::READ, Mode::Level);
        loop_handle
            .insert_source(src, |_, _, app: &mut X11App| {
                let mut dead = false;
                let mut updated = false;
                if let Some(g) = app.gnome.as_mut() {
                    match g.read_events() {
                        Ok(u) => updated = u,
                        Err(_) => dead = true,
                    }
                }
                if dead {
                    app.gnome = None;
                    return Ok(PostAction::Remove);
                }
                if updated {
                    app.schedule_refresh();
                }
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow!("gnome bridge source: {e}"))?;
    }

    // Reload pinned.json, settings.json and .desktop / icons on disk
    loop_handle
        .insert_source(
            Timer::from_duration(Duration::from_secs(2)),
            |_, _, app: &mut X11App| {
                let cstamp = model::Catalog::stamp();
                if cstamp != app.core.catalog_stamp {
                    let egl = &app.egl;
                    let surfs: Vec<Option<khronos_egl::Surface>> = app.x_views.iter().map(|v| v.egl_surf).collect();
                    app.core.reload_catalog(&mut || make_any_current(egl, &surfs));
                    app.refresh();
                }
                if app.core.pinned.reload_if_changed() {
                    app.refresh();
                }
                let stamp = config::Settings::stamp();
                if stamp != app.core.settings_stamp {
                    let mut actions = CoreActions::default();
                    app.core.reload_settings(None, &mut actions);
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
        .insert_source(add_rx, |ev, _, app: &mut X11App| {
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
                .insert_source(src, |_, l, app: &mut X11App| {
                    while let Ok((mut s, _)) = unsafe { l.get_mut() }.accept() {
                        let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
                        let mut line = String::new();
                        let mut b = [0u8; 256];
                        if let Ok(n) = s.read(&mut b) {
                            line.push_str(&String::from_utf8_lossy(&b[..n]));
                        }
                        let mut actions = CoreActions::default();
                        let reply = {
                            let egl = &app.egl;
                            let surfs: Vec<Option<khronos_egl::Surface>> =
                                app.x_views.iter().map(|v| v.egl_surf).collect();
                            app.core
                                .on_ctl(line.trim(), None, &mut || make_any_current(egl, &surfs), &mut actions)
                        };
                        app.process_actions(actions);
                        let _ = s.write_all(reply.as_bytes());
                    }
                    Ok(PostAction::Continue)
                })
                .map_err(|e| anyhow!("control socket: {e}"))?;
        }
    }

    app.sync_monitors()?;
    {
        let mut actions = CoreActions::default();
        app.core.sync_accent(None, true, false, &mut actions);
    }
    app.refresh();
    for vi in 0..app.core.views.len() {
        app.request_redraw(vi);
    }

    event_loop.run(None, &mut app, |app| {
        if app.core.quit {
            std::process::exit(0);
        }
    })?;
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

impl X11App {
    fn screen(&self) -> &xproto::Screen {
        &self.conn.setup().roots[self.screen_num]
    }

    fn root_size(&self) -> (i32, i32) {
        let s = self.screen();
        (s.width_in_pixels as i32, s.height_in_pixels as i32)
    }

    fn view_idx_by_win(&self, win: u32) -> Option<usize> {
        self.x_views.iter().position(|v| v.win == win)
    }

    fn make_current(&self, vi: usize) -> bool {
        match self.x_views.get(vi).and_then(|v| v.egl_surf) {
            Some(s) => self.egl.make_current(s).is_ok(),
            None => false,
        }
    }

    fn wm_snapshot(&self) -> WmSnapshot {
        if let Some(g) = &self.gnome {
            if let Some(snap) = &g.latest {
                return snap.clone();
            }
        }
        let mons: Vec<XMonitor> = self.x_views.iter().map(|v| v.mon.clone()).collect();
        let own: Vec<u32> = self.x_views.iter().map(|v| v.win).collect();
        x11_wm::query_windows(&self.conn, self.root, &self.atoms, &mons, &own)
    }

    fn perform_wm_action(&mut self, action: &WmAction) {
        let addr = match action {
            WmAction::Focus(a) | WmAction::Minimize(a) | WmAction::Close(a) => a.as_str(),
        };
        if addr.starts_with("gnome:") {
            if let Some(g) = self.gnome.as_mut() {
                let _ = g.perform(action);
            }
        } else {
            x11_wm::perform_action(&self.conn, self.root, &self.atoms, action);
        }
    }

    fn sync_monitors(&mut self) -> Result<()> {
        let screen = self.screen().clone();
        let mons: Vec<XMonitor> = x11_wm::query_monitors(&self.conn, self.root, &screen)
            .into_iter()
            .filter(|m| self.core.accepts_output(&m.name))
            .collect();

        // Remove views whose monitor disappeared or resized/moved significantly.
        let mut i = 0;
        while i < self.x_views.len() {
            let cur = &self.x_views[i].mon;
            if mons.iter().any(|m| m == cur) {
                i += 1;
            } else {
                let c = self.core.views.remove(i);
                let xv = self.x_views.remove(i);
                self.destroy_view(c, xv);
            }
        }

        let snap = self.wm_snapshot();
        for mon in mons {
            if self.x_views.iter().any(|v| v.mon.name == mon.name) {
                continue;
            }
            self.create_view_for(mon, &snap)?;
        }
        Ok(())
    }

    fn create_view_for(&mut self, mon: XMonitor, snap: &WmSnapshot) -> Result<()> {
        let screen = self.screen().clone();
        let out_size = (
            (mon.w as f32 / self.scale).round() as i32,
            (mon.h as f32 / self.scale).round() as i32,
        );
        let is_empty = snap.empty_monitors.contains(&mon.name);
        let mut vc = self
            .core
            .make_view_core(mon.name.clone(), out_size, self.scale, is_empty);
        let (sw, sh) = vc.layout.screen_size();
        let (wx, wy, bw, bh) = compute_window_geom(self.core.settings.position, &mon, (sw, sh), self.scale);

        let mask = EventMask::EXPOSURE
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::POINTER_MOTION
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::STRUCTURE_NOTIFY;
        let (win, cmap) =
            x11_wm::create_argb_window(&self.conn, &screen, self.visual_id, [wx, wy, bw, bh], false, mask)?;
        x11_wm::set_dock_properties(&self.conn, win, &self.atoms)?;
        x11_wm::set_wm_normal_hints_pos_size(&self.conn, win, wx, wy, bw, bh, true)?;
        let zone_px = (self.core.exclusive_zone().max(0) as f32 * self.scale).round() as i32;
        x11_wm::set_strut(
            &self.conn,
            win,
            &self.atoms,
            self.core.settings.position,
            &mon,
            self.root_size(),
            zone_px,
        )?;
        let rects = vc.layout.input_rects_screen();
        let scaled = scale_rects(&rects, self.scale);
        let _ = x11_wm::set_input_shape(&self.conn, win, &scaled);
        self.conn.map_window(win)?;
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new().x(wx).y(wy).width(bw as u32).height(bh as u32),
        );
        self.conn.sync()?;

        let surf = unsafe { self.egl.create_x11_surface(win)? };
        self.egl.make_current(surf)?;
        self.egl.set_swap_interval0();
        if self.core.gfx.is_none() {
            let egl = &self.egl;
            let gl = unsafe { glow::Context::from_loader_function(|n| egl.proc_address(n)) };
            self.core.init_gfx_if_needed(gl)?;
        }

        vc.buf = (bw, bh);
        vc.configured = true;
        vc.dirty = true;
        self.core.views.push(vc);
        self.x_views.push(XView {
            mon,
            win,
            cmap,
            egl_surf: Some(surf),
            kwin_blur_sig: None,
            geom: (wx, wy, bw, bh),
        });
        let surfs: Vec<Option<khronos_egl::Surface>> = self.x_views.iter().map(|v| v.egl_surf).collect();
        let egl = &self.egl;
        self.core.sync_icons(&mut || make_any_current(egl, &surfs));
        Ok(())
    }

    fn destroy_view(&mut self, mut c: ViewCore, xv: XView) {
        let egl = &self.egl;
        let surf = xv.egl_surf;
        self.core
            .release_view_gl(&mut c, &mut || surf.is_some_and(|s| egl.make_current(s).is_ok()));
        if let Some(s) = xv.egl_surf {
            self.egl.destroy_surface(s);
        }
        let _ = self.conn.destroy_window(xv.win);
        let _ = self.conn.free_colormap(xv.cmap);
        let _ = self.conn.flush();
    }

    fn apply_view_geometry(&mut self, vi: usize) {
        let (sw, sh) = self.core.views[vi].layout.screen_size();
        let (wx, wy, bw, bh) =
            compute_window_geom(self.core.settings.position, &self.x_views[vi].mon, (sw, sh), self.scale);
        if self.x_views[vi].geom != (wx, wy, bw, bh) {
            let win = self.x_views[vi].win;
            let _ = x11_wm::set_wm_normal_hints_pos_size(&self.conn, win, wx, wy, bw, bh, true);
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new().x(wx).y(wy).width(bw as u32).height(bh as u32),
            );
            let _ = self.conn.flush();
            self.x_views[vi].geom = (wx, wy, bw, bh);
            self.core.views[vi].buf = (bw, bh);
            self.core.views[vi].backdrop_stale = true;
        }
    }

    fn schedule_refresh(&mut self) {
        if self.refresh_scheduled {
            return;
        }
        self.refresh_scheduled = true;
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(80)),
            |_, _, app: &mut X11App| {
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
            let surfs: Vec<Option<khronos_egl::Surface>> = self.x_views.iter().map(|v| v.egl_surf).collect();
            self.core
                .refresh(snap, &mut || make_any_current(egl, &surfs), &mut actions);
        }
        for vi in actions.resized_views.drain(..) {
            if vi < self.x_views.len() {
                self.apply_view_geometry(vi);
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
            let zone_px = (self.core.exclusive_zone().max(0) as f32 * self.scale).round() as i32;
            let root_size = self.root_size();
            let pos = self.core.settings.position;
            for vi in 0..self.x_views.len() {
                self.apply_view_geometry(vi);
                let xv = &self.x_views[vi];
                let _ = x11_wm::set_strut(&self.conn, xv.win, &self.atoms, pos, &xv.mon, root_size, zone_px);
            }
            let _ = self.conn.flush();
        } else if actions.exclusive_zone_changed {
            let zone_px = (self.core.exclusive_zone().max(0) as f32 * self.scale).round() as i32;
            let root_size = self.root_size();
            let pos = self.core.settings.position;
            for xv in &self.x_views {
                let _ = x11_wm::set_strut(&self.conn, xv.win, &self.atoms, pos, &xv.mon, root_size, zone_px);
            }
            let _ = self.conn.flush();
        }
        if actions.open_app_menu {
            let opened_gnome = self.core.desktop_env == desktop::DesktopEnv::Gnome
                && self.gnome.as_mut().is_some_and(|g| g.open_apps());
            if !opened_gnome && !desktop::open_app_menu(self.core.desktop_env) {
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
                .insert_source(Timer::from_duration(dur), move |_, _, app: &mut X11App| {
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

    fn request_window_thumb(&mut self, address: &str) {
        if !self.core.thumb_should_request(address) {
            return;
        }
        let Some(xid) = x11_wm::parse_xid(address) else {
            return;
        };
        let rgba = x11_wm::capture_window_thumb(&self.conn, xid, preview::THUMB_MAX_SIDE);
        let mut actions = CoreActions::default();
        let egl = &self.egl;
        let surfs: Vec<Option<khronos_egl::Surface>> = self.x_views.iter().map(|v| v.egl_surf).collect();
        self.core
            .thumb_capture_done(address, rgba, &mut || make_any_current(egl, &surfs), &mut actions);
        self.process_actions(actions);
    }

    fn capture_backdrop(&mut self, vi: usize) {
        let v = &mut self.core.views[vi];
        if v.capturing {
            return;
        }
        v.capturing = true;
        let (wx, wy, bw, bh) = self.x_views[vi].geom;
        let allow_root = self.core.settings.auto_hide;
        let rgba = x11_wm::capture_backdrop(&self.conn, self.root, &self.atoms, [wx, wy, bw, bh], allow_root);
        let mut actions = CoreActions::default();
        let egl = &self.egl;
        let surfs: Vec<Option<khronos_egl::Surface>> = self.x_views.iter().map(|v| v.egl_surf).collect();
        self.core.capture_done(
            vi,
            rgba,
            &mut |idx| {
                surfs
                    .get(idx)
                    .and_then(|s| *s)
                    .is_some_and(|s| egl.make_current(s).is_ok())
            },
            &mut actions,
        );
        self.process_actions(actions);
    }

    fn update_kde_blur(&mut self, vi: usize) {
        if self.core.desktop_env != desktop::DesktopEnv::Kde {
            return;
        }
        let c = &mut self.core.views[vi];
        let xv = &mut self.x_views[vi];
        if self.core.settings.blur_dock && self.core.settings.bg_opacity > 0.02 && c.layout.reveal >= 0.02 {
            let pg = c.layout.panel_geom();
            let r = map_rect(c.layout.pos, [pg.left, pg.top, pg.width, pg.height], c.layout.h);
            let rect = [
                (r[0] * self.scale).round().max(0.0) as u32,
                (r[1] * self.scale).round().max(0.0) as u32,
                (r[2] * self.scale).round().max(1.0) as u32,
                (r[3] * self.scale).round().max(1.0) as u32,
            ];
            if xv.kwin_blur_sig != Some(rect) {
                x11_wm::set_kde_blur(&self.conn, xv.win, &self.atoms, Some(rect));
                xv.kwin_blur_sig = Some(rect);
            }
        } else if xv.kwin_blur_sig.is_some() {
            x11_wm::set_kde_blur(&self.conn, xv.win, &self.atoms, None);
            xv.kwin_blur_sig = None;
        }
    }

    fn set_cursor(&self, shape: CursorShape) {
        let cid = match shape {
            CursorShape::Default => self.cursors.default,
            CursorShape::Pointer => self.cursors.pointer,
            CursorShape::Grabbing => self.cursors.grabbing,
        };
        if let Some(c) = cid {
            for xv in &self.x_views {
                let _ = self
                    .conn
                    .change_window_attributes(xv.win, &ChangeWindowAttributesAux::new().cursor(c));
            }
            let _ = self.conn.flush();
        }
    }

    fn schedule_wake(&mut self, d: Duration) {
        let _ = self
            .loop_handle
            .insert_source(Timer::from_duration(d), |_, _, app: &mut X11App| {
                for vi in 0..app.core.views.len() {
                    app.request_redraw(vi);
                }
                TimeoutAction::Drop
            });
    }

    fn arm_frame_timer(&mut self) {
        if self.frame_timer_armed {
            return;
        }
        self.frame_timer_armed = true;
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(16)),
            |_, _, app: &mut X11App| {
                app.frame_timer_armed = false;
                for vi in 0..app.core.views.len() {
                    if app.core.views[vi].busy || app.core.views[vi].dirty {
                        app.draw(vi);
                    }
                }
                TimeoutAction::Drop
            },
        );
    }

    fn request_redraw(&mut self, vi: usize) {
        if vi >= self.core.views.len() || !self.core.views[vi].configured {
            return;
        }
        self.core.views[vi].dirty = true;
        self.draw(vi);
    }

    fn draw(&mut self, vi: usize) {
        if vi >= self.core.views.len() || !self.core.views[vi].configured || self.core.gfx.is_none() {
            return;
        }
        if !self.make_current(vi) {
            return;
        }
        let now = Instant::now();
        let can_capture = !self.core.settings.live_glass;
        let mut actions = CoreActions::default();
        let step = self.core.begin_draw(vi, now, can_capture, &mut actions);
        for addr in step.need_thumbs {
            self.request_window_thumb(&addr);
        }
        if step.revealed_for_accent {
            let mut a2 = CoreActions::default();
            self.core.sync_accent(None, true, false, &mut a2);
        }
        if step.start_capture {
            self.capture_backdrop(vi);
        }
        if let Some(rects) = step.input_rects {
            let scaled = scale_rects(&rects, self.scale);
            let _ = x11_wm::set_input_shape(&self.conn, self.x_views[vi].win, &scaled);
        }
        let has_compositor_blur = self.core.desktop_env == desktop::DesktopEnv::Kde && self.core.settings.blur_dock;
        self.core.render_view(vi, now, has_compositor_blur);
        self.update_kde_blur(vi);

        self.core.views[vi].draws += 1;
        self.core.total_draws += 1;
        self.core.views[vi].busy = step.busy;
        self.core.views[vi].dirty = false;

        if let Some(s) = self.x_views[vi].egl_surf {
            let _ = self.egl.swap(s);
        }
        let _ = self.conn.flush();

        if step.busy {
            self.arm_frame_timer();
        } else if let Some(w) = step.hold_wake {
            self.schedule_wake(w);
        }
    }

    fn drain_x11_events(&mut self) {
        let _ = self.conn.flush();
        while let Ok(Some(ev)) = self.conn.poll_for_event() {
            match ev {
                Event::Expose(e) => {
                    if e.count == 0 {
                        if let Some(vi) = self.view_idx_by_win(e.window) {
                            self.request_redraw(vi);
                        }
                    }
                }
                Event::EnterNotify(e) => {
                    if let Some(vi) = self.view_idx_by_win(e.event) {
                        let pos = (e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                        let mut actions = CoreActions::default();
                        self.core.pointer_enter(vi, pos, &mut actions);
                        self.process_actions(actions);
                    }
                }
                Event::LeaveNotify(e) => {
                    if e.mode != xproto::NotifyMode::NORMAL || e.detail == xproto::NotifyDetail::INFERIOR {
                        continue;
                    }
                    if let Some(vi) = self.view_idx_by_win(e.event) {
                        let mut actions = CoreActions::default();
                        self.core.pointer_leave(vi, &mut actions);
                        self.process_actions(actions);
                    }
                }
                Event::MotionNotify(e) => {
                    if let Some(vi) = self.view_idx_by_win(e.event) {
                        let pos = (e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                        let mut actions = CoreActions::default();
                        self.core.pointer_motion(vi, pos, &mut actions);
                        self.process_actions(actions);
                    }
                }
                Event::ButtonPress(e) => {
                    if let (Some(vi), Some(btn)) = (self.view_idx_by_win(e.event), button_to_linux(e.detail)) {
                        let pos = (e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                        let mut actions = CoreActions::default();
                        self.core.pointer_press(vi, pos, btn, &mut actions);
                        self.process_actions(actions);
                    }
                }
                Event::ButtonRelease(e) => {
                    if let (Some(vi), Some(btn)) = (self.view_idx_by_win(e.event), button_to_linux(e.detail)) {
                        let pos = (e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                        let mut actions = CoreActions::default();
                        self.core.pointer_release(vi, pos, btn, &mut actions);
                        self.process_actions(actions);
                    }
                }
                Event::PropertyNotify(e) if e.window == self.root => {
                    if e.atom == self.atoms.net_client_list
                        || e.atom == self.atoms.net_client_list_stacking
                        || e.atom == self.atoms.net_active_window
                        || e.atom == self.atoms.net_current_desktop
                    {
                        self.schedule_refresh();
                    }
                }
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                    if self.sync_monitors().is_ok() {
                        for vi in 0..self.core.views.len() {
                            self.apply_view_geometry(vi);
                        }
                        self.refresh();
                    }
                }
                Event::ConfigureNotify(e) => {
                    if let Some(vi) = self.view_idx_by_win(e.window) {
                        let (wx, wy, bw, bh) = self.x_views[vi].geom;
                        // Re-assert position if a tiling/floating WM shifted the dock window.
                        if (e.x as i32, e.y as i32) != (wx, wy) && (e.width as i32, e.height as i32) == (bw, bh) {
                            dbg_log(&format!("configure shifted ({}, {}) -> ({wx}, {wy})", e.x, e.y));
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn scale_rects(rects: &[(i32, i32, i32, i32)], scale: f32) -> Vec<(i32, i32, i32, i32)> {
    rects
        .iter()
        .map(|&(x, y, w, h)| {
            (
                (x as f32 * scale).floor() as i32,
                (y as f32 * scale).floor() as i32,
                ((w as f32 * scale).ceil() as i32).max(1),
                ((h as f32 * scale).ceil() as i32).max(1),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_window_geom_on_all_edges() {
        let mon = XMonitor {
            name: "DP-1".into(),
            x: 1920,
            y: 0,
            w: 2560,
            h: 1440,
        };
        assert_eq!(
            compute_window_geom(Position::Bottom, &mon, (800.0, 400.0), 1.0),
            (1920 + (2560 - 800) / 2, 1440 - 400, 800, 400)
        );
        assert_eq!(
            compute_window_geom(Position::Top, &mon, (800.0, 400.0), 1.0),
            (1920 + (2560 - 800) / 2, 0, 800, 400)
        );
        assert_eq!(
            compute_window_geom(Position::Left, &mon, (400.0, 800.0), 1.0),
            (1920, (1440 - 800) / 2, 400, 800)
        );
        assert_eq!(
            compute_window_geom(Position::Right, &mon, (400.0, 800.0), 1.0),
            (1920 + 2560 - 400, (1440 - 800) / 2, 400, 800)
        );
    }
}
