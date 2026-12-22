//! Optional GNOME Shell Wayland bridge client (`$XDG_RUNTIME_DIR/glassdock-gnome.sock`).
//!
//! When the companion `glassdock-bridge@glassdock.local` GNOME Shell extension is enabled, it
//! streams live native + XWayland window state over this Unix socket and executes focus, minimize,
//! and close requests even for pure Wayland windows inside GNOME Shell.
use crate::model;
use crate::wm::{focus_history_from_seq, WmAction, WmSnapshot};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

pub fn socket_path() -> PathBuf {
    let rt = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    rt.join("glassdock-gnome.sock")
}

/// Parses one newline-delimited JSON state update sent by `glassdock-bridge@glassdock.local`.
pub fn parse_state_line(line: &str) -> Option<WmSnapshot> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let arr = v.get("windows")?.as_array()?;
    let active_raw = v.get("active").and_then(Value::as_str);
    let active = active_raw.filter(|s| !s.is_empty()).map(|s| format!("gnome:{s}"));

    let mut windows = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(id) = item.get("id").and_then(|x| {
            x.as_str()
                .map(str::to_string)
                .or_else(|| x.as_u64().map(|n| n.to_string()))
        }) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let class = item.get("class").and_then(Value::as_str).unwrap_or("").to_string();
        let title = item.get("title").and_then(Value::as_str).unwrap_or("").to_string();
        let minimized = item.get("minimized").and_then(Value::as_bool).unwrap_or(false);
        let focus_seq = item
            .get("focus_seq")
            .and_then(Value::as_u64)
            .unwrap_or((arr.len().saturating_sub(idx)) as u64);
        let w = item.get("w").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
        let h = item.get("h").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
        windows.push(model::Window {
            address: format!("gnome:{id}"),
            class,
            title,
            workspace: if minimized { "minimized" } else { "1" }.to_string(),
            focus_history: focus_history_from_seq(focus_seq),
            pid: item.get("pid").and_then(Value::as_i64).unwrap_or(0) as i32,
            monitor: item.get("monitor").and_then(Value::as_i64).unwrap_or(0) as i32,
            mapped: true,
            size: (w, h),
        });
    }

    let empty_monitors: HashSet<String> = v
        .get("empty_monitors")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();

    Some(WmSnapshot {
        windows,
        active,
        empty_monitors,
        queried: true,
    })
}

pub fn format_command(action: &WmAction) -> Option<String> {
    let (cmd, addr) = match action {
        WmAction::Focus(a) => ("focus", a.as_str()),
        WmAction::Minimize(a) => ("minimize", a.as_str()),
        WmAction::Close(a) => ("close", a.as_str()),
    };
    let id = addr.strip_prefix("gnome:")?;
    if id.is_empty() || id.contains(['\n', '\r', '"', '\\']) {
        return None;
    }
    Some(format!("{{\"cmd\":\"{cmd}\",\"id\":\"{id}\"}}\n"))
}

pub struct GnomeBridge {
    stream: UnixStream,
    buf: Vec<u8>,
    pub latest: Option<WmSnapshot>,
}

impl GnomeBridge {
    pub fn connect() -> Option<Self> {
        let sock = socket_path();
        if !sock.exists() {
            return None;
        }
        let stream = UnixStream::connect(sock).ok()?;
        let _ = stream.set_nonblocking(true);
        Some(GnomeBridge {
            stream,
            buf: Vec::new(),
            latest: None,
        })
    }

    pub fn stream_mut(&mut self) -> &mut UnixStream {
        &mut self.stream
    }

    /// Reads any pending state updates. Returns `Ok(true)` if a new snapshot arrived,
    /// `Err` if the peer disconnected.
    pub fn read_events(&mut self) -> io::Result<bool> {
        let mut chunk = [0u8; 8192];
        let mut updated = false;
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof")),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                        let line = String::from_utf8_lossy(&self.buf[..pos]).into_owned();
                        self.buf.drain(..=pos);
                        if let Some(snap) = parse_state_line(&line) {
                            self.latest = Some(snap);
                            updated = true;
                        }
                    }
                    if self.buf.len() > 256 * 1024 {
                        self.buf.clear();
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(updated)
    }

    pub fn perform(&mut self, action: &WmAction) -> bool {
        let Some(cmd) = format_command(action) else {
            return false;
        };
        self.stream.write_all(cmd.as_bytes()).is_ok()
    }

    pub fn open_apps(&mut self) -> bool {
        self.stream.write_all(b"{\"cmd\":\"apps\"}\n").is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gnome_bridge_state_and_formats_commands() {
        let line = r#"{"windows":[{"id":"42","class":"firefox","title":"Mozilla Firefox","minimized":false,"focus_seq":9,"w":1200,"h":800},{"id":"43","class":"kitty","title":"shell","minimized":true,"focus_seq":3}],"active":"42","empty_monitors":["DP-1"]}"#;
        let snap = parse_state_line(line).unwrap();
        assert!(snap.queried);
        assert_eq!(snap.active.as_deref(), Some("gnome:42"));
        assert_eq!(snap.windows.len(), 2);
        assert_eq!(snap.windows[0].address, "gnome:42");
        assert_eq!(snap.windows[0].size, (1200, 800));
        assert_eq!(snap.windows[1].workspace, "minimized");
        assert!(snap.empty_monitors.contains("DP-1"));

        assert_eq!(
            format_command(&WmAction::Focus("gnome:42".into())).as_deref(),
            Some("{\"cmd\":\"focus\",\"id\":\"42\"}\n")
        );
        assert_eq!(
            format_command(&WmAction::Close("gnome:42".into())).as_deref(),
            Some("{\"cmd\":\"close\",\"id\":\"42\"}\n")
        );
        assert!(format_command(&WmAction::Focus("x11:0x1".into())).is_none());
        assert!(format_command(&WmAction::Focus("gnome:42\"bad".into())).is_none());
    }
}
