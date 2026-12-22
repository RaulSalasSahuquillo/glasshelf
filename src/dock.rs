//! Layout, parabolic magnification and animations of the dock (pure logic, no Wayland).
//! Units are LOGICAL pixels unless stated otherwise.
//!
//! The layout always works in an abstract space where the dock lies along a horizontal axis `a`
//! (left to right) and its screen edge is the bottom of the surface (`c` grows towards the edge,
//! icons magnify towards smaller `c`). `Layout::pos` says which real edge that is; the helpers
//! `map_pt`, `unmap_pt`, `map_rect` and `map_vec` turn abstract coordinates into surface
//! coordinates (and back) for the bottom, top, left and right docks. Only the code that talks to
//! the screen (drawing, pointer, input region, layer-shell) needs them.
use crate::config::{DockStyle, Position};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const ICON: f32 = 44.0;
pub const APP_MENU_BASE: f32 = 36.0;
pub const ADD_BASE: f32 = 34.0;
pub const SEP_W: f32 = 14.0;
pub const GAP: f32 = 6.0;
pub const PAD_X: f32 = 16.0;
pub const PAD_TOP: f32 = 10.0;
pub const PAD_BOTTOM: f32 = 14.0;
pub const PANEL_H: f32 = PAD_TOP + ICON + PAD_BOTTOM; // 68
pub const ZOOM: f32 = 1.78;
pub const ZOOM_RANGE: f32 = 2.7 * (ICON + GAP);
pub const BOTTOM_GAP: f32 = 10.0;
pub const SIDE_MARGIN: f32 = 56.0;

// Compact Windows 11-style edge-to-edge taskbar metrics.
pub const TASKBAR_ICON: f32 = 26.0;
pub const TASKBAR_APP_MENU_BASE: f32 = 24.0;
pub const TASKBAR_ADD_BASE: f32 = 22.0;
pub const TASKBAR_SEP_W: f32 = 10.0;
pub const TASKBAR_GAP: f32 = 5.0;
pub const TASKBAR_PAD_X: f32 = 12.0;
pub const TASKBAR_PAD_TOP: f32 = 6.0;
pub const TASKBAR_PAD_BOTTOM: f32 = 8.0;
pub const TASKBAR_PANEL_H: f32 = TASKBAR_PAD_TOP + TASKBAR_ICON + TASKBAR_PAD_BOTTOM; // 40
pub const TASKBAR_BOTTOM_GAP: f32 = 0.0;
pub const TASKBAR_ZOOM_RANGE: f32 = 2.7 * (TASKBAR_ICON + TASKBAR_GAP);
/// Room above the icons for the name pill and the context menu (the surface has a fixed, transparent size).
pub const LABEL_SPACE: f32 = 340.0;
pub const HOT_H: f32 = 4.0;
pub const HOT_PAD: f32 = 80.0;

pub const HIDE_DELAY: Duration = Duration::from_millis(450);
pub const K_SCALE: f32 = 24.0;
pub const K_REVEAL: f32 = 13.0;
pub const K_LABEL: f32 = 16.0;
/// How fast icons glide to their new place when the order changes while dragging.
pub const K_SHIFT: f32 = 22.0;
/// Pointer travel (logical px) before a press on an icon becomes a drag.
pub const DRAG_THRESHOLD: f32 = 6.0;
pub const BOUNCE_TIME: f32 = 0.55;
pub const BOUNCE_HEIGHT: f32 = 18.0;
pub const CAPTURE_WAIT: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    AppMenu,
    App,
    Sep,
    Add,
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub kind: Kind,
    /// Index into the entry list (only meaningful for `Kind::App`).
    pub entry: usize,
    pub key: String,
    pub base: f32,
    pub s: f32,
    pub x: f32,
    pub w: f32,
    /// Pinned app: can be dragged to a new place.
    pub draggable: bool,
}

impl Slot {
    pub fn interactive(&self) -> bool {
        self.kind != Kind::Sep
    }
}

/// An icon being dragged by the pointer.
#[derive(Clone, Debug)]
pub struct DragState {
    pub key: String,
    /// Left edge of the dragged icon (logical px), follows the pointer.
    pub x: f32,
    /// Pointer offset inside the icon when the drag started.
    pub grab_dx: f32,
    /// Order of the draggable slots when the drag started.
    pub origin: Vec<String>,
}

/// Abstract point `(along, cross)` -> surface point `(x, y)`. `cross_len` is the abstract height
/// of the surface (`Layout::h`, in the unit of the coordinates).
pub fn map_pt(pos: Position, (a, c): (f32, f32), cross_len: f32) -> (f32, f32) {
    match pos {
        Position::Bottom => (a, c),
        Position::Top => (a, cross_len - c),
        Position::Left => (cross_len - c, a),
        Position::Right => (c, a),
    }
}

/// Surface point `(x, y)` -> abstract point `(along, cross)` (inverse of `map_pt`).
pub fn unmap_pt(pos: Position, (x, y): (f32, f32), cross_len: f32) -> (f32, f32) {
    match pos {
        Position::Bottom => (x, y),
        Position::Top => (x, cross_len - y),
        Position::Left => (y, cross_len - x),
        Position::Right => (y, x),
    }
}

/// Abstract rectangle `(along, cross, along_len, cross_len)` -> surface rectangle `(x, y, w, h)`.
pub fn map_rect(pos: Position, r: [f32; 4], cross_len: f32) -> [f32; 4] {
    let [a, c, la, lc] = r;
    match pos {
        Position::Bottom => [a, c, la, lc],
        Position::Top => [a, cross_len - c - lc, la, lc],
        Position::Left => [cross_len - c - lc, a, lc, la],
        Position::Right => [c, a, lc, la],
    }
}

/// Abstract displacement `(along, cross)` -> surface displacement.
pub fn map_vec(pos: Position, (a, c): (f32, f32)) -> (f32, f32) {
    match pos {
        Position::Bottom => (a, c),
        Position::Top => (a, -c),
        Position::Left => (-c, a),
        Position::Right => (c, a),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PanelGeom {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub struct Layout {
    pub slots: Vec<Slot>,
    /// Logical size of the surface in the abstract space: `w` along the dock, `h` across it.
    /// For a left/right dock the real surface is `h` wide and `w` tall (see `screen_size`).
    pub w: f32,
    pub h: f32,
    pub reveal: f32,
    pub label_alpha: f32,
    pub hover: f32,
    pub label_slot: Option<usize>,
    pub pointer: Option<(f32, f32)>,
    pub hold_until: Option<Instant>,
    pub menu_open: bool,
    pub preview_open: bool,
    pub forced_visible: bool,
    pub manual_until: Option<Instant>,
    pub bounce: HashMap<String, Instant>,
    /// Deadline while waiting for the backdrop capture to finish.
    pub capture_wait_until: Option<Instant>,
    /// Peak magnification scale (see `config::Settings::zoom`).
    pub zoom: f32,
    /// Magnification on or off.
    pub magnify: bool,
    /// Window hover previews on or off: reserves enough width along the dock for multi-window cards.
    pub window_preview: bool,
    /// Hide when the pointer leaves (see `config::Settings::auto_hide`); false keeps it visible.
    pub auto_hide: bool,
    /// Length of the monitor along the dock (its width, or its height for a left/right dock):
    /// the surface and the magnified dock never exceed it.
    pub max_w: f32,
    pub drag: Option<DragState>,
    /// Visual offsets (logical px) of slots that just changed place; they decay to zero.
    pub shift: HashMap<String, f32>,
    /// Screen edge of the dock (see the module docs for the abstract space).
    pub pos: Position,
    /// Visual style (`Dock` floating capsule or `Taskbar` edge-to-edge compact bar).
    pub style: DockStyle,
    /// Logical length along the dock reserved at the trailing edge for system status widgets.
    pub status_reserve: f32,
    /// Enable the soft cursor-following glow on the glass surface.
    pub hover_glow: bool,
}

impl Layout {
    pub fn new() -> Layout {
        let mut l = Layout {
            slots: vec![],
            w: 800.0,
            h: 200.0,
            reveal: 0.0,
            label_alpha: 0.0,
            hover: 0.0,
            label_slot: None,
            pointer: None,
            hold_until: None,
            menu_open: false,
            preview_open: false,
            forced_visible: false,
            manual_until: None,
            bounce: HashMap::new(),
            capture_wait_until: None,
            zoom: ZOOM,
            magnify: true,
            window_preview: true,
            auto_hide: true,
            max_w: f32::INFINITY,
            drag: None,
            shift: HashMap::new(),
            pos: Position::Bottom,
            style: DockStyle::Dock,
            status_reserve: 0.0,
            hover_glow: true,
        };
        l.resize_for_slots();
        l
    }

    pub fn is_taskbar(&self) -> bool {
        self.style == DockStyle::Taskbar
    }
    pub fn icon_size(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_ICON
        } else {
            ICON
        }
    }
    pub fn app_menu_base(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_APP_MENU_BASE
        } else {
            APP_MENU_BASE
        }
    }
    pub fn add_base(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_ADD_BASE
        } else {
            ADD_BASE
        }
    }
    pub fn sep_w(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_SEP_W
        } else {
            SEP_W
        }
    }
    pub fn gap(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_GAP
        } else {
            GAP
        }
    }
    pub fn pad_x(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_PAD_X
        } else {
            PAD_X
        }
    }
    pub fn pad_top(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_PAD_TOP
        } else {
            PAD_TOP
        }
    }
    pub fn pad_bottom(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_PAD_BOTTOM
        } else {
            PAD_BOTTOM
        }
    }
    pub fn panel_h(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_PANEL_H
        } else {
            PANEL_H
        }
    }
    pub fn bottom_gap(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_BOTTOM_GAP
        } else {
            BOTTOM_GAP
        }
    }
    pub fn zoom_range(&self) -> f32 {
        if self.is_taskbar() {
            TASKBAR_ZOOM_RANGE
        } else {
            ZOOM_RANGE
        }
    }
    pub fn panel_radius(&self) -> f32 {
        if self.is_taskbar() {
            0.0
        } else {
            self.panel_h() * 0.5
        }
    }

    /// Size `(width, height)` of the surface on the screen.
    pub fn screen_size(&self) -> (f32, f32) {
        if self.pos.is_vertical() {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        }
    }

    /// Surface point (pointer position) -> abstract point.
    pub fn to_abs(&self, p: (f32, f32)) -> (f32, f32) {
        unmap_pt(self.pos, p, self.h)
    }

    /// Peak icon scale in use: 1.0 when magnification is off.
    pub fn eff_zoom(&self) -> f32 {
        if !self.magnify {
            return 1.0;
        }
        let icon = self.icon_size();
        let gap = self.gap();
        let zr = self.zoom_range();
        let margin = if self.is_taskbar() { 0.0 } else { 2.0 * SIDE_MARGIN };
        // Never wider than the monitor: with many icons the peak zoom is reduced until the
        // magnified dock (and its surface) still fits in `max_w`.
        let room = self.max_w - margin - self.rest_total();
        let cap = 1.0 + room.max(0.0) / (icon * (zr / (icon + gap)) * 1.15);
        self.zoom.max(1.0).min(cap.max(1.0))
    }

    pub fn slots_rest_width(&self) -> f32 {
        let n = self.slots.len();
        if n == 0 {
            return self.icon_size();
        }
        self.slots.iter().map(|s| s.base).sum::<f32>() + self.gap() * (n as f32 - 1.0)
    }

    fn status_block_width(&self) -> f32 {
        if self.status_reserve <= 0.0 {
            return 0.0;
        }
        if self.is_taskbar() {
            self.gap() + self.status_reserve
        } else {
            self.gap() + self.sep_w() + self.gap() + self.status_reserve
        }
    }

    pub fn rest_total(&self) -> f32 {
        2.0 * self.pad_x() + self.slots_rest_width() + self.status_block_width()
    }

    /// Computes the surface size. Returns `true` if it changed.
    pub fn resize_for_slots(&mut self) -> bool {
        let z = self.eff_zoom();
        let icon = self.icon_size();
        let gap = self.gap();
        let zr = self.zoom_range();
        let mut w = if self.is_taskbar() && self.max_w.is_finite() {
            (self.max_w.round() as i32).max(2)
        } else {
            let extra = (z - 1.0) * icon * (zr / (icon + gap)) * 1.15;
            let mut w = (self.rest_total() + extra).ceil() as i32 + 2 * SIDE_MARGIN as i32;
            if self.window_preview {
                w = w.max(760);
            }
            w += w % 2;
            if self.max_w.is_finite() {
                w = w.min(self.max_w as i32 - (self.max_w as i32) % 2);
            }
            w
        };
        if !self.is_taskbar() {
            w = w.max(2);
        }
        let mut h = (z * icon + self.pad_top() + self.pad_bottom() + self.bottom_gap() + LABEL_SPACE + 24.0).ceil() as i32;
        h += h % 2;
        let changed = (w as f32 - self.w).abs() > 0.5 || (h as f32 - self.h).abs() > 0.5;
        self.w = w as f32;
        self.h = h as f32;
        changed
    }

    fn slots_start_x(&self, slots_w: f32, panel_left: f32) -> f32 {
        let pad_x = self.pad_x();
        if self.is_taskbar() {
            let right_reserve = if self.status_reserve > 0.0 {
                self.status_reserve + self.gap()
            } else {
                0.0
            };
            let max_right = (self.w - pad_x - right_reserve).max(pad_x);
            (self.w / 2.0 - slots_w / 2.0)
                .min(max_right - slots_w)
                .max(pad_x)
        } else {
            panel_left + pad_x
        }
    }

    pub fn rest_centers(&self) -> Vec<f32> {
        let total = self.rest_total();
        let slots_w = self.slots_rest_width();
        let panel_left = if self.is_taskbar() {
            0.0
        } else {
            self.w / 2.0 - total / 2.0
        };
        let mut x = self.slots_start_x(slots_w, panel_left);
        let gap = self.gap();
        let mut out = Vec::with_capacity(self.slots.len());
        for s in &self.slots {
            out.push(x + s.base / 2.0);
            x += s.base + gap;
        }
        out
    }

    /// Current positions from each element's animated scale. Returns `(left, total_width)`.
    pub fn layout(&mut self) -> (f32, f32) {
        let n = self.slots.len();
        let gap = self.gap();
        let pad_x = self.pad_x();
        let mut slots_w = gap * (n.max(1) as f32 - 1.0);
        for s in &mut self.slots {
            s.w = if s.kind == Kind::Sep { s.base } else { s.base * s.s };
            slots_w += s.w;
        }
        let (left, total) = if self.is_taskbar() {
            (0.0, self.w)
        } else {
            let total = 2.0 * pad_x + slots_w + self.status_block_width();
            (self.w / 2.0 - total / 2.0, total)
        };
        let mut x = self.slots_start_x(slots_w, left);
        for s in &mut self.slots {
            s.x = x + self.shift.get(&s.key).copied().unwrap_or(0.0);
            x += s.w + gap;
        }
        (left, total)
    }

    fn pointer_to_rest(&self, px: f32, rest: &[f32]) -> f32 {
        if self.slots.is_empty() {
            return px;
        }
        let cs: Vec<f32> = self.slots.iter().map(|s| s.x + s.w / 2.0).collect();
        if px <= cs[0] {
            return rest[0] + (px - cs[0]);
        }
        let last = cs.len() - 1;
        if px >= cs[last] {
            return rest[last] + (px - cs[last]);
        }
        for i in 0..last {
            if cs[i] <= px && px <= cs[i + 1] {
                let t = (px - cs[i]) / (cs[i + 1] - cs[i]).max(1e-6);
                return rest[i] + t * (rest[i + 1] - rest[i]);
            }
        }
        px
    }

    pub fn slot_at(&self, x: f32) -> Option<usize> {
        let half_gap = self.gap() / 2.0;
        self.slots
            .iter()
            .position(|s| s.interactive() && s.x - half_gap <= x && x <= s.x + s.w + half_gap)
    }

    pub fn want_visible(&self, now: Instant) -> bool {
        !self.auto_hide
            || self.pointer.is_some()
            || self.menu_open
            || self.preview_open
            || self.forced_visible
            || self.manual_until.is_some_and(|t| now < t)
            || self.hold_until.is_some_and(|t| now < t)
    }

    /// Current geometry of the panel inside the surface.
    pub fn panel_geom(&mut self) -> PanelGeom {
        let (left, total) = self.layout();
        let panel_h = self.panel_h();
        let bottom_gap = self.bottom_gap();
        let slide = (1.0 - self.reveal).max(0.0).powf(1.6) * (panel_h + bottom_gap + 30.0);
        let bottom = self.h - bottom_gap + slide;
        PanelGeom {
            left,
            top: bottom - panel_h,
            width: total,
            height: panel_h,
        }
    }

    /// Resting position of the panel's top edge (not slid down).
    pub fn rest_top(&self) -> f32 {
        self.h - self.bottom_gap() - self.panel_h()
    }

    /// Advances the animation by `dt` seconds. `capturing`: a backdrop capture is in flight.
    /// `StepResult::busy` stays true while anything is still animating.
    pub fn step(&mut self, dt: f32, now: Instant, need_capture: bool, capturing: bool) -> StepResult {
        let mut busy = false;
        let mut start_capture = false;
        let want = self.want_visible(now);
        let mut target = if want { 1.0 } else { 0.0 };
        if want && self.reveal < 0.02 {
            if need_capture && !capturing && self.capture_wait_until.is_none() {
                start_capture = true;
                self.capture_wait_until = Some(now + CAPTURE_WAIT);
            }
            if let Some(t) = self.capture_wait_until {
                if (capturing || start_capture) && now < t {
                    target = 0.0;
                    busy = true;
                }
            }
        }
        if !want {
            self.capture_wait_until = None;
        }
        let k = 1.0 - (-dt * K_REVEAL).exp();
        if (target - self.reveal).abs() > 0.002 {
            self.reveal += (target - self.reveal) * k;
            busy = true;
        } else {
            self.reveal = target;
        }
        if self.pointer.is_none() && self.hold_until.is_some_and(|t| now < t) {
            busy = true; // waiting for the hide delay to expire
        }

        // magnification
        let rest = self.rest_centers();
        let zoom_on = self.magnify && self.drag.is_none() && self.pointer.is_some() && self.reveal > 0.55;
        let zoom = self.eff_zoom();
        let u = match (zoom_on, self.pointer) {
            (true, Some((px, _))) => Some(self.pointer_to_rest(px, &rest)),
            _ => None,
        };
        let ks = 1.0 - (-dt * K_SCALE).exp();
        let zr = self.zoom_range();
        for (i, s) in self.slots.iter_mut().enumerate() {
            if !s.interactive() {
                continue;
            }
            let mut ts = 1.0;
            if let Some(u) = u {
                let d = (u - rest[i]).abs() / zr;
                if d < 1.0 {
                    ts = 1.0 + (zoom - 1.0) * 0.5 * (1.0 + (std::f32::consts::PI * d).cos());
                }
            }
            if (ts - s.s).abs() > 0.0015 {
                s.s += (ts - s.s) * ks;
                busy = true;
            } else {
                s.s = ts;
            }
        }

        // name pill of the icon under the pointer
        let hov = match (self.drag.is_none() && self.reveal > 0.55, self.pointer) {
            (true, Some((px, _))) => self.slot_at(px),
            _ => None,
        };
        let mut tl = 0.0;
        if let Some(i) = hov {
            if matches!(self.slots[i].kind, Kind::App | Kind::AppMenu) {
                self.label_slot = Some(i);
                tl = 1.0;
            }
        }
        let kl = 1.0 - (-dt * K_LABEL).exp();
        if (tl - self.label_alpha).abs() > 0.004 {
            self.label_alpha += (tl - self.label_alpha) * kl;
            busy = true;
        } else {
            self.label_alpha = tl;
        }

        // strength of the pointer light on the glass
        let th = if zoom_on && self.hover_glow { 1.0 } else { 0.0 };
        if (th - self.hover).abs() > 0.004 {
            self.hover += (th - self.hover) * kl;
            busy = true;
        } else {
            self.hover = th;
        }

        // launch bounce
        let t_max = BOUNCE_TIME * 3.2;
        self.bounce
            .retain(|_, t0| now.duration_since(*t0).as_secs_f32() <= t_max);
        if !self.bounce.is_empty() {
            busy = true;
        }

        if !self.shift.is_empty() {
            let k = 1.0 - (-dt * K_SHIFT).exp();
            self.shift.retain(|_, v| {
                *v -= *v * k;
                v.abs() > 0.25
            });
            busy = true;
        }

        self.layout();
        StepResult { busy, start_capture }
    }

    /// Input region `(a, c, along_len, cross_len)` in abstract logical px (`input_rects_screen`
    /// gives it in surface px). Rectangles that take the pointer: the hot strip at the screen edge, plus (once it shows) the panel
    /// where it physically is right now. Two rects, not their bounding box, so the empty space
    /// beside the panel above the (wider) hot strip does not count as dock.
    pub fn input_rects(&mut self) -> Vec<(i32, i32, i32, i32)> {
        let h = self.h;
        let (left, total) = self.layout();
        let (hot_x, hot_w) = if self.is_taskbar() {
            (0.0, self.w.ceil())
        } else {
            let hw = self.rest_total() + HOT_PAD;
            ((self.w / 2.0 - hw / 2.0).max(0.0), hw.min(self.w))
        };
        let hot = (hot_x as i32, (h - HOT_H) as i32, hot_w as i32, HOT_H as i32);
        if self.reveal < 0.02 {
            return vec![hot];
        }
        // Only the panel's physical surface where it is NOW (it slides down while hiding),
        // plus the bottom hot strip: pointing at the empty place the dock just left must not
        // bring it back up, touching the dock itself or the bottom edge does.
        let top = self.panel_geom().top;
        let lift = self
            .slots
            .iter()
            .filter(|s| s.interactive())
            .map(|s| s.w - s.base)
            .fold(0.0f32, f32::max);
        let y0 = (top - lift - 6.0).max(0.0).min(h - HOT_H);
        let panel = if self.is_taskbar() {
            (0, y0 as i32, self.w.ceil() as i32, (h - y0).ceil() as i32)
        } else {
            (
                (left - 6.0) as i32,
                y0 as i32,
                (total + 12.0).ceil() as i32,
                (h - y0).ceil() as i32,
            )
        };
        vec![panel, hot]
    }

    /// `input_rects` in surface coordinates (what the compositor is told).
    pub fn input_rects_screen(&mut self) -> Vec<(i32, i32, i32, i32)> {
        let (pos, h) = (self.pos, self.h);
        self.input_rects()
            .into_iter()
            .map(|(x, y, w, hh)| {
                let r = map_rect(pos, [x as f32, y as f32, w as f32, hh as f32], h);
                (r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32)
            })
            .collect()
    }

    fn draggable_indices(&self) -> Vec<usize> {
        (0..self.slots.len()).filter(|&i| self.slots[i].draggable).collect()
    }

    /// Keys of the draggable slots in their current order.
    pub fn draggable_keys(&self) -> Vec<String> {
        self.draggable_indices()
            .iter()
            .map(|&i| self.slots[i].key.clone())
            .collect()
    }

    /// Starts dragging the slot `key`, grabbed at `pointer_x`. False if it is not draggable.
    pub fn begin_drag(&mut self, key: &str, pointer_x: f32) -> bool {
        self.layout();
        let Some(s) = self.slots.iter().find(|s| s.key == key && s.draggable) else {
            return false;
        };
        // The icon may be magnified when the drag starts: keep the same relative grab point.
        let frac = ((pointer_x - s.x) / s.w.max(1.0)).clamp(0.0, 1.0);
        let icon = self.icon_size();
        self.drag = Some(DragState {
            key: key.to_string(),
            x: s.x,
            grab_dx: frac * icon,
            origin: self.draggable_keys(),
        });
        true
    }

    /// Moves the dragged icon with the pointer and reorders the slots around it. Returns true
    /// if the order changed.
    pub fn drag_to(&mut self, pointer_x: f32) -> bool {
        let Some(mut d) = self.drag.take() else {
            return false;
        };
        let idxs = self.draggable_indices();
        let n = idxs.len();
        let Some(cur) = idxs.iter().position(|&i| self.slots[i].key == d.key) else {
            self.drag = Some(d);
            return false;
        };
        let icon = self.icon_size();
        let gap = self.gap();
        // Resting layout, so the cells do not depend on how magnified the icons still are.
        let left0 = self.rest_centers()[idxs[0]] - icon / 2.0;
        let pitch = icon + gap;
        d.x = (pointer_x - d.grab_dx).clamp(left0, left0 + (n as f32 - 1.0) * pitch);
        let centre = d.x + icon / 2.0;
        let target = (((centre - left0) / pitch).floor().max(0.0) as usize).min(n - 1);
        let moved = target != cur;
        if moved {
            let before: Vec<(String, f32)> = self.slots.iter().map(|s| (s.key.clone(), s.x)).collect();
            let slot = self.slots.remove(idxs[cur]);
            self.slots.insert(idxs[target], slot);
            for (k, _) in &before {
                self.shift.remove(k);
            }
            self.layout(); // resting positions in the new order
            for s in &self.slots {
                if s.key == d.key {
                    continue;
                }
                if let Some((_, old_x)) = before.iter().find(|(k, _)| *k == s.key) {
                    let off = old_x - s.x;
                    if off.abs() > 0.1 {
                        self.shift.insert(s.key.clone(), off);
                    }
                }
            }
        }
        self.drag = Some(d);
        moved
    }

    /// Drops the icon. Returns the new order of the draggable slots if it differs from the one
    /// at the start of the drag. The dropped icon glides from where it was released.
    pub fn end_drag(&mut self) -> Option<Vec<String>> {
        let d = self.drag.take()?;
        self.shift.remove(&d.key);
        self.layout();
        if let Some(s) = self.slots.iter().find(|s| s.key == d.key) {
            let off = d.x - s.x;
            if off.abs() > 0.1 {
                self.shift.insert(d.key.clone(), off);
            }
        }
        let now = self.draggable_keys();
        (now != d.origin).then_some(now)
    }

    /// Forgets the drag without keeping the new order (the caller rebuilds the slots).
    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.shift.clear();
    }

    pub fn bounce_offset(&self, key: &str, now: Instant) -> f32 {
        match self.bounce.get(key) {
            None => 0.0,
            Some(t0) => {
                let tt = now.duration_since(*t0).as_secs_f32() / BOUNCE_TIME;
                (std::f32::consts::PI * tt).sin().abs() * BOUNCE_HEIGHT * (1.0 - tt / 3.2).max(0.0)
            }
        }
    }
}

pub struct StepResult {
    pub busy: bool,
    pub start_capture: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(kind: Kind, key: &str, base: f32) -> Slot {
        Slot {
            kind,
            entry: 0,
            key: key.into(),
            base,
            s: 1.0,
            x: 0.0,
            w: base,
            draggable: kind == Kind::App,
        }
    }

    /// Eight apps, a separator and the "+" button: the shape of a typical dock.
    fn typical_layout() -> Layout {
        let mut l = Layout::new();
        l.slots = (0..8).map(|i| slot(Kind::App, &format!("app{i}"), ICON)).collect();
        l.slots.push(slot(Kind::Sep, "sep", SEP_W));
        l.slots.push(slot(Kind::Add, "add", ADD_BASE));
        l.resize_for_slots();
        l
    }

    fn settle(l: &mut Layout, now: Instant, steps: usize) {
        for _ in 0..steps {
            l.step(1.0 / 60.0, now, false, false);
        }
    }

    #[test]
    fn every_edge_maps_points_and_rects_consistently() {
        for pos in Position::ALL {
            let (w, h) = (400.0, 100.0);
            let (sw, sh) = if pos.is_vertical() { (h, w) } else { (w, h) };
            let on_screen = |p: (f32, f32)| p.0 >= 0.0 && p.0 <= sw && p.1 >= 0.0 && p.1 <= sh;
            for p in [(0.0, 0.0), (400.0, 100.0), (123.0, 7.0), (399.0, 99.0)] {
                let s = map_pt(pos, p, h);
                assert!(on_screen(s), "{pos:?} {p:?} -> {s:?}");
                let back = unmap_pt(pos, s, h);
                assert!((back.0 - p.0).abs() < 1e-4 && (back.1 - p.1).abs() < 1e-4);
            }
            // The edge row (largest cross) lies on the screen edge of the position.
            let e = map_pt(pos, (50.0, h), h);
            match pos {
                Position::Bottom => assert_eq!(e.1, sh),
                Position::Top => assert_eq!(e.1, 0.0),
                Position::Left => assert_eq!(e.0, 0.0),
                Position::Right => assert_eq!(e.0, sw),
            }
            // A rect maps to the bounding box of its mapped corners.
            let r = [30.0, 20.0, 60.0, 40.0];
            let m = map_rect(pos, r, h);
            let c0 = map_pt(pos, (r[0], r[1]), h);
            let c1 = map_pt(pos, (r[0] + r[2], r[1] + r[3]), h);
            assert!((m[0] - c0.0.min(c1.0)).abs() < 1e-4 && (m[1] - c0.1.min(c1.1)).abs() < 1e-4);
            assert!((m[2] - (c1.0 - c0.0).abs()).abs() < 1e-4 && (m[3] - (c1.1 - c0.1).abs()).abs() < 1e-4);
            // Moving towards smaller cross (away from the edge) moves away from the screen edge.
            let v = map_vec(pos, (0.0, -1.0));
            let a = map_pt(pos, (50.0, 50.0), h);
            let b = map_pt(pos, (50.0, 49.0), h);
            assert_eq!((b.0 - a.0, b.1 - a.1), v);
        }
    }

    #[test]
    fn screen_input_rects_keep_the_hot_strip_on_the_screen_edge() {
        for pos in Position::ALL {
            let mut l = typical_layout();
            l.pos = pos;
            let (sw, sh) = l.screen_size();
            let r = l.input_rects_screen();
            assert_eq!(r.len(), 1);
            let (x, y, w, h) = r[0];
            assert!(
                x >= 0 && y >= 0 && (x + w) as f32 <= sw && (y + h) as f32 <= sh,
                "{pos:?} {r:?}"
            );
            match pos {
                Position::Bottom => assert!(y + h == sh as i32 && h == HOT_H as i32),
                Position::Top => assert!(y == 0 && h == HOT_H as i32),
                Position::Left => assert!(x == 0 && w == HOT_H as i32),
                Position::Right => assert!(x + w == sw as i32 && w == HOT_H as i32),
            }
        }
    }

    #[test]
    fn surface_has_even_size_and_room_for_the_zoomed_dock() {
        let l = typical_layout();
        assert_eq!(l.w as i32 % 2, 0);
        assert_eq!(l.h as i32 % 2, 0);
        // Wide enough for the resting dock plus the growth caused by magnification.
        assert!(l.w > l.rest_total() + 2.0 * SIDE_MARGIN);
        // Tall enough for a fully zoomed icon, the panel padding and the label space.
        assert!(l.h >= ZOOM * ICON + PAD_TOP + PAD_BOTTOM + BOTTOM_GAP + LABEL_SPACE);
    }

    #[test]
    fn resting_dock_is_centred_and_ordered() {
        let mut l = typical_layout();
        let (left, total) = l.layout();
        assert!(
            (left + total / 2.0 - l.w / 2.0).abs() < 0.01,
            "dock must be centred in its surface"
        );
        assert!((total - l.rest_total()).abs() < 0.01);
        for pair in l.slots.windows(2) {
            assert!(pair[1].x > pair[0].x, "slots must be laid out left to right");
        }
    }

    #[test]
    fn magnification_peaks_under_the_pointer_and_falls_off() {
        let mut l = typical_layout();
        let now = Instant::now();
        let rest = l.rest_centers();
        let target = 3;
        l.pointer = Some((rest[target], l.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
        settle(&mut l, now, 240);

        let scales: Vec<f32> = l.slots.iter().filter(|s| s.kind == Kind::App).map(|s| s.s).collect();
        let (peak_idx, peak) = scales
            .iter()
            .copied()
            .enumerate()
            .fold((0, 0.0), |a, (i, v)| if v > a.1 { (i, v) } else { a });
        assert!(
            (peak_idx as i32 - target as i32).abs() <= 1,
            "peak at {peak_idx}, expected near {target}"
        );
        assert!(
            peak > ZOOM - 0.05 && peak <= ZOOM + 0.001,
            "peak scale {peak} should reach ZOOM ({ZOOM})"
        );
        // Far-away icons are untouched.
        assert!(
            (scales[7] - 1.0).abs() < 0.01,
            "icon far from the pointer must stay at 1.0, got {}",
            scales[7]
        );
        // The dock widened.
        let (_, total) = l.layout();
        assert!(total > l.rest_total() + 20.0);
    }

    #[test]
    fn magnification_relaxes_when_the_pointer_leaves() {
        let mut l = typical_layout();
        let now = Instant::now();
        let rest = l.rest_centers();
        l.pointer = Some((rest[2], l.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
        settle(&mut l, now, 200);
        assert!(l.slots[2].s > 1.5);
        l.pointer = None;
        settle(&mut l, now, 400);
        assert!(
            l.slots.iter().all(|s| (s.s - 1.0).abs() < 0.01),
            "every icon must return to its resting size"
        );
    }

    #[test]
    fn hidden_dock_only_exposes_a_thin_hot_zone() {
        let mut l = typical_layout();
        assert_eq!(l.reveal, 0.0);
        let r = l.input_rects();
        assert_eq!(r.len(), 1, "hidden: only the hot strip");
        let (x, y, w, h) = r[0];
        assert_eq!(h, HOT_H as i32);
        assert_eq!(y, (l.h - HOT_H) as i32);
        assert!(
            w as f32 >= l.rest_total(),
            "the hot zone must be at least as wide as the resting dock"
        );
        assert!(x >= 0 && (x + w) as f32 <= l.w);
    }

    #[test]
    fn while_hiding_only_the_sliding_panel_and_the_edge_take_the_pointer() {
        let mut l = typical_layout();
        let inside = |r: &[(i32, i32, i32, i32)], x: f32, y: f32| {
            r.iter().any(|&(rx, ry, rw, rh)| {
                x >= rx as f32 && x < (rx + rw) as f32 && y >= ry as f32 && y < (ry + rh) as f32
            })
        };
        l.reveal = 1.0;
        let rest_top = l.rest_top();
        // Halfway down: the place the panel's top just left is no longer part of the dock.
        l.reveal = 0.5;
        let r = l.input_rects();
        let g = l.panel_geom();
        assert!(g.top > rest_top + 10.0, "the panel did slide down");
        assert!(
            !inside(&r, l.w / 2.0, rest_top + 2.0),
            "an empty spot where the dock was must not reveal it"
        );
        assert!(
            inside(&r, l.w / 2.0, g.top + 2.0),
            "the panel's current surface is still inside"
        );
        // Beside the panel (above the wider hot strip) is empty space too.
        assert!(
            !inside(&r, g.left - 20.0, g.top + 2.0),
            "empty space beside the panel must not count"
        );
        // The bottom hot strip (the gesture that shows the dock) is always included.
        let hot_w = l.rest_total() + HOT_PAD;
        assert!(inside(&r, l.w / 2.0 - hot_w / 2.0 + 2.0, l.h - 1.0));
        assert!(inside(&r, l.w / 2.0 + hot_w / 2.0 - 2.0, l.h - 1.0));
    }

    #[test]
    fn zoom_is_capped_so_the_dock_fits_the_monitor() {
        let mut l = typical_layout();
        while l.slots.len() < 24 {
            let mut s = l.slots[0].clone();
            s.key = format!("extra{}", l.slots.len());
            l.slots.insert(1, s);
        }
        l.zoom = crate::config::ZOOM_MAX;
        l.max_w = 1600.0;
        l.resize_for_slots();
        assert!(l.w <= 1600.0, "surface {} wider than the monitor", l.w);
        assert!(l.eff_zoom() < crate::config::ZOOM_MAX);
        // Peak magnification under the pointer still fits.
        let t0 = Instant::now();
        l.reveal = 1.0;
        for i in 0..200u64 {
            l.pointer = Some((l.w * (i as f32 % 40.0) / 40.0, l.h - 20.0));
            l.step(1.0 / 60.0, t0 + Duration::from_millis(i * 16), false, false);
            let (left, total) = l.layout();
            assert!(
                left >= 0.0 && left + total <= l.w + 0.5,
                "magnified dock {left}+{total} > {}",
                l.w
            );
        }
    }

    #[test]
    fn zoom_up_to_five_fits_the_surface() {
        let mut l = typical_layout();
        l.zoom = crate::config::ZOOM_MAX;
        l.resize_for_slots();
        assert!(l.h >= 5.0 * ICON + PANEL_H, "room for a 5x icon above the panel");
    }

    #[test]
    fn without_auto_hide_the_dock_stays_visible() {
        let mut l = Layout::new();
        l.auto_hide = false;
        let t0 = Instant::now();
        assert!(l.want_visible(t0), "no pointer, no menu: still wanted");
        for i in 1..=60 {
            l.step(1.0 / 60.0, t0 + Duration::from_millis(i * 16), false, false);
        }
        assert!(l.reveal > 0.99);
    }

    #[test]
    fn reveal_follows_the_pointer_and_respects_the_hide_delay() {
        let mut l = typical_layout();
        let t0 = Instant::now();
        // Pointer arrives: the dock slides in.
        l.pointer = Some((l.w / 2.0, l.h - 2.0));
        settle(&mut l, t0, 240);
        assert!(l.reveal > 0.99);

        // Pointer leaves: it stays up during the hold delay...
        l.pointer = None;
        l.hold_until = Some(t0 + HIDE_DELAY);
        l.step(1.0 / 60.0, t0 + HIDE_DELAY / 2, false, false);
        assert!(l.want_visible(t0 + HIDE_DELAY / 2));
        assert!(l.reveal > 0.99);

        // ...and slides away once the delay has passed.
        let later = t0 + HIDE_DELAY + Duration::from_millis(50);
        assert!(!l.want_visible(later));
        settle(&mut l, later, 240);
        assert!(l.reveal < 0.01);
    }

    #[test]
    fn menu_and_empty_workspace_keep_the_dock_visible() {
        let mut l = typical_layout();
        let now = Instant::now();
        assert!(!l.want_visible(now));
        l.menu_open = true;
        assert!(l.want_visible(now));
        l.menu_open = false;
        l.forced_visible = true;
        assert!(l.want_visible(now));
    }

    #[test]
    fn launch_bounce_decays_to_nothing() {
        let mut l = typical_layout();
        let t0 = Instant::now();
        l.bounce.insert("app0".into(), t0);
        let mid = l.bounce_offset("app0", t0 + Duration::from_millis(140));
        assert!(mid > 0.0 && mid <= BOUNCE_HEIGHT, "mid-bounce offset {mid}");
        assert_eq!(l.bounce_offset("app0", t0 + Duration::from_secs(10)), 0.0);
        assert_eq!(l.bounce_offset("missing", t0), 0.0);
    }

    #[test]
    fn slot_hit_testing_ignores_separators() {
        let mut l = typical_layout();
        l.layout();
        let sep = l.slots.iter().find(|s| s.kind == Kind::Sep).unwrap().clone();
        assert!(l
            .slot_at(sep.x + sep.w / 2.0)
            .is_none_or(|i| l.slots[i].kind != Kind::Sep));
        let first = l.slots[0].clone();
        assert_eq!(l.slot_at(first.x + first.w / 2.0), Some(0));
        assert_eq!(l.slot_at(-50.0), None);
    }

    #[test]
    fn dragging_reorders_and_reports_the_new_order() {
        let mut l = typical_layout();
        l.layout();
        let start = l.slots[0].x + ICON / 2.0;
        assert!(l.begin_drag("app0", start));
        // Far to the right: app0 ends up the last draggable slot, before the separator.
        assert!(l.drag_to(start + 20.0 * (ICON + GAP)));
        let keys = l.draggable_keys();
        assert_eq!(keys.last().map(String::as_str), Some("app0"));
        assert_eq!(keys.len(), 8);
        assert_eq!(l.slots[8].kind, Kind::Sep, "non-draggable slots keep their place");
        assert_eq!(l.slots[9].kind, Kind::Add);
        let order = l.end_drag().expect("order changed");
        assert_eq!(order[0], "app1");
        assert_eq!(order[7], "app0");
        assert!(l.drag.is_none());
    }

    #[test]
    fn dragging_inside_the_own_cell_changes_nothing() {
        let mut l = typical_layout();
        l.layout();
        let start = l.slots[3].x + ICON / 2.0;
        assert!(l.begin_drag("app3", start));
        assert!(!l.drag_to(start + 5.0));
        assert!(l.end_drag().is_none());
        assert!(!l.begin_drag("sep", 0.0), "separators are not draggable");
        assert!(!l.begin_drag("add", 0.0), "the + button is not draggable");
    }

    #[test]
    fn displaced_icons_glide_and_the_shift_decays() {
        let mut l = typical_layout();
        l.layout();
        let start = l.slots[0].x + ICON / 2.0;
        l.begin_drag("app0", start);
        l.drag_to(start + ICON + GAP + 2.0); // one cell to the right: app1 moves left
        assert!(
            l.shift.get("app1").is_some_and(|v| *v > 0.0),
            "app1 starts at its old place"
        );
        l.layout(); // applies the shift to the slot positions
        let before = l.slots.iter().find(|s| s.key == "app1").unwrap().x;
        let now = Instant::now();
        settle(&mut l, now, 90);
        assert!(l.shift.is_empty(), "the glide ends");
        let after = l.slots.iter().find(|s| s.key == "app1").unwrap().x;
        assert!(after < before, "app1 moved left to its new cell");
    }

    #[test]
    fn dragging_disables_magnification() {
        let mut l = typical_layout();
        let now = Instant::now();
        let rest = l.rest_centers();
        l.pointer = Some((rest[3], l.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
        l.begin_drag("app3", rest[3]);
        settle(&mut l, now, 120);
        assert!(l.slots.iter().all(|s| (s.s - 1.0).abs() < 0.01));
    }

    #[test]
    fn magnification_can_be_turned_off_or_tuned() {
        let mut l = typical_layout();
        let now = Instant::now();
        let h_default = l.h;
        l.magnify = false;
        l.resize_for_slots();
        assert!(l.h < h_default, "no room for zoomed icons is needed");
        let rest = l.rest_centers();
        l.pointer = Some((rest[3], l.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
        settle(&mut l, now, 240);
        assert!(l.slots.iter().all(|s| (s.s - 1.0).abs() < 0.001));

        l.magnify = true;
        l.zoom = 1.4;
        settle(&mut l, now, 240);
        let peak = l.slots.iter().map(|s| s.s).fold(0.0f32, f32::max);
        assert!(peak > 1.35 && peak <= 1.401, "peak {peak} follows the configured zoom");
    }

    #[test]
    fn taskbar_spans_full_monitor_and_avoids_status_tray_overlap() {
        let mut l = Layout::new();
        l.style = DockStyle::Taskbar;
        l.max_w = 1920.0;
        l.status_reserve = 180.0;
        l.slots = (0..6)
            .map(|i| slot(Kind::App, &format!("app{i}"), TASKBAR_ICON))
            .collect();
        l.resize_for_slots();

        assert_eq!(l.w, 1920.0);
        assert_eq!(l.panel_h(), TASKBAR_PANEL_H);
        assert_eq!(l.bottom_gap(), 0.0);
        assert_eq!(l.panel_radius(), 0.0);
        let pg = l.panel_geom();
        assert_eq!(pg.left, 0.0);
        assert_eq!(pg.width, 1920.0);

        let rest = l.rest_centers();
        let mid = (rest.first().unwrap() + rest.last().unwrap()) * 0.5;
        assert!((mid - 960.0).abs() < 1.0, "slots stay centered like Windows 11");

        // On a narrow monitor with a wide status tray, slots shift left to avoid colliding.
        l.max_w = 420.0;
        l.resize_for_slots();
        let (_, _) = l.layout();
        let last = l.slots.last().unwrap();
        let status_left = l.w - l.pad_x() - l.status_reserve;
        assert!(
            last.x + last.w <= status_left + 0.01,
            "last slot {}..{} overlaps status tray at {status_left}",
            last.x,
            last.x + last.w
        );
    }

    #[test]
    fn floating_dock_expands_for_status_reserve_and_app_menu_drag() {
        let mut l = typical_layout();
        let base_w = l.rest_total();
        l.status_reserve = 120.0;
        assert!(
            (l.rest_total() - (base_w + GAP + SEP_W + GAP + 120.0)).abs() < 0.01,
            "floating dock reserves separator and status tray width"
        );
        l.slots.insert(0, slot(Kind::AppMenu, "appmenu", APP_MENU_BASE));
        l.slots.insert(1, slot(Kind::Sep, "sep0", SEP_W));
        l.resize_for_slots();
        l.layout();
        let first_app = l.slots.iter().find(|s| s.key == "app0").unwrap().clone();
        assert!(l.begin_drag("app0", first_app.x + ICON / 2.0));
        assert!(l.drag_to(first_app.x + 20.0 * (ICON + GAP)));
        assert_eq!(l.slots[0].kind, Kind::AppMenu);
        assert_eq!(l.slots[1].kind, Kind::Sep);
        assert_eq!(l.draggable_keys().last().map(String::as_str), Some("app0"));
    }

    #[test]
    fn hover_glow_disabled_keeps_hover_at_zero() {
        let mut l = typical_layout();
        l.hover_glow = false;
        let now = Instant::now();
        let rest = l.rest_centers();
        l.pointer = Some((rest[2], l.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
        settle(&mut l, now, 240);
        assert!(l.reveal > 0.99);
        assert_eq!(l.hover, 0.0);
    }
}
