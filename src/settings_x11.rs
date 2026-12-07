//! X11 backend for the `glassdock settings` window (`Renderer` + `Ui` + `Anims` from `settings.rs`).
use crate::config::{self, Settings};
use crate::desktop::{self, DesktopEnv};
use crate::gfx;
use crate::i18n::{tr, Msg};
use crate::model;
use crate::settings::{
    apply_debug, parse_debug, Anims, Effects, Gate, Layout, ReloadGate, Renderer, Ui, APP_ID, CLEARED_FOR, WIN_H, WIN_W,
};
use crate::usage::Usage;
use crate::x11_egl::XlibDisplay;
use crate::x11_wm::{self, Atoms, Cursors};
use anyhow::{anyhow, Result};
use smithay_client_toolkit::reexports::calloop::{
    generic::Generic,
    timer::{TimeoutAction, Timer},
    EventLoop, Interest, LoopHandle, Mode, PostAction,
};
use std::ffi::c_void;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, KeyButMask, PropMode};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const XK_ESCAPE: u32 = 0xff1b;
const XK_W_LOWER: u32 = 0x0077;
const XK_W_UPPER: u32 = 0x0057;

struct X11SettingsApp {
    conn: RustConnection,
    root: u32,
    win: u32,
    cmap: u32,
    atoms: Atoms,
    cursors: Cursors,
    _xlib: XlibDisplay,
    egl: gfx::EglCtx,
    egl_surf: Option<khronos_egl::Surface>,
    renderer: Option<Renderer>,
    loop_handle: LoopHandle<'static, X11SettingsApp>,
    scale: f32,
    buf: (i32, i32),
    active: bool,
    cursor_is_pointer: bool,
    last_root_pos: (i32, i32),
    last_draw: Instant,
    ui: Ui,
    an: Anims,
    gate: ReloadGate,
    cleared_until: Option<Instant>,
    reload_threads: Vec<std::thread::JoinHandle<()>>,
    frame_timer_armed: bool,
    debug: bool,
    quit: bool,
    esc_codes: Vec<u8>,
    w_codes: Vec<u8>,
}

fn find_keycodes(conn: &RustConnection, min_kc: u8, max_kc: u8) -> (Vec<u8>, Vec<u8>) {
    let mut esc = vec![9];
    let mut w = vec![25];
    let count = max_kc.saturating_sub(min_kc).saturating_add(1);
    if let Some(map) = conn
        .get_keyboard_mapping(min_kc, count)
        .ok()
        .and_then(|c| c.reply().ok())
    {
        let syms_per = map.keysyms_per_keycode as usize;
        if syms_per > 0 {
            esc.clear();
            w.clear();
            for i in 0..count as usize {
                let kc = min_kc + i as u8;
                let row = &map.keysyms[i * syms_per..(i + 1) * syms_per];
                if row.contains(&XK_ESCAPE) {
                    esc.push(kc);
                }
                if row.contains(&XK_W_LOWER) || row.contains(&XK_W_UPPER) {
                    w.push(kc);
                }
            }
        }
    }
    (esc, w)
}

pub fn run_x11() -> Result<()> {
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

    let mut scale = x11_wm::query_scale(&conn, root);
    let settings = Settings::load();
    crate::i18n::sync_from_settings(settings.language.as_deref());
    let lay = Layout::new(WIN_W, WIN_H);
    let mut ui = Ui::new(settings, lay);
    let mut debug = false;
    let mut timed_debug = vec![];
    if let Ok(spec) = std::env::var("GLASSDOCK_SETTINGS_DEBUG") {
        let cmds = parse_debug(&spec);
        if !cmds.is_empty() {
            let (now_cmds, later): (Vec<_>, Vec<_>) = cmds.into_iter().partition(|(ms, _)| *ms == 0);
            if let Some(s) = apply_debug(&mut ui, &now_cmds.into_iter().map(|(_, c)| c).collect::<Vec<_>>()) {
                scale = s;
            }
            timed_debug = later;
            debug = true;
        }
    }
    let an = Anims::new(&ui);

    let bw = ((WIN_W * scale).round() as i32).max(120);
    let bh = ((WIN_H * scale).round() as i32).max(120);
    let mons = x11_wm::query_monitors(&conn, root, &screen);
    let mon = &mons[0];
    let wx = mon.x + (mon.w - bw) / 2;
    let wy = mon.y + (mon.h - bh) / 2;

    let mask = EventMask::EXPOSURE
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::POINTER_MOTION
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::KEY_PRESS
        | EventMask::FOCUS_CHANGE;
    let (win, cmap) = x11_wm::create_argb_window(&conn, &screen, visual_id, [wx, wy, bw, bh], false, mask)?;

    x11_wm::set_motif_borderless(&conn, win, &atoms)?;
    x11_wm::set_wm_normal_hints_pos_size(&conn, win, wx, wy, bw, bh, true)?;
    let class_val = format!("{APP_ID}\0GlassDock Settings\0");
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms.wm_class,
        xproto::AtomEnum::STRING,
        class_val.as_bytes(),
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms.net_wm_name,
        atoms.utf8_string,
        tr(Msg::SettingsTitle).as_bytes(),
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.wm_protocols,
        xproto::AtomEnum::ATOM,
        &[atoms.wm_delete_window],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.net_wm_bypass_compositor,
        xproto::AtomEnum::CARDINAL,
        &[2],
    )?;
    if desktop::detect_desktop_env() == DesktopEnv::Kde {
        x11_wm::set_kde_blur(&conn, win, &atoms, Some([0, 0, bw as u32, bh as u32]));
    }
    conn.map_window(win)?;
    conn.sync()?;

    let surf = unsafe { egl.create_x11_surface(win)? };
    egl.make_current(surf)?;
    egl.set_swap_interval0();
    let gl = unsafe { glow::Context::from_loader_function(|n| egl.proc_address(n)) };
    let renderer = Renderer::new(gl)?;
    let cursors = Cursors::load(&conn);
    let (esc_codes, w_codes) = find_keycodes(&conn, conn.setup().min_keycode, conn.setup().max_keycode);

    let mut event_loop: EventLoop<X11SettingsApp> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();

    let mut app = X11SettingsApp {
        conn,
        root,
        win,
        cmap,
        atoms,
        cursors,
        _xlib: xlib,
        egl,
        egl_surf: Some(surf),
        renderer: Some(renderer),
        loop_handle: loop_handle.clone(),
        scale,
        buf: (bw, bh),
        active: true,
        cursor_is_pointer: false,
        last_root_pos: (wx + bw / 2, wy + 20),
        last_draw: Instant::now(),
        ui,
        an,
        gate: ReloadGate::default(),
        cleared_until: None,
        reload_threads: vec![],
        frame_timer_armed: false,
        debug,
        quit: false,
        esc_codes,
        w_codes,
    };

    {
        let raw_fd = app.conn.stream().as_raw_fd();
        let bfd = unsafe { BorrowedFd::borrow_raw(raw_fd) };
        let src = Generic::new(bfd, Interest::READ, Mode::Level);
        loop_handle
            .insert_source(src, |_, _, app: &mut X11SettingsApp| {
                app.drain_events();
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow!("x11 settings event source: {e}"))?;
    }

    for (ms, cmd) in timed_debug {
        let _ = app.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(ms)),
            move |_, _, app: &mut X11SettingsApp| {
                apply_debug(&mut app.ui, std::slice::from_ref(&cmd));
                app.update_cursor();
                app.draw();
                TimeoutAction::Drop
            },
        );
    }

    app.draw();
    let signal = event_loop.get_signal();
    event_loop.run(None, &mut app, |app| {
        if app.quit {
            signal.stop();
        }
    })?;
    app.teardown();
    Ok(())
}

impl X11SettingsApp {
    fn teardown(&mut self) {
        if let Some(s) = self.egl_surf.take() {
            self.egl.destroy_surface(s);
        }
        let _ = self.conn.destroy_window(self.win);
        let _ = self.conn.free_colormap(self.cmap);
        let _ = self.conn.flush();
        let deadline = Instant::now() + Duration::from_millis(300);
        for t in self.reload_threads.drain(..) {
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }

    fn arm_frame_timer(&mut self) {
        if self.frame_timer_armed {
            return;
        }
        self.frame_timer_armed = true;
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(16)),
            |_, _, app: &mut X11SettingsApp| {
                app.frame_timer_armed = false;
                if app.an.is_busy(&app.ui) {
                    app.draw();
                }
                TimeoutAction::Drop
            },
        );
    }

    fn draw(&mut self) {
        let Some(surf) = self.egl_surf else { return };
        if self.egl.make_current(surf).is_err() {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_draw).as_secs_f32().clamp(0.0005, 0.05);
        self.last_draw = now;
        let busy = self.an.step(&self.ui, dt);
        let (bw, bh) = self.buf;
        if let Some(r) = self.renderer.as_mut() {
            r.frame(bw, bh, self.scale, &self.ui, &self.an, self.active);
        }
        let _ = self.egl.swap(surf);
        let _ = self.conn.flush();
        if busy {
            self.arm_frame_timer();
        }
    }

    fn update_cursor(&mut self) {
        let want = self.ui.hover.is_some();
        if want == self.cursor_is_pointer {
            return;
        }
        self.cursor_is_pointer = want;
        let cid = if want {
            self.cursors.pointer
        } else {
            self.cursors.default
        };
        if let Some(c) = cid {
            let _ = self
                .conn
                .change_window_attributes(self.win, &ChangeWindowAttributesAux::new().cursor(c));
            let _ = self.conn.flush();
        }
    }

    fn spawn_reload(&mut self) {
        self.reload_threads.retain(|t| !t.is_finished());
        let t = std::thread::Builder::new().name("glassdock-reload".into()).spawn(|| {
            let _ = config::ctl("reload");
        });
        if let Ok(t) = t {
            self.reload_threads.push(t);
        }
    }

    fn apply(&mut self, fx: Effects) {
        let now = Instant::now();
        if fx.save {
            if let Err(e) = self.ui.s.save() {
                eprintln!("glassdock settings: could not save {}: {e}", Settings::path().display());
            }
        }
        if fx.reload_now {
            self.gate.force(now);
            self.spawn_reload();
        } else if fx.reload_soon {
            match self.gate.change(now) {
                Gate::SendNow => self.spawn_reload(),
                Gate::Schedule(d) => {
                    let _ =
                        self.loop_handle
                            .insert_source(Timer::from_duration(d), |_, _, app: &mut X11SettingsApp| {
                                if app.gate.timer_fired(Instant::now()) {
                                    app.spawn_reload();
                                }
                                TimeoutAction::Drop
                            });
                }
                Gate::Nothing => {}
            }
        }
        if fx.clear_history {
            if let Err(e) = Usage::clear_file(&Usage::default_path()) {
                eprintln!("could not clear the usage history: {e}");
            }
            self.gate.force(now);
            self.spawn_reload();
            self.ui.cleared = true;
            self.cleared_until = Some(now + CLEARED_FOR);
            let _ = self.loop_handle.insert_source(
                Timer::from_duration(CLEARED_FOR + Duration::from_millis(20)),
                |_, _, app: &mut X11SettingsApp| {
                    if app.cleared_until.is_some_and(|t| Instant::now() >= t) {
                        app.cleared_until = None;
                        app.ui.cleared = false;
                        app.draw();
                    }
                    TimeoutAction::Drop
                },
            );
        }
        if fx.close {
            self.quit = true;
        }
        if fx.move_window {
            let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
            x11_wm::start_window_move(
                &self.conn,
                self.root,
                self.win,
                &self.atoms,
                self.last_root_pos.0,
                self.last_root_pos.1,
            );
        }
        self.update_cursor();
        if fx.redraw {
            self.draw();
        }
    }

    fn drain_events(&mut self) {
        let _ = self.conn.flush();
        while let Ok(Some(ev)) = self.conn.poll_for_event() {
            match ev {
                Event::Expose(e) if e.count == 0 => self.draw(),
                Event::FocusIn(_) => {
                    self.active = true;
                    self.draw();
                }
                Event::FocusOut(_) => {
                    self.active = false;
                    self.draw();
                }
                Event::ClientMessage(e) => {
                    if e.type_ == self.atoms.wm_protocols && e.data.as_data32()[0] == self.atoms.wm_delete_window {
                        self.quit = true;
                    }
                }
                Event::KeyPress(e) => {
                    if self.esc_codes.contains(&e.detail)
                        || (self.w_codes.contains(&e.detail) && e.state.contains(KeyButMask::CONTROL))
                    {
                        self.quit = true;
                    }
                }
                Event::EnterNotify(e) if !self.debug => {
                    self.last_root_pos = (e.root_x as i32, e.root_y as i32);
                    let fx = self
                        .ui
                        .motion(e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                    self.apply(fx);
                }
                Event::LeaveNotify(e) if !self.debug => {
                    if e.mode != xproto::NotifyMode::NORMAL || e.detail == xproto::NotifyDetail::INFERIOR {
                        continue;
                    }
                    let fx = self.ui.leave();
                    self.apply(fx);
                }
                Event::MotionNotify(e) if !self.debug => {
                    self.last_root_pos = (e.root_x as i32, e.root_y as i32);
                    let fx = self
                        .ui
                        .motion(e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                    self.apply(fx);
                }
                Event::ButtonPress(e) if !self.debug && e.detail == 1 => {
                    self.last_root_pos = (e.root_x as i32, e.root_y as i32);
                    let fx = self
                        .ui
                        .press(e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                    self.apply(fx);
                }
                Event::ButtonRelease(e) if !self.debug && e.detail == 1 => {
                    self.last_root_pos = (e.root_x as i32, e.root_y as i32);
                    let fx = self
                        .ui
                        .release(e.event_x as f32 / self.scale, e.event_y as f32 / self.scale);
                    self.apply(fx);
                }
                _ => {}
            }
        }
    }
}

#[allow(dead_code)]
fn _unused(_: *mut c_void) {}
