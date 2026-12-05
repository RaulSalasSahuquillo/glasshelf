//! Window hover previews for open dock apps: Wayland `hyprland-toplevel-export-v1` protocol
//! bindings, pure popup/card layout across all four screen edges, hit-testing and hover state.
use crate::config::Position;
use std::time::{Duration, Instant};

#[allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
#[allow(non_upper_case_globals, non_snake_case, unused_imports, clippy::all)]
pub mod proto {
    use foreign_toplevel::*;
    use smithay_client_toolkit::reexports::protocols_wlr::foreign_toplevel::v1::client as foreign_toplevel;
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use smithay_client_toolkit::reexports::protocols_wlr::foreign_toplevel::v1::client::__interfaces::*;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/hyprland-toplevel-export-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/hyprland-toplevel-export-v1.xml");
}

pub const HOVER_DELAY: Duration = Duration::from_millis(200);
pub const THUMB_MAX_SIDE: usize = 480;
pub const THUMB_REFRESH_AGE: Duration = Duration::from_millis(1500);
pub const MAX_CARDS: usize = 4;
pub const K_PREVIEW: f32 = 18.0;

pub const POPUP_PAD: f32 = 10.0;
pub const CARD_GAP: f32 = 8.0;
pub const CARD_PAD: f32 = 6.0;
pub const HEADER_H: f32 = 22.0;
pub const HEADER_GAP: f32 = 5.0;
pub const THUMB_H_HORIZ: f32 = 118.0;
pub const THUMB_H_VERT: f32 = 92.0;
pub const CLOSE_BTN: f32 = 18.0;
pub const POPUP_GAP: f32 = 12.0;

/// Extracts the 32-bit handle expected by `hyprland_toplevel_export_manager_v1::capture_toplevel`
/// from a Hyprland window address string such as `"0x5666c8f6ce00"`.
pub fn toplevel_handle(address: &str) -> Option<u32> {
    let hex = address
        .trim()
        .strip_prefix("0x")
        .or_else(|| address.trim().strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 16 {
        return None;
    }
    let val = u64::from_str_radix(hex, 16).ok()?;
    if val == 0 {
        return None;
    }
    Some((val & 0xffff_ffff) as u32)
}

/// Metadata of one open window passed into [`Popup::layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct WinInput {
    pub address: String,
    pub title: String,
    pub active: bool,
    /// Captured width / height, if a thumbnail is already cached.
    pub aspect: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardGeom {
    pub address: String,
    pub title: String,
    pub active: bool,
    /// Card box `[x, y, w, h]` in surface logical px.
    pub rect: [f32; 4],
    /// Thumbnail well `[x, y, w, h]` in surface logical px.
    pub well: [f32; 4],
    /// Close button `[x, y, w, h]` in surface logical px.
    pub close: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Card(usize),
    Close(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    pub key: String,
    /// Anchor position along the dock (slot centre in abstract logical px).
    pub anchor_along: f32,
    /// Outer liquid-glass container `[x, y, w, h]` in surface logical px.
    pub rect: [f32; 4],
    /// Input-region bridge `[x, y, w, h]` in surface logical px connecting the dock panel to `rect`.
    pub bridge: [f32; 4],
    pub cards: Vec<CardGeom>,
    pub hover: Option<Hit>,
}

fn rect_contains(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

/// Fits a `(tw, th)` texture inside `well` (`[x, y, w, h]`), centred and preserving aspect ratio.
pub fn fit_aspect(well: [f32; 4], tw: i32, th: i32) -> [f32; 4] {
    let [wx, wy, ww, wh] = well;
    if tw <= 0 || th <= 0 || ww <= 0.0 || wh <= 0.0 {
        return well;
    }
    let src = tw as f32 / th as f32;
    let dst = ww / wh;
    let (iw, ih) = if src >= dst {
        (ww, (ww / src).min(wh))
    } else {
        ((wh * src).min(ww), wh)
    };
    [wx + (ww - iw) * 0.5, wy + (wh - ih) * 0.5, iw, ih]
}

impl Popup {
    /// Lays out the preview popup for `wins` (up to [`MAX_CARDS`]) on the free side of the dock.
    ///
    /// * `surf`: `(sw, sh)` logical surface size (`Layout::screen_size()`).
    /// * `anchor_along`: icon centre along the dock in abstract logical px.
    /// * `far_edge`: distance from the screen edge to the inner tip of the (zoomed) icon.
    /// * `panel_edge`: distance from the screen edge to the dock panel's inner edge.
    pub fn layout(
        key: &str,
        wins: &[WinInput],
        pos: Position,
        surf: (f32, f32),
        anchor_along: f32,
        far_edge: f32,
        panel_edge: f32,
    ) -> Option<Popup> {
        let count = wins.len().min(MAX_CARDS);
        if count == 0 {
            return None;
        }
        let wins = &wins[..count];
        let (sw, sh) = surf;

        if !pos.is_vertical() {
            let avail_w = (sw - 12.0).max(120.0);
            let mut thumb_h = THUMB_H_HORIZ;
            let mut thumb_ws: Vec<f32> = wins
                .iter()
                .map(|w| (thumb_h * w.aspect.unwrap_or(1.58).clamp(1.15, 1.85)).round())
                .collect();
            let overhead_w =
                2.0 * POPUP_PAD + count as f32 * (2.0 * CARD_PAD) + (count.saturating_sub(1)) as f32 * CARD_GAP;
            let sum_tw: f32 = thumb_ws.iter().sum();
            if overhead_w + sum_tw > avail_w && sum_tw > 1.0 {
                let scale = ((avail_w - overhead_w).max(count as f32 * 64.0) / sum_tw).clamp(0.35, 1.0);
                for tw in &mut thumb_ws {
                    *tw = (*tw * scale).floor().max(64.0);
                }
                thumb_h = (thumb_h * scale.sqrt()).round().max(72.0);
            }
            let card_h = 2.0 * CARD_PAD + HEADER_H + HEADER_GAP + thumb_h;
            let popup_h = 2.0 * POPUP_PAD + card_h;
            let popup_w = 2.0 * POPUP_PAD
                + thumb_ws.iter().map(|tw| tw + 2.0 * CARD_PAD).sum::<f32>()
                + (count.saturating_sub(1)) as f32 * CARD_GAP;

            let px = (anchor_along - popup_w * 0.5).clamp(6.0, (sw - popup_w - 6.0).max(6.0));
            let py = match pos {
                Position::Bottom => (sh - far_edge - POPUP_GAP - popup_h).max(4.0),
                Position::Top => (far_edge + POPUP_GAP).min((sh - popup_h - 4.0).max(4.0)),
                _ => unreachable!(),
            };

            let mut cards = Vec::with_capacity(count);
            let mut cx = px + POPUP_PAD;
            let cy = py + POPUP_PAD;
            for (w, tw) in wins.iter().zip(thumb_ws) {
                let cw = tw + 2.0 * CARD_PAD;
                let well = [cx + CARD_PAD, cy + CARD_PAD + HEADER_H + HEADER_GAP, tw, thumb_h];
                let close = [
                    cx + cw - CARD_PAD - CLOSE_BTN,
                    cy + CARD_PAD + (HEADER_H - CLOSE_BTN) * 0.5,
                    CLOSE_BTN,
                    CLOSE_BTN,
                ];
                cards.push(CardGeom {
                    address: w.address.clone(),
                    title: w.title.clone(),
                    active: w.active,
                    rect: [cx, cy, cw, card_h],
                    well,
                    close,
                });
                cx += cw + CARD_GAP;
            }

            let bx0 = px.min(anchor_along - 28.0).max(0.0);
            let bx1 = (px + popup_w).max(anchor_along + 28.0).min(sw);
            let bridge = match pos {
                Position::Bottom => {
                    let y0 = py + popup_h - 2.0;
                    let y1 = (sh - panel_edge + 6.0).max(y0 + 2.0);
                    [bx0, y0, (bx1 - bx0).max(1.0), y1 - y0]
                }
                Position::Top => {
                    let y0 = (panel_edge - 6.0).min(py);
                    let y1 = (py + 2.0).max(y0 + 2.0);
                    [bx0, y0, (bx1 - bx0).max(1.0), y1 - y0]
                }
                _ => unreachable!(),
            };

            Some(Popup {
                key: key.to_string(),
                anchor_along,
                rect: [px, py, popup_w, popup_h],
                bridge,
                cards,
                hover: None,
            })
        } else {
            // Left / Right dock: stack cards vertically so the popup stays compact across the surface.
            let max_popup_w = (sw - far_edge - POPUP_GAP - 6.0).max(140.0);
            let thumb_w = 168.0f32.min(max_popup_w - 2.0 * POPUP_PAD - 2.0 * CARD_PAD).max(96.0);
            let card_w = thumb_w + 2.0 * CARD_PAD;
            let popup_w = card_w + 2.0 * POPUP_PAD;

            let avail_h = (sh - 12.0).max(120.0);
            let overhead_h = 2.0 * POPUP_PAD
                + count as f32 * (2.0 * CARD_PAD + HEADER_H + HEADER_GAP)
                + (count.saturating_sub(1)) as f32 * CARD_GAP;
            let mut thumb_h = THUMB_H_VERT;
            if overhead_h + count as f32 * thumb_h > avail_h {
                thumb_h = ((avail_h - overhead_h) / count as f32).floor().max(56.0);
            }
            let card_h = 2.0 * CARD_PAD + HEADER_H + HEADER_GAP + thumb_h;
            let popup_h = 2.0 * POPUP_PAD + count as f32 * card_h + (count.saturating_sub(1)) as f32 * CARD_GAP;

            let py = (anchor_along - popup_h * 0.5).clamp(6.0, (sh - popup_h - 6.0).max(6.0));
            let px = match pos {
                Position::Left => (far_edge + POPUP_GAP).min((sw - popup_w - 4.0).max(4.0)),
                Position::Right => (sw - far_edge - POPUP_GAP - popup_w).max(4.0),
                _ => unreachable!(),
            };

            let mut cards = Vec::with_capacity(count);
            let cx = px + POPUP_PAD;
            let mut cy = py + POPUP_PAD;
            for w in wins {
                let well = [cx + CARD_PAD, cy + CARD_PAD + HEADER_H + HEADER_GAP, thumb_w, thumb_h];
                let close = [
                    cx + card_w - CARD_PAD - CLOSE_BTN,
                    cy + CARD_PAD + (HEADER_H - CLOSE_BTN) * 0.5,
                    CLOSE_BTN,
                    CLOSE_BTN,
                ];
                cards.push(CardGeom {
                    address: w.address.clone(),
                    title: w.title.clone(),
                    active: w.active,
                    rect: [cx, cy, card_w, card_h],
                    well,
                    close,
                });
                cy += card_h + CARD_GAP;
            }

            let by0 = py.min(anchor_along - 28.0).max(0.0);
            let by1 = (py + popup_h).max(anchor_along + 28.0).min(sh);
            let bridge = match pos {
                Position::Left => {
                    let x0 = (panel_edge - 6.0).min(px);
                    let x1 = (px + 2.0).max(x0 + 2.0);
                    [x0, by0, x1 - x0, (by1 - by0).max(1.0)]
                }
                Position::Right => {
                    let x0 = px + popup_w - 2.0;
                    let x1 = (sw - panel_edge + 6.0).max(x0 + 2.0);
                    [x0, by0, x1 - x0, (by1 - by0).max(1.0)]
                }
                _ => unreachable!(),
            };

            Some(Popup {
                key: key.to_string(),
                anchor_along,
                rect: [px, py, popup_w, popup_h],
                bridge,
                cards,
                hover: None,
            })
        }
    }

    pub fn contains_popup(&self, x: f32, y: f32) -> bool {
        rect_contains(self.rect, x, y)
    }

    /// True when the pointer is inside the popup OR crossing the gap between the dock panel and the
    /// popup (not yet back on the dock's row of icons).
    pub fn captures_pointer(&self, pos: Position, surf: (f32, f32), panel_edge: f32, x: f32, y: f32) -> bool {
        if self.contains_popup(x, y) {
            return true;
        }
        if !rect_contains(self.bridge, x, y) {
            return false;
        }
        let (sw, sh) = surf;
        match pos {
            Position::Bottom => y < sh - panel_edge + 2.0,
            Position::Top => y > panel_edge - 2.0,
            Position::Left => x > panel_edge - 2.0,
            Position::Right => x < sw - panel_edge + 2.0,
        }
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        if !self.contains_popup(x, y) {
            return None;
        }
        for (i, c) in self.cards.iter().enumerate() {
            let [cx, cy, cw, ch] = c.close;
            if rect_contains([cx - 2.0, cy - 2.0, cw + 4.0, ch + 4.0], x, y) {
                return Some(Hit::Close(i));
            }
            if rect_contains(c.rect, x, y) {
                return Some(Hit::Card(i));
            }
        }
        None
    }
}

/// Outcome of updating which dock icon is hovered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoverUpdate {
    /// Open or switch the popup immediately to this entry key.
    pub open_now: Option<String>,
    /// Arm a wakeup timer so a resting hover opens after [`HOVER_DELAY`].
    pub wake_after: Option<Duration>,
    /// Start fading out / redraw.
    pub redraw: bool,
}

/// Per-monitor window preview state machine (pure, no Wayland).
#[derive(Debug, Default)]
pub struct PreviewState {
    pub pending: Option<(String, Instant)>,
    pub popup: Option<Popup>,
    pub want_open: bool,
    pub pointer_inside: bool,
    pub alpha: f32,
}

impl PreviewState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_visible(&self) -> bool {
        self.popup.is_some() && self.alpha > 0.02
    }

    /// Updates hover when the pointer is over the dock bar (`open_key` is `Some` only when the
    /// hovered slot is an `App` with at least one open window and previews are enabled).
    pub fn on_dock_hover(&mut self, open_key: Option<&str>, now: Instant) -> HoverUpdate {
        let mut out = HoverUpdate::default();
        let Some(key) = open_key else {
            if self.pending.take().is_some() || self.want_open {
                self.want_open = false;
                out.redraw = true;
            }
            return out;
        };
        if self.want_open && self.popup.as_ref().is_some_and(|p| p.key == key) {
            self.pending = None;
            return out;
        }
        // Scrubbing: if a preview is already visible, switch immediately without waiting HOVER_DELAY.
        if self.alpha > 0.12 {
            self.pending = None;
            self.want_open = true;
            out.open_now = Some(key.to_string());
            out.redraw = true;
            return out;
        }
        match &self.pending {
            Some((pk, t0)) if pk == key => {
                if now.duration_since(*t0) >= HOVER_DELAY {
                    self.pending = None;
                    self.want_open = true;
                    out.open_now = Some(key.to_string());
                    out.redraw = true;
                }
            }
            _ => {
                self.pending = Some((key.to_string(), now));
                if self.want_open {
                    self.want_open = false;
                    out.redraw = true;
                }
                out.wake_after = Some(HOVER_DELAY + Duration::from_millis(15));
            }
        }
        out
    }

    /// Starts a smooth fade-out (pointer left the dock and popup, or clicked a window).
    pub fn dismiss(&mut self) -> bool {
        let changed = self.pending.take().is_some() || self.want_open;
        self.want_open = false;
        self.pointer_inside = false;
        if let Some(p) = self.popup.as_mut() {
            p.hover = None;
        }
        changed
    }

    /// Immediately drops any preview without animation (context menu opened, drag started, etc.).
    pub fn clear(&mut self) {
        self.pending = None;
        self.popup = None;
        self.want_open = false;
        self.pointer_inside = false;
        self.alpha = 0.0;
    }

    /// Advances the fade animation and checks if a pending hover delay matured.
    /// Returns `(busy, open_key_if_matured)`.
    pub fn step(&mut self, dt: f32, now: Instant) -> (bool, Option<String>) {
        let mut matured = None;
        let mut busy = false;
        if let Some((k, t0)) = &self.pending {
            if now.duration_since(*t0) >= HOVER_DELAY {
                let key = k.clone();
                self.pending = None;
                self.want_open = true;
                matured = Some(key);
                busy = true;
            } else {
                busy = true;
            }
        }
        let target = if self.want_open && self.popup.is_some() {
            1.0
        } else {
            0.0
        };
        let k = 1.0 - (-dt * K_PREVIEW).exp();
        if (target - self.alpha).abs() > 0.004 {
            self.alpha += (target - self.alpha) * k;
            busy = true;
        } else {
            self.alpha = target;
        }
        if !self.want_open && self.alpha == 0.0 {
            self.popup = None;
        }
        (busy, matured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_wins(n: usize) -> Vec<WinInput> {
        (0..n)
            .map(|i| WinInput {
                address: format!("0x5666c8f6ce0{i}"),
                title: format!("Window {i}"),
                active: i == 0,
                aspect: Some(1.6),
            })
            .collect()
    }

    #[test]
    fn parses_hyprland_window_handles() {
        assert_eq!(toplevel_handle("0x5666c8f6ce00"), Some(0xc8f6_ce00));
        assert_eq!(toplevel_handle("0Xabcd"), Some(0xabcd));
        assert_eq!(toplevel_handle("0x0"), None);
        assert_eq!(toplevel_handle(""), None);
        assert_eq!(toplevel_handle("5666c8f6ce00"), None);
        assert_eq!(toplevel_handle("0xzzzz"), None);
    }

    #[test]
    fn popup_fits_surface_on_every_edge_and_bridges_to_panel() {
        for pos in Position::ALL {
            let surf = if pos.is_vertical() {
                (520.0, 900.0)
            } else {
                (760.0, 520.0)
            };
            let p = Popup::layout("firefox.desktop", &sample_wins(3), pos, surf, 380.0, 102.0, 78.0).unwrap();
            assert_eq!(p.cards.len(), 3);
            assert!(p.rect[0] >= 0.0 && p.rect[1] >= 0.0);
            assert!(p.rect[0] + p.rect[2] <= surf.0 + 0.1, "{pos:?} {:?}", p.rect);
            assert!(p.rect[1] + p.rect[3] <= surf.1 + 0.1, "{pos:?} {:?}", p.rect);
            // Cards lie inside the popup and do not overlap.
            for c in &p.cards {
                assert!(c.rect[0] >= p.rect[0] && c.rect[0] + c.rect[2] <= p.rect[0] + p.rect[2] + 0.1);
                assert!(c.rect[1] >= p.rect[1] && c.rect[1] + c.rect[3] <= p.rect[1] + p.rect[3] + 0.1);
            }
            // Hit-testing distinguishes card body from its close button.
            let c0 = &p.cards[0];
            assert_eq!(p.hit_test(c0.well[0] + 10.0, c0.well[1] + 10.0), Some(Hit::Card(0)));
            assert_eq!(p.hit_test(c0.close[0] + 4.0, c0.close[1] + 4.0), Some(Hit::Close(0)));
        }
    }

    #[test]
    fn hover_waits_from_rest_and_scrubs_instantly_when_open() {
        let t0 = Instant::now();
        let mut st = PreviewState::new();
        let u = st.on_dock_hover(Some("firefox.desktop"), t0);
        assert!(u.open_now.is_none() && u.wake_after.is_some());

        // Still waiting halfway through HOVER_DELAY.
        let (busy, matured) = st.step(1.0 / 60.0, t0 + Duration::from_millis(90));
        assert!(busy && matured.is_none());

        // Matures after HOVER_DELAY and fades in to 1.0.
        let t1 = t0 + HOVER_DELAY + Duration::from_millis(5);
        let (_, matured) = st.step(1.0 / 60.0, t1);
        assert_eq!(matured.as_deref(), Some("firefox.desktop"));
        st.popup = Popup::layout(
            "firefox.desktop",
            &sample_wins(1),
            Position::Bottom,
            (760.0, 520.0),
            380.0,
            102.0,
            78.0,
        );
        for _ in 0..90 {
            st.step(1.0 / 60.0, t1);
        }
        assert_eq!(st.alpha, 1.0);

        // Moving onto another open app while visible switches immediately (0 ms delay).
        let u2 = st.on_dock_hover(Some("kitty.desktop"), t1);
        assert_eq!(u2.open_now.as_deref(), Some("kitty.desktop"));

        // Dismissing fades cleanly back to 0.0 and drops the popup (0 % CPU when idle).
        assert!(st.dismiss());
        let mut busy = true;
        for _ in 0..120 {
            (busy, _) = st.step(1.0 / 60.0, t1);
        }
        assert!(!busy && st.alpha == 0.0 && st.popup.is_none());
    }

    #[test]
    fn fit_aspect_centres_and_keeps_proportions() {
        let r = fit_aspect([10.0, 20.0, 200.0, 100.0], 400, 400);
        assert_eq!(r, [60.0, 20.0, 100.0, 100.0]);
        let r2 = fit_aspect([10.0, 20.0, 200.0, 100.0], 400, 100);
        assert_eq!(r2, [10.0, 45.0, 200.0, 50.0]);
    }
}
