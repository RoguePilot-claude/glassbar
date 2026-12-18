//! Themes: the colours and look of the graphs, kept in their own small files so they can be copied,
//! shared and switched without touching the rest of Glassbar.ini.
//!
//!   Glassbar.ini            [theme] name = aurora-australis
//!   themes/aurora-australis.ini   (the `themes` folder sits next to Glassbar.ini)
//!
//! A theme file uses the usual sections ([look], [text], [cpu] ...), but only the keys in `KEYS` count:
//! anything else in it is ignored, so a theme can't resize or move the graphs. A theme wins over the
//! same keys in Glassbar.ini; keys it leaves out come from Glassbar.ini, then from the defaults.
//! Shared by every platform: each one calls `prepare` once at start-up and `active` + `effective`
//! whenever it (re)loads its settings.
#![cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))] // Linux and Windows are wired up so far

use crate::config::Ini;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a theme holds ("section.key"). Everything else stays in Glassbar.ini.
/// `text.font` is left out on purpose: font names differ between Windows, macOS and Linux.
pub const KEYS: &[&str] = &[
    "taskbar.style", "taskbar.color",
    "look.background", "look.graph_opacity", "look.graph_background", "look.border", "look.grid", "look.grid_lines",
    "look.peak_markers", "look.style", "look.fill_alpha", "look.line_width", "look.antialias",
    "text.font_size", "text.bold", "text.color", "text.shadow", "text.position", "text.colored_values",
    "cpu.color", "cpu.core_color_from", "cpu.core_color_to", "cpu.core_line_width",
    "gpu.colors", "disk.colors", "disk.color", "net.color", "net.color_up", "ram.color",
    "temps.color", "battery.charging_color", "battery.low_color",
];

/// The theme Glassbar starts with: its original colours.
pub const CLASSIC: &str = "classic";

/// Themes that come with Glassbar, written to the themes folder when missing (never over a file that's there).
pub const BUNDLED: &[(&str, &str)] = &[
    ("aurora-australis", include_str!("../../themes/aurora-australis.ini")),
    ("neon-dusk", include_str!("../../themes/neon-dusk.ini")),
];

pub fn is_key(section: &str, key: &str) -> bool {
    KEYS.iter().any(|k| k.split_once('.') == Some((section, key)))
}

/// One line of an ini file, read the same way `Ini::parse` reads it.
enum Line<'a> {
    Section(String),
    Key(String, &'a str), // lower-case key, whole line
    Other(&'a str),       // comment, blank, or something Ini::parse ignores
}

fn lines(text: &str) -> Vec<Line<'_>> {
    text.lines().map(|raw| {
        let line = match raw.find(';') { Some(i) => &raw[..i], None => raw }.trim();
        if line.starts_with('[') && line.ends_with(']') {
            Line::Section(line[1..line.len() - 1].trim().to_ascii_lowercase())
        } else if let Some(eq) = line.find('=').filter(|&eq| eq > 0) {
            Line::Key(line[..eq].trim().to_ascii_lowercase(), raw)
        } else {
            Line::Other(raw)
        }
    }).collect()
}

/// Only the theme keys of an ini text, each under its section header. Used on theme files, so whatever
/// else is in one never reaches the settings.
pub fn keep_only(text: &str) -> String {
    let mut out = String::new();
    let (mut sec, mut written) = (String::new(), None::<String>);
    for l in lines(text) {
        match l {
            Line::Section(s) => sec = s,
            Line::Key(k, raw) if is_key(&sec, &k) => {
                if written.as_deref() != Some(sec.as_str()) { out.push_str(&format!("[{sec}]\n")); written = Some(sec.clone()); }
                out.push_str(raw.trim());
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

/// The ini text without its theme keys, comments and everything else kept. A section that only had theme
/// keys goes altogether (header and comments), so nothing is left dangling.
pub fn strip(text: &str) -> String {
    // blocks: the part before the first header, then one per section
    let mut blocks: Vec<(Option<String>, Vec<String>, bool, bool)> = vec![(None, Vec::new(), false, false)]; // (section, lines, kept a key, dropped a key)
    for l in lines(text) {
        match l {
            Line::Section(s) => blocks.push((Some(s), Vec::new(), false, false)),
            Line::Key(k, raw) => {
                let b = blocks.last_mut().unwrap();
                let sec = b.0.clone().unwrap_or_default();
                if is_key(&sec, &k) { b.3 = true; } else { b.1.push(raw.to_string()); b.2 = true; }
            }
            Line::Other(raw) => blocks.last_mut().unwrap().1.push(raw.to_string()),
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (sec, body, kept, dropped) in blocks {
        if sec.is_some() && dropped && !kept { continue; }
        if let Some(s) = &sec {
            // keep the header exactly as the file wrote it
            let header = text.lines().find(|r| r.trim().trim_start_matches('[').trim_end_matches(']').trim().eq_ignore_ascii_case(s) && r.trim().starts_with('['));
            out.push(header.map(str::to_string).unwrap_or_else(|| format!("[{s}]")));
        }
        out.extend(body);
    }
    // no runs of blank lines where keys or sections went
    let mut tidy: Vec<String> = Vec::new();
    for l in out {
        if l.trim().is_empty() && tidy.last().is_some_and(|p| p.trim().is_empty()) { continue; }
        tidy.push(l);
    }
    while tidy.last().is_some_and(|l| l.trim().is_empty()) { tidy.pop(); }
    tidy.join("\n") + "\n"
}

/// A theme file holding the theme keys' current values (defaults, Glassbar.ini and theme already merged).
pub fn render(ini: &Ini, title: &str) -> String {
    let mut out = format!("; Glassbar theme: {title}\n{HOW_TO}\n");
    let mut sec = "";
    for k in KEYS {
        if *k == "disk.color" { continue; } // older single-colour key: disk.colors says it all
        let Some(v) = ini.get(k) else { continue };
        let (s, key) = k.split_once('.').unwrap();
        if s != sec { out.push_str(&format!("\n[{s}]\n")); sec = s; }
        out.push_str(&format!("{key} = {v}\n"));
    }
    out
}

const HOW_TO: &str = "; Put this file in Glassbar's themes folder (right-click the graphs > Theme > Open themes folder)
; and pick it from Theme in the same menu. Only colours and look live here; sizes and graphs stay in Glassbar.ini.";

/// What `[theme] name` says, made safe to use as a file name. None = no theme (colours from Glassbar.ini).
pub fn name_of(settings: &Ini) -> Option<String> {
    let n = settings.get("theme.name")?.trim();
    let n = if n.to_ascii_lowercase().ends_with(".ini") { &n[..n.len() - 4] } else { n };
    // Only what can't be in a file name (or would leave the themes folder) goes: the menu lists
    // every .ini in the folder, so "Neon (v2)" or "Rogue's" must still find its file.
    let n: String = n.chars().filter(|&c| !c.is_control() && !"/\\<>:\"|?*;".contains(c)).collect();
    let n = n.trim_matches(['.', ' ']).to_string();
    if n.is_empty() || n.eq_ignore_ascii_case("none") { None } else { Some(n) }
}

pub fn dir(cfg_path: &Path) -> PathBuf { cfg_path.with_file_name("themes") }
pub fn file(cfg_path: &Path, name: &str) -> PathBuf {
    let d = dir(cfg_path);
    let p = d.join(format!("{name}.ini"));
    if p.exists() { return p; }
    // "Dark.INI" is listed (the .ini check ignores case) but isn't "Dark.ini" on Linux
    std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path())
        .find(|q| q.file_stem().is_some_and(|s| s == name) && q.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")))
        .unwrap_or(p)
}

/// Theme names in the themes folder, sorted.
pub fn list(cfg_path: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir(cfg_path)).into_iter().flatten().flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) { p.file_stem().map(|s| s.to_string_lossy().into_owned()) } else { None }
        })
        .collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

/// The theme the settings ask for.
pub struct Active {
    pub name: Option<String>,
    pub path: Option<PathBuf>,
    pub mtime: Option<SystemTime>,
    pub text: String,   // its theme keys only
    pub missing: bool,  // named, but the file isn't there (or can't be read)
}

pub fn active(cfg_path: &Path, settings: &Ini) -> Active {
    let Some(name) = name_of(settings) else { return Active { name: None, path: None, mtime: None, text: String::new(), missing: false } };
    let path = file(cfg_path, &name);
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    match std::fs::read_to_string(&path) {
        Ok(t) => Active { name: Some(name), path: Some(path), mtime, text: keep_only(&t), missing: false },
        Err(_) => Active { name: Some(name), path: Some(path), mtime, text: String::new(), missing: true },
    }
}

/// Defaults, then Glassbar.ini, then the theme: later keys win.
pub fn effective(defaults: &str, settings: &str, theme: &Active) -> String {
    format!("{defaults}\n{settings}\n{}", theme.text)
}

/// Save the current look as a new theme file (my-theme-1, my-theme-2 ...). Returns its name.
pub fn save_new(cfg_path: &Path, current: &Ini) -> std::io::Result<String> {
    std::fs::create_dir_all(dir(cfg_path))?;
    let name = free_name(cfg_path, "my-theme");
    std::fs::write(file(cfg_path, &name), render(current, &format!("{name} (saved from the menu; rename the file to rename the theme)")))?;
    Ok(name)
}

fn free_name(cfg_path: &Path, base: &str) -> String {
    (1..).map(|i| format!("{base}-{i}")).find(|n| !file(cfg_path, n).exists()).unwrap()
}

const THEME_SECTION: &str = "[theme]
name = NAME   ; colours and look come from themes/<name>.ini (right-click > Theme to switch, save or edit; none = use this file)
";

fn theme_section(name: &str) -> String { THEME_SECTION.replace("NAME", name) }

/// Start-up: make the themes folder and the bundled themes, and split the theme out of Glassbar.ini.
///  - no Glassbar.ini: write one without theme keys, using the classic theme;
///  - a Glassbar.ini from before themes (no [theme] section): copy it to Glassbar.ini.before-themes, move its
///    colours into themes/my-look.ini (or use classic when they are the classic ones) and take them out of it.
/// Returns what it did, for the log.
pub fn prepare(cfg_path: &Path, defaults: &str) -> Vec<String> {
    let mut did = Vec::new();
    let tdir = dir(cfg_path);
    if std::fs::create_dir_all(&tdir).is_err() { return did; }
    let classic = render(&Ini::parse(defaults), "Classic (Glassbar's original colours)");
    for (name, text) in std::iter::once((CLASSIC, classic.as_str())).chain(BUNDLED.iter().copied()) {
        let p = file(cfg_path, name);
        if !p.exists() && std::fs::write(&p, text).is_ok() { did.push(format!("theme {name} written to {}", p.display())); }
    }

    let Ok(text) = std::fs::read_to_string(cfg_path) else {
        if !cfg_path.exists() {
            let _ = std::fs::write(cfg_path, format!("{}\n{}", strip(defaults), theme_section(CLASSIC)));
            did.push(format!("new {} (theme: classic)", cfg_path.display()));
        }
        return did;
    };
    let has_section = lines(&text).iter().any(|l| matches!(l, Line::Section(s) if s == "theme"));
    if has_section { return did; }

    let backup = cfg_path.with_extension("ini.before-themes");
    if !backup.exists() && std::fs::copy(cfg_path, &backup).is_err() { return did; } // no backup, no change
    let mine = render(&Ini::parse(&format!("{defaults}\n{text}")), "My look (the colours Glassbar.ini had before themes)");
    let body = |t: &str| t.lines().filter(|l| !l.trim_start().starts_with(';')).collect::<Vec<_>>().join("\n");
    let name = if body(&mine) == body(&classic) {
        CLASSIC.to_string()
    } else {
        let n = if file(cfg_path, "my-look").exists() { free_name(cfg_path, "my-look") } else { "my-look".into() };
        if std::fs::write(file(cfg_path, &n), &mine).is_err() { return did; }
        n
    };
    let new_text = format!("{}\n{}", strip(&text), theme_section(&name));
    if std::fs::write(cfg_path, new_text).is_ok() {
        did.push(format!("moved the colours out of {} into theme {name} (old file kept as {})", cfg_path.display(), backup.display()));
    }
    did
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "; top comment\n[layout]\nwidth = 300 ; mine\n\n[look]\nborder = #111111\ngrid_lines = 2\ntooltip = false\n\n[ram]\ncolor = #222222\n\n[timing]\nsample_ms = 500\n";

    #[test]
    fn keep_only_takes_theme_keys() {
        let t = keep_only("[layout]\nwidth = 1\n[look]\nborder = #010203\ntooltip = false\n[ram]\nlabel = R\ncolor = #040506\n");
        assert_eq!(t, "[look]\nborder = #010203\n[ram]\ncolor = #040506\n");
    }

    #[test]
    fn strip_removes_theme_keys_and_empty_sections() {
        let s = strip(SAMPLE);
        assert!(s.contains("width = 300 ; mine"));
        assert!(s.contains("tooltip = false"));
        assert!(!s.contains("border"));
        assert!(!s.contains("[ram]"), "a section with only theme keys goes: {s}");
        assert!(s.contains("[timing]"));
        assert!(s.starts_with("; top comment"));
    }

    #[test]
    fn theme_wins_but_cannot_change_layout() {
        let theme = Active { name: Some("t".into()), path: None, mtime: None, missing: false,
            text: keep_only("[look]\nborder = #ABCDEF\n[layout]\nwidth = 99\n") };
        let ini = Ini::parse(&effective("[layout]\nwidth = 440\n[look]\nborder = #000000\n", "[look]\nborder = #111111\n", &theme));
        assert_eq!(ini.get("look.border"), Some("#ABCDEF"));
        assert_eq!(ini.get("layout.width"), Some("440"));
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(name_of(&Ini::parse("[theme]\nname = ../../etc/passwd")).as_deref(), Some("etcpasswd"));
        assert_eq!(name_of(&Ini::parse("[theme]\nname = Neon Dusk.ini")).as_deref(), Some("Neon Dusk"));
        assert_eq!(name_of(&Ini::parse("[theme]\nname = none")), None);
        assert_eq!(name_of(&Ini::parse("[theme]\nname =")), None);
        assert_eq!(name_of(&Ini::parse("[theme]\nname = Neon (v2)")).as_deref(), Some("Neon (v2)"));
        assert_eq!(name_of(&Ini::parse("[theme]\nname = Dark.INI")).as_deref(), Some("Dark"));
    }

    #[test]
    fn every_listed_theme_can_be_picked() {
        let d = std::env::temp_dir().join(format!("glassbar-theme-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("themes")).unwrap();
        let cfg = d.join("Glassbar.ini");
        for f in ["Dark.INI", "Neon (v2).ini", "Rogue's.ini"] { std::fs::write(d.join("themes").join(f), "[look]\nborder = #123456\n").unwrap(); }
        for name in list(&cfg) {
            let a = active(&cfg, &Ini::parse(&format!("[theme]\nname = {name}")));
            assert!(!a.missing, "{name} is in the menu but picking it says the file is missing");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn render_round_trips() {
        let ini = Ini::parse(SAMPLE);
        let again = Ini::parse(&keep_only(&render(&ini, "x")));
        assert_eq!(again.get("look.border"), Some("#111111"));
        assert_eq!(again.get("ram.color"), Some("#222222"));
        assert_eq!(again.get("look.tooltip"), None);
    }

    #[test]
    fn prepare_migrates_once_and_keeps_a_backup() {
        let d = std::env::temp_dir().join(format!("glassbar-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cfg = d.join("Glassbar.ini");
        let defaults = "[layout]\nwidth = 440\n[look]\nborder = #3A3A3A\n[ram]\ncolor = #E57373\n";
        // fresh install
        prepare(&cfg, defaults);
        let fresh = std::fs::read_to_string(&cfg).unwrap();
        assert!(fresh.contains("name = classic") && !fresh.contains("border"), "{fresh}");
        assert!(file(&cfg, "classic").exists() && file(&cfg, "aurora-australis").exists());
        // an old file with its own colours
        std::fs::write(&cfg, "[layout]\nwidth = 300\n[look]\nborder = #123456\n").unwrap();
        prepare(&cfg, defaults);
        let new = std::fs::read_to_string(&cfg).unwrap();
        assert!(new.contains("name = my-look") && new.contains("width = 300") && !new.contains("#123456"), "{new}");
        assert!(std::fs::read_to_string(file(&cfg, "my-look")).unwrap().contains("border = #123456"));
        assert!(cfg.with_extension("ini.before-themes").exists());
        // and only once
        let again = prepare(&cfg, defaults);
        assert!(again.is_empty(), "{again:?}");
        // an old file with the classic colours just uses classic
        std::fs::write(&cfg, "[layout]\nwidth = 300\n").unwrap();
        let _ = std::fs::remove_file(cfg.with_extension("ini.before-themes"));
        prepare(&cfg, defaults);
        assert!(std::fs::read_to_string(&cfg).unwrap().contains("name = classic"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
