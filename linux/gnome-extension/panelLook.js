// The panel behind the graphs: Glassbar.ini's [taskbar] style / color / normal_when_maximized, done the
// GNOME way. On Windows Glassbar paints the taskbar itself; here the panel belongs to Dash to Panel (or
// to GNOME's top bar), so the style is passed on to them:
//
//   normal          leave the panel alone (and put back anything Glassbar changed)
//   clear           fully see-through
//   tint            see-through, tinted with `color` (#AARRGGBB: AA = how solid)
//   blur / acrylic  like tint, plus Blur my Shell's panel blur when that extension is on
//   opaque          solid `color`
//
// Dash to Panel: its own transparency settings (trans-*); normal_when_maximized = its "dynamic opacity",
// solid while a window is maximised. Top bar without Dash to Panel: a background colour on the panel.
// The settings Glassbar changes are saved first (~/.local/state/glassbar/panel-original.json) and put
// back when the style goes back to normal or Glassbar is switched off, even after a crash.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const DTP = {uuid: 'dash-to-panel@jderose9.github.com', schema: 'org.gnome.shell.extensions.dash-to-panel'};
const BMS = {uuid: 'blur-my-shell@aunetx', schema: 'org.gnome.shell.extensions.blur-my-shell.panel'};
const ACTIVE = 1; // ExtensionState.ACTIVE

const DTP_KEYS = ['trans-use-custom-opacity', 'trans-panel-opacity', 'trans-use-custom-bg', 'trans-bg-color',
    'trans-use-dynamic-opacity', 'trans-dynamic-behavior', 'trans-dynamic-anim-target'];
const BMS_KEYS = ['blur'];

/** Another extension's settings, if it is switched on (its schema usually ships inside its own folder). */
function extSettings(ext) {
    const e = Main.extensionManager.lookup(ext.uuid);
    if (!e || e.state !== ACTIVE) return null;
    let src = Gio.SettingsSchemaSource.get_default();
    let schema = src?.lookup(ext.schema, true) ?? null;
    if (!schema) {
        const dir = e.dir.get_child('schemas');
        if (!dir.query_exists(null)) return null;
        try {
            src = Gio.SettingsSchemaSource.new_from_directory(dir.get_path(), src, false);
            schema = src.lookup(ext.schema, false);
        } catch (err) { return null; }
    }
    return schema ? new Gio.Settings({settings_schema: schema}) : null;
}

const hex2 = v => v.toString(16).padStart(2, '0');

export class PanelLook {
    constructor(log, stateDir) {
        this._log = log;
        this._file = GLib.build_filenamev([stateDir, 'panel-original.json']);
        this._spec = null;
        this._topStyled = false;
        // Dash to Panel / Blur my Shell switched on or off later: apply again
        this._extId = Main.extensionManager.connect('extension-state-changed', (m, ext) => {
            if ((ext.uuid === DTP.uuid || ext.uuid === BMS.uuid) && this._spec) this.apply(this._spec, true);
        });
    }

    destroy() {
        if (this._extId) Main.extensionManager.disconnect(this._extId);
        this._extId = 0;
        this.restore();
        this._spec = null;
    }

    /** spec: {style, color (0xAARRGGBB), normalMax}. */
    apply(spec, force = false) {
        const key = JSON.stringify(spec);
        if (!force && key === JSON.stringify(this._spec)) return;
        this._spec = spec;
        const style = (spec.style || 'normal').toLowerCase();
        if (!['clear', 'tint', 'blur', 'acrylic', 'opaque'].includes(style)) { this.restore(); return; }

        const dtp = extSettings(DTP), bms = extSettings(BMS);
        this._saveOriginals(dtp, bms);
        const c = spec.color >>> 0;
        const rgb = `#${hex2((c >>> 16) & 0xFF)}${hex2((c >>> 8) & 0xFF)}${hex2(c & 0xFF)}`;
        let a = ((c >>> 24) & 0xFF) / 255;
        if (style === 'clear') a = 0;
        if (style === 'opaque') a = 1;
        const blur = style === 'blur' || style === 'acrylic';

        if (dtp) {
            this._set(dtp, 'trans-use-custom-opacity', 'b', true);
            this._set(dtp, 'trans-panel-opacity', 'd', a);
            this._set(dtp, 'trans-use-custom-bg', 'b', style !== 'clear');
            if (style !== 'clear') this._set(dtp, 'trans-bg-color', 's', rgb);
            this._set(dtp, 'trans-use-dynamic-opacity', 'b', !!spec.normalMax);
            if (spec.normalMax) {
                this._set(dtp, 'trans-dynamic-behavior', 's', 'MAXIMIZED_WINDOWS');
                this._set(dtp, 'trans-dynamic-anim-target', 'd', 1.0);
            }
            this._unstyleTop();
        } else {
            const [r, g, b] = [(c >>> 16) & 0xFF, (c >>> 8) & 0xFF, c & 0xFF];
            Main.panel.set_style(`background-color: rgba(${r}, ${g}, ${b}, ${a.toFixed(3)});`);
            this._topStyled = true;
        }
        if (bms) this._set(bms, 'blur', 'b', blur);
        this._log(`panel look: ${style} ${rgb} at ${Math.round(a * 100)}%${spec.normalMax ? ', solid when maximised' : ''} via ${dtp ? 'Dash to Panel' : 'the top bar'}${bms ? `, Blur my Shell panel blur ${blur ? 'on' : 'off'}` : ''}`);
    }

    /** Put back what Glassbar changed. */
    restore() {
        this._unstyleTop();
        let saved = null;
        try {
            const [ok, bytes] = GLib.file_get_contents(this._file);
            if (ok) saved = JSON.parse(new TextDecoder().decode(bytes));
        } catch (e) { return; } // nothing saved = nothing changed
        if (!saved) return;
        for (const [ext, keys] of [[DTP, saved.dtp], [BMS, saved.bms]]) {
            if (!keys) continue;
            const s = extSettings(ext);
            if (!s) continue; // switched off now: keep the file, restore when it's back
            for (const [k, v] of Object.entries(keys)) {
                try {
                    const val = GLib.Variant.parse(null, v, null, null);
                    if (!s.get_value(k).equal(val)) s.set_value(k, val);
                } catch (e) { this._log(`could not restore ${k}: ${e.message}`); }
            }
            delete saved[ext === DTP ? 'dtp' : 'bms'];
        }
        if (saved.dtp || saved.bms) {
            GLib.file_set_contents(this._file, JSON.stringify(saved));
        } else {
            GLib.unlink(this._file);
            this._log('panel look: put back as it was');
        }
    }

    _saveOriginals(dtp, bms) {
        let saved = {};
        try {
            const [ok, bytes] = GLib.file_get_contents(this._file);
            if (ok) saved = JSON.parse(new TextDecoder().decode(bytes));
        } catch (e) { /* first time */ }
        let changed = false;
        for (const [s, keys, name] of [[dtp, DTP_KEYS, 'dtp'], [bms, BMS_KEYS, 'bms']]) {
            if (!s || saved[name]) continue; // already saved: keep the real originals
            saved[name] = {};
            for (const k of keys) if (s.settings_schema.has_key(k)) saved[name][k] = s.get_value(k).print(true);
            changed = true;
        }
        if (changed) {
            GLib.mkdir_with_parents(GLib.path_get_dirname(this._file), 0o755);
            GLib.file_set_contents(this._file, JSON.stringify(saved));
        }
    }

    _set(s, key, type, value) {
        if (!s.settings_schema.has_key(key)) return;
        const v = new GLib.Variant(type, value);
        if (!s.get_value(key).equal(v)) s.set_value(key, v);
    }

    _unstyleTop() {
        if (!this._topStyled) return;
        Main.panel.set_style(null);
        this._topStyled = false;
    }
}
