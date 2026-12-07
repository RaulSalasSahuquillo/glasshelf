//! Cross-compositor window-management abstractions and Wayland toplevel trackers
//! (`wlr-foreign-toplevel-management-v1`, `org_kde_plasma_window_management`,
//! `ext-foreign-toplevel-list-v1`).
use crate::model;
use smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay_client_toolkit::reexports::protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1;
use std::collections::{HashMap, HashSet};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_output, wl_seat};
use wayland_client::Proxy;
use wayland_protocols_plasma::plasma_window_management::client::org_kde_plasma_window::OrgKdePlasmaWindow;

#[derive(Clone, Debug, Default)]
pub struct WmSnapshot {
    pub windows: Vec<model::Window>,
    pub active: Option<String>,
    pub empty_monitors: HashSet<String>,
    /// True when the source actually returned real state (even if `windows` is empty).
    pub queried: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WmAction {
    Focus(String),
    Minimize(String),
    Close(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    Pointer,
    Grabbing,
}

/// Converts a monotonically increasing focus sequence into Hyprland-style `focus_history`
/// where smaller values mean more recently focused (`0` = most recent).
pub fn focus_history_from_seq(seq: u64) -> i32 {
    if seq == 0 {
        i32::MAX
    } else {
        (i32::MAX as u64).saturating_sub(seq).min(i32::MAX as u64) as i32
    }
}

// ---------------------------------------------------------------------------------------------
// wlr-foreign-toplevel-management-unstable-v1 (Sway, River, Labwc, Wayfire, Niri, COSMIC...)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct WlrToplevel {
    pub id: u64,
    pub handle: ZwlrForeignToplevelHandleV1,
    pub title: String,
    pub app_id: String,
    pub activated: bool,
    pub minimized: bool,
    pub outputs: HashSet<u32>,
    pub focus_seq: u64,
    pub pending_title: Option<String>,
    pub pending_app_id: Option<String>,
    pub pending_activated: Option<bool>,
    pub pending_minimized: Option<bool>,
}

#[derive(Default)]
pub struct WlrToplevelTracker {
    next_id: u64,
    next_seq: u64,
    items: HashMap<ObjectId, WlrToplevel>,
}

impl WlrToplevelTracker {
    pub fn add(&mut self, handle: ZwlrForeignToplevelHandleV1) {
        self.next_id += 1;
        let oid = handle.id();
        self.items.insert(
            oid,
            WlrToplevel {
                id: self.next_id,
                handle,
                title: String::new(),
                app_id: String::new(),
                activated: false,
                minimized: false,
                outputs: HashSet::new(),
                focus_seq: 0,
                pending_title: None,
                pending_app_id: None,
                pending_activated: None,
                pending_minimized: None,
            },
        );
    }

    pub fn get_mut(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> Option<&mut WlrToplevel> {
        self.items.get_mut(&handle.id())
    }

    pub fn commit(&mut self, handle: &ZwlrForeignToplevelHandleV1) {
        let Some(item) = self.items.get_mut(&handle.id()) else {
            return;
        };
        if let Some(t) = item.pending_title.take() {
            item.title = t;
        }
        if let Some(a) = item.pending_app_id.take() {
            item.app_id = a;
        }
        if let Some(m) = item.pending_minimized.take() {
            item.minimized = m;
        }
        if let Some(act) = item.pending_activated.take() {
            if act && !item.activated {
                self.next_seq += 1;
                item.focus_seq = self.next_seq;
            }
            item.activated = act;
        }
    }

    pub fn remove(&mut self, handle: &ZwlrForeignToplevelHandleV1) {
        self.items.remove(&handle.id());
    }

    pub fn snapshot(&self, output_names: &[(wl_output::WlOutput, String)]) -> WmSnapshot {
        let mut windows = Vec::with_capacity(self.items.len());
        let mut active = None;
        let mut occupied_outputs: HashSet<u32> = HashSet::new();

        for item in self.items.values() {
            if item.app_id.is_empty() && item.title.is_empty() {
                continue;
            }
            let addr = format!("wlr:{}", item.id);
            if item.activated {
                active = Some(addr.clone());
            }
            if !item.minimized {
                for &oid in &item.outputs {
                    occupied_outputs.insert(oid);
                }
            }
            windows.push(model::Window {
                address: addr,
                class: item.app_id.clone(),
                title: item.title.clone(),
                workspace: if item.minimized {
                    "minimized".to_string()
                } else {
                    "1".to_string()
                },
                focus_history: focus_history_from_seq(item.focus_seq),
                pid: 0,
                monitor: 0,
                mapped: true,
                size: (0, 0),
            });
        }

        let mut empty_monitors = HashSet::new();
        for (out, name) in output_names {
            if !occupied_outputs.contains(&out.id().protocol_id()) {
                empty_monitors.insert(name.clone());
            }
        }

        WmSnapshot {
            windows,
            active,
            empty_monitors,
            queried: true,
        }
    }

    pub fn perform(&self, action: &WmAction, seat: Option<&wl_seat::WlSeat>) -> bool {
        let (addr, kind) = match action {
            WmAction::Focus(a) => (a, 0),
            WmAction::Minimize(a) => (a, 1),
            WmAction::Close(a) => (a, 2),
        };
        let Some(id_str) = addr.strip_prefix("wlr:") else {
            return false;
        };
        let Ok(id) = id_str.parse::<u64>() else {
            return false;
        };
        let Some(item) = self.items.values().find(|i| i.id == id) else {
            return false;
        };
        match kind {
            0 => {
                if let Some(s) = seat {
                    if item.minimized {
                        item.handle.unset_minimized();
                    }
                    item.handle.activate(s);
                    true
                } else {
                    false
                }
            }
            1 => {
                item.handle.set_minimized();
                true
            }
            2 => {
                item.handle.close();
                true
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// org_kde_plasma_window_management (KDE Plasma Wayland)
// ---------------------------------------------------------------------------------------------

pub const PLASMA_STATE_ACTIVE: u32 = 0x1;
pub const PLASMA_STATE_MINIMIZED: u32 = 0x2;
pub const PLASMA_STATE_SKIPTASKBAR: u32 = 0x1000;

#[derive(Clone, Debug)]
pub struct PlasmaWindow {
    pub id: u64,
    pub handle: OrgKdePlasmaWindow,
    pub title: String,
    pub app_id: String,
    pub state: u32,
    pub size: (i32, i32),
    pub focus_seq: u64,
    pub mapped: bool,
}

#[derive(Default)]
pub struct PlasmaWindowTracker {
    next_id: u64,
    next_seq: u64,
    items: HashMap<ObjectId, PlasmaWindow>,
}

impl PlasmaWindowTracker {
    pub fn add(&mut self, handle: OrgKdePlasmaWindow) {
        self.next_id += 1;
        let oid = handle.id();
        self.items.insert(
            oid,
            PlasmaWindow {
                id: self.next_id,
                handle,
                title: String::new(),
                app_id: String::new(),
                state: 0,
                size: (0, 0),
                focus_seq: 0,
                mapped: true,
            },
        );
    }

    pub fn set_title(&mut self, handle: &OrgKdePlasmaWindow, title: String) {
        if let Some(w) = self.items.get_mut(&handle.id()) {
            w.title = title;
        }
    }

    pub fn set_app_id(&mut self, handle: &OrgKdePlasmaWindow, app_id: String) {
        if let Some(w) = self.items.get_mut(&handle.id()) {
            w.app_id = app_id;
        }
    }

    pub fn set_state(&mut self, handle: &OrgKdePlasmaWindow, flags: u32) {
        let Some(w) = self.items.get_mut(&handle.id()) else {
            return;
        };
        let was_active = (w.state & PLASMA_STATE_ACTIVE) != 0;
        let now_active = (flags & PLASMA_STATE_ACTIVE) != 0;
        w.state = flags;
        if now_active && !was_active {
            self.next_seq += 1;
            w.focus_seq = self.next_seq;
        }
    }

    pub fn set_geometry(&mut self, handle: &OrgKdePlasmaWindow, width: u32, height: u32) {
        if let Some(w) = self.items.get_mut(&handle.id()) {
            w.size = (width as i32, height as i32);
        }
    }

    pub fn remove(&mut self, handle: &OrgKdePlasmaWindow) {
        self.items.remove(&handle.id());
    }

    pub fn snapshot(&self, output_names: &[(wl_output::WlOutput, String)]) -> WmSnapshot {
        let mut windows = Vec::with_capacity(self.items.len());
        let mut active = None;
        let mut visible_count = 0usize;

        for item in self.items.values() {
            if !item.mapped || (item.state & PLASMA_STATE_SKIPTASKBAR) != 0 {
                continue;
            }
            if item.app_id.is_empty() && item.title.is_empty() {
                continue;
            }
            if item.app_id == "glassdock-settings" || item.app_id == "glassdock" {
                continue;
            }
            let minimized = (item.state & PLASMA_STATE_MINIMIZED) != 0;
            if !minimized {
                visible_count += 1;
            }
            let addr = format!("kde:{}", item.id);
            if (item.state & PLASMA_STATE_ACTIVE) != 0 {
                active = Some(addr.clone());
            }
            windows.push(model::Window {
                address: addr,
                class: item.app_id.clone(),
                title: item.title.clone(),
                workspace: if minimized {
                    "minimized".to_string()
                } else {
                    "1".to_string()
                },
                focus_history: focus_history_from_seq(item.focus_seq),
                pid: 0,
                monitor: 0,
                mapped: true,
                size: item.size,
            });
        }

        let mut empty_monitors = HashSet::new();
        if visible_count == 0 {
            for (_, name) in output_names {
                empty_monitors.insert(name.clone());
            }
        }

        WmSnapshot {
            windows,
            active,
            empty_monitors,
            queried: true,
        }
    }

    pub fn perform(&self, action: &WmAction) -> bool {
        let (addr, kind) = match action {
            WmAction::Focus(a) => (a, 0),
            WmAction::Minimize(a) => (a, 1),
            WmAction::Close(a) => (a, 2),
        };
        let Some(id_str) = addr.strip_prefix("kde:") else {
            return false;
        };
        let Ok(id) = id_str.parse::<u64>() else {
            return false;
        };
        let Some(item) = self.items.values().find(|i| i.id == id) else {
            return false;
        };
        match kind {
            0 => {
                item.handle
                    .set_state(PLASMA_STATE_ACTIVE | PLASMA_STATE_MINIMIZED, PLASMA_STATE_ACTIVE);
                true
            }
            1 => {
                item.handle.set_state(PLASMA_STATE_MINIMIZED, PLASMA_STATE_MINIMIZED);
                true
            }
            2 => {
                item.handle.close();
                true
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ext-foreign-toplevel-list-v1 (read-only fallback)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ExtToplevel {
    pub id: u64,
    pub _handle: ExtForeignToplevelHandleV1,
    pub title: String,
    pub app_id: String,
    pub pending_title: Option<String>,
    pub pending_app_id: Option<String>,
}

#[derive(Default)]
pub struct ExtToplevelTracker {
    next_id: u64,
    items: HashMap<ObjectId, ExtToplevel>,
}

impl ExtToplevelTracker {
    pub fn add(&mut self, handle: ExtForeignToplevelHandleV1) {
        self.next_id += 1;
        let oid = handle.id();
        self.items.insert(
            oid,
            ExtToplevel {
                id: self.next_id,
                _handle: handle,
                title: String::new(),
                app_id: String::new(),
                pending_title: None,
                pending_app_id: None,
            },
        );
    }

    pub fn get_mut(&mut self, handle: &ExtForeignToplevelHandleV1) -> Option<&mut ExtToplevel> {
        self.items.get_mut(&handle.id())
    }

    pub fn commit(&mut self, handle: &ExtForeignToplevelHandleV1) {
        if let Some(item) = self.items.get_mut(&handle.id()) {
            if let Some(t) = item.pending_title.take() {
                item.title = t;
            }
            if let Some(a) = item.pending_app_id.take() {
                item.app_id = a;
            }
        }
    }

    pub fn remove(&mut self, handle: &ExtForeignToplevelHandleV1) {
        self.items.remove(&handle.id());
    }

    pub fn snapshot(&self, output_names: &[(wl_output::WlOutput, String)]) -> WmSnapshot {
        let mut windows = Vec::with_capacity(self.items.len());
        for item in self.items.values() {
            if item.app_id.is_empty() && item.title.is_empty() {
                continue;
            }
            windows.push(model::Window {
                address: format!("ext:{}", item.id),
                class: item.app_id.clone(),
                title: item.title.clone(),
                workspace: "1".to_string(),
                focus_history: i32::MAX,
                pid: 0,
                monitor: 0,
                mapped: true,
                size: (0, 0),
            });
        }
        let mut empty_monitors = HashSet::new();
        if windows.is_empty() {
            for (_, name) in output_names {
                empty_monitors.insert(name.clone());
            }
        }
        WmSnapshot {
            windows,
            active: None,
            empty_monitors,
            queried: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_history_orders_newer_events_first() {
        assert_eq!(focus_history_from_seq(0), i32::MAX);
        assert!(focus_history_from_seq(10) < focus_history_from_seq(5));
        assert!(focus_history_from_seq(5) < focus_history_from_seq(0));
    }
}
