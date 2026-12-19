# Glassbar on Linux

The same graphs (CPU with per-core lines, GPU per card, drives, network, optional RAM, battery,
temperature warnings, hover details) in the **GNOME panel**: the top bar or Dash to Panel's taskbar.

## Install

Needs GNOME Shell 45 or newer (Debian 13, Ubuntu 24.04, Fedora 39 and later) on x86_64. No root.

1. Download `Glassbar-linux-x86_64.tar.gz` from [Releases](https://github.com/RoguePilot-claude/glassbar/releases/latest) and unpack it.
2. In the unpacked folder: `./install.sh`. It puts `glassbar` in `~/.local/bin` and the extension in `~/.local/share/gnome-shell/extensions`.
3. Restart GNOME Shell so it finds the extension (X11: Alt+F2, type `r`, Enter; Wayland: log out and in), then `gnome-extensions enable glassbar@roguepilot.github.io` or switch it on in the Extensions app.

The graphs appear at the left of the panel's right-hand part, next to the tray icons. Right-click them for the menu,
double-click for System Monitor, hover for details. **Updating**: unpack the new release and run `./install.sh` again.
**Uninstalling**: `./install.sh --uninstall` (keeps `~/.config/glassbar`).

`sha256sum -c Glassbar-linux-x86_64.tar.gz.sha256` checks the download against the hash shown in the GitHub Actions run that built it.

## The panel's look

`[taskbar] style` works on Linux too, through whatever draws the panel: `normal` leaves it alone, `clear` makes it
see-through, `tint` see-through with `color` (#AARRGGBB, AA = how solid), `blur` / `acrylic` the same plus Blur my
Shell's panel blur, `opaque` solid `color`. With **Dash to Panel** Glassbar sets Dash to Panel's own transparency
settings, and `normal_when_maximized = true` turns on its dynamic opacity (solid while a window is maximised). That
is off by default on Linux: GNOME's panel never sits over a window, and with it on, one maximised window anywhere on
that screen keeps the panel solid, so it looks as if transparency never works. On
GNOME's plain top bar it sets the bar's background colour. While the style isn't `normal`, Glassbar looks after those
Dash to Panel settings; the originals come back when you set `normal` or switch Glassbar off.

## How it fits together

On GNOME only a Shell extension can draw inside the panel (on X11 and on Wayland alike), so the Linux
version is two parts:

| Part | Where | Does |
|---|---|---|
| `glassbar` (Rust) | `rust/src/linux/` | measures, keeps the history, reads `Glassbar.ini`, works out warnings and tooltip text; `glassbar --feed` streams JSON lines to the extension |
| GNOME extension `glassbar@roguepilot.github.io` | `linux/gnome-extension/` | starts `glassbar --feed`, draws the graphs with Cairo (a port of `render.rs`), hover tooltip, right-click menu, double-click = System Monitor; restarts the helper if it stops |

The extension only draws; all logic stays in Rust and reuses `config.rs` (`Look`).

Where the numbers come from (no root needed):

- **CPU**: `/proc/stat` (busy = everything except idle and iowait), total + each logical core
- **GPU**: busiest engine, like Task Manager. NVIDIA: the driver's NVML (`libnvidia-ml.so.1`, dlopen; skipped while the card is runtime-suspended so laptops' GPUs stay asleep). AMD: `gpu_busy_percent`. Intel / others: per-client engine time from DRM `fdinfo` (this user's processes only, which normally includes Xorg / the compositor; the `/proc` walk is cached for 10 s)
- **Drives**: `/proc/diskstats` time-doing-I/O = % busy. Whole drives only; by default only drives with something mounted (or swap), the system drive (`/`) first, labelled by mount point
- **Network**: `/proc/net/dev`, minus loopback and the `[net] exclude` list (VPN / VM / container adapters)
- **RAM**: `/proc/meminfo` (total - available)
- **Temperatures**: hwmon `coretemp` / `k10temp`, else thermal zones; "slowed down for heat" = the kernel's `thermal_throttle` counters went up. NVIDIA via NVML, AMD via hwmon
- **Battery**: `/sys/class/power_supply` (system battery only)

## Files

| | |
|---|---|
| helper | `~/.local/bin/glassbar` |
| extension | `~/.local/share/gnome-shell/extensions/glassbar@roguepilot.github.io/` |
| settings | `~/.config/glassbar/Glassbar.ini` (created on first run, reloads live). Linux has `[panel] position / index` and `[disk] show_unmounted / exclude`; `[theme] name` picks a theme from the folder below |
| themes | `~/.config/glassbar/themes/*.ini` (colours and look; see Themes in the README) |
| panel originals | `~/.local/state/glassbar/panel-original.json`: Dash to Panel / Blur my Shell settings as they were before `[taskbar]` changed them (put back and deleted when the style is `normal` again or Glassbar is switched off) |
| debug log | `~/.local/state/glassbar/Glassbar.log` (rolls to `Glassbar.old.log` at 5 MB). With the debug log on, the extension's own messages are written here too, marked `[panel]` |
| journal | the extension also logs to gnome-shell's journal as `Glassbar: ...`; helper crashes (panics) show up there |

## Building, installing, testing

`linux/glassbar-dev` (linked as `~/.local/bin/glassbar-dev`) does everything:

```
glassbar-dev install     # build (2 cores) + install helper and extension; restarts the running helper
glassbar-dev enable      # first time: restart GNOME Shell first (X11: Alt+F2, r, Enter)
glassbar-dev logs        # follow the debug log + journal lines
glassbar-dev status      # what is installed / running
glassbar-dev print       # the numbers in a terminal, no panel needed
glassbar-dev debug on|off
glassbar-dev nested      # try it in a separate nested GNOME Shell window
```

Changing only Rust code: `glassbar-dev install`; the panel picks up the new helper within seconds.
Changing the extension: `glassbar-dev install`, then restart the shell (X11: Alt+F2 `r`; Wayland: log out and in).

Rust tests: `glassbar-dev test` (JSON writer, drive labels, Linux default settings).

### Manual checklist

- Graphs appear left of the tray icons in Dash to Panel; height fills the panel
- Values match `glassbar --print`, `nvidia-smi`, System Monitor
- Hover each graph: tooltip above the panel with per-card / per-drive lines, peaks, temperatures, and the 3 programs using the most at the peak (CPU, GPU, RAM, disk)
- Right-click: menu (Edit look, Theme, Reload settings, Debug log, Open debug log, System Monitor, Restart measuring)
- Double-click: System Monitor opens
- Save `Glassbar.ini` with another `width`, `order` or colours: the panel updates within a second
- `[panel] position = center` moves it
- `pkill glassbar`: graphs come back within a few seconds (log: `helper ... killed by signal`)
- Plug a USB drive and mount it: a new disk line appears within ~5 s
- Disable the extension: graphs gone, no `glassbar` process left (`pgrep glassbar`)

## Known gaps

- Built for the user's setup (GNOME 48, X11, Dash to Panel, 1x scaling). HiDPI / fractional scaling and Wayland are untested
- KDE Plasma / other desktops: not yet (the helper's `--feed` output could drive a Plasma applet the same way)
- `[look] tooltip` and `[text]` font names: `Segoe UI` from a Windows ini is replaced with `Sans`
