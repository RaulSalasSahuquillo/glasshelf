//! X11 / EWMH / RandR / SHAPE / XComposite helpers for the X11 dock and settings backends.
use crate::capture;
use crate::config::Position;
use crate::model;
use crate::wm::{focus_history_from_seq, WmAction, WmSnapshot};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use x11rb::connection::Connection;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, AtomEnum, ClientMessageEvent, ConnectionExt as _, PropMode, Rectangle, Screen, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

#[derive(Clone, Debug)]
pub struct Atoms {
    pub net_client_list: u32,
    pub net_client_list_stacking: u32,
    pub net_active_window: u32,
    pub net_current_desktop: u32,
    pub net_wm_desktop: u32,
    pub net_wm_name: u32,
    pub net_wm_state: u32,
    pub net_wm_state_sticky: u32,
    pub net_wm_state_above: u32,
    pub net_wm_state_skip_taskbar: u32,
    pub net_wm_state_skip_pager: u32,
    pub net_wm_state_hidden: u32,
    pub net_wm_window_type: u32,
    pub net_wm_window_type_dock: u32,
    pub net_wm_window_type_desktop: u32,
    pub net_wm_window_type_notification: u32,
    pub net_wm_window_type_splash: u32,
    pub net_wm_window_type_tooltip: u32,
    pub net_wm_window_type_popup_menu: u32,
    pub net_wm_window_type_dropdown_menu: u32,
    pub net_wm_strut: u32,
    pub net_wm_strut_partial: u32,
    pub net_close_window: u32,
    pub net_wm_moveresize: u32,
    pub net_wm_bypass_compositor: u32,
    pub kde_blur_region: u32,
    pub motif_wm_hints: u32,
    pub wm_class: u32,
    pub wm_change_state: u32,
    pub wm_delete_window: u32,
    pub wm_protocols: u32,
    pub utf8_string: u32,
    pub xrootpmap_id: u32,
    pub esetroot_pmap_id: u32,
}

impl Atoms {
    pub fn intern<C: Connection>(conn: &C) -> Result<Self> {
        let req = |name: &[u8]| conn.intern_atom(false, name);
        // Pipeline all intern_atom requests before awaiting replies (single X11 roundtrip).
        let c1 = req(b"_NET_CLIENT_LIST")?;
        let c2 = req(b"_NET_CLIENT_LIST_STACKING")?;
        let c3 = req(b"_NET_ACTIVE_WINDOW")?;
        let c4 = req(b"_NET_CURRENT_DESKTOP")?;
        let c5 = req(b"_NET_WM_DESKTOP")?;
        let c6 = req(b"_NET_WM_NAME")?;
        let c7 = req(b"_NET_WM_STATE")?;
        let c8 = req(b"_NET_WM_STATE_STICKY")?;
        let c9 = req(b"_NET_WM_STATE_ABOVE")?;
        let c10 = req(b"_NET_WM_STATE_SKIP_TASKBAR")?;
        let c11 = req(b"_NET_WM_STATE_SKIP_PAGER")?;
        let c12 = req(b"_NET_WM_STATE_HIDDEN")?;
        let c13 = req(b"_NET_WM_WINDOW_TYPE")?;
        let c14 = req(b"_NET_WM_WINDOW_TYPE_DOCK")?;
        let c15 = req(b"_NET_WM_WINDOW_TYPE_DESKTOP")?;
        let c16 = req(b"_NET_WM_WINDOW_TYPE_NOTIFICATION")?;
        let c17 = req(b"_NET_WM_WINDOW_TYPE_SPLASH")?;
        let c18 = req(b"_NET_WM_WINDOW_TYPE_TOOLTIP")?;
        let c19 = req(b"_NET_WM_WINDOW_TYPE_POPUP_MENU")?;
        let c20 = req(b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU")?;
        let c21 = req(b"_NET_WM_STRUT")?;
        let c22 = req(b"_NET_WM_STRUT_PARTIAL")?;
        let c23 = req(b"_NET_CLOSE_WINDOW")?;
        let c24 = req(b"_NET_WM_MOVERESIZE")?;
        let c25 = req(b"_NET_WM_BYPASS_COMPOSITOR")?;
        let c26 = req(b"_KDE_NET_WM_BLUR_BEHIND_REGION")?;
        let c27 = req(b"_MOTIF_WM_HINTS")?;
        let c28 = req(b"WM_CLASS")?;
        let c30 = req(b"WM_CHANGE_STATE")?;
        let c31 = req(b"WM_DELETE_WINDOW")?;
        let c32 = req(b"WM_PROTOCOLS")?;
        let c33 = req(b"UTF8_STRING")?;
        let c34 = req(b"_XROOTPMAP_ID")?;
        let c35 = req(b"ESETROOT_PMAP_ID")?;
        Ok(Atoms {
            net_client_list: c1.reply()?.atom,
            net_client_list_stacking: c2.reply()?.atom,
            net_active_window: c3.reply()?.atom,
            net_current_desktop: c4.reply()?.atom,
            net_wm_desktop: c5.reply()?.atom,
            net_wm_name: c6.reply()?.atom,
            net_wm_state: c7.reply()?.atom,
            net_wm_state_sticky: c8.reply()?.atom,
            net_wm_state_above: c9.reply()?.atom,
            net_wm_state_skip_taskbar: c10.reply()?.atom,
            net_wm_state_skip_pager: c11.reply()?.atom,
            net_wm_state_hidden: c12.reply()?.atom,
            net_wm_window_type: c13.reply()?.atom,
            net_wm_window_type_dock: c14.reply()?.atom,
            net_wm_window_type_desktop: c15.reply()?.atom,
            net_wm_window_type_notification: c16.reply()?.atom,
            net_wm_window_type_splash: c17.reply()?.atom,
            net_wm_window_type_tooltip: c18.reply()?.atom,
            net_wm_window_type_popup_menu: c19.reply()?.atom,
            net_wm_window_type_dropdown_menu: c20.reply()?.atom,
            net_wm_strut: c21.reply()?.atom,
            net_wm_strut_partial: c22.reply()?.atom,
            net_close_window: c23.reply()?.atom,
            net_wm_moveresize: c24.reply()?.atom,
            net_wm_bypass_compositor: c25.reply()?.atom,
            kde_blur_region: c26.reply()?.atom,
            motif_wm_hints: c27.reply()?.atom,
            wm_class: c28.reply()?.atom,
            wm_change_state: c30.reply()?.atom,
            wm_delete_window: c31.reply()?.atom,
            wm_protocols: c32.reply()?.atom,
            utf8_string: c33.reply()?.atom,
            xrootpmap_id: c34.reply()?.atom,
            esetroot_pmap_id: c35.reply()?.atom,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XMonitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    /// Physical pixels.
    pub w: i32,
    /// Physical pixels.
    pub h: i32,
}

pub fn query_monitors<C: Connection>(conn: &C, root: u32, screen: &Screen) -> Vec<XMonitor> {
    if let Ok(cookie) = conn.randr_get_monitors(root, true) {
        if let Ok(reply) = cookie.reply() {
            let mut out = Vec::new();
            for (idx, m) in reply.monitors.iter().enumerate() {
                if m.width == 0 || m.height == 0 {
                    continue;
                }
                let name = conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("monitor-{idx}"));
                out.push(XMonitor {
                    name,
                    x: m.x as i32,
                    y: m.y as i32,
                    w: m.width as i32,
                    h: m.height as i32,
                });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    if let Ok(cookie) = conn.randr_get_screen_resources_current(root) {
        if let Ok(res) = cookie.reply() {
            let mut out = Vec::new();
            for &o in &res.outputs {
                let Some(info) = conn
                    .randr_get_output_info(o, res.config_timestamp)
                    .ok()
                    .and_then(|c| c.reply().ok())
                else {
                    continue;
                };
                if info.crtc == 0 || info.connection != randr::Connection::CONNECTED {
                    continue;
                }
                let Some(crtc) = conn
                    .randr_get_crtc_info(info.crtc, res.config_timestamp)
                    .ok()
                    .and_then(|c| c.reply().ok())
                else {
                    continue;
                };
                if crtc.width == 0 || crtc.height == 0 {
                    continue;
                }
                let name = String::from_utf8_lossy(&info.name).into_owned();
                out.push(XMonitor {
                    name: if name.is_empty() { format!("output-{o}") } else { name },
                    x: crtc.x as i32,
                    y: crtc.y as i32,
                    w: crtc.width as i32,
                    h: crtc.height as i32,
                });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    vec![XMonitor {
        name: "default".to_string(),
        x: 0,
        y: 0,
        w: screen.width_in_pixels as i32,
        h: screen.height_in_pixels as i32,
    }]
}

pub fn parse_xft_dpi(resources: &str) -> Option<f32> {
    for line in resources.lines() {
        let l = line.trim();
        if let Some((k, v)) = l.split_once(':') {
            if k.trim() == "Xft.dpi" {
                if let Ok(dpi) = v.trim().parse::<f32>() {
                    if dpi.is_finite() && dpi >= 72.0 {
                        return Some((dpi / 96.0).clamp(0.5, 4.0));
                    }
                }
            }
        }
    }
    None
}

pub fn query_scale<C: Connection>(conn: &C, root: u32) -> f32 {
    if let Ok(cookie) = conn.get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 16384) {
        if let Ok(reply) = cookie.reply() {
            let txt = String::from_utf8_lossy(&reply.value);
            if let Some(s) = parse_xft_dpi(&txt) {
                return s;
            }
        }
    }
    for var in ["GDK_SCALE", "QT_SCALE_FACTOR"] {
        if let Ok(v) = std::env::var(var) {
            if let Ok(s) = v.trim().parse::<f32>() {
                if s.is_finite() && (0.5..=4.0).contains(&s) {
                    return s;
                }
            }
        }
    }
    1.0
}

pub fn find_argb32_visuals(screen: &Screen) -> Vec<u32> {
    let mut out = Vec::new();
    for d in &screen.allowed_depths {
        if d.depth == 32 {
            for v in &d.visuals {
                if v.class == xproto::VisualClass::TRUE_COLOR {
                    out.push(v.visual_id);
                }
            }
        }
    }
    out
}

pub fn visual_depth(screen: &Screen, visual_id: u32) -> u8 {
    for d in &screen.allowed_depths {
        if d.visuals.iter().any(|v| v.visual_id == visual_id) {
            return d.depth;
        }
    }
    screen.root_depth
}

/// Computes `_NET_WM_STRUT_PARTIAL` (12 cardinals) for a dock on `mon` inside a virtual root of
/// `root_size = (rw, rh)` reserving `zone_px` physical pixels along `pos`.
pub fn compute_strut_partial(pos: Position, mon: &XMonitor, root_size: (i32, i32), zone_px: i32) -> [u32; 12] {
    if zone_px <= 0 {
        return [0; 12];
    }
    let (rw, rh) = (root_size.0.max(mon.x + mon.w), root_size.1.max(mon.y + mon.h));
    let mut s = [0u32; 12];
    match pos {
        Position::Left => {
            s[0] = (mon.x + zone_px).max(0) as u32;
            s[4] = mon.y.max(0) as u32;
            s[5] = (mon.y + mon.h - 1).max(0) as u32;
        }
        Position::Right => {
            s[1] = (rw - (mon.x + mon.w) + zone_px).max(0) as u32;
            s[6] = mon.y.max(0) as u32;
            s[7] = (mon.y + mon.h - 1).max(0) as u32;
        }
        Position::Top => {
            s[2] = (mon.y + zone_px).max(0) as u32;
            s[8] = mon.x.max(0) as u32;
            s[9] = (mon.x + mon.w - 1).max(0) as u32;
        }
        Position::Bottom => {
            s[3] = (rh - (mon.y + mon.h) + zone_px).max(0) as u32;
            s[10] = mon.x.max(0) as u32;
            s[11] = (mon.x + mon.w - 1).max(0) as u32;
        }
    }
    s
}

pub fn set_dock_properties<C: Connection>(conn: &C, win: u32, atoms: &Atoms) -> Result<()> {
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.net_wm_window_type,
        AtomEnum::ATOM,
        &[atoms.net_wm_window_type_dock],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.net_wm_state,
        AtomEnum::ATOM,
        &[
            atoms.net_wm_state_sticky,
            atoms.net_wm_state_above,
            atoms.net_wm_state_skip_taskbar,
            atoms.net_wm_state_skip_pager,
        ],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.net_wm_desktop,
        AtomEnum::CARDINAL,
        &[0xffff_ffff],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.net_wm_bypass_compositor,
        AtomEnum::CARDINAL,
        &[2], // 2 = never bypass compositor (transparency must stay composited)
    )?;
    // WM_HINTS: flags = InputHint (1), input = 0 (dock never steals keyboard focus)
    let wm_hints: [u32; 9] = [1, 0, 0, 0, 0, 0, 0, 0, 0];
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_HINTS,
        AtomEnum::WM_HINTS,
        &wm_hints,
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms.wm_class,
        AtomEnum::STRING,
        b"glassdock\0GlassDock\0",
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms.net_wm_name,
        atoms.utf8_string,
        b"GlassDock",
    )?;
    Ok(())
}

pub fn set_wm_normal_hints_pos_size<C: Connection>(
    conn: &C,
    win: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    fixed: bool,
) -> Result<()> {
    // ICCCM WM_SIZE_HINTS (18 x u32): USPosition(1) | USSize(2) | PPosition(4) | PSize(8)
    // + PMinSize(16) | PMaxSize(32) when fixed.
    let mut flags: u32 = 1 | 2 | 4 | 8;
    if fixed {
        flags |= 16 | 32;
    }
    let mut hints = [0u32; 18];
    hints[0] = flags;
    hints[1] = x as u32;
    hints[2] = y as u32;
    hints[3] = w.max(1) as u32;
    hints[4] = h.max(1) as u32;
    if fixed {
        hints[5] = w.max(1) as u32;
        hints[6] = h.max(1) as u32;
        hints[7] = w.max(1) as u32;
        hints[8] = h.max(1) as u32;
    }
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &hints,
    )?;
    Ok(())
}

pub fn set_strut<C: Connection>(
    conn: &C,
    win: u32,
    atoms: &Atoms,
    pos: Position,
    mon: &XMonitor,
    root_size: (i32, i32),
    zone_px: i32,
) -> Result<()> {
    let partial = compute_strut_partial(pos, mon, root_size, zone_px);
    if zone_px <= 0 {
        let _ = conn.delete_property(win, atoms.net_wm_strut_partial);
        let _ = conn.delete_property(win, atoms.net_wm_strut);
    } else {
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms.net_wm_strut_partial,
            AtomEnum::CARDINAL,
            &partial,
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms.net_wm_strut,
            AtomEnum::CARDINAL,
            &partial[..4],
        )?;
    }
    Ok(())
}

pub fn set_input_shape<C: Connection>(conn: &C, win: u32, rects_px: &[(i32, i32, i32, i32)]) -> Result<()> {
    let xrects: Vec<Rectangle> = rects_px
        .iter()
        .map(|&(x, y, w, h)| Rectangle {
            x: x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            y: y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            width: w.clamp(1, u16::MAX as i32) as u16,
            height: h.clamp(1, u16::MAX as i32) as u16,
        })
        .collect();
    conn.shape_rectangles(
        shape::SO::SET,
        shape::SK::INPUT,
        xproto::ClipOrdering::UNSORTED,
        win,
        0,
        0,
        &xrects,
    )?;
    Ok(())
}

pub fn set_kde_blur<C: Connection>(conn: &C, win: u32, atoms: &Atoms, rect_px: Option<[u32; 4]>) {
    match rect_px {
        Some(r) => {
            let _ = conn.change_property32(PropMode::REPLACE, win, atoms.kde_blur_region, AtomEnum::CARDINAL, &r);
        }
        None => {
            let _ = conn.delete_property(win, atoms.kde_blur_region);
        }
    }
}

pub fn set_motif_borderless<C: Connection>(conn: &C, win: u32, atoms: &Atoms) -> Result<()> {
    // MotifWmHints: flags = 2 (decorations), functions = 0, decorations = 0, input_mode = 0, status = 0
    let hints: [u32; 5] = [2, 0, 0, 0, 0];
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.motif_wm_hints,
        atoms.motif_wm_hints,
        &hints,
    )?;
    Ok(())
}

pub fn parse_wm_class(bytes: &[u8]) -> String {
    let mut parts = bytes.split(|&b| b == 0).filter(|p| !p.is_empty());
    let instance = parts.next().map(|p| String::from_utf8_lossy(p).into_owned());
    let class = parts.next().map(|p| String::from_utf8_lossy(p).into_owned());
    // Prefer the res_class (second string), fallback to res_name (first).
    class.or(instance).unwrap_or_default()
}

pub fn format_xid(xid: u32) -> String {
    format!("x11:0x{xid:x}")
}

pub fn parse_xid(addr: &str) -> Option<u32> {
    let hex = addr.strip_prefix("x11:0x")?;
    u32::from_str_radix(hex, 16).ok()
}

fn get_prop_u32_list<C: Connection>(conn: &C, win: u32, prop: u32) -> Vec<u32> {
    let Ok(cookie) = conn.get_property(false, win, prop, xproto::AtomEnum::ANY, 0, 4096) else {
        return Vec::new();
    };
    let Ok(reply) = cookie.reply() else {
        return Vec::new();
    };
    if reply.format != 32 {
        return Vec::new();
    }
    reply.value32().map(|it| it.collect()).unwrap_or_default()
}

fn get_prop_string<C: Connection>(conn: &C, win: u32, prop: u32) -> Option<String> {
    let reply = conn
        .get_property(false, win, prop, xproto::AtomEnum::ANY, 0, 4096)
        .ok()?
        .reply()
        .ok()?;
    if reply.value.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string())
}

pub fn should_skip_window_type(types: &[u32], atoms: &Atoms) -> bool {
    types.iter().any(|&t| {
        t == atoms.net_wm_window_type_dock
            || t == atoms.net_wm_window_type_desktop
            || t == atoms.net_wm_window_type_notification
            || t == atoms.net_wm_window_type_splash
            || t == atoms.net_wm_window_type_tooltip
            || t == atoms.net_wm_window_type_popup_menu
            || t == atoms.net_wm_window_type_dropdown_menu
    })
}

pub fn query_windows<C: Connection>(
    conn: &C,
    root: u32,
    atoms: &Atoms,
    monitors: &[XMonitor],
    own_windows: &[u32],
) -> WmSnapshot {
    let mut stacking = get_prop_u32_list(conn, root, atoms.net_client_list_stacking);
    let queried = !stacking.is_empty()
        || conn
            .get_property(false, root, atoms.net_client_list, xproto::AtomEnum::ANY, 0, 1)
            .ok()
            .is_some_and(|c| c.reply().is_ok());
    if stacking.is_empty() {
        stacking = get_prop_u32_list(conn, root, atoms.net_client_list);
    }
    if !queried {
        return WmSnapshot::default();
    }
    let active_xid = get_prop_u32_list(conn, root, atoms.net_active_window)
        .first()
        .copied()
        .filter(|&id| id != 0);
    let current_desktop = get_prop_u32_list(conn, root, atoms.net_current_desktop)
        .first()
        .copied();

    // Stacking order is bottom-to-top, so later elements were raised more recently.
    let n = stacking.len();
    let mut windows = Vec::with_capacity(n);
    let mut occupied_monitors: HashSet<String> = HashSet::new();

    for (idx, &xid) in stacking.iter().enumerate() {
        if xid == 0 || own_windows.contains(&xid) {
            continue;
        }
        let wtypes = get_prop_u32_list(conn, xid, atoms.net_wm_window_type);
        if should_skip_window_type(&wtypes, atoms) {
            continue;
        }
        let states = get_prop_u32_list(conn, xid, atoms.net_wm_state);
        if states.contains(&atoms.net_wm_state_skip_taskbar) {
            continue;
        }
        let class_bytes = conn
            .get_property(false, xid, atoms.wm_class, AtomEnum::STRING, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.value)
            .unwrap_or_default();
        let class = parse_wm_class(&class_bytes);
        if class == "GlassDock" || class == "glassdock" || class == "glassdock-settings" {
            continue;
        }
        let title = get_prop_string(conn, xid, atoms.net_wm_name)
            .or_else(|| get_prop_string(conn, xid, AtomEnum::WM_NAME.into()))
            .unwrap_or_default();
        if class.is_empty() && title.is_empty() {
            continue;
        }
        let minimized = states.contains(&atoms.net_wm_state_hidden);
        let win_desk = get_prop_u32_list(conn, xid, atoms.net_wm_desktop).first().copied();
        let on_current_desktop = match (current_desktop, win_desk) {
            (_, Some(0xffff_ffff)) => true,
            (Some(c), Some(d)) => c == d,
            _ => true,
        };
        let mut size = (0, 0);
        if let Some(g) = conn.get_geometry(xid).ok().and_then(|c| c.reply().ok()) {
            size = (g.width as i32, g.height as i32);
            if !minimized && on_current_desktop {
                if let Some(coords) = conn
                    .translate_coordinates(xid, root, 0, 0)
                    .ok()
                    .and_then(|c| c.reply().ok())
                {
                    let cx = coords.dst_x as i32 + size.0 / 2;
                    let cy = coords.dst_y as i32 + size.1 / 2;
                    for m in monitors {
                        if cx >= m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h {
                            occupied_monitors.insert(m.name.clone());
                        }
                    }
                }
            }
        }
        let focus_seq = if active_xid == Some(xid) {
            (n as u64) + 10
        } else {
            (idx as u64) + 1
        };
        windows.push(model::Window {
            address: format_xid(xid),
            class,
            title,
            workspace: if minimized {
                "minimized".to_string()
            } else {
                win_desk.map(|d| d.to_string()).unwrap_or_else(|| "1".to_string())
            },
            focus_history: focus_history_from_seq(focus_seq),
            pid: 0,
            monitor: 0,
            mapped: true,
            size,
        });
    }

    let mut empty_monitors = HashSet::new();
    for m in monitors {
        if !occupied_monitors.contains(&m.name) {
            empty_monitors.insert(m.name.clone());
        }
    }

    WmSnapshot {
        windows,
        active: active_xid.map(format_xid),
        empty_monitors,
        queried: true,
    }
}

fn send_client_msg<C: Connection>(conn: &C, root: u32, target: u32, msg_type: u32, data: [u32; 5]) -> Result<()> {
    let ev = ClientMessageEvent::new(32, target, msg_type, data);
    conn.send_event(
        false,
        root,
        xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY,
        ev,
    )?;
    conn.flush()?;
    Ok(())
}

pub fn perform_action<C: Connection>(conn: &C, root: u32, atoms: &Atoms, action: &WmAction) -> bool {
    let (kind, addr) = match action {
        WmAction::Focus(a) => (0, a.as_str()),
        WmAction::Minimize(a) => (1, a.as_str()),
        WmAction::Close(a) => (2, a.as_str()),
    };
    let Some(xid) = parse_xid(addr) else {
        return false;
    };
    match kind {
        0 => {
            // source indication = 2 (pager/dock), timestamp = 0
            send_client_msg(conn, root, xid, atoms.net_active_window, [2, 0, 0, 0, 0]).is_ok()
        }
        1 => {
            // IconicState = 3
            send_client_msg(conn, root, xid, atoms.wm_change_state, [3, 0, 0, 0, 0]).is_ok()
        }
        2 => send_client_msg(conn, root, xid, atoms.net_close_window, [0, 2, 0, 0, 0]).is_ok(),
        _ => false,
    }
}

pub fn start_window_move<C: Connection>(conn: &C, root: u32, win: u32, atoms: &Atoms, rx: i32, ry: i32) {
    // _NET_WM_MOVERESIZE_MOVE = 8, button 1, source indication 1
    let _ = send_client_msg(
        conn,
        root,
        win,
        atoms.net_wm_moveresize,
        [rx as u32, ry as u32, 8, 1, 1],
    );
}

pub fn focus_window_by_class<C: Connection>(conn: &C, root: u32, atoms: &Atoms, target_class: &str) -> bool {
    let list = get_prop_u32_list(conn, root, atoms.net_client_list);
    for xid in list {
        if let Some(r) = conn
            .get_property(false, xid, atoms.wm_class, AtomEnum::STRING, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            let cls = parse_wm_class(&r.value);
            if cls.eq_ignore_ascii_case(target_class) {
                return send_client_msg(conn, root, xid, atoms.net_active_window, [2, 0, 0, 0, 0]).is_ok();
            }
        }
    }
    false
}

/// Converts X11 32-bit ZPixmap data (BGRX/BGRA little-endian) to opaque RGBA8.
pub fn bgra_to_rgba_opaque(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 4 || !data.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    for px in data.chunks_exact(4) {
        out.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Some(out)
}

/// Returns true if an image buffer has zero variance / is completely flat black (typical when
/// XWayland returns zeroed pixels for root `GetImage`).
pub fn is_blank_frame(rgba: &[u8]) -> bool {
    let mut non_black = 0usize;
    for px in rgba.chunks_exact(4).step_by(8) {
        if px[0] > 2 || px[1] > 2 || px[2] > 2 {
            non_black += 1;
            if non_black >= 4 {
                return false;
            }
        }
    }
    true
}

pub fn capture_backdrop<C: Connection>(
    conn: &C,
    root: u32,
    atoms: &Atoms,
    rect: [i32; 4],
    allow_root_grab: bool,
) -> Option<(Vec<u8>, i32, i32)> {
    let [x, y, w, h] = rect;
    if w <= 0 || h <= 0 {
        return None;
    }
    let drawable = if allow_root_grab {
        root
    } else {
        // When the dock is always visible, sample from the root wallpaper pixmap if published.
        get_prop_u32_list(conn, root, atoms.xrootpmap_id)
            .first()
            .copied()
            .or_else(|| get_prop_u32_list(conn, root, atoms.esetroot_pmap_id).first().copied())
            .filter(|&p| p != 0)?
    };
    let geom = conn.get_geometry(drawable).ok()?.reply().ok()?;
    let sx = x.clamp(0, (geom.width as i32 - 1).max(0));
    let sy = y.clamp(0, (geom.height as i32 - 1).max(0));
    let sw = w.min((geom.width as i32 - sx).max(0));
    let sh = h.min((geom.height as i32 - sy).max(0));
    if sw <= 0 || sh <= 0 {
        return None;
    }
    let img = conn
        .get_image(
            xproto::ImageFormat::Z_PIXMAP,
            drawable,
            sx as i16,
            sy as i16,
            sw as u16,
            sh as u16,
            !0,
        )
        .ok()?
        .reply()
        .ok()?;
    if img.depth < 24 || img.data.len() < (sw as usize) * (sh as usize) * 4 {
        return None;
    }
    let rgba = bgra_to_rgba_opaque(&img.data[..(sw as usize) * (sh as usize) * 4])?;
    if is_blank_frame(&rgba) {
        return None;
    }
    Some((rgba, sw, sh))
}

/// Captures a live thumbnail of an X11 window using XComposite `NameWindowPixmap`.
pub fn capture_window_thumb<C: Connection>(conn: &C, xid: u32, max_side: usize) -> Option<(Vec<u8>, i32, i32)> {
    let geom = conn.get_geometry(xid).ok()?.reply().ok()?;
    if geom.width == 0 || geom.height == 0 || geom.depth < 24 {
        return None;
    }
    let pixmap = conn.generate_id().ok()?;
    if conn.composite_name_window_pixmap(xid, pixmap).is_err() {
        return None;
    }
    let res = (|| {
        let img = conn
            .get_image(xproto::ImageFormat::Z_PIXMAP, pixmap, 0, 0, geom.width, geom.height, !0)
            .ok()?
            .reply()
            .ok()?;
        let (w, h) = (geom.width as usize, geom.height as usize);
        let stride = w * 4;
        if img.data.len() < stride * h {
            return None;
        }
        capture::to_rgba_thumbnail(
            wayland_client::protocol::wl_shm::Format::Xrgb8888,
            w,
            h,
            stride,
            &img.data,
            false,
            max_side,
        )
    })();
    let _ = conn.free_pixmap(pixmap);
    res
}

pub fn create_argb_window<C: Connection>(
    conn: &C,
    screen: &Screen,
    visual_id: u32,
    rect: [i32; 4],
    override_redirect: bool,
    event_mask: xproto::EventMask,
) -> Result<(u32, u32)> {
    let [x, y, w, h] = rect;
    let depth = visual_depth(screen, visual_id);
    let cmap = conn.generate_id()?;
    conn.create_colormap(xproto::ColormapAlloc::NONE, cmap, screen.root, visual_id)?;
    let win = conn.generate_id()?;
    let aux = xproto::CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0)
        .override_redirect(u32::from(override_redirect))
        .event_mask(event_mask)
        .colormap(cmap);
    conn.create_window(
        depth,
        win,
        screen.root,
        x as i16,
        y as i16,
        w.max(1) as u16,
        h.max(1) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        visual_id,
        &aux,
    )?;
    Ok((win, cmap))
}

pub fn create_glyph_cursor<C: Connection>(conn: &C, font: u32, glyph: u16) -> Option<u32> {
    let cid = conn.generate_id().ok()?;
    conn.create_glyph_cursor(cid, font, font, glyph, glyph + 1, 0xffff, 0xffff, 0xffff, 0, 0, 0)
        .ok()?;
    Some(cid)
}

pub struct Cursors {
    pub default: Option<u32>,
    pub pointer: Option<u32>,
    pub grabbing: Option<u32>,
}

impl Cursors {
    pub fn load<C: Connection>(conn: &C) -> Self {
        let Ok(font) = conn.generate_id() else {
            return Cursors {
                default: None,
                pointer: None,
                grabbing: None,
            };
        };
        if conn.open_font(font, b"cursor").is_err() {
            return Cursors {
                default: None,
                pointer: None,
                grabbing: None,
            };
        }
        // Standard X11 cursor font glyph indices: XC_left_ptr=68, XC_hand2=60, XC_fleur=52
        let c = Cursors {
            default: create_glyph_cursor(conn, font, 68),
            pointer: create_glyph_cursor(conn, font, 60),
            grabbing: create_glyph_cursor(conn, font, 52),
        };
        let _ = conn.close_font(font);
        c
    }
}

pub fn enable_composite_and_randr<C: Connection>(conn: &C, root: u32) {
    let _ = composite::query_version(conn, 0, 4);
    let _ = randr::select_input(
        conn,
        root,
        randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::OUTPUT_CHANGE,
    );
}

#[allow(dead_code)]
fn _unused_map(_: HashMap<u32, u32>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xft_dpi_and_wm_class() {
        assert_eq!(parse_xft_dpi("Xft.antialias: 1\nXft.dpi: 192\n"), Some(2.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 96\n"), Some(1.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 0\n"), None);
        assert_eq!(parse_wm_class(b"Navigator\0firefox\0"), "firefox");
        assert_eq!(parse_wm_class(b"kitty\0"), "kitty");
        assert_eq!(parse_wm_class(b""), "");
    }

    #[test]
    fn strut_partial_handles_single_and_multi_monitor() {
        let mon = XMonitor {
            name: "DP-1".into(),
            x: 1920,
            y: 0,
            w: 2560,
            h: 1440,
        };
        let root = (4480, 1440);
        let b = compute_strut_partial(Position::Bottom, &mon, root, 78);
        assert_eq!(b[3], 78);
        assert_eq!((b[10], b[11]), (1920, 1920 + 2560 - 1));

        let l = compute_strut_partial(Position::Left, &mon, root, 78);
        assert_eq!(l[0], 1920 + 78);
        assert_eq!((l[4], l[5]), (0, 1439));

        let r = compute_strut_partial(Position::Right, &mon, root, 78);
        assert_eq!(r[1], 78);
        assert_eq!((r[6], r[7]), (0, 1439));

        assert_eq!(compute_strut_partial(Position::Top, &mon, root, 0), [0; 12]);
    }

    #[test]
    fn bgra_conversion_and_blank_frame_check() {
        let bgra = [10, 20, 30, 0, 40, 50, 60, 255];
        let rgba = bgra_to_rgba_opaque(&bgra).unwrap();
        assert_eq!(rgba, [30, 20, 10, 255, 60, 50, 40, 255]);
        assert!(!is_blank_frame(&vec![50u8; 64 * 4]));
        assert!(is_blank_frame(&vec![0u8; 64 * 4]));
    }
}
