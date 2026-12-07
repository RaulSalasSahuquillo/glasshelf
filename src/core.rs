//! Display-agnostic dock engine shared by the Wayland and X11 backends.
//!
//! Owns the dock model (`Catalog`, `Pinned`, `Usage`, `Settings`, `Entry` list),
//! layout/animations (`ViewCore` per monitor), context menu, window preview state,
//! GL texture caches (`icons`, `labels`, `thumbs`), accent tween, and `glassdockctl`
//! command handling. Platform backends own the native surfaces, EGL windows, event loop,
//! and window-manager IPC/protocols, and execute the [`CoreActions`] returned here.
use crate::accent;
use crate::config::{self, Position};
use crate::desktop::{self, DesktopEnv};
use crate::dock::{
    map_rect, map_vec, Kind, Layout, Slot, ADD_BASE, BOTTOM_GAP, DRAG_THRESHOLD, HIDE_DELAY, ICON, PAD_BOTTOM, PANEL_H,
};
use crate::gfx;
use crate::i18n::{tr, Msg};
use crate::model;
use crate::preview;
use crate::raster;
use crate::usage;
use crate::wm::{CursorShape, WmAction, WmSnapshot};
use anyhow::anyhow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const GLASS_VS: &str = include_str!("../shaders/glass.vert");
pub const GLASS_FS: &str = include_str!("../shaders/glass.frag");

pub const C_FG: [f32; 3] = [0.753, 0.792, 0.961];
pub const C_BLUE: [f32; 3] = [0.478, 0.635, 0.969];
pub const BACKDROP_MAX_AGE: Duration = Duration::from_millis(1200);
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

pub const MENU_ROW: f32 = 30.0;
pub const MENU_SEP: f32 = 9.0;
pub const MENU_PAD: f32 = 8.0;

pub fn dbg_log(msg: &str) {
    if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
        eprintln!("[glassdock] {msg}");
    }
}

/// Length of a monitor along the dock (`Layout::max_w`): its width, or its height for left/right.
pub fn along_len(pos: Position, logical: (i32, i32)) -> f32 {
    if pos.is_vertical() {
        logical.1 as f32
    } else {
        logical.0 as f32
    }
}

/// Layer-shell / WM class namespace of the dock. Default `glassdock`.
pub fn namespace() -> String {
    std::env::var("GLASSDOCK_NAMESPACE")
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "glassdock".to_string())
}

/// Where the pinned apps are stored: `$GLASSDOCK_PINNED`, otherwise
/// `$XDG_CONFIG_HOME/glassdock/pinned.json` (default `~/.config/glassdock/pinned.json`).
pub fn pinned_path() -> PathBuf {
    if let Some(p) = std::env::var_os("GLASSDOCK_PINNED").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join(".config"));
    base.join("glassdock").join("pinned.json")
}

pub fn output_filter_from_env() -> Option<Vec<String>> {
    std::env::var("GLASSDOCK_OUTPUTS").ok().map(|s| {
        s.split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
    })
}

/// Icon texture side for a peak zoom: the magnified icon on a HiDPI monitor (up to 2x) must not
/// be upscaled from a smaller texture. 256 px covers up to ~2.9x; beyond that 512 px.
pub fn icon_px_for(zoom: f32) -> u32 {
    if ICON * zoom.max(1.0) * 2.0 <= 256.0 {
        256
    } else {
        512
    }
}

#[derive(Clone, Debug)]
pub enum MenuAction {
    NewWindow,
    DesktopAction(String),
    Minimize,
    Close,
    Pin,
    Unpin,
    MoveLeft,
    MoveRight,
    /// Removes a recommended app from the suggestions.
    Forget,
    OpenSettings,
}

#[derive(Clone, Debug)]
pub enum ItemKind {
    Title,
    Sep,
    Item(MenuAction),
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub kind: ItemKind,
}

pub struct Menu {
    /// Key of the app the menu belongs to (not an index: the entries can change while it is open).
    pub key: Option<String>,
    pub items: Vec<MenuItem>,
    /// x, y, w, h in logical px
    pub rect: [f32; 4],
    pub hover: Option<usize>,
}

impl Menu {
    pub fn row_geom(&self, i: usize) -> (f32, f32) {
        let mut y = self.rect[1] + MENU_PAD;
        for (j, it) in self.items.iter().enumerate() {
            let h = if matches!(it.kind, ItemKind::Sep) {
                MENU_SEP
            } else {
                MENU_ROW
            };
            if j == i {
                return (y, h);
            }
            y += h;
        }
        (y, 0.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.rect[0] && x <= self.rect[0] + self.rect[2] && y >= self.rect[1] && y <= self.rect[1] + self.rect[3]
    }

    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        (0..self.items.len()).find(|&i| {
            let (ry, rh) = self.row_geom(i);
            matches!(self.items[i].kind, ItemKind::Item(_)) && y >= ry && y < ry + rh
        })
    }
}

pub struct ViewCore {
    pub name: String,
    pub out_size: (i32, i32), // logical
    pub scale: f32,
    pub buf: (i32, i32), // device px
    pub configured: bool,
    pub dirty: bool,
    pub busy: bool,
    pub last_draw: Instant,
    pub backdrop: Option<gfx::Tex>,
    pub lum: f32,
    pub backdrop_time: Option<Instant>,
    pub backdrop_stale: bool,
    pub capturing: bool,
    pub layout: Layout,
    pub menu: Option<Menu>,
    pub menu_close_at: Option<Instant>,
    pub preview: preview::PreviewState,
    pub region_sig: Option<Vec<(i32, i32, i32, i32)>>,
    pub draws: u64,
    pub fake_until: Option<Instant>,
}

/// A left button press on an app icon, waiting to become a click (on release) or a drag.
pub struct Press {
    pub vi: usize,
    pub key: String,
    /// Pointer position when it went down, in the layout's abstract space (see `dock`).
    pub pos: (f32, f32),
    pub draggable: bool,
}

pub struct Thumb {
    pub tex: gfx::Tex,
    pub captured_at: Instant,
}

pub type PickerRequest = (Vec<(String, String, String)>, String);

#[derive(Default)]
pub struct CoreActions {
    pub wm_actions: Vec<WmAction>,
    pub cursor: Option<CursorShape>,
    pub redraw_views: Vec<usize>,
    pub redraw_all: bool,
    pub wake_after: Vec<Duration>,
    pub need_thumbs: Vec<String>,
    pub resized_views: Vec<usize>,
    pub reposition_all: bool,
    pub exclusive_zone_changed: bool,
    pub sync_effects: bool,
    pub refresh_requested: bool,
    pub spawn_add_picker: Option<PickerRequest>,
    pub menu_close_timer: Option<(usize, Duration)>,
    pub need_accent_read: bool,
}

impl CoreActions {
    pub fn redraw(&mut self, vi: usize) {
        if !self.redraw_all && !self.redraw_views.contains(&vi) {
            self.redraw_views.push(vi);
        }
    }
    pub fn wake(&mut self, d: Duration) {
        self.wake_after.push(d);
    }
}

pub struct DrawStep {
    pub busy: bool,
    pub start_capture: bool,
    pub revealed_for_accent: bool,
    pub need_thumbs: Vec<String>,
    pub input_rects: Option<Vec<(i32, i32, i32, i32)>>,
    pub hold_wake: Option<Duration>,
}

pub struct DockCore {
    pub backend_name: &'static str,
    pub desktop_env: DesktopEnv,
    pub gfx: Option<gfx::Gfx>,
    pub views: Vec<ViewCore>,
    pub filter: Option<Vec<String>>,
    pub catalog: model::Catalog,
    pub catalog_stamp: u64,
    pub pinned: model::Pinned,
    pub entries: Vec<model::Entry>,
    pub windows_by_addr: HashMap<String, model::Window>,
    pub active_addr: Option<String>,
    pub thumbs: HashMap<String, Thumb>,
    pub thumbs_in_flight: HashSet<String>,
    pub theme: raster::IconTheme,
    pub text: Option<raster::TextRenderer>,
    pub icons: HashMap<String, gfx::Tex>,
    pub icon_px: u32,
    pub icons_stale: bool,
    pub labels: HashMap<(String, u32, bool), (gfx::Tex, i32, i32)>,
    pub settings: config::Settings,
    pub settings_stamp: Option<std::time::SystemTime>,
    pub usage: usage::Usage,
    pub known_windows: HashSet<String>,
    pub usage_ready: bool,
    pub press: Option<Press>,
    pub refresh_deferred: bool,
    pub start: Instant,
    pub quit: bool,
    pub total_draws: u64,
    pub accent: accent::Tween,
    pub accent_grad: Option<accent::Gradient>,
}

impl DockCore {
    pub fn new(backend_name: &'static str) -> Self {
        let filter = output_filter_from_env();
        let catalog = model::Catalog::load();
        let pinned_file = pinned_path();
        if let Some(dir) = pinned_file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let pinned = model::Pinned::load(&pinned_file, &catalog);
        let settings = config::Settings::load();
        crate::i18n::sync_from_settings(settings.language.as_deref());
        let icon_px = icon_px_for(settings.zoom);

        DockCore {
            backend_name,
            desktop_env: desktop::detect_desktop_env(),
            gfx: None,
            views: vec![],
            filter,
            catalog,
            catalog_stamp: model::Catalog::stamp(),
            pinned,
            entries: vec![],
            windows_by_addr: HashMap::new(),
            active_addr: None,
            thumbs: HashMap::new(),
            thumbs_in_flight: HashSet::new(),
            theme: raster::IconTheme::detect(),
            text: raster::TextRenderer::new(),
            icons: HashMap::new(),
            icon_px,
            icons_stale: false,
            labels: HashMap::new(),
            settings,
            settings_stamp: config::Settings::stamp(),
            usage: usage::Usage::load_or_seed(&usage::Usage::default_path()),
            known_windows: HashSet::new(),
            usage_ready: false,
            press: None,
            refresh_deferred: false,
            start: Instant::now(),
            quit: false,
            total_draws: 0,
            accent: accent::Tween::new(Instant::now()),
            accent_grad: None,
        }
    }

    pub fn accepts_output(&self, name: &str) -> bool {
        self.filter.as_ref().is_none_or(|f| f.iter().any(|x| x == name))
    }

    pub fn make_view_core(&self, name: String, out_size: (i32, i32), scale: f32, is_empty: bool) -> ViewCore {
        let mut layout = Layout::new();
        self.rebuild_slots_for(&mut layout);
        layout.forced_visible = is_empty;
        layout.max_w = along_len(self.settings.position, out_size);
        layout.resize_for_slots();
        ViewCore {
            name,
            out_size,
            scale,
            buf: (0, 0),
            configured: false,
            dirty: true,
            busy: false,
            last_draw: Instant::now(),
            backdrop: None,
            lum: 0.3,
            backdrop_time: None,
            backdrop_stale: true,
            capturing: false,
            layout,
            menu: None,
            menu_close_at: None,
            preview: preview::PreviewState::new(),
            region_sig: None,
            draws: 0,
            fake_until: None,
        }
    }

    pub fn release_view_gl(&mut self, v: &mut ViewCore, make_current: &mut dyn FnMut() -> bool) {
        self.press = None;
        if let Some(t) = v.backdrop.take() {
            if let Some(g) = self.gfx.as_ref() {
                let _ = make_current();
                g.delete_tex(t);
            }
        }
    }

    pub fn init_gfx_if_needed(&mut self, gl: glow::Context) -> anyhow::Result<()> {
        if self.gfx.is_none() {
            let g = gfx::Gfx::new(gl, Some(GLASS_VS), Some(GLASS_FS))?;
            eprintln!(
                "GL ready ({}, {}, glass: {})",
                self.backend_name,
                self.desktop_env.as_str(),
                if g.glass_is_fallback { "fallback" } else { "shader" }
            );
            self.gfx = Some(g);
        }
        Ok(())
    }

    pub fn rebuild_slots_for(&self, layout: &mut Layout) {
        let old: HashMap<String, f32> = layout.slots.iter().map(|s| (s.key.clone(), s.s)).collect();
        let pinned: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].pinned).collect();
        let extra: Vec<usize> = (0..self.entries.len())
            .filter(|&i| !self.entries[i].pinned && !self.entries[i].recommended)
            .collect();
        let recommended: Vec<usize> = (0..self.entries.len())
            .filter(|&i| self.entries[i].recommended)
            .collect();
        let mut slots: Vec<Slot> = vec![];
        let mk = |kind: Kind, entry: usize, key: String, base: f32| Slot {
            kind,
            entry,
            s: old.get(&key).copied().unwrap_or(1.0),
            key,
            base,
            x: 0.0,
            w: base,
            draggable: false,
        };
        for &i in &pinned {
            let mut sl = mk(Kind::App, i, self.entries[i].key.clone(), ICON);
            sl.draggable = true;
            slots.push(sl);
        }
        if !pinned.is_empty() && !extra.is_empty() {
            slots.push(mk(Kind::Sep, 0, "sep1".into(), crate::dock::SEP_W));
        }
        for &i in &extra {
            slots.push(mk(Kind::App, i, self.entries[i].key.clone(), ICON));
        }
        if !recommended.is_empty() {
            if !pinned.is_empty() || !extra.is_empty() {
                slots.push(mk(Kind::Sep, 0, "sepR".into(), crate::dock::SEP_W));
            }
            for &i in &recommended {
                slots.push(mk(Kind::App, i, self.entries[i].key.clone(), ICON));
            }
        }
        slots.push(mk(Kind::Sep, 0, "sep2".into(), crate::dock::SEP_W));
        slots.push(mk(Kind::Add, 0, "add".into(), ADD_BASE));
        layout.slots = slots;
        layout.pos = self.settings.position;
        layout.zoom = self.settings.zoom;
        layout.magnify = self.settings.magnification;
        layout.window_preview = self.settings.window_preview;
        layout.auto_hide = self.settings.auto_hide;
    }

    pub fn exclusive_zone(&self) -> i32 {
        if self.settings.auto_hide {
            -1
        } else {
            (PANEL_H + BOTTOM_GAP).ceil() as i32
        }
    }

    fn track_usage(&mut self, windows: &[model::Window]) {
        let now = usage::now_secs();
        let mut seen: HashSet<String> = HashSet::new();
        let mut changed = false;
        for w in windows.iter().filter(|w| w.mapped && !w.class.is_empty()) {
            seen.insert(w.address.clone());
            if self.known_windows.insert(w.address.clone()) && self.usage_ready {
                if let Some(app) = self.catalog.match_class(&w.class) {
                    self.usage.record(&app.id, now);
                    changed = true;
                }
            }
        }
        self.known_windows.retain(|a| seen.contains(a));
        self.usage_ready = true;
        if changed {
            if let Err(e) = self.usage.save(now) {
                eprintln!("could not save the usage history: {e}");
            }
        }
    }

    fn append_recommended(&mut self) {
        if !self.settings.recommended {
            return;
        }
        let running: HashSet<&str> = self.entries.iter().map(|e| e.key.as_str()).collect();
        let keys = self
            .usage
            .ranked(usage::now_secs(), self.settings.recommended_count as usize, |k| {
                self.pinned.contains(k) || running.contains(k) || !self.catalog.get(k).is_some_and(|a| !a.no_display)
            });
        let extra: Vec<model::Entry> = keys
            .iter()
            .filter_map(|k| self.catalog.get(k))
            .map(model::recommended_entry)
            .collect();
        self.entries.extend(extra);
    }

    pub fn drag_active(&self) -> bool {
        self.views.iter().any(|v| v.layout.drag.is_some())
    }

    pub fn refresh(&mut self, snap: WmSnapshot, make_current: &mut dyn FnMut() -> bool, actions: &mut CoreActions) {
        dbg_log("refresh");
        if self.drag_active() {
            self.refresh_deferred = true;
            return;
        }
        self.refresh_deferred = false;
        self.entries = model::build_entries(&self.catalog, self.pinned.list(), &snap.windows, snap.active.as_deref());
        if snap.queried {
            self.active_addr = snap.active.clone();
            self.windows_by_addr = snap.windows.iter().map(|w| (w.address.clone(), w.clone())).collect();
            self.prune_thumbs(make_current);
            self.track_usage(&snap.windows);
        }
        self.append_recommended();
        for vi in 0..self.views.len() {
            let mut layout = std::mem::replace(&mut self.views[vi].layout, Layout::new());
            self.rebuild_slots_for(&mut layout);
            layout.forced_visible = snap.empty_monitors.contains(&self.views[vi].name);
            let changed = layout.resize_for_slots();
            let v = &mut self.views[vi];
            v.layout = layout;
            v.backdrop_stale = true;
            if changed {
                actions.resized_views.push(vi);
            }
            if let Some(key) = v
                .preview
                .popup
                .as_ref()
                .filter(|_| v.preview.want_open)
                .map(|p| p.key.clone())
            {
                self.open_or_update_preview(vi, &key, false, actions);
            }
        }
        self.sync_icons(make_current);
        actions.redraw_all = true;
    }

    pub fn reload_catalog(&mut self, make_current: &mut dyn FnMut() -> bool) {
        self.catalog_stamp = model::Catalog::stamp();
        self.catalog = model::Catalog::load();
        self.theme = raster::IconTheme::detect();
        self.icons_stale = true;
        if !self.labels.is_empty() && make_current() {
            for (_, (t, _, _)) in self.labels.drain() {
                if let Some(g) = self.gfx.as_ref() {
                    g.delete_tex(t);
                }
            }
        }
    }

    pub fn reload_settings(&mut self, hypr_accent: Option<&str>, actions: &mut CoreActions) {
        self.settings_stamp = config::Settings::stamp();
        let new = config::Settings::load();
        crate::i18n::sync_from_settings(new.language.as_deref());
        self.usage = usage::Usage::load(&usage::Usage::default_path());
        if new != self.settings {
            dbg_log(&format!("settings changed: {new:?}"));
            let hide_changed = new.auto_hide != self.settings.auto_hide;
            let pos_changed = new.position != self.settings.position;
            self.settings = new;
            if pos_changed {
                self.apply_position();
                actions.reposition_all = true;
            }
            if !self.settings.window_preview {
                for v in &mut self.views {
                    v.preview.clear();
                    v.layout.preview_open = false;
                }
            }
            self.sync_accent(hypr_accent, true, true, actions);
            actions.sync_effects = true;
            let px = icon_px_for(self.settings.zoom);
            if px != self.icon_px {
                self.icon_px = px;
                self.icons_stale = true;
            }
            if hide_changed && !pos_changed {
                actions.exclusive_zone_changed = true;
            }
        }
        actions.refresh_requested = true;
        actions.redraw_all = true;
    }

    pub fn apply_position(&mut self) {
        let pos = self.settings.position;
        self.press = None;
        for v in &mut self.views {
            v.layout.cancel_drag();
            v.layout.pos = pos;
            v.layout.max_w = along_len(pos, v.out_size);
            v.layout.resize_for_slots();
            v.layout.pointer = None;
            v.layout.menu_open = false;
            v.layout.preview_open = false;
            v.menu = None;
            v.preview.clear();
            v.region_sig = None;
            v.backdrop_stale = true;
        }
    }

    pub fn prune_thumbs(&mut self, make_current: &mut dyn FnMut() -> bool) {
        let stale: Vec<String> = self
            .thumbs
            .keys()
            .filter(|a| !self.windows_by_addr.contains_key(*a))
            .cloned()
            .collect();
        if stale.is_empty() && self.thumbs.len() <= 20 {
            return;
        }
        if !make_current() {
            return;
        }
        for a in stale {
            if let Some(th) = self.thumbs.remove(&a) {
                if let Some(g) = self.gfx.as_ref() {
                    g.delete_tex(th.tex);
                }
            }
        }
        while self.thumbs.len() > 20 {
            let Some(oldest) = self
                .thumbs
                .iter()
                .min_by_key(|(_, t)| t.captured_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(th) = self.thumbs.remove(&oldest) {
                if let Some(g) = self.gfx.as_ref() {
                    g.delete_tex(th.tex);
                }
            }
        }
    }

    pub fn thumb_should_request(&self, address: &str) -> bool {
        if self.thumbs_in_flight.contains(address) {
            return false;
        }
        if self
            .thumbs
            .get(address)
            .is_some_and(|t| t.captured_at.elapsed() < preview::THUMB_REFRESH_AGE)
        {
            return false;
        }
        true
    }

    pub fn thumb_capture_done(
        &mut self,
        address: &str,
        rgba: Option<(Vec<u8>, i32, i32)>,
        make_current: &mut dyn FnMut() -> bool,
        actions: &mut CoreActions,
    ) {
        self.thumbs_in_flight.remove(address);
        let Some((px, w, h)) = rgba else {
            return;
        };
        if !make_current() {
            return;
        }
        let Some(g) = self.gfx.as_ref() else {
            return;
        };
        let mut slot = self.thumbs.remove(address).map(|t| t.tex);
        if g.update_rgba(&mut slot, w, h, &px, true).is_ok() {
            if let Some(tex) = slot {
                self.thumbs.insert(
                    address.to_string(),
                    Thumb {
                        tex,
                        captured_at: Instant::now(),
                    },
                );
            }
        }
        for v_idx in 0..self.views.len() {
            let key = self.views[v_idx]
                .preview
                .popup
                .as_ref()
                .filter(|p| p.cards.iter().any(|c| c.address == address))
                .map(|p| p.key.clone());
            if let Some(k) = key {
                if self.views[v_idx].preview.want_open {
                    self.open_or_update_preview(v_idx, &k, false, actions);
                }
                actions.redraw(v_idx);
            }
        }
    }

    pub fn open_or_update_preview(&mut self, vi: usize, key: &str, capture_now: bool, actions: &mut CoreActions) {
        if !self.settings.window_preview || self.views[vi].menu.is_some() || self.views[vi].layout.drag.is_some() {
            self.views[vi].preview.dismiss();
            self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
            return;
        }
        self.views[vi].layout.layout();
        let Some(si) = self.views[vi]
            .layout
            .slots
            .iter()
            .position(|s| s.key == key && s.kind == Kind::App)
        else {
            self.views[vi].preview.dismiss();
            self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
            return;
        };
        let entry_idx = self.views[vi].layout.slots[si].entry;
        let Some(e) = self.entries.get(entry_idx).cloned() else {
            self.views[vi].preview.dismiss();
            self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
            return;
        };
        if e.windows.is_empty() {
            self.views[vi].preview.dismiss();
            self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
            return;
        }
        let wins: Vec<preview::WinInput> = e
            .windows
            .iter()
            .take(preview::MAX_CARDS)
            .map(|addr| {
                let title = self
                    .windows_by_addr
                    .get(addr)
                    .map(|w| w.title.trim())
                    .filter(|t| !t.is_empty())
                    .unwrap_or(e.name.as_str())
                    .to_string();
                let active = self
                    .active_addr
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(addr));
                let aspect = self
                    .thumbs
                    .get(addr)
                    .map(|t| t.tex.w as f32 / t.tex.h.max(1) as f32)
                    .or_else(|| {
                        self.windows_by_addr
                            .get(addr)
                            .filter(|w| w.size.0 > 0 && w.size.1 > 0)
                            .map(|w| w.size.0 as f32 / w.size.1 as f32)
                    });
                preview::WinInput {
                    address: addr.clone(),
                    title,
                    active,
                    aspect,
                }
            })
            .collect();
        let (pos, surf, anchor_along, far_edge) = {
            let v = &self.views[vi];
            let s = &v.layout.slots[si];
            let reach = ICON * v.layout.eff_zoom();
            (
                v.layout.pos,
                v.layout.screen_size(),
                s.x + s.w * 0.5,
                BOTTOM_GAP + PAD_BOTTOM + reach,
            )
        };
        let old_hover = self.views[vi]
            .preview
            .popup
            .as_ref()
            .filter(|p| p.key == key && p.cards.len() == wins.len())
            .and_then(|p| p.hover);
        let mut popup = preview::Popup::layout(key, &wins, pos, surf, anchor_along, far_edge, BOTTOM_GAP + PANEL_H);
        if let Some(p) = popup.as_mut() {
            p.hover = old_hover;
        }
        let v = &mut self.views[vi];
        v.preview.popup = popup;
        v.preview.want_open = v.preview.popup.is_some();
        v.layout.preview_open = v.preview.want_open || v.preview.is_visible();
        if capture_now {
            for addr in e.windows.iter().take(preview::MAX_CARDS) {
                if self.thumb_should_request(addr) && !actions.need_thumbs.contains(addr) {
                    actions.need_thumbs.push(addr.clone());
                }
            }
        }
    }

    pub fn sync_dock_hover_preview(&mut self, vi: usize, now: Instant, actions: &mut CoreActions) {
        if !self.settings.window_preview
            || self.views[vi].menu.is_some()
            || self.views[vi].layout.drag.is_some()
            || self.views[vi].layout.reveal < 0.55
        {
            if self.views[vi].preview.dismiss() {
                self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
            }
            return;
        }
        let open_key = {
            let v = &self.views[vi];
            v.layout
                .pointer
                .and_then(|(px, _)| v.layout.slot_at(px))
                .and_then(|si| {
                    let s = &v.layout.slots[si];
                    if s.kind != Kind::App {
                        return None;
                    }
                    let e = self.entries.get(s.entry)?;
                    (!e.windows.is_empty()).then(|| e.key.clone())
                })
        };
        let u = self.views[vi].preview.on_dock_hover(open_key.as_deref(), now);
        if let Some(k) = u.open_now {
            self.open_or_update_preview(vi, &k, true, actions);
        }
        self.views[vi].layout.preview_open = self.views[vi].preview.want_open || self.views[vi].preview.is_visible();
        if let Some(d) = u.wake_after {
            actions.wake(d);
        }
    }

    pub fn sync_icons(&mut self, make_current: &mut dyn FnMut() -> bool) {
        if self.gfx.is_none() || !make_current() {
            return;
        }
        let gfx = self.gfx.as_ref().unwrap();
        if self.icons_stale {
            for (_, t) in self.icons.drain() {
                gfx.delete_tex(t);
            }
            self.icons_stale = false;
        }
        for e in &self.entries {
            if self.icons.contains_key(&e.key) {
                continue;
            }
            if let Some(b) = raster::load_icon(&self.theme, &e.icon, self.icon_px) {
                if let Ok(t) = gfx.upload_rgba(b.w as i32, b.h as i32, &b.rgba, true) {
                    self.icons.insert(e.key.clone(), t);
                }
            }
        }
    }

    pub fn sync_accent(
        &mut self,
        hypr_text: Option<&str>,
        read: bool,
        redraw: bool,
        actions: &mut CoreActions,
    ) -> bool {
        let on = self.settings.outline_system;
        if on && read {
            if let Some(g) = desktop::detect_accent(hypr_text) {
                self.accent_grad = Some(g);
            }
        }
        let now = Instant::now();
        let to = match (on, self.accent_grad) {
            (true, Some(g)) => accent::Look::on(g),
            _ => accent::Look {
                amt: 0.0,
                ..self.accent.target()
            },
        };
        let before = self.accent.target();
        self.accent.retarget(now, to);
        if before != to && redraw {
            dbg_log(&format!("outline accent -> {to:?}"));
            actions.redraw_all = true;
        }
        on
    }

    pub fn capture_done(
        &mut self,
        vi: usize,
        rgba: Option<(Vec<u8>, i32, i32)>,
        make_view_current: &mut dyn FnMut(usize) -> bool,
        actions: &mut CoreActions,
    ) {
        if vi >= self.views.len() {
            return;
        }
        self.views[vi].capturing = false;
        dbg_log(&format!("capture finished (ok={})", rgba.is_some()));
        if let Some((px, w, h)) = rgba {
            if make_view_current(vi) {
                if let Some(g) = self.gfx.as_ref() {
                    let lum = crate::capture::mean_luma(&px, w as usize, h as usize);
                    let v = &mut self.views[vi];
                    if g.update_rgba(&mut v.backdrop, w, h, &px, true).is_ok() {
                        v.lum = lum;
                        v.backdrop_time = Some(Instant::now());
                        v.backdrop_stale = false;
                    }
                }
            }
        }
        actions.redraw(vi);
    }

    pub fn text_tex(&mut self, text: &str, px: f32, bold: bool) -> Option<(i32, i32)> {
        let key = (text.to_string(), (px * 10.0) as u32, bold);
        if let Some((_, w, h)) = self.labels.get(&key) {
            return Some((*w, *h));
        }
        let tr = self.text.as_mut()?;
        let b = tr.render(text, px, bold);
        let g = self.gfx.as_ref()?;
        let t = g.upload_rgba(b.w as i32, b.h as i32, &b.rgba, false).ok()?;
        let (w, h) = (b.w as i32, b.h as i32);
        if self.labels.len() > 200 {
            let old: Vec<_> = self.labels.drain().collect();
            for (_, (t, _, _)) in old {
                g.delete_tex(t);
            }
        }
        self.labels.insert(key, (t, w, h));
        Some((w, h))
    }

    pub fn begin_draw(
        &mut self,
        vi: usize,
        now: Instant,
        can_capture_backdrop: bool,
        actions: &mut CoreActions,
    ) -> DrawStep {
        if !self.views[vi].preview.pointer_inside && self.views[vi].layout.pointer.is_some() {
            self.sync_dock_hover_preview(vi, now, actions);
        }
        let (busy, start_cap, revealed, matured) = {
            let v = &mut self.views[vi];
            let dt = now.duration_since(v.last_draw).as_secs_f32().clamp(0.0005, 0.08);
            v.last_draw = now;
            if let Some(t) = v.fake_until {
                if now >= t {
                    v.fake_until = None;
                    if v.menu.is_none() {
                        v.layout.pointer = None;
                        v.preview.dismiss();
                        v.layout.hold_until = Some(now + HIDE_DELAY);
                    }
                }
            }
            let was_hidden = v.layout.reveal < 0.004;
            let need = v.backdrop_stale || v.backdrop_time.is_none_or(|t| now.duration_since(t) > BACKDROP_MAX_AGE);
            let r = v.layout.step(dt, now, need && can_capture_backdrop, v.capturing);
            let (prev_busy, matured) = v.preview.step(dt, now);
            v.layout.preview_open = v.preview.want_open || v.preview.is_visible();
            (
                r.busy || prev_busy,
                r.start_capture,
                was_hidden && v.layout.reveal >= 0.004,
                matured,
            )
        };
        let mut need_thumbs = vec![];
        if let Some(key) = matured {
            let mut tmp = CoreActions::default();
            self.open_or_update_preview(vi, &key, true, &mut tmp);
            need_thumbs = tmp.need_thumbs;
        }
        if revealed && self.settings.outline_system {
            actions.need_accent_read = true;
        }
        let busy = busy || (self.views[vi].layout.reveal >= 0.004 && self.accent.active(now));
        let input_rects = self.compute_input_rects(vi);
        let hold_wake = if !busy {
            self.views[vi].layout.hold_until.and_then(|t| {
                let n = Instant::now();
                (t > n).then(|| t - n + Duration::from_millis(30))
            })
        } else {
            None
        };
        DrawStep {
            busy,
            start_capture: start_cap,
            revealed_for_accent: revealed && self.settings.outline_system,
            need_thumbs,
            input_rects,
            hold_wake,
        }
    }

    pub fn compute_input_rects(&mut self, vi: usize) -> Option<Vec<(i32, i32, i32, i32)>> {
        let menu_rect = self.views[vi].menu.as_ref().map(|m| m.rect);
        let preview_rects = self.views[vi]
            .preview
            .popup
            .as_ref()
            .filter(|_| self.views[vi].preview.is_visible())
            .map(|p| (p.rect, p.bridge));
        let v = &mut self.views[vi];
        let mut rects = v.layout.input_rects_screen();
        if let Some(m) = menu_rect {
            let i = if rects.len() > 1 { 0 } else { rects.len() };
            let (x, y, w, h) = if i < rects.len() {
                rects[i]
            } else {
                (m[0] as i32, m[1] as i32, 0, 0)
            };
            let x0 = x.min(m[0] as i32 - 4);
            let y0 = y.min(m[1] as i32 - 4);
            let x1 = (x + w).max((m[0] + m[2]) as i32 + 4);
            let y1 = (y + h).max((m[1] + m[3]) as i32 + 4);
            let r = (x0, y0, x1 - x0, y1 - y0);
            if i < rects.len() {
                rects[i] = r;
            } else {
                rects.push(r);
            }
        }
        if let Some((pr, br)) = preview_rects {
            rects.push((
                pr[0] as i32 - 4,
                pr[1] as i32 - 4,
                pr[2].ceil() as i32 + 8,
                pr[3].ceil() as i32 + 8,
            ));
            rects.push((br[0] as i32, br[1] as i32, br[2].ceil() as i32, br[3].ceil() as i32));
        }
        if v.region_sig.as_ref() == Some(&rects) {
            return None;
        }
        dbg_log(&format!(
            "input region {:?} -> {:?} (reveal {:.2})",
            v.region_sig, rects, v.layout.reveal
        ));
        v.region_sig = Some(rects.clone());
        Some(rects)
    }

    pub fn render_view(&mut self, vi: usize, now: Instant, has_compositor_blur: bool) {
        let (bw, bh, scale, pos) = {
            let v = &self.views[vi];
            (
                v.buf.0,
                v.buf.1,
                v.buf.0 as f32 / v.layout.screen_size().0.max(1.0),
                v.layout.pos,
            )
        };
        let surf = (bw as f32, bh as f32);
        let vertical = pos.is_vertical();
        let (along, cross) = if vertical { (surf.1, surf.0) } else { (surf.0, surf.1) };
        let m = |r: [f32; 4]| map_rect(pos, r, cross);
        self.gfx.as_ref().unwrap().begin_frame(bw, bh);
        if self.views[vi].layout.reveal < 0.004 || self.views[vi].layout.slots.is_empty() {
            return;
        }
        let pg = self.views[vi].layout.panel_geom();
        let rest_top = self.views[vi].layout.rest_top();
        let bright = self.views[vi].lum > 0.62;
        let lum = self.views[vi].lum;
        let hover = self.views[vi].layout.hover;
        let pointer = self.views[vi].layout.pointer;
        let panel_px = [pg.left * scale, pg.top * scale, pg.width * scale, pg.height * scale];
        let margin = 48.0 * scale;
        let qx = (panel_px[0] - margin).max(0.0);
        let qy = (panel_px[1] - margin).max(0.0);
        let quad = [
            qx,
            qy,
            (panel_px[2] + 2.0 * margin).min(along - qx),
            (panel_px[3] + 2.0 * margin + 20.0 * scale).min(cross - qy),
        ];
        let t = now.duration_since(self.start).as_secs_f32();
        let accent_now = self.accent.current(now);
        {
            let g = self.gfx.as_ref().unwrap();
            let v = &self.views[vi];
            let ptr = match pointer {
                Some((px, py)) => {
                    let (x, y) = crate::dock::map_pt(pos, (px * scale, py * scale), cross);
                    (x, y, hover)
                }
                None => (-1000.0, -1000.0, 0.0),
            };
            // 0.0 = refracted snapshot, 1.0 = compositor blur veil, 2.0 = standalone frosted glass.
            let (bd_tex, glass_mode) = match (v.backdrop.as_ref(), self.settings.live_glass, has_compositor_blur) {
                (Some(bd), false, _) => (bd, 0.0),
                (bd, true, true) => (bd.unwrap_or(&g.blank_tex), 1.0),
                (Some(bd), true, false) => (bd, 2.0),
                (None, _, true) => (&g.blank_tex, 1.0),
                (None, _, false) => (&g.blank_tex, 2.0),
            };
            g.glass(
                surf,
                bd_tex,
                m(panel_px),
                m(quad),
                scale,
                map_vec(pos, (0.0, (rest_top - pg.top) * scale)),
                ptr,
                lum,
                t,
                glass_mode,
                &accent_now,
            );
        }

        // icons and decorations
        let icon_bottom = (pg.top + PANEL_H - PAD_BOTTOM) * scale;
        let panel_bottom = (pg.top + PANEL_H) * scale;
        let slots = self.views[vi].layout.slots.clone();
        let label_slot = self.views[vi].layout.label_slot;
        let label_alpha = self.views[vi].layout.label_alpha;
        let mut lifted: Vec<(usize, [f32; 4])> = vec![];
        {
            let g = self.gfx.as_ref().unwrap();
            let v = &self.views[vi];
            let drag = v.layout.drag.clone();
            for (si, s) in slots.iter().enumerate() {
                match s.kind {
                    Kind::Sep => {
                        let c = if bright {
                            [0.10, 0.11, 0.18, 0.28]
                        } else {
                            [1.0, 1.0, 1.0, 0.22]
                        };
                        let a = c[3];
                        g.shape(
                            surf,
                            m([
                                (s.x + s.w / 2.0) * scale - 0.5 * scale,
                                (pg.top + 14.0) * scale,
                                1.0 * scale,
                                (PANEL_H - 28.0) * scale,
                            ]),
                            0.0,
                            [c[0] * a, c[1] * a, c[2] * a, a],
                            [0.0; 4],
                            0.0,
                        );
                    }
                    Kind::Add => {
                        let size = s.w * scale;
                        let x = s.x * scale;
                        let y = icon_bottom - size * (ICON / ADD_BASE) / 2.0 - size / 2.0;
                        let (fill, stroke, plus) = if bright {
                            (
                                [0.0, 0.0, 0.0, 0.07],
                                [0.04, 0.044, 0.072, 0.40],
                                [0.09, 0.10, 0.16, 0.9],
                            )
                        } else {
                            (
                                [0.10, 0.10, 0.10, 0.10],
                                [0.28, 0.28, 0.28, 0.28],
                                [C_FG[0] * 0.9, C_FG[1] * 0.9, C_FG[2] * 0.9, 0.9],
                            )
                        };
                        g.shape(surf, m([x, y, size, size]), size / 2.0, fill, stroke, 1.0 * scale);
                        let k = size * 0.22;
                        let th = (size * 0.055).max(1.5 * scale);
                        let (cx, cy) = (x + size / 2.0, y + size / 2.0);
                        g.shape(
                            surf,
                            m([cx - k, cy - th / 2.0, 2.0 * k, th]),
                            th / 2.0,
                            plus,
                            [0.0; 4],
                            0.0,
                        );
                        g.shape(
                            surf,
                            m([cx - th / 2.0, cy - k, th, 2.0 * k]),
                            th / 2.0,
                            plus,
                            [0.0; 4],
                            0.0,
                        );
                    }
                    Kind::App => {
                        if drag.as_ref().is_some_and(|d| d.key == s.key) {
                            continue;
                        }
                        let bounce = v.layout.bounce_offset(&s.key, now);
                        let size = s.w * scale;
                        let rect = [s.x * scale, icon_bottom - size - bounce * scale, size, size];
                        if s.s > 1.02 {
                            lifted.push((si, rect));
                        } else if let Some(t) = self.icons.get(&s.key) {
                            g.texture(surf, t, m(rect), [1.0; 4], false);
                        }
                        if let Some(e) = self.entries.get(s.entry) {
                            if !e.windows.is_empty() {
                                let cx = (s.x + s.w / 2.0) * scale;
                                let cy = panel_bottom - (PAD_BOTTOM / 2.0 - 1.0) * scale;
                                if e.active {
                                    let (w, h) = (14.0 * scale, 4.0 * scale);
                                    g.shape(
                                        surf,
                                        m([cx - w / 2.0, cy - h / 2.0, w, h]),
                                        h / 2.0,
                                        [C_BLUE[0] * 0.95, C_BLUE[1] * 0.95, C_BLUE[2] * 0.95, 0.95],
                                        [0.0; 4],
                                        0.0,
                                    );
                                } else {
                                    let r = 2.2 * scale;
                                    let c = if bright {
                                        [0.065, 0.07, 0.117, 0.65]
                                    } else {
                                        [0.55, 0.55, 0.55, 0.55]
                                    };
                                    g.shape(surf, m([cx - r, cy - r, 2.0 * r, 2.0 * r]), r, c, [0.0; 4], 0.0);
                                }
                            }
                        }
                    }
                }
            }
            for (si, rect) in &lifted {
                if let Some(t) = self.icons.get(&slots[*si].key) {
                    g.texture(surf, t, m(*rect), [1.0; 4], false);
                }
            }
            if let Some(d) = &drag {
                if let Some(t) = self.icons.get(&d.key) {
                    let size = ICON * scale * 1.14;
                    let cx = (d.x + ICON / 2.0) * scale;
                    let cy = icon_bottom - ICON * scale / 2.0 - 6.0 * scale;
                    for (grow, a) in [(9.0, 0.07), (5.5, 0.10), (2.5, 0.14)] {
                        let r = size + 2.0 * grow * scale;
                        g.shape(
                            surf,
                            m([cx - r / 2.0, cy - r / 2.0 + 5.0 * scale, r, r]),
                            r * 0.24,
                            [0.0, 0.0, 0.0, a],
                            [0.0; 4],
                            0.0,
                        );
                    }
                    g.texture(
                        surf,
                        t,
                        m([cx - size / 2.0, cy - size / 2.0, size, size]),
                        [1.0; 4],
                        false,
                    );
                }
            }
        }

        // name pill of the icon under the pointer (hidden while a window preview is showing)
        let preview_covering = self.views[vi].preview.alpha > 0.08;
        if label_alpha > 0.02 && !preview_covering {
            if let Some(si) = label_slot {
                if let Some(s) = slots.get(si) {
                    if let Some(e) = self.entries.get(s.entry).cloned() {
                        let mut text = e.name.clone();
                        if e.windows.len() > 1 {
                            text.push_str(&format!("  ·  {}", e.windows.len()));
                        }
                        if let Some((tw, th)) = self.text_tex(&text, 13.0 * scale, true) {
                            let g = self.gfx.as_ref().unwrap();
                            let (pw, ph) = (tw as f32 + 26.0 * scale, th as f32 + 14.0 * scale);
                            let cx = (s.x + s.w / 2.0) * scale;
                            let (pa, pc) = if vertical { (ph, pw) } else { (pw, ph) };
                            let a0 = (cx - pa / 2.0).clamp(4.0 * scale, (along - pa - 4.0 * scale).max(4.0 * scale));
                            let c0 = icon_bottom - s.w * scale - 16.0 * scale - pc;
                            let [x, y, _, _] = m([a0, c0, pa, pc]);
                            let a = label_alpha;
                            g.shape(
                                surf,
                                [x, y, pw, ph],
                                ph / 2.0,
                                [0.055 * a, 0.062 * a, 0.094 * a, 0.78 * a],
                                [0.16 * a, 0.16 * a, 0.16 * a, 0.16 * a],
                                1.0 * scale,
                            );
                            let key = (text.clone(), (13.0 * scale * 10.0) as u32, true);
                            if let Some((t, _, _)) = self.labels.get(&key) {
                                g.texture(
                                    surf,
                                    t,
                                    [x + 13.0 * scale, y + 7.0 * scale, tw as f32, th as f32],
                                    [C_FG[0] * a, C_FG[1] * a, C_FG[2] * a, a],
                                    true,
                                );
                            }
                        }
                    }
                }
            }
        }

        self.render_preview(vi, surf, scale);
        self.render_menu(vi, surf, scale);
    }

    fn fit_preview_title(&mut self, text: &str, max_w: f32) -> String {
        let Some(tr) = self.text.as_mut() else {
            return String::new();
        };
        if tr.measure(text, 12.0, true).0 <= max_w {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let cand: String = chars[..mid].iter().collect::<String>().trim_end().to_string() + "…";
            if tr.measure(&cand, 12.0, true).0 <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
    }

    fn render_preview(&mut self, vi: usize, surf: (f32, f32), scale: f32) {
        let alpha = self.views[vi].preview.alpha;
        if alpha <= 0.02 {
            return;
        }
        let Some(popup) = self.views[vi].preview.popup.clone() else {
            return;
        };
        let pos = self.views[vi].layout.pos;
        let (dx, dy) = map_vec(pos, (0.0, (1.0 - alpha) * 6.0 * scale));

        let mut titles: Vec<String> = Vec::with_capacity(popup.cards.len());
        for c in &popup.cards {
            let icon_space = 18.0;
            let max_w = (c.close[0] - (c.rect[0] + preview::CARD_PAD + icon_space) - 6.0).max(24.0);
            let fitted = self.fit_preview_title(&c.title, max_w);
            self.text_tex(&fitted, 12.0 * scale, true);
            titles.push(fitted);
        }
        self.text_tex("×", 13.5 * scale, true);

        let g = self.gfx.as_ref().unwrap();
        let a = alpha;
        let pr = [
            popup.rect[0] * scale + dx,
            popup.rect[1] * scale + dy,
            popup.rect[2] * scale,
            popup.rect[3] * scale,
        ];
        for (grow, sa) in [(8.0, 0.045), (4.0, 0.075)] {
            let s = grow * scale;
            let sa = sa * a;
            g.shape(
                surf,
                [pr[0] - s, pr[1] - s + 3.0 * scale, pr[2] + 2.0 * s, pr[3] + 2.0 * s],
                14.0 * scale + s,
                [0.0, 0.0, 0.0, sa],
                [0.0; 4],
                0.0,
            );
        }
        g.shape(
            surf,
            pr,
            14.0 * scale,
            [0.062 * a, 0.068 * a, 0.102 * a, 0.88 * a],
            [0.24 * a, 0.26 * a, 0.34 * a, 0.24 * a],
            1.0 * scale,
        );

        for (i, c) in popup.cards.iter().enumerate() {
            let card_hovered =
                matches!(popup.hover, Some(preview::Hit::Card(j)) | Some(preview::Hit::Close(j)) if j == i);
            let close_hovered = popup.hover == Some(preview::Hit::Close(i));
            let cr = [
                c.rect[0] * scale + dx,
                c.rect[1] * scale + dy,
                c.rect[2] * scale,
                c.rect[3] * scale,
            ];
            let (fill, stroke, sw) = if card_hovered {
                (
                    [0.14 * a, 0.18 * a, 0.28 * a, 0.26 * a],
                    if c.active {
                        [
                            C_BLUE[0] * 0.80 * a,
                            C_BLUE[1] * 0.80 * a,
                            C_BLUE[2] * 0.80 * a,
                            0.80 * a,
                        ]
                    } else {
                        [0.32 * a, 0.36 * a, 0.48 * a, 0.34 * a]
                    },
                    1.2 * scale,
                )
            } else if c.active {
                (
                    [0.08 * a, 0.11 * a, 0.18 * a, 0.16 * a],
                    [
                        C_BLUE[0] * 0.55 * a,
                        C_BLUE[1] * 0.55 * a,
                        C_BLUE[2] * 0.55 * a,
                        0.55 * a,
                    ],
                    1.1 * scale,
                )
            } else {
                ([0.0; 4], [0.16 * a, 0.17 * a, 0.22 * a, 0.16 * a], 1.0 * scale)
            };
            g.shape(surf, cr, 10.0 * scale, fill, stroke, sw);

            let head_cy = cr[1] + (preview::CARD_PAD + preview::HEADER_H * 0.5) * scale;
            let icon_s = 14.0 * scale;
            let ix = cr[0] + preview::CARD_PAD * scale;
            if let Some(ic) = self.icons.get(&popup.key) {
                g.texture(surf, ic, [ix, head_cy - icon_s * 0.5, icon_s, icon_s], [a; 4], false);
            }
            let title_key = (titles[i].clone(), (12.0 * scale * 10.0) as u32, true);
            if let Some((tt, tw, th)) = self.labels.get(&title_key) {
                let col = if card_hovered || c.active {
                    [0.94 * a, 0.96 * a, 1.0 * a, a]
                } else {
                    [C_FG[0] * 0.92 * a, C_FG[1] * 0.92 * a, C_FG[2] * 0.92 * a, 0.92 * a]
                };
                g.texture(
                    surf,
                    tt,
                    [
                        (ix + icon_s + 5.0 * scale).round(),
                        (head_cy - *th as f32 * 0.5).round(),
                        *tw as f32,
                        *th as f32,
                    ],
                    col,
                    true,
                );
            }

            let clr = [
                c.close[0] * scale + dx,
                c.close[1] * scale + dy,
                c.close[2] * scale,
                c.close[3] * scale,
            ];
            if close_hovered {
                g.shape(
                    surf,
                    clr,
                    clr[3] * 0.5,
                    [0.86 * a, 0.24 * a, 0.23 * a, 0.90 * a],
                    [0.0; 4],
                    0.0,
                );
            } else if card_hovered {
                g.shape(
                    surf,
                    clr,
                    clr[3] * 0.5,
                    [0.18 * a, 0.20 * a, 0.26 * a, 0.26 * a],
                    [0.0; 4],
                    0.0,
                );
            }
            if card_hovered {
                let x_key = ("×".to_string(), (13.5 * scale * 10.0) as u32, true);
                if let Some((xt, xw, xh)) = self.labels.get(&x_key) {
                    let xcol = if close_hovered {
                        [a, a, a, a]
                    } else {
                        [C_FG[0] * 0.85 * a, C_FG[1] * 0.85 * a, C_FG[2] * 0.85 * a, 0.85 * a]
                    };
                    g.texture(
                        surf,
                        xt,
                        [
                            (clr[0] + (clr[2] - *xw as f32) * 0.5).round(),
                            (clr[1] + (clr[3] - *xh as f32) * 0.5).round(),
                            *xw as f32,
                            *xh as f32,
                        ],
                        xcol,
                        true,
                    );
                }
            }

            let well = [
                c.well[0] * scale + dx,
                c.well[1] * scale + dy,
                c.well[2] * scale,
                c.well[3] * scale,
            ];
            g.shape(
                surf,
                well,
                8.0 * scale,
                [0.022 * a, 0.025 * a, 0.040 * a, 0.68 * a],
                [0.14 * a, 0.15 * a, 0.20 * a, 0.18 * a],
                1.0 * scale,
            );
            if let Some(th) = self.thumbs.get(&c.address) {
                let fit = preview::fit_aspect(well, th.tex.w, th.tex.h);
                g.rounded_texture(surf, &th.tex, fit, fit, 7.0 * scale, a);
            } else if let Some(ic) = self.icons.get(&popup.key) {
                let isz = (38.0 * scale).min(well[2] * 0.45).min(well[3] * 0.55);
                g.texture(
                    surf,
                    ic,
                    [
                        well[0] + (well[2] - isz) * 0.5,
                        well[1] + (well[3] - isz) * 0.5,
                        isz,
                        isz,
                    ],
                    [0.85 * a; 4],
                    false,
                );
            }
        }
    }

    fn render_menu(&mut self, vi: usize, surf: (f32, f32), scale: f32) {
        let Some(menu) = self.views[vi].menu.as_ref() else {
            return;
        };
        let items = menu.items.clone();
        let rect = menu.rect;
        let hover = menu.hover;
        let rows: Vec<(f32, f32)> = (0..items.len()).map(|i| menu.row_geom(i)).collect();
        for it in &items {
            if !matches!(it.kind, ItemKind::Sep) {
                self.text_tex(&it.label, 13.0 * scale, matches!(it.kind, ItemKind::Title));
            }
        }
        let g = self.gfx.as_ref().unwrap();
        let r = [rect[0] * scale, rect[1] * scale, rect[2] * scale, rect[3] * scale];
        g.shape(
            surf,
            r,
            14.0 * scale,
            [0.067, 0.071, 0.105, 0.95],
            [0.18, 0.18, 0.20, 0.20],
            1.0 * scale,
        );
        for (i, it) in items.iter().enumerate() {
            let (ry, rh) = rows[i];
            match &it.kind {
                ItemKind::Sep => {
                    g.shape(
                        surf,
                        [
                            (rect[0] + 12.0) * scale,
                            (ry + rh / 2.0) * scale,
                            (rect[2] - 24.0) * scale,
                            1.0 * scale,
                        ],
                        0.0,
                        [0.16, 0.16, 0.18, 0.16],
                        [0.0; 4],
                        0.0,
                    );
                }
                ItemKind::Title | ItemKind::Item(_) => {
                    let is_title = matches!(it.kind, ItemKind::Title);
                    if hover == Some(i) {
                        g.shape(
                            surf,
                            [
                                (rect[0] + 6.0) * scale,
                                ry * scale,
                                (rect[2] - 12.0) * scale,
                                rh * scale,
                            ],
                            8.0 * scale,
                            [0.105, 0.14, 0.213, 0.22],
                            [0.0; 4],
                            0.0,
                        );
                    }
                    let key = (it.label.clone(), (13.0 * scale * 10.0) as u32, is_title);
                    if let Some((t, tw, th)) = self.labels.get(&key) {
                        let col = if is_title {
                            [0.34, 0.37, 0.54, 1.0]
                        } else if hover == Some(i) {
                            [C_BLUE[0], C_BLUE[1], C_BLUE[2], 1.0]
                        } else {
                            [C_FG[0], C_FG[1], C_FG[2], 1.0]
                        };
                        g.texture(
                            surf,
                            t,
                            [
                                (rect[0] + 16.0) * scale,
                                (ry + rh / 2.0) * scale - *th as f32 / 2.0,
                                *tw as f32,
                                *th as f32,
                            ],
                            col,
                            true,
                        );
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Input handling
    // -----------------------------------------------------------------------------------------

    pub fn pointer_enter(&mut self, vi: usize, pos: (f32, f32), actions: &mut CoreActions) {
        if vi >= self.views.len() {
            return;
        }
        self.press = None;
        actions.cursor = Some(CursorShape::Default);
        let v = &mut self.views[vi];
        v.preview.pointer_inside = false;
        v.layout.pointer = Some(v.layout.to_abs(pos));
        v.menu_close_at = None;
        self.sync_dock_hover_preview(vi, Instant::now(), actions);
        actions.redraw(vi);
    }

    pub fn pointer_motion(&mut self, vi: usize, pos: (f32, f32), actions: &mut CoreActions) {
        if vi >= self.views.len() {
            return;
        }
        if self.views[vi].menu.is_some() {
            let v = &mut self.views[vi];
            let apos = v.layout.to_abs(pos);
            v.layout.pointer = Some(apos);
            if let Some(m) = v.menu.as_mut() {
                m.hover = m.item_at(pos.0, pos.1);
            }
            actions.redraw(vi);
            return;
        }
        let in_preview = {
            let v = &self.views[vi];
            v.layout.drag.is_none()
                && v.preview.is_visible()
                && v.preview.popup.as_ref().is_some_and(|p| {
                    p.captures_pointer(v.layout.pos, v.layout.screen_size(), BOTTOM_GAP + PANEL_H, pos.0, pos.1)
                })
        };
        if in_preview {
            let (hit, changed) = {
                let v = &mut self.views[vi];
                v.preview.pointer_inside = true;
                v.preview.want_open = true;
                v.preview.pending = None;
                v.layout.preview_open = true;
                let p = v.preview.popup.as_mut().unwrap();
                let anchor = p.anchor_along;
                v.layout.pointer = Some((anchor, v.layout.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
                let hit = p.hit_test(pos.0, pos.1);
                let changed = p.hover != hit;
                p.hover = hit;
                (hit, changed)
            };
            actions.cursor = Some(if hit.is_some() {
                CursorShape::Pointer
            } else {
                CursorShape::Default
            });
            if changed {
                actions.redraw(vi);
            }
            return;
        }
        let was_in_preview = self.views[vi].preview.pointer_inside;
        {
            let v = &mut self.views[vi];
            v.preview.pointer_inside = false;
            if let Some(p) = v.preview.popup.as_mut() {
                p.hover = None;
            }
        }
        if was_in_preview && self.views[vi].layout.drag.is_none() {
            actions.cursor = Some(CursorShape::Default);
        }
        let apos = self.views[vi].layout.to_abs(pos);
        self.views[vi].layout.pointer = Some(apos);
        self.drag_motion(vi, apos, actions);
        if self.views[vi].layout.drag.is_some() {
            self.views[vi].preview.clear();
            self.views[vi].layout.preview_open = false;
        } else {
            self.sync_dock_hover_preview(vi, Instant::now(), actions);
        }
        actions.redraw(vi);
    }

    fn drag_motion(&mut self, vi: usize, pos: (f32, f32), actions: &mut CoreActions) {
        let Some(pr) = self.press.as_ref().filter(|p| p.vi == vi && p.draggable) else {
            return;
        };
        let (key, press_x) = (pr.key.clone(), pr.pos.0);
        let v = &mut self.views[vi];
        if v.layout.drag.is_none() {
            if (pos.0 - press_x).abs() < DRAG_THRESHOLD || v.menu.is_some() {
                return;
            }
            if !v.layout.begin_drag(&key, press_x) {
                self.press = None;
                return;
            }
            actions.cursor = Some(CursorShape::Grabbing);
        }
        self.views[vi].layout.drag_to(pos.0);
    }

    pub fn finish_drag(&mut self, vi: usize, actions: &mut CoreActions) {
        let order = self.views[vi].layout.end_drag();
        actions.cursor = Some(CursorShape::Default);
        if let Some(keys) = order {
            if self.pinned.set_order(&keys) {
                if let Err(e) = self.pinned.save() {
                    eprintln!("could not save the pinned apps: {e}");
                }
            }
        }
        actions.refresh_requested = true;
        actions.redraw(vi);
    }

    pub fn pointer_release(&mut self, vi: usize, pos: (f32, f32), button: u32, actions: &mut CoreActions) {
        if button != BTN_LEFT || vi >= self.views.len() {
            return;
        }
        let Some(pr) = self.press.take() else {
            return;
        };
        if self.views[vi].layout.drag.is_some() {
            self.finish_drag(vi, actions);
            return;
        }
        if pr.vi != vi {
            return;
        }
        let layout = &self.views[vi].layout;
        let hit = layout.slot_at(layout.to_abs(pos).0).map(|si| layout.slots[si].clone());
        if let Some(slot) = hit.filter(|sl| sl.key == pr.key && sl.kind == Kind::App) {
            if let Some(e) = self.entries.get(slot.entry).cloned() {
                self.activate_entry(vi, &e, actions);
            }
        }
    }

    pub fn pointer_leave(&mut self, vi: usize, actions: &mut CoreActions) {
        if vi >= self.views.len() {
            return;
        }
        dbg_log(&format!("pointer_leave (reveal {:.2})", self.views[vi].layout.reveal));
        self.press = None;
        if self.views[vi].layout.drag.is_some() {
            self.views[vi].layout.cancel_drag();
            actions.cursor = Some(CursorShape::Default);
            actions.refresh_requested = true;
        }
        let now = Instant::now();
        actions.cursor = Some(CursorShape::Default);
        let v = &mut self.views[vi];
        v.layout.pointer = None;
        v.preview.dismiss();
        v.layout.preview_open = v.preview.is_visible();
        v.layout.hold_until = Some(now + HIDE_DELAY);
        if v.menu.is_some() {
            v.menu_close_at = Some(now + Duration::from_millis(900));
        }
        let has_menu = v.menu.is_some();
        actions.redraw(vi);
        actions.wake(HIDE_DELAY + Duration::from_millis(30));
        if has_menu {
            actions.menu_close_timer = Some((vi, Duration::from_millis(950)));
        }
    }

    pub fn menu_released(&mut self, actions: &mut CoreActions) {
        let now = Instant::now();
        for v in &mut self.views {
            v.layout.menu_open = v.menu.is_some();
            if v.menu.is_none() {
                v.layout.hold_until = Some(now + HIDE_DELAY);
            }
        }
        actions.wake(HIDE_DELAY + Duration::from_millis(30));
        actions.redraw_all = true;
    }

    pub fn pointer_press(&mut self, vi: usize, pos: (f32, f32), button: u32, actions: &mut CoreActions) {
        if vi >= self.views.len() {
            return;
        }
        if let Some(menu) = self.views[vi].menu.as_ref() {
            let hit = menu.item_at(pos.0, pos.1);
            let inside = menu.contains(pos.0, pos.1);
            let key = menu.key.clone();
            let action = hit.and_then(|i| match &menu.items[i].kind {
                ItemKind::Item(a) => Some(a.clone()),
                _ => None,
            });
            if inside && action.is_none() {
                return;
            }
            self.views[vi].menu = None;
            self.menu_released(actions);
            if let Some(a) = action {
                self.run_menu_action(key, a, actions);
            }
            return;
        }
        if self.views[vi].preview.is_visible() {
            let popup_hit = self.views[vi].preview.popup.as_ref().and_then(|p| {
                p.contains_popup(pos.0, pos.1).then(|| {
                    let hit = p.hit_test(pos.0, pos.1);
                    let addr = match hit {
                        Some(preview::Hit::Card(i) | preview::Hit::Close(i)) => {
                            p.cards.get(i).map(|c| c.address.clone())
                        }
                        None => None,
                    };
                    (hit, addr, p.cards.len())
                })
            });
            if let Some((hit, addr, card_count)) = popup_hit {
                self.press = None;
                match (button, hit, addr) {
                    (BTN_LEFT, Some(preview::Hit::Close(_)), Some(addr))
                    | (BTN_MIDDLE, Some(preview::Hit::Card(_) | preview::Hit::Close(_)), Some(addr)) => {
                        actions.wm_actions.push(WmAction::Close(addr));
                        if card_count <= 1 {
                            self.views[vi].preview.dismiss();
                            self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
                            actions.cursor = Some(CursorShape::Default);
                        }
                        actions.redraw(vi);
                    }
                    (BTN_LEFT, Some(preview::Hit::Card(_)), Some(addr)) => {
                        actions.wm_actions.push(WmAction::Focus(addr));
                        self.views[vi].preview.dismiss();
                        self.views[vi].layout.preview_open = self.views[vi].preview.is_visible();
                        actions.cursor = Some(CursorShape::Default);
                        actions.redraw(vi);
                    }
                    _ => {}
                }
                return;
            }
        }
        let apos = self.views[vi].layout.to_abs(pos);
        let Some(si) = self.views[vi].layout.slot_at(apos.0) else {
            return;
        };
        let slot = self.views[vi].layout.slots[si].clone();
        match slot.kind {
            Kind::Add => match button {
                BTN_LEFT => self.prepare_add_app_dialog(actions),
                BTN_RIGHT => self.open_settings_menu(vi, si, actions),
                _ => {}
            },
            Kind::App => {
                let Some(e) = self.entries.get(slot.entry).cloned() else {
                    return;
                };
                match button {
                    BTN_LEFT => {
                        self.press = Some(Press {
                            vi,
                            key: slot.key.clone(),
                            pos: apos,
                            draggable: slot.draggable && e.pinned,
                        });
                    }
                    BTN_MIDDLE => self.launch_entry(vi, &e, actions),
                    BTN_RIGHT => self.open_menu(vi, si, &e, actions),
                    _ => {}
                }
            }
            Kind::Sep => {}
        }
    }

    pub fn launch_entry(&mut self, vi: usize, e: &model::Entry, actions: &mut CoreActions) {
        if let Some(app) = &e.app {
            model::launch(app, None);
            if e.windows.is_empty() {
                self.views[vi].layout.bounce.insert(e.key.clone(), Instant::now());
                actions.redraw(vi);
            }
        }
    }

    pub fn activate_entry(&mut self, vi: usize, e: &model::Entry, actions: &mut CoreActions) {
        if e.windows.is_empty() {
            self.launch_entry(vi, e, actions);
            return;
        }
        let mut target = e.windows[0].clone();
        if e.active && e.windows.len() > 1 {
            if let Some(act) = &self.active_addr {
                if let Some(i) = e.windows.iter().position(|w| w == act) {
                    target = e.windows[(i + 1) % e.windows.len()].clone();
                }
            }
        }
        actions.wm_actions.push(WmAction::Focus(target));
    }

    pub fn open_menu(&mut self, vi: usize, si: usize, e: &model::Entry, actions: &mut CoreActions) {
        let mut items: Vec<MenuItem> = vec![];
        let push = |items: &mut Vec<MenuItem>, label: &str, kind: ItemKind| {
            items.push(MenuItem {
                label: label.to_string(),
                kind,
            })
        };
        push(&mut items, &e.name, ItemKind::Title);
        push(&mut items, "", ItemKind::Sep);
        push(&mut items, tr(Msg::NewWindow), ItemKind::Item(MenuAction::NewWindow));
        if let Some(app) = &e.app {
            for a in &app.actions {
                push(
                    &mut items,
                    &a.name,
                    ItemKind::Item(MenuAction::DesktopAction(a.id.clone())),
                );
            }
        }
        if !e.windows.is_empty() {
            push(&mut items, "", ItemKind::Sep);
            let many = e.windows.len() > 1;
            push(
                &mut items,
                tr(if many { Msg::MinimizeAll } else { Msg::MinimizeOne }),
                ItemKind::Item(MenuAction::Minimize),
            );
            push(
                &mut items,
                tr(if many { Msg::CloseAll } else { Msg::CloseOne }),
                ItemKind::Item(MenuAction::Close),
            );
        }
        push(&mut items, "", ItemKind::Sep);
        if e.recommended {
            push(&mut items, tr(Msg::Pin), ItemKind::Item(MenuAction::Pin));
            push(&mut items, tr(Msg::ForgetRecent), ItemKind::Item(MenuAction::Forget));
        } else if e.pinned {
            let list = self.pinned.list();
            let idx = e.app.as_ref().and_then(|a| list.iter().position(|p| *p == a.id));
            if let Some(i) = idx {
                let vert = self.settings.position.is_vertical();
                if i > 0 {
                    let label = tr(if vert { Msg::MoveUp } else { Msg::MoveLeft });
                    push(&mut items, label, ItemKind::Item(MenuAction::MoveLeft));
                }
                if i + 1 < list.len() {
                    let label = tr(if vert { Msg::MoveDown } else { Msg::MoveRight });
                    push(&mut items, label, ItemKind::Item(MenuAction::MoveRight));
                }
            }
            push(&mut items, tr(Msg::Unpin), ItemKind::Item(MenuAction::Unpin));
        } else if e.app.is_some() {
            push(&mut items, tr(Msg::Pin), ItemKind::Item(MenuAction::Pin));
        }
        push(&mut items, "", ItemKind::Sep);
        push(
            &mut items,
            tr(Msg::SettingsMenu),
            ItemKind::Item(MenuAction::OpenSettings),
        );
        self.place_menu(vi, si, items, Some(e.key.clone()), actions);
    }

    pub fn open_settings_menu(&mut self, vi: usize, si: usize, actions: &mut CoreActions) {
        let items = vec![MenuItem {
            label: tr(Msg::SettingsMenu).to_string(),
            kind: ItemKind::Item(MenuAction::OpenSettings),
        }];
        self.place_menu(vi, si, items, None, actions);
    }

    fn place_menu(
        &mut self,
        vi: usize,
        si: usize,
        items: Vec<MenuItem>,
        key: Option<String>,
        actions: &mut CoreActions,
    ) {
        let mut maxw = 120.0f32;
        for it in &items {
            if !matches!(it.kind, ItemKind::Sep) {
                if let Some(tr) = self.text.as_mut() {
                    maxw = maxw.max(tr.measure(&it.label, 13.0, matches!(it.kind, ItemKind::Title)).0);
                }
            }
        }
        let w = maxw + 40.0;
        let h = 2.0 * MENU_PAD
            + items
                .iter()
                .map(|i| {
                    if matches!(i.kind, ItemKind::Sep) {
                        MENU_SEP
                    } else {
                        MENU_ROW
                    }
                })
                .sum::<f32>();
        let v = &mut self.views[vi];
        let s = &v.layout.slots[si];
        let far = BOTTOM_GAP + PAD_BOTTOM + s.w;
        let mid = s.x + s.w / 2.0;
        let (sw, sh) = v.layout.screen_size();
        let (x, y) = match v.layout.pos {
            Position::Bottom => (mid - w / 2.0, sh - far - 14.0 - h),
            Position::Top => (mid - w / 2.0, far + 14.0),
            Position::Left => (far + 14.0, mid - h / 2.0),
            Position::Right => (sw - far - 14.0 - w, mid - h / 2.0),
        };
        let x = x.clamp(4.0, (sw - w - 4.0).max(4.0));
        let y = y.clamp(4.0, (sh - h - 4.0).max(4.0));
        v.preview.clear();
        v.layout.preview_open = false;
        v.menu = Some(Menu {
            key,
            items,
            rect: [x, y, w, h],
            hover: None,
        });
        v.layout.menu_open = true;
        actions.redraw(vi);
    }

    fn run_menu_action(&mut self, key: Option<String>, a: MenuAction, actions: &mut CoreActions) {
        if matches!(a, MenuAction::OpenSettings) {
            self.open_settings();
            return;
        }
        let Some(e) = key.and_then(|k| self.entries.iter().find(|e| e.key == k).cloned()) else {
            return;
        };
        match a {
            MenuAction::NewWindow => {
                if let Some(app) = &e.app {
                    model::launch(app, None);
                }
            }
            MenuAction::DesktopAction(id) => {
                if let Some(app) = &e.app {
                    model::launch(app, Some(&id));
                }
            }
            MenuAction::Minimize => {
                for w in &e.windows {
                    actions.wm_actions.push(WmAction::Minimize(w.clone()));
                }
            }
            MenuAction::Close => {
                for w in &e.windows {
                    actions.wm_actions.push(WmAction::Close(w.clone()));
                }
            }
            MenuAction::OpenSettings => {}
            MenuAction::Forget => {
                self.usage.forget(&e.key);
                if let Err(err) = self.usage.save(usage::now_secs()) {
                    eprintln!("could not save the usage history: {err}");
                }
                actions.refresh_requested = true;
            }
            MenuAction::Pin | MenuAction::Unpin | MenuAction::MoveLeft | MenuAction::MoveRight => {
                if let Some(app) = &e.app {
                    let id = app.id.clone();
                    let ok = match a {
                        MenuAction::Pin => self.pinned.pin(&id),
                        MenuAction::Unpin => self.pinned.unpin(&id),
                        MenuAction::MoveLeft => self.pinned.move_by(&id, -1),
                        _ => self.pinned.move_by(&id, 1),
                    };
                    if ok {
                        let _ = self.pinned.save();
                        actions.refresh_requested = true;
                    }
                }
            }
        }
    }

    pub fn open_settings(&self) {
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().trim_end_matches(" (deleted)").to_string())
            .filter(|p| std::path::Path::new(p).exists())
            .unwrap_or_else(|| "glassdock".to_string());
        if let Err(e) = model::spawn_detached(&[exe, "settings".to_string()]) {
            eprintln!("could not open the settings window: {e}");
        }
    }

    pub fn prepare_add_app_dialog(&mut self, actions: &mut CoreActions) {
        self.catalog = model::Catalog::load();
        let pinned: Vec<String> = self.pinned.list().to_vec();
        let apps: Vec<(String, String, String)> = self
            .catalog
            .visible()
            .into_iter()
            .filter(|a| !pinned.contains(&a.id))
            .map(|a| (a.id.clone(), a.name.replace('\n', " "), a.icon.clone()))
            .collect();
        for v in &mut self.views {
            v.preview.clear();
            v.layout.preview_open = false;
            v.layout.menu_open = true;
        }
        actions.spawn_add_picker = Some((apps, tr(Msg::AddPrompt).to_string()));
    }

    pub fn apply_add_result(&mut self, res: Option<String>, actions: &mut CoreActions) {
        if let Some(id) = res {
            if self.pinned.pin(&id) {
                let _ = self.pinned.save();
                actions.refresh_requested = true;
            }
        }
        self.menu_released(actions);
    }

    pub fn on_ctl(
        &mut self,
        line: &str,
        hypr_accent: Option<&str>,
        make_current: &mut dyn FnMut() -> bool,
        actions: &mut CoreActions,
    ) -> String {
        let mut it = line.split_whitespace();
        let cmd = it.next().unwrap_or("");
        let a1 = it.next();
        let a2 = it.next();
        let a3 = it.next();
        let a4 = it.next();
        let now = Instant::now();
        let pick = |core: &DockCore, name: Option<&str>| -> Vec<usize> {
            match name {
                Some(n) if n != "all" => (0..core.views.len()).filter(|&i| core.views[i].name == n).collect(),
                _ => (0..core.views.len()).collect(),
            }
        };
        match cmd {
            "reveal" => {
                for vi in pick(self, a1) {
                    self.views[vi].layout.manual_until = Some(now + Duration::from_secs(4));
                    actions.redraw(vi);
                }
                actions.wake(Duration::from_millis(4100));
                "ok\n".into()
            }
            "hide" => {
                for vi in pick(self, a1) {
                    let v = &mut self.views[vi];
                    v.layout.manual_until = None;
                    v.layout.pointer = None;
                    v.layout.hold_until = None;
                    v.menu = None;
                    v.layout.menu_open = false;
                    v.preview.clear();
                    v.layout.preview_open = false;
                    actions.redraw(vi);
                }
                "ok\n".into()
            }
            "preview" => {
                let key = a2.unwrap_or("");
                if key.is_empty() || key == "off" {
                    for vi in pick(self, a1) {
                        self.views[vi].preview.dismiss();
                        actions.redraw(vi);
                    }
                    return "ok\n".into();
                }
                let mut ok = false;
                for vi in pick(self, a1) {
                    if self.views[vi]
                        .layout
                        .slots
                        .iter()
                        .any(|s| s.key == key && s.kind == Kind::App)
                    {
                        self.views[vi].layout.manual_until = Some(now + Duration::from_secs(6));
                        self.open_or_update_preview(vi, key, true, actions);
                        if self.views[vi].preview.popup.is_some() {
                            actions.redraw(vi);
                            ok = true;
                        }
                    }
                }
                if ok {
                    "ok\n".into()
                } else {
                    "not-found\n".into()
                }
            }
            "hover" => {
                for vi in pick(self, a1) {
                    let v = &mut self.views[vi];
                    match a2 {
                        Some("off") | None => {
                            v.layout.pointer = None;
                            v.fake_until = None;
                            v.layout.hold_until = Some(now + HIDE_DELAY);
                        }
                        Some(x) => {
                            if let Ok(x) = x.parse::<f32>() {
                                v.layout.pointer = Some((x, v.layout.h - BOTTOM_GAP - PAD_BOTTOM - 8.0));
                                v.fake_until = Some(now + Duration::from_secs(4));
                            }
                        }
                    }
                    actions.redraw(vi);
                }
                actions.wake(Duration::from_millis(4100));
                "ok\n".into()
            }
            "menu" => {
                let key = a2.unwrap_or("");
                let mut ok = false;
                for vi in pick(self, a1) {
                    if let Some(si) = self.views[vi].layout.slots.iter().position(|s| s.key == key) {
                        let e = self.entries.get(self.views[vi].layout.slots[si].entry).cloned();
                        if let Some(e) = e {
                            self.views[vi].layout.manual_until = Some(now + Duration::from_secs(8));
                            self.open_menu(vi, si, &e, actions);
                            ok = true;
                        }
                    }
                }
                if ok {
                    "ok\n".into()
                } else {
                    "not-found\n".into()
                }
            }
            "refresh" => {
                actions.refresh_requested = true;
                "ok\n".into()
            }
            "dragend" => {
                for vi in pick(self, a1) {
                    if self.views[vi].layout.drag.is_some() {
                        self.finish_drag(vi, actions);
                    }
                }
                "ok\n".into()
            }
            "reload" => {
                self.reload_catalog(make_current);
                self.reload_settings(hypr_accent, actions);
                "ok\n".into()
            }
            "color" => {
                if self.sync_accent(hypr_accent, true, true, actions) {
                    "ok\n".into()
                } else {
                    "off\n".into()
                }
            }
            "drag" => {
                let (key, x) = (a2.unwrap_or(""), a3.and_then(|x| x.parse::<f32>().ok()));
                let Some(x) = x else {
                    return "usage: drag <output> <key> <x>\n".into();
                };
                let mut ok = false;
                for vi in pick(self, a1) {
                    let slot = self.views[vi]
                        .layout
                        .slots
                        .iter()
                        .find(|s| s.key == key && s.draggable)
                        .cloned();
                    if let Some(sl) = slot {
                        if self.views[vi].layout.begin_drag(key, sl.x + sl.w / 2.0) {
                            self.views[vi].layout.drag_to(x);
                            if a4 == Some("hold") {
                                self.views[vi].layout.manual_until = Some(now + Duration::from_secs(30));
                                actions.redraw(vi);
                            } else {
                                self.finish_drag(vi, actions);
                            }
                            ok = true;
                        }
                    }
                }
                if ok {
                    "ok\n".into()
                } else {
                    "not-found\n".into()
                }
            }
            "shader" => {
                let Some(dir) = a1 else {
                    return "usage: shader <directory>\n".into();
                };
                let vs = std::fs::read_to_string(std::path::Path::new(dir).join("glass.vert"));
                let fs = std::fs::read_to_string(std::path::Path::new(dir).join("glass.frag"));
                match (vs, fs) {
                    (Ok(vs), Ok(fs)) => {
                        let _ = make_current();
                        let res = match self.gfx.as_mut() {
                            Some(g) => g.set_glass(&vs, &fs),
                            None => Err(anyhow!("GL not ready")),
                        };
                        match res {
                            Ok(()) => {
                                actions.redraw_all = true;
                                "ok\n".into()
                            }
                            Err(e) => format!("shader error: {e}\n"),
                        }
                    }
                    _ => "could not read glass.vert/glass.frag\n".into(),
                }
            }
            "add" => {
                self.prepare_add_app_dialog(actions);
                "ok\n".into()
            }
            "dump" => {
                let mut s = String::from("{\n");
                s.push_str(&format!(
                    "  \"backend\": \"{}\",\n  \"desktop\": \"{}\",\n  \"total_draws\": {},\n  \"gl\": \"{}\",\n  \"entries\": {},\n  \"views\": [\n",
                    self.backend_name,
                    self.desktop_env.as_str(),
                    self.total_draws,
                    self.gfx
                        .as_ref()
                        .map(|g| if g.glass_is_fallback { "fallback" } else { "shader" })
                        .unwrap_or("none"),
                    self.entries.len()
                ));
                for (i, v) in self.views.iter().enumerate() {
                    let ptr = v
                        .layout
                        .pointer
                        .map(|p| format!("[{:.1},{:.1}]", p.0, p.1))
                        .unwrap_or_else(|| "null".into());
                    let reg = v
                        .region_sig
                        .as_ref()
                        .map(|rs| {
                            let v: Vec<String> = rs
                                .iter()
                                .map(|r| format!("[{},{},{},{}]", r.0, r.1, r.2, r.3))
                                .collect();
                            format!("[{}]", v.join(","))
                        })
                        .unwrap_or_else(|| "null".into());
                    s.push_str(&format!(
                        "    {{\"name\":\"{}\",\"position\":\"{}\",\"reveal\":{:.3},\"scale\":{:.3},\"buf\":[{},{}],\"surface\":[{},{}],\"draws\":{},\"busy\":{},\"frame_pending\":false,\"lum\":{:.3},\"backdrop\":{},\"capturing\":{},\"pointer\":{},\"menu\":{},\"preview\":{},\"region\":{},\"slots\":[{}]}}{}\n",
                        v.name,
                        v.layout.pos.as_str(),
                        v.layout.reveal,
                        v.buf.0 as f32 / v.layout.screen_size().0.max(1.0),
                        v.buf.0,
                        v.buf.1,
                        v.layout.screen_size().0,
                        v.layout.screen_size().1,
                        v.draws,
                        v.busy,
                        v.lum,
                        v.backdrop.is_some(),
                        v.capturing,
                        ptr,
                        v.menu.is_some(),
                        v.preview.is_visible(),
                        reg,
                        v.layout
                            .slots
                            .iter()
                            .map(|s| format!("[\"{}\",{:.3},{:.1},{:.1}]", s.key, s.s, s.x, s.w))
                            .collect::<Vec<_>>()
                            .join(","),
                        if i + 1 < self.views.len() { "," } else { "" }
                    ));
                }
                s.push_str("  ]\n}\n");
                s
            }
            "quit" => {
                self.quit = true;
                "ok\n".into()
            }
            _ => "unknown command: reveal|hide|hover|menu|preview|refresh|color|add|shader|dump|quit\n".into(),
        }
    }
}
