import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

export default class GlassDockBridgeExtension extends Extension {
    enable() {
        this._clients = new Set();
        this._signals = [];
        this._winSignals = new Map();
        this._focusSeq = 0;
        this._focusOrder = new Map();

        const runtimeDir = GLib.get_user_runtime_dir() || '/tmp';
        this._sockPath = GLib.build_filenamev([runtimeDir, 'glassdock-gnome.sock']);
        try {
            const file = Gio.File.new_for_path(this._sockPath);
            if (file.query_exists(null))
                file.delete(null);
        } catch (_e) {
            // ignore
        }

        this._service = new Gio.SocketService();
        const addr = Gio.UnixSocketAddress.new(this._sockPath);
        this._service.add_address(addr, Gio.SocketType.STREAM, Gio.SocketProtocol.DEFAULT, null);
        this._service.connect('incoming', (_svc, conn) => {
            this._onClient(conn);
            return false;
        });
        this._service.start();

        this._connectSignals();
        this._broadcast();
    }

    disable() {
        for (const [obj, id] of this._signals) {
            try {
                obj.disconnect(id);
            } catch (_e) {
                // ignore
            }
        }
        this._signals = [];

        for (const [win, ids] of this._winSignals) {
            for (const id of ids) {
                try {
                    win.disconnect(id);
                } catch (_e) {
                    // ignore
                }
            }
        }
        this._winSignals.clear();

        for (const c of this._clients) {
            try {
                c.close(null);
            } catch (_e) {
                // ignore
            }
        }
        this._clients.clear();

        if (this._service) {
            try {
                this._service.stop();
                this._service.close();
            } catch (_e) {
                // ignore
            }
            this._service = null;
        }
        if (this._sockPath) {
            try {
                Gio.File.new_for_path(this._sockPath).delete(null);
            } catch (_e) {
                // ignore
            }
        }
    }

    _connectSignals() {
        const display = global.display;
        const wm = global.workspace_manager;

        this._signals.push([display, display.connect('window-created', (_d, win) => {
            this._watchWindow(win);
            this._broadcast();
        })]);
        this._signals.push([display, display.connect('notify::focus-window', () => {
            const fw = display.focus_window;
            if (fw) {
                this._focusSeq += 1;
                this._focusOrder.set(fw.get_id(), this._focusSeq);
            }
            this._broadcast();
        })]);
        this._signals.push([wm, wm.connect('active-workspace-changed', () => this._broadcast())]);

        for (const actor of global.get_window_actors()) {
            const w = actor.get_meta_window();
            if (w)
                this._watchWindow(w);
        }
    }

    _watchWindow(win) {
        if (this._winSignals.has(win))
            return;
        const ids = [
            win.connect('notify::title', () => this._broadcast()),
            win.connect('notify::wm-class', () => this._broadcast()),
            win.connect('notify::minimized', () => this._broadcast()),
            win.connect('unmanaged', () => {
                this._focusOrder.delete(win.get_id());
                this._winSignals.delete(win);
                this._broadcast();
            }),
        ];
        this._winSignals.set(win, ids);
    }

    _snapshot() {
        const display = global.display;
        const activeWin = display.focus_window;
        const activeWs = global.workspace_manager.get_active_workspace();
        const occupiedMonitors = new Set();
        const windows = [];

        for (const actor of global.get_window_actors()) {
            const w = actor.get_meta_window();
            if (!w || w.is_skip_taskbar())
                continue;
            const wt = w.get_window_type();
            if (wt !== Meta.WindowType.NORMAL && wt !== Meta.WindowType.DIALOG)
                continue;
            const wmClass = w.get_wm_class() || '';
            const appId = w.get_gtk_application_id() || wmClass;
            if (appId === 'glassdock' || appId === 'glassdock-settings')
                continue;

            const id = String(w.get_id());
            const rect = w.get_frame_rect();
            const minimized = w.minimized;
            const monIdx = w.get_monitor();
            if (!minimized && (w.is_on_all_workspaces() || w.get_workspace() === activeWs))
                occupiedMonitors.add(monIdx);

            windows.push({
                id,
                class: appId,
                title: w.get_title() || '',
                minimized,
                focus_seq: this._focusOrder.get(w.get_id()) || 0,
                pid: w.get_pid(),
                monitor: monIdx,
                w: rect.width,
                h: rect.height,
            });
        }

        const nMonitors = display.get_n_monitors();
        const emptyMonitors = [];
        const monitorManager = global.backend?.get_monitor_manager?.();
        for (let i = 0; i < nMonitors; i++) {
            if (!occupiedMonitors.has(i)) {
                const connector = monitorManager?.get_monitor_connector?.(i);
                if (connector)
                    emptyMonitors.push(connector);
            }
        }

        return {
            windows,
            active: activeWin && !activeWin.is_skip_taskbar() ? String(activeWin.get_id()) : null,
            empty_monitors: emptyMonitors,
        };
    }

    _broadcast() {
        if (this._clients.size === 0)
            return;
        const line = `${JSON.stringify(this._snapshot())}\n`;
        const bytes = new TextEncoder().encode(line);
        for (const c of [...this._clients]) {
            try {
                c.get_output_stream().write_all(bytes, null);
            } catch (_e) {
                this._clients.delete(c);
                try {
                    c.close(null);
                } catch (_e2) {
                    // ignore
                }
            }
        }
    }

    _onClient(conn) {
        this._clients.add(conn);
        const line = `${JSON.stringify(this._snapshot())}\n`;
        try {
            conn.get_output_stream().write_all(new TextEncoder().encode(line), null);
        } catch (_e) {
            this._clients.delete(conn);
            return;
        }
        const dis = new Gio.DataInputStream({base_stream: conn.get_input_stream()});
        this._readLoop(conn, dis);
    }

    _readLoop(conn, dis) {
        dis.read_line_async(GLib.PRIORITY_DEFAULT, null, (_obj, res) => {
            try {
                const [line] = dis.read_line_finish_utf8(res);
                if (line === null) {
                    this._clients.delete(conn);
                    try {
                        conn.close(null);
                    } catch (_e) {
                        // ignore
                    }
                    return;
                }
                this._handleCommand(line);
                this._readLoop(conn, dis);
            } catch (_e) {
                this._clients.delete(conn);
            }
        });
    }

    _handleCommand(line) {
        let msg;
        try {
            msg = JSON.parse(line);
        } catch (_e) {
            return;
        }
        if (msg.cmd === 'apps') {
            Main.overview.showApps();
            return;
        }
        const idNum = Number(msg.id);
        if (!Number.isFinite(idNum))
            return;

        for (const actor of global.get_window_actors()) {
            const w = actor.get_meta_window();
            if (!w || w.get_id() !== idNum)
                continue;
            const now = global.get_current_time();
            if (msg.cmd === 'focus') {
                if (w.minimized)
                    w.unminimize();
                const ws = w.get_workspace();
                if (ws)
                    ws.activate(now);
                w.activate(now);
            } else if (msg.cmd === 'minimize') {
                w.minimize();
            } else if (msg.cmd === 'close') {
                w.delete(now);
            }
            break;
        }
    }
}
