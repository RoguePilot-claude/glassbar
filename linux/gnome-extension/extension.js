// Glassbar for GNOME Shell: draws the graphs in the panel (top bar or Dash to Panel).
// The measuring is done by the `glassbar` program (Rust, rust/src/linux in the repo), started here as
// `glassbar --feed`: it prints one JSON message per line ("setup" when the look or the hardware changes,
// "tick" every sample, "note" for a notification) and reads commands on stdin (reload, debug on|off,
// elog <text>, theme <name>, savetheme, quit). panelLook.js passes [taskbar] on to the panel itself.
// This file only keeps the ring buffers and draws them; it is a port of rust/src/render.rs to Cairo.
//
// Logs: everything here goes to the journal as "Glassbar: ..." and, while the debug log is on, also
// into ~/.local/state/glassbar/Glassbar.log next to the helper's own lines (marked [panel]).

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import PangoCairo from 'gi://PangoCairo';
import St from 'gi://St';
import Cairo from 'cairo';

import * as Config from 'resource:///org/gnome/shell/misc/config.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {PanelLook} from './panelLook.js';

const BATTERY_W = 20;
const SPACE = 3;
const MIN_SQUEEZE = 0.6; // narrowest the numbers get squeezed before the rest is cut off at the graph's edge

// ---- colours: 0xAARRGGBB numbers, as in Glassbar.ini

const alpha = c => (c >>> 24) & 0xFF;
const withAlpha = (c, a) => ((Math.min(a, 255) << 24) | (c & 0xFFFFFF)) >>> 0;
function lighten(c) {
    const ch = s => { const v = (c >>> s) & 0xFF; return v + Math.floor((255 - v) / 3); };
    return ((0xFF << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0)) >>> 0;
}
function setColor(cr, c) {
    cr.setSourceRGBA(((c >>> 16) & 0xFF) / 255, ((c >>> 8) & 0xFF) / 255, (c & 0xFF) / 255, alpha(c) / 255);
}
function cssColor(c) {
    return `rgba(${(c >>> 16) & 0xFF}, ${(c >>> 8) & 0xFF}, ${c & 0xFF}, ${(alpha(c) / 255).toFixed(3)})`;
}

/** Where each graph (and the battery) goes inside a w x h meter: same as render::layout. */
function layout(w, h, look, n, battery) {
    const ph = h - 2 * look.pad_y;
    const top = look.pad_y;
    let right = w - look.pad_x;
    let bat = null;
    if (battery) {
        bat = {x: right - BATTERY_W, y: top, w: BATTERY_W, h: ph};
        right -= BATTERY_W + look.gap;
    }
    const left = look.pad_x, gap = look.gap;
    const rects = [];
    if (n > 0) {
        const pw = (right - left - gap * (n - 1)) / n;
        if (pw >= 4 && ph >= 4) {
            for (let i = 0; i < n; i++) {
                const x0 = Math.round(left + i * (pw + gap));
                const x1 = Math.round(left + i * (pw + gap) + pw);
                rects.push({x: x0, y: top, w: x1 - x0, h: ph});
            }
        }
    }
    return [rects, bat];
}

// ---- the panel button: right-click = menu, double-click = System Monitor, hover = details

function doubleClickMs() {
    try {
        return Clutter.Settings.get_default().double_click_time || 400;
    } catch (e) {
        return 400;
    }
}

const GlassbarButton = GObject.registerClass(
class GlassbarButton extends PanelMenu.Button {
    _init(owner) {
        super._init(0.5, 'Glassbar', false);
        this._owner = owner;
        this.add_style_class_name('glassbar-button');
        this.area = new St.DrawingArea({reactive: true, track_hover: true, y_expand: true, x_expand: false});
        this.add_child(this.area);
    }

    vfunc_event(event) {
        const t = event.type();
        if (t === Clutter.EventType.BUTTON_PRESS) {
            const b = event.get_button();
            if (b === 3) {
                this._owner.hideTip();
                this.menu.toggle();
            } else if (b === 1) {
                // Clutter events no longer carry a click count (GNOME 48): time the presses ourselves
                const now = event.get_time();
                if (this._lastPress && now - this._lastPress <= doubleClickMs()) {
                    this._lastPress = 0;
                    this._owner.openSystemMonitor();
                } else {
                    this._lastPress = now;
                }
            }
            return Clutter.EVENT_STOP;
        }
        if (t === Clutter.EventType.TOUCH_BEGIN) {
            this.menu.toggle();
            return Clutter.EVENT_STOP;
        }
        return Clutter.EVENT_PROPAGATE;
    }
});

export default class GlassbarExtension extends Extension {
    enable() {
        this._stopping = false;
        this._look = null;
        this._meters = [];   // {id, label, icon, rate, n, head, series: [{c, fill, line, w, data: Float64Array}], text, warn}
        this._bat = null;
        this._tips = [];
        this._batTip = [];
        this._hover = null;   // index of the hovered graph, or 'bat'
        this._status = 'starting...';
        this._debug = false;
        this._cfgPath = null;
        this._logPath = null;
        this._backoff = 2;
        this._respawnId = 0;
        this._drawMs = 0;
        this._draws = 0;
        this._placement = null;
        this._fontKey = '';
        this._theme = '';
        this._themeMissing = false;
        this._themeFile = '';
        this._themesDir = '';
        this._panelLook = new PanelLook(m => this._log(m), GLib.build_filenamev([GLib.get_user_state_dir(), 'glassbar']));
        this._buildButton('right', 0);
        this._spawn();
        this._log(`enabled (GNOME Shell ${Config.PACKAGE_VERSION}, scale ${this._scale()})`);
    }

    disable() {
        this._stopping = true;
        if (this._respawnId) { GLib.source_remove(this._respawnId); this._respawnId = 0; }
        this._stopHelper();
        this._panelLook?.destroy();
        this._panelLook = null;
        this._destroyTip();
        this._button?.destroy();
        this._button = null;
        this._meters = [];
        this._look = null;
    }

    // ---- logging

    _log(msg) {
        console.log(`Glassbar: ${msg}`);
        if (this._debug) this._send(`elog ${msg.replace(/\n/g, ' ')}`);
    }

    _scale() { return St.ThemeContext.get_for_stage(global.stage).scale_factor; }

    // ---- the panel button

    _buildButton(box, index) {
        this._destroyTip();
        this._button?.destroy();
        this._button = new GlassbarButton(this);
        this._button.area.connect('repaint', a => this._repaint(a));
        this._button.area.connect('motion-event', (a, e) => this._onMotion(a, e));
        this._button.area.connect('leave-event', () => this.hideTip());
        this._button.connect('destroy', () => this._destroyTip());
        this._buildMenu();
        this._button.menu.connect('open-state-changed', (m, open) => {
            if (open) this.hideTip();
            this._log(`menu ${open ? 'opened' : 'closed'}`);
        });
        Main.panel.addToStatusArea(this.uuid, this._button, index < 0 ? 999 : index, box);
        this._placement = `${box}:${index}`;
        this._applyWidth();
    }

    _applyWidth() {
        const w = this._look ? this._look.width : 160;
        this._button.area.set_width(Math.round(w * this._scale()));
        this._button.area.queue_repaint();
    }

    _buildMenu() {
        const menu = this._button.menu;
        menu.addAction('Edit look', () => this._openFile(this._cfgPath));
        this._themeItem = new PopupMenu.PopupSubMenuMenuItem('Theme');
        menu.addMenuItem(this._themeItem);
        menu.addAction('Reload settings', () => this._send('reload'));
        this._debugItem = new PopupMenu.PopupSwitchMenuItem('Debug log', this._debug);
        this._debugItem.connect('toggled', (item, state) => {
            if (state === this._debug) return; // synced from the settings, not clicked
            this._send(`debug ${state ? 'on' : 'off'}`);
            this._debug = state;
            if (state) this._log('debug log switched on from the menu');
        });
        menu.addMenuItem(this._debugItem);
        menu.addAction('Open debug log', () => this._openFile(this._logPath));
        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        menu.addAction('System Monitor', () => this.openSystemMonitor());
        menu.addAction('Restart measuring', () => {
            this._log('restart asked from the menu');
            this._backoff = 0;
            if (this._proc) {
                this._stopHelper();
            } else {
                // not running (crashed or not found): a backed-off retry can be a minute away, start now
                if (this._respawnId) { GLib.source_remove(this._respawnId); this._respawnId = 0; }
                this._spawn();
            }
        });
        this._infoItem = new PopupMenu.PopupMenuItem('Glassbar', {reactive: false});
        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        menu.addMenuItem(this._infoItem);
        menu.connect('open-state-changed', (m, open) => {
            if (open) this._fillThemes();
            if (open) this._infoItem.label.text = `Glassbar ${this.metadata['version-name'] ?? ''}: ${this._proc ? `measuring (pid ${this._proc.get_identifier()})` : this._status}`;
        });
    }

    /** The Theme submenu: every .ini in the themes folder, plus save / edit / folder. Read on each open. */
    _fillThemes() {
        const item = this._themeItem, sub = item.menu;
        sub.removeAll();
        item.label.text = this._theme ? `Theme: ${this._theme}${this._themeMissing ? ' (file missing)' : ''}` : 'Theme: none';
        const names = [];
        if (this._themesDir) {
            try {
                const en = Gio.File.new_for_path(this._themesDir).enumerate_children('standard::name', Gio.FileQueryInfoFlags.NONE, null);
                let info;
                while ((info = en.next_file(null))) {
                    const n = info.get_name();
                    if (/\.ini$/i.test(n)) names.push(n.slice(0, -4));
                }
                en.close(null);
            } catch (e) { this._log(`themes folder: ${e.message}`); }
        }
        names.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
        const check = PopupMenu.Ornament.CHECK ?? PopupMenu.Ornament.DOT;
        for (const n of [...names, null]) {
            const it = sub.addAction(n ?? 'None (colours from Glassbar.ini)', () => this._send(`theme ${n ?? 'none'}`));
            if ((n ?? '') === this._theme) it.setOrnament(check);
        }
        sub.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        sub.addAction('Save current look as a theme', () => this._send('savetheme'));
        sub.addAction('Edit this theme', () => this._openFile(this._theme && !this._themeMissing ? this._themeFile : this._cfgPath));
        sub.addAction('Open themes folder', () => this._openFile(this._themesDir));
    }

    _openFile(path) {
        if (!path) { Main.notify('Glassbar', 'The glassbar program is not running yet.'); return; }
        if (!GLib.file_test(path, GLib.FileTest.EXISTS)) { Main.notify('Glassbar', `${path} does not exist yet.`); return; }
        try {
            Gio.AppInfo.launch_default_for_uri(GLib.filename_to_uri(path, null), global.create_app_launch_context(0, -1));
        } catch (e) {
            this._log(`could not open ${path}: ${e.message}`);
        }
    }

    openSystemMonitor() {
        for (const id of ['org.gnome.SystemMonitor.desktop', 'gnome-system-monitor.desktop', 'io.missioncenter.MissionCenter.desktop']) {
            const app = Gio.DesktopAppInfo.new(id);
            if (app) {
                try { app.launch([], global.create_app_launch_context(0, -1)); return; } catch (e) { this._log(`launch ${id}: ${e.message}`); }
            }
        }
        Main.notify('Glassbar', 'No system monitor app found.');
    }

    // ---- the measuring program

    _findBinary() {
        const candidates = [
            GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'glassbar']),
            GLib.build_filenamev([this.path, 'glassbar']),
        ];
        for (const c of candidates) if (GLib.file_test(c, GLib.FileTest.IS_EXECUTABLE)) return c;
        return GLib.find_program_in_path('glassbar');
    }

    _spawn() {
        this._respawnId = 0;
        if (this._stopping) return;
        const bin = this._findBinary();
        if (!bin) {
            this._status = 'glassbar program not found (~/.local/bin/glassbar)';
            this._log(this._status);
            this._button?.area.queue_repaint();
            this._scheduleRespawn();
            return;
        }
        let proc;
        try {
            // stderr is inherited: panics end up in the journal next to these lines
            proc = Gio.Subprocess.new([bin, '--feed'], Gio.SubprocessFlags.STDIN_PIPE | Gio.SubprocessFlags.STDOUT_PIPE);
        } catch (e) {
            this._status = `could not start ${bin}: ${e.message}`;
            this._log(this._status);
            this._scheduleRespawn();
            return;
        }
        const pid = proc.get_identifier();
        this._proc = proc;
        this._startedAt = GLib.get_monotonic_time();
        this._stdin = proc.get_stdin_pipe();
        this._cancel = new Gio.Cancellable();
        const stdout = new Gio.DataInputStream({base_stream: proc.get_stdout_pipe(), close_base_stream: true});
        this._log(`started ${bin} (pid ${pid})`);
        this._readLine(proc, stdout, this._cancel);
        proc.wait_async(null, (p, res) => {
            try { p.wait_finish(res); } catch (e) { /* cancelled */ }
            const how = p.get_if_signaled() ? `killed by signal ${p.get_term_sig()}` : `exited with code ${p.get_exit_status()}`;
            if (this._proc === p) {
                this._proc = null;
                this._stdin = null;
                this._cancel?.cancel();
            } else {
                // stopped on purpose (_stopHelper already planned the restart) or already replaced
                this._log(`old helper pid ${pid} ${how}`);
                return;
            }
            if (this._stopping) return;
            this._status = `measuring stopped (${how}), restarting...`;
            this._log(`helper pid ${pid} ${how}`);
            this._button?.area.queue_repaint();
            // ran a good while: come back quickly; crashing on start: back off up to a minute
            const ranFor = (GLib.get_monotonic_time() - this._startedAt) / 1e6;
            if (ranFor > 30) this._backoff = 2;
            this._scheduleRespawn();
        });
    }

    _scheduleRespawn() {
        if (this._stopping || this._respawnId) return;
        const delay = Math.max(this._backoff, 1);
        this._backoff = Math.min(Math.max(this._backoff * 2, 2), 60);
        this._respawnId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, delay, () => { this._spawn(); return GLib.SOURCE_REMOVE; });
    }

    _readLine(proc, stream, cancel) {
        stream.read_line_async(GLib.PRIORITY_DEFAULT, cancel, (s, res) => {
            let line;
            try {
                [line] = s.read_line_finish_utf8(res);
            } catch (e) {
                if (!cancel.is_cancelled()) this._log(`reading from helper: ${e.message}`);
                return;
            }
            if (line === null) return; // end of output: wait_async reports how it ended
            if (this._proc !== proc) return;
            try {
                this._onMessage(JSON.parse(line));
            } catch (e) {
                this._log(`bad message (${e.message}): ${line.slice(0, 200)}`);
            }
            this._readLine(proc, s, cancel);
        });
    }

    _send(cmd) {
        if (!this._stdin) return;
        try {
            this._stdin.write_all(new TextEncoder().encode(`${cmd}\n`), null);
        } catch (e) {
            console.log(`Glassbar: could not send "${cmd}": ${e.message}`);
        }
    }

    _stopHelper() {
        const p = this._proc;
        if (!p) return;
        this._send('quit');
        try { this._stdin?.close(null); } catch (e) { /* already gone */ }
        this._cancel?.cancel();
        this._stdin = null;
        try { p.send_signal(15); } catch (e) { /* already gone */ }
        this._proc = null;
        if (!this._stopping) this._scheduleRespawn();
    }

    // ---- messages

    _onMessage(msg) {
        if (msg.k === 'setup') this._onSetup(msg);
        else if (msg.k === 'tick') this._onTick(msg);
        else if (msg.k === 'note') Main.notify('Glassbar', msg.text);
    }

    _onSetup(msg) {
        this._look = msg.look;
        this._cfgPath = msg.cfg;
        this._logPath = msg.log;
        this._theme = msg.theme ?? '';
        this._themeMissing = !!msg.theme_missing;
        this._themeFile = msg.theme_file ?? '';
        this._themesDir = msg.themes_dir ?? '';
        this._panelLook?.apply({style: this._look.tb_style, color: this._look.tb_color >>> 0, normalMax: this._look.tb_normal_max});
        if (this._debug !== msg.debug) {
            this._debug = msg.debug;
            this._debugItem?.setToggleState(msg.debug);
        }
        this._meters = msg.meters.map(m => {
            const series = m.series.map(s => {
                const data = new Float64Array(m.n);
                data.set(s.data.slice(-(m.n - 1)));
                return {c: s.c >>> 0, fill: s.fill, line: s.line, w: s.w, data};
            });
            return {id: m.id, label: m.label, icon: m.icon, rate: m.rate, n: m.n, head: m.n - 1, series, text: [], warn: null};
        });
        this._fontKey = '';
        const placement = `${this._look.panel_box}:${this._look.panel_index}`;
        if (placement !== this._placement) {
            this._log(`moving to panel ${placement}`);
            this._buildButton(this._look.panel_box, this._look.panel_index);
        } else {
            this._applyWidth();
        }
        this._log(`setup: v${msg.version}, ${this._meters.map(m => `${m.id}(${m.series.length})`).join(' ')}, width ${this._look.width}`);
    }

    _onTick(msg) {
        if (!this._look || msg.v.length !== this._meters.length) return;
        this._meters.forEach((m, i) => {
            const v = msg.v[i];
            if (v.length !== m.series.length) return;
            m.series.forEach((s, k) => { s.data[m.head] = v[k]; });
            m.head = (m.head + 1) % m.n;
            m.text = msg.text[i];
            m.warn = msg.warn[i];
        });
        this._bat = msg.bat;
        this._tips = msg.tips ?? [];
        this._batTip = msg.bat_tip ?? [];
        this._status = '';
        this._button?.area.queue_repaint();
        if (this._hover !== null) this._showTip();
        if (this._debug && ++this._draws % 60 === 0) {
            this._log(`last minute: ${(this._drawMs / 60).toFixed(2)} ms per draw`);
            this._drawMs = 0;
        }
    }

    // ---- drawing (port of render.rs)

    _font(cr) {
        const l = this._look;
        const key = `${l.font}|${l.font_size}|${l.bold}`;
        if (key !== this._fontKey) {
            const family = l.font === 'Segoe UI' ? 'Sans' : l.font; // a Windows ini copied over
            this._desc = Pango.FontDescription.from_string(`${family} ${l.bold ? 'Bold ' : ''}${l.font_size}`);
            this._fontKey = key;
        }
        const pl = PangoCairo.create_layout(cr);
        pl.set_font_description(this._desc);
        return pl;
    }

    _repaint(area) {
        const t0 = GLib.get_monotonic_time();
        const cr = area.get_context();
        try {
            const sf = this._scale();
            const [pw, ph] = area.get_surface_size();
            cr.scale(sf, sf);
            const w = pw / sf, h = ph / sf;
            const pl = this._look ? this._font(cr) : PangoCairo.create_layout(cr);
            if (!this._look || this._status) {
                pl.set_text(`Glassbar: ${this._status || 'starting...'}`, -1);
                const [, ext] = pl.get_pixel_extents();
                cr.setSourceRGBA(1, 1, 1, 0.8);
                cr.moveTo(2, (h - ext.height) / 2);
                PangoCairo.show_layout(cr, pl);
                return;
            }
            this._pl = pl;
            this._render(cr, w, h);
        } catch (e) {
            console.log(`Glassbar: draw failed: ${e.message}\n${e.stack}`);
        } finally {
            cr.$dispose();
            this._pl = null;
            this._drawMs += (GLib.get_monotonic_time() - t0) / 1000;
        }
    }

    _render(cr, w, h) {
        const l = this._look;
        if (alpha(l.background) > 0) { setColor(cr, l.background); cr.rectangle(0, 0, w, h); cr.fill(); }
        cr.setAntialias(l.antialias ? Cairo.Antialias.DEFAULT : Cairo.Antialias.NONE);
        const [rects, bat] = layout(w, h, l, this._meters.length, !!this._bat);
        this._meters.forEach((m, i) => { if (rects[i]) this._drawMeter(cr, rects[i], m); });
        if (this._bat && bat) this._drawBattery(cr, bat, this._bat);
    }

    _op(c) { return withAlpha(c, Math.floor(alpha(c) * this._look.opacity)); }

    _drawMeter(cr, r, m) {
        const l = this._look;
        if (alpha(l.graph_bg) > 0) { setColor(cr, this._op(l.graph_bg)); cr.rectangle(r.x, r.y, r.w, r.h); cr.fill(); }
        if (l.grid_lines > 0 && alpha(l.grid) > 0) {
            setColor(cr, this._op(l.grid));
            cr.setLineWidth(1);
            for (let j = 1; j <= l.grid_lines; j++) {
                const y = Math.floor(r.y + r.h * j / (l.grid_lines + 1)) + 0.5;
                cr.moveTo(r.x, y);
                cr.lineTo(r.x + r.w, y);
            }
            cr.stroke();
        }
        let scale = 100;
        if (m.rate) {
            scale = l.net_min_scale; // autoscale to the highest value in the visible history
            for (const s of m.series) for (const v of s.data) if (v > scale) scale = v;
        }
        cr.save();
        cr.rectangle(r.x, r.y, r.w, r.h);
        cr.clip();
        for (const s of m.series) this._drawSeries(cr, r, s, m, scale);
        cr.restore();

        const border = m.warn ? l.warn_color : this._op(l.border);
        if (alpha(border) > 0) {
            setColor(cr, border);
            cr.setLineWidth(1);
            cr.rectangle(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1);
            cr.stroke();
        }
        this._drawText(cr, r, m);
    }

    _drawSeries(cr, r, s, m, scale) {
        const l = this._look;
        // at most one point per pixel, keeping each pixel's highest value so spikes survive
        const total = m.n;
        const n = Math.min(total, Math.max(Math.floor(r.w), 2));
        const dx = (r.w - 1) / (n - 1);
        const bottom = r.y + r.h - 1;
        const span = r.h - 2;
        const log = m.rate && l.net_log;
        const logMax = Math.log10(1 + scale / 1024);
        const xs = new Float64Array(n), ys = new Float64Array(n);
        let peak = -Infinity, peakAt = 0;
        for (let i = 0; i < n; i++) {
            const a = Math.floor(i * total / n);
            const b = Math.max(Math.floor((i + 1) * total / n), a + 1);
            let v = -Infinity;
            for (let k = a; k < b; k++) v = Math.max(v, s.data[(m.head + k) % total]);
            if (v >= peak) { peak = v; peakAt = i; }
            let f = log ? Math.log10(1 + Math.max(v, 0) / 1024) / logMax : v / scale;
            f = Number.isFinite(f) ? Math.min(Math.max(f, 0), 1) : 0;
            xs[i] = r.x + i * dx + 0.5;
            ys[i] = bottom - f * span + 0.5;
        }
        const c = this._op(s.c);
        const fillC = withAlpha(c, Math.floor(l.fill_alpha * alpha(c) / 255));
        if (l.style === 'bars') {
            if (!s.fill && !s.line) return;
            setColor(cr, s.line ? c : fillC);
            cr.save();
            cr.setAntialias(Cairo.Antialias.NONE);
            for (let i = 0; i < n; i++) {
                if (ys[i] < bottom) cr.rectangle(xs[i] - 0.5, ys[i] - 0.5, Math.max(dx - 0.5, 1), bottom - ys[i] + 1);
            }
            cr.fill();
            cr.restore();
            return;
        }
        if (s.fill && l.style === 'filled' && l.fill_alpha > 0) {
            cr.moveTo(xs[0], ys[0]);
            for (let i = 1; i < n; i++) cr.lineTo(xs[i], ys[i]);
            cr.lineTo(xs[n - 1], bottom + 1);
            cr.lineTo(xs[0], bottom + 1);
            cr.closePath();
            setColor(cr, fillC);
            cr.fill();
        }
        if (s.line) {
            cr.moveTo(xs[0], ys[0]);
            for (let i = 1; i < n; i++) cr.lineTo(xs[i], ys[i]);
            setColor(cr, c);
            cr.setLineWidth(s.w);
            cr.setLineJoin(Cairo.LineJoin.ROUND);
            cr.stroke();
        }
        // peak marker: main series only (not the per-core lines), and only if something happened
        const minimum = m.rate ? l.net_min_scale * 0.05 : 1;
        if (l.peak_markers && s.fill && peak >= minimum) {
            setColor(cr, lighten(s.c));
            cr.arc(xs[peakAt], Math.max(ys[peakAt], r.y + 1.75), 1.75, 0, 2 * Math.PI);
            cr.fill();
        }
    }

    _measure(text) {
        this._pl.set_text(text, -1);
        const [, ext] = this._pl.get_pixel_extents();
        return [ext.width, ext.height];
    }

    _label(cr, text, x, y, color) {
        const l = this._look;
        this._pl.set_text(text, -1);
        if (alpha(l.shadow) > 0) {
            setColor(cr, l.shadow);
            cr.moveTo(x + 1, y + 1);
            PangoCairo.show_layout(cr, this._pl);
        }
        setColor(cr, color);
        cr.moveTo(x, y);
        PangoCairo.show_layout(cr, this._pl);
    }

    _drawText(cr, r, m) {
        const l = this._look;
        const th = this._measure('Ag')[1];
        const widths = m.text.map(([t]) => this._measure(t)[0]);
        const total = widths.reduce((a, b) => a + b, 0) + SPACE * Math.max(widths.length - 1, 0);
        const y = l.text_pos === 'bottom' ? r.y + r.h - th - 1 : l.text_pos === 'center' ? r.y + (r.h - th) / 2 : r.y + 1;
        // wider than the graph (three GPUs, long drive names): squeeze the numbers sideways, and
        // never draw past the graph's edges into the next one
        const avail = r.w - 6;
        const k = total > avail ? Math.max(avail / total, MIN_SQUEEZE) : 1;
        const used = total * k;
        cr.save();
        cr.rectangle(r.x, r.y - th, r.w, r.h + 2 * th);
        cr.clip();
        cr.translate(r.x + r.w - 3 - used, 0);
        cr.scale(k, 1);
        let x = 0;
        m.text.forEach(([t, c], i) => {
            this._label(cr, t, x, y, l.colored_values && alpha(c) > 0 ? lighten(c) : l.text_color);
            x += widths[i] + SPACE;
        });
        cr.restore();
        if (m.warn) {
            this._label(cr, m.warn, r.x + 3, y, l.warn_color); // always shown
        } else if (l.show_labels && m.icon) {
            const iw = Math.max(Math.round(th), 8); // drive symbol, as wide as the text is tall
            if (r.x + 3 + iw + SPACE <= r.x + r.w - 3 - used) this._drawDrive(cr, r.x + 3, y, iw, th);
        } else if (l.show_labels && m.label) {
            const lw = this._measure(m.label)[0];
            if (r.x + 3 + lw + SPACE <= r.x + r.w - 3 - used) this._label(cr, m.label, r.x + 3, y, l.text_color);
        }
    }

    _drawDrive(cr, x, y, w, th) {
        const l = this._look;
        const h = Math.max(Math.round(th * 0.6), 5);
        const top = Math.round(y + (th - h) / 2) + 0.5;
        x = Math.round(x) + 0.5;
        cr.setLineWidth(1);
        if (alpha(l.shadow) > 0) {
            setColor(cr, l.shadow);
            cr.rectangle(x + 1, top + 1, w - 1, h);
            cr.stroke();
        }
        setColor(cr, l.text_color);
        cr.rectangle(x, top, w - 1, h);
        const mid = top + h / 2;
        cr.moveTo(x + 2, mid);
        cr.lineTo(x + w * 0.5, mid);
        cr.stroke();
        cr.arc(x + w - 3.25, mid, 1.25, 0, 2 * Math.PI);
        cr.fill();
    }

    _drawBattery(cr, r, b) {
        const l = this._look;
        if (alpha(l.graph_bg) > 0) { setColor(cr, this._op(l.graph_bg)); cr.rectangle(r.x, r.y, r.w, r.h); cr.fill(); }
        const low = b.p <= l.battery_low;
        const fill = b.ch ? l.battery_charging : low ? l.battery_low_color : l.text_color;
        const bw = r.w - 7, bh = 7;
        const x = r.x + 3, y = r.y + 3;
        setColor(cr, withAlpha(l.text_color, 200));
        cr.setLineWidth(1);
        cr.rectangle(x + 0.5, y + 0.5, bw, bh);
        cr.stroke();
        cr.rectangle(x + bw + 1, y + 2, 1.5, bh - 3); // nub
        cr.fill();
        const level = Math.max((bw - 2) * Math.min(Math.max(b.p, 0), 100) / 100, 1);
        setColor(cr, fill);
        cr.rectangle(x + 1.5, y + 1.5, level - 0.5, bh - 2.5);
        cr.fill();
        const text = `${Math.round(b.p)}`;
        const [tw, th] = this._measure(text);
        this._label(cr, text, r.x + (r.w - tw) / 2, Math.max(r.y + r.h - th, y + bh + 1), low && !b.ch ? fill : l.text_color);
    }

    // ---- hover tooltip

    _onMotion(area, event) {
        if (!this._look?.tooltip || this._button.menu.isOpen) return Clutter.EVENT_PROPAGATE;
        const [sx, sy] = event.get_coords();
        const [ok, lx] = area.transform_stage_point(sx, sy);
        if (!ok) return Clutter.EVENT_PROPAGATE;
        const slot = this._slotAt(lx / this._scale());
        if (slot !== this._hover) {
            this._hover = slot;
            this._showTip();
        }
        return Clutter.EVENT_PROPAGATE;
    }

    _slotRects() {
        const area = this._button.area;
        const sf = this._scale();
        return layout(area.width / sf, area.height / sf, this._look, this._meters.length, !!this._bat);
    }

    _slotAt(x) {
        const [rects, bat] = this._slotRects();
        const half = this._look.gap / 2 + 0.5;
        if (bat && x >= bat.x - half) return 'bat';
        const i = rects.findIndex(r => x >= r.x - half && x < r.x + r.w + half);
        return i < 0 ? null : i;
    }

    _showTip() {
        const lines = this._hover === 'bat' ? this._batTip : this._tips[this._hover];
        if (this._hover === null || !lines?.length) { this._hideTipActor(); return; }
        const l = this._look;
        if (!this._tip) {
            this._tip = new St.BoxLayout({style_class: 'glassbar-tip', reactive: false, vertical: true});
            Main.uiGroup.add_child(this._tip);
        }
        const kids = this._tip.get_children();
        lines.forEach(([text, c], i) => {
            let lab = kids[i];
            if (!lab) { lab = new St.Label({style_class: 'glassbar-tip-line'}); this._tip.add_child(lab); }
            lab.text = text;
            const color = alpha(c) > 0 ? lighten(c) : l.text_color;
            const family = l.font === 'Segoe UI' ? 'Sans' : l.font;
            lab.set_style(`color: ${cssColor(color)}; font-family: "${family}"; font-size: ${l.font_size + 1.5}pt;`);
            lab.show();
        });
        for (let i = lines.length; i < kids.length; i++) kids[i].hide();

        const area = this._button.area;
        const [ax, ay] = area.get_transformed_position();
        const sf = this._scale();
        const [rects, bat] = this._slotRects();
        const r = this._hover === 'bat' ? bat : rects[this._hover];
        if (!r) { this._hideTipActor(); return; }
        const mon = Main.layoutManager.findMonitorForActor(area) ?? Main.layoutManager.primaryMonitor;
        const [, tw] = this._tip.get_preferred_width(-1);
        const [, th] = this._tip.get_preferred_height(tw);
        const above = ay > mon.y + mon.height / 2; // panel at the bottom
        const anchor = ax + (r.x + r.w / 2) * sf;
        const x = Math.min(Math.max(anchor - tw / 2, mon.x), mon.x + mon.width - tw);
        const y = above ? ay - th - 6 * sf : ay + area.height + 6 * sf;
        this._tip.set_position(Math.round(x), Math.round(y));
        this._tip.show();
        Main.uiGroup.set_child_above_sibling(this._tip, null);
    }

    _hideTipActor() { this._tip?.hide(); }

    hideTip() {
        this._hover = null;
        this._hideTipActor();
    }

    _destroyTip() {
        this._tip?.destroy();
        this._tip = null;
        this._hover = null;
    }
}
