# Glassbar

A tiny system monitor docked in the **Windows 10 taskbar**, just left of the tray, that also makes the taskbar transparent (no TranslucentTB needed).

![Glassbar in the taskbar](docs/screenshot.png)

- **CPU**: total usage as a shaded area plus one line per logical core
- **GPU**: one line and one % per graphics card (discrete first), measured like Task Manager (busiest engine)
- **Drives**: one line and % per drive (SSD, HDD or USB), labelled by drive letter, under a small drive symbol
- **NET**: download and upload lines with live speeds; linear or log scale, auto-scaled to the last minute
- **RAM**: optional
- **Works with any hardware**: cores, drives and graphics cards are discovered at start-up from Windows' own lists and re-checked while running. USB drives get a line when plugged in, and >64-thread CPUs are handled
- 60 seconds of history per graph (up to an hour if you like), so you can see the spikes that happened while you weren't looking. A dot marks each graph's highest point
- **Hover a graph for details**: each card, drive and direction with its current value, its peak and how long ago it happened; the busiest CPU threads; RAM in GB; temperatures
- **Who caused the peak**: the CPU, GPU, disk and RAM details name the three programs using the most at the moment of the peak, with how much each used (Windows and Linux; `[look] top_programs = false` turns it off). See [what can be measured per program](#what-can-be-measured-per-program)
- **Temperature warnings, otherwise invisible**: when the CPU or an NVIDIA graphics card runs hot or is being slowed down for heat, that graph's label turns orange and shows the temperature
- **Battery indicator** on PCs with a battery (can be turned off)
- **Gets out of the way**: hides while a fullscreen video, game or app covers the taskbar's screen, and while an auto-hiding taskbar is tucked away; comes back with the taskbar
- **Transparent taskbar**: `clear`, `tint`, `blur`, `acrylic` or `opaque`; switches back to the normal look while a window is maximised or fullscreen on that screen
- **While Start is open** (right-click menu, or `start_look` in `[taskbar]`): Windows lifts the taskbar above the graphs whenever Start / Search / Task View opens, so a solid taskbar hides them. Pick `see-through` (default: graphs stay visible), `tint` (half-transparent dark, graphs dimmed) or `normal` (Windows' look, graphs hidden until Start closes; over a fullscreen app it goes see-through anyway). Replaces `normal_when_start_open`, which is still read if `start_look` is missing
- Everything is styled from a plain `Glassbar.ini` (colours, opacity, sizes, fonts, graph style, history length...) and **reloads live** when you save it
- **Themes**: colours and look live in their own small file in a `themes` folder next to `Glassbar.ini`, so a theme can be copied, shared or swapped on its own (see [Themes](#themes))

Glassbar runs on **Windows 10** (the main version), **Linux with GNOME** (graphs in the panel) and, experimentally, **macOS** (graphs in the menu bar).

## What's new on `main` (not released yet)

The latest release is **1.4.0** (14 December 2026). These are on `main` since then and will be in the next release:

- **Themes** on Windows and Linux, with a *Theme* menu (see [Themes](#themes)). Bundled: `classic`, `aurora-australis`, `neon-dusk`
- **Linux panel transparency**: `[taskbar] style` now works on Linux too, through Dash to Panel or GNOME's top bar (see [Linux](#linux-gnome)). `normal_when_maximized` is off by default on Linux: with it on, any maximised window kept Dash to Panel solid, so the panel never looked transparent
- **Who caused the peak**: hovering the CPU, GPU, disk or RAM graph names the three programs using the most at the moment of the peak, with their use (Windows and Linux; see [what can be measured per program](#what-can-be-measured-per-program))
- Numbers that were wider than their graph (several GPUs, long drive names) no longer spill over the next graph; they are squeezed and clipped
- `history_seconds` up to 3600 now really keeps an hour (it was cut at 2000 samples)
- Linux: a heat throttle event is counted once, not once per CPU thread; *Restart measuring* also starts a helper that had stopped; the feed no longer drops a message when a number rounds to a whole number
- Theme files with any name (spaces, brackets, apostrophes, `.INI`) can be picked from the menu

## How light is it?

Written in Rust directly on the Win32 API (no runtime, no UI framework):

| | |
|---|---|
| Executable | ~450 KB, single file |
| Private memory | ~6 MB |
| CPU | ~0.15–0.25% of one core (measuring once per second) |

Almost all of that CPU time is Windows' own performance counters producing the numbers. Drawing is GDI+ into a 32-bit bitmap shown with `UpdateLayeredWindow` once per second; long histories are squeezed to one point per pixel, so they cost the same. Temperatures are read once a minute. (With the debug log on it costs a little more.) Naming the programs behind each peak (`[look] top_programs`, on by default) reads the process list once per second as well: on Linux that measured about 0.5% of one core on a 4-thread PC (one walk over `/proc`); on Windows it is one system call per second and has not been measured yet. `top_programs = false` turns it off.

## Use

1. Download `Glassbar.exe` from [Releases](https://github.com/RoguePilot-claude/glassbar/releases/latest) (or build it) and put it in a folder you can write to.
2. Run it. It creates `Glassbar.ini` next to itself on first run. Windows SmartScreen may warn because the exe isn't signed: *More info → Run anyway*.
3. **Right-click the graphs** for: *Edit look*, *Theme* (on `main`, next release), *Reload config*, *Start with Windows*, *Taskbar while Start is open* (see-through / dark tint / Windows look), *Task Manager*, *Debug log*, *Exit*.
   **Double-click** opens Task Manager.

If you were using TranslucentTB, quit it first, or set `[taskbar] style = normal` in the ini to leave the taskbar alone.

**Upgrading**: *Exit* from the menu, replace `Glassbar.exe`, start it again. Your `Glassbar.ini` is kept; settings added in newer versions use their defaults until you add them.

**Uninstalling**: untick *Start with Windows*, then *Exit* (this gives the taskbar its space and look back), then delete the folder.

## Settings

*Edit look* opens `Glassbar.ini`; every key is commented in the file. Save it and the change shows within a second.

| Section | What it controls |
|---|---|
| `[taskbar]` | transparency style and tint colour, the look while Start is open (`start_look`: `see-through`, `tint` or `normal`), whether to go back to normal for maximised windows, how often to re-apply |
| `[layout]` | total width (max 600 px), which graphs and in what order (`cpu,gpu,disk,net`, plus `ram`), gaps, padding, horizontal nudge |
| `[look]` | background, graph opacity, graph background / border / grid colours, `filled`, `line` or `bars`, line width, antialiasing, peak dots, hover tooltip |
| `[text]` | font, size, bold, colour, shadow, position, labels on/off, numbers coloured per line |
| `[timing]` | how often to measure, how many seconds of history |
| `[cpu]` `[gpu]` `[disk]` `[net]` `[ram]` | labels and colours; per-core lines and their colour fade; network units (bytes or bits), scale (linear or log), minimum scale, adapters to ignore |
| `[temps]` | temperature warnings on/off, how often to read (default 60 s), warning temperatures for CPU and GPU, warn on heat throttling, warning colour |
| `[battery]` | `auto` (only if there is a battery), `true` or `false`; low level and colours |
| `[debug]` | `log = true` writes a debug log (below) |

Colours are `#RRGGBB` or `#AARRGGBB` (AA = opacity) or `none`.

## Themes

*Windows and Linux, on `main` (next release after 1.4.0). The macOS build doesn't read themes yet.*

A theme is a short `.ini` file in the `themes` folder next to `Glassbar.ini`. It holds only colours and looks
(`[taskbar] style / color`, `[look]`, text colour, size and shadow, and the colour of every graph) and never sizes,
graphs or timing, so swapping themes can't move anything. `Glassbar.ini` says which one is used:

```ini
[theme]
name = aurora-australis   ; themes/aurora-australis.ini; none = use the colours in Glassbar.ini
```

A theme wins over the same keys in `Glassbar.ini`; anything it leaves out comes from `Glassbar.ini`. Glassbar ships
`classic` (its original colours), `aurora-australis` and `neon-dusk`, and writes them to the folder on start if they
aren't there. To share a theme, send the file; to use one, drop it in the
folder and pick it. Editing a theme file reloads live, like `Glassbar.ini`. Font names aren't part of a theme
because they differ between Windows, macOS and Linux.

The right-click menu has **Theme** (Windows and Linux): every theme in the folder, *Save current look as a (new) theme*
(writes `my-theme-1.ini` and switches to it; rename the file to rename the theme), *Edit this theme* and *Open themes
folder*. Theme files with any name can be picked, `.INI` in capitals included.

**Upgrading from a version without themes**: on its first start Glassbar copies `Glassbar.ini` to
`Glassbar.ini.before-themes`, moves its colours into `themes/my-look.ini` (or uses `classic` if they were the
original ones) and takes them out of `Glassbar.ini`. Everything else in the file is kept as it was.

## What can be measured per program

| Graph | Windows | Linux |
|---|---|---|
| CPU | every program (share of the whole CPU, like Task Manager) | every program; short commands that end between two samples count for the program that started them (bash, make, cargo) |
| GPU | every program (busiest engine, like Task Manager's GPU column) | NVIDIA: every program (NVML). Intel / AMD: your own programs (DRM fdinfo) |
| RAM | every program (private working set, Task Manager's "Memory") | every program (resident memory) |
| Disk | every program, but as all its reads + writes: includes reads served from the file cache and traffic between programs (pipes), so a browser can show a few MB/s with the disk idle (Windows only counts real disk traffic per program for admins) | your own programs only, real disk traffic; system services and other users' programs need root, which Glassbar doesn't use. Not split per drive |
| Network | not available: Windows keeps no per-program traffic counters without admin rights | not available: Linux keeps no per-process traffic counters |

A browser's many processes count as one program. The macOS build has no hover details yet.

## Troubleshooting

### Debug log

Tick **Debug log** in the right-click menu (or set `[debug] log = true`) and Glassbar writes `Glassbar.log` next to itself, with millisecond timestamps:

- each time the taskbar switches between styled and normal, and why (Start open and which `start_look`, or which maximised/fullscreen window);
- each time the graphs hide or come back, and why (which fullscreen window, auto-hide), Explorer's fullscreen notices, and the taskbar's z-order band (`1 -> 6` while Start is open);
- the window events that triggered it;
- right-clicks on the graphs and the menu opening and closing;
- task-button strip resizes and meter placement;
- `SLOW:` lines whenever Glassbar's thread was busy for 30 ms or more;
- a summary every minute.

If something goes wrong, note the time and look at the lines just before it. The log rolls over to `Glassbar.old.log` at 5 MB. *Open debug log* in the menu opens it. The log includes window titles (e.g. browser tab names), so check it before sharing it.

### Common problems

- **Taskbar stops responding to clicks** (versions before 1.1.1): update. Older versions put the graphs inside the taskbar's own window, which could make Explorer freeze it for up to a few minutes.
- **The taskbar flickers between looks / isn't transparent**: another tool (TranslucentTB, StartIsBack, ...) is also setting the taskbar style. Quit it, or set `[taskbar] style = normal`.
- **Graphs stay over a fullscreen video, or stay hidden after leaving one** (1.3.0): update to 1.3.1.
- **Graphs disappear while Start is open**: `start_look = normal` keeps Windows' solid look, which covers them. Pick *See-through* or *Dark tint* under *Taskbar while Start is open*.
- **Graphs missing after Explorer restarts**: they come back within a fraction of a second; if not, *Exit* and start Glassbar again.
- **A network adapter is counted twice** (VPN, virtual machines): add part of its name to `[net] exclude`.
- **A graph's numbers run over the graph next to it** (several GPUs or long drive names, 1.4.0 and older): fixed on `main`, in the next release.

## macOS (experimental)

From 1.4.0 each release also has `Glassbar-mac.zip`: a universal app for Apple Silicon and Intel Macs, macOS 11 or later. On a Mac the graphs sit in the **menu bar** (there is no taskbar look to change). Click them for live numbers, *Settings…*, *Show Log* and *Quit*. Settings are in `~/Library/Application Support/Glassbar/Glassbar.ini` (same keys as on Windows; `[taskbar]` doesn't apply) and the log is `~/Library/Logs/Glassbar.log`.

The app isn't notarised by Apple, so macOS blocks the first launch: on macOS 15 or later use System Settings > Privacy & Security > *Open Anyway*; on older versions right-click the app > *Open*. Not in the Mac build yet: hover details, peak dots, temperature warnings, battery, start at login. Testers: see [docs/TESTING-MAC.md](docs/TESTING-MAC.md).

## Linux (GNOME)

From 1.4.0 each release also has `Glassbar-linux-x86_64.tar.gz` for GNOME Shell 45 or later (Debian 13, Ubuntu 24.04, Fedora 39 and later). So far tested on GNOME 48 on X11 with Dash to Panel; Wayland and HiDPI scaling are untested. The graphs sit in the **panel**: the top bar, or the taskbar if you use Dash to Panel. A small GNOME extension draws them; the `glassbar` program does the measuring. Unpack the archive and run `./install.sh` (no root needed), restart GNOME Shell (X11: Alt+F2, `r`; Wayland: log out and in), then `gnome-extensions enable glassbar@roguepilot.github.io`. Hover details, peak dots, temperature warnings, battery, right-click menu and double-click for System Monitor all work. On `main` (next release), `[taskbar] style` also works on Linux: Glassbar sets Dash to Panel's own transparency (or the top bar's background, plus Blur my Shell's blur for `blur` / `acrylic`) and puts the originals back on `normal` or when it is switched off. Settings are in `~/.config/glassbar/Glassbar.ini` (same keys, plus `[panel]`; in 1.4.0 `[taskbar]` doesn't apply) and the debug log is `~/.local/state/glassbar/Glassbar.log`. Details and how it works: [docs/LINUX.md](docs/LINUX.md).

## Build

Needs the Rust toolchain ([rustup](https://rustup.rs)). The GNU toolchain is enough; Visual Studio is not required.

```
cd rust
cargo build --release
```

The same command builds the macOS app on a Mac and the `glassbar` helper on Linux. `rust\build.cmd` (Windows) builds, copies the exe to the repo root and restarts it; `linux/glassbar-dev` (Linux) has commands to build, install the helper and GNOME extension for your user, enable or disable it, restart the helper, and show its status or log (run it with no arguments for the list).

`cargo test --release` runs the unit tests: the show / hide decisions in `sight.rs` (Windows only), and themes, settings and the Linux feed on every platform. [docs/TESTING.md](docs/TESTING.md) has the manual checklist (fullscreen videos, games, multi-monitor, auto-hide, sleep, Explorer restart) and the live z-order probe in `tools/`.

Release builds are made by [GitHub Actions](.github/workflows/build.yml): every push to `main` builds all three (Windows exe, Mac zip, Linux tar.gz) as workflow artifacts, and pushing a tag like `v1.5.0` also attaches them to a GitHub release of that name. The version number is in `rust/Cargo.toml`. The Windows exe uses the MSVC toolchain and a statically linked C runtime (no Visual C++ Redistributable needed). Each download has a `.sha256` file next to it, and the workflow run shows the same hash, so you can check the download was built from this source.

## How it works

- **Docking**: the task-button strip (`MSTaskSwWClass`) is narrowed to leave a gap next to the tray, and Glassbar's window sits in it. The window is a layered popup *owned by* `Shell_TrayWnd` and kept directly above it, not a child inside it: as a child, Explorer's taskbar thread could get stuck repainting around it and freeze the taskbar (no clicks, no redraw) for up to minutes. Position is re-checked every 100 ms in case Explorer re-lays out the taskbar, and the window is recreated if Explorer restarts. On the same check (and on window events) it hides itself whenever the taskbar can't be seen: a visible window above the taskbar fills its whole screen (click-through overlays, tool windows and cloaked UWP windows don't count), or the taskbar is auto-hidden, or the foreground window fills the screen even though Explorer left the taskbar on top. Besides the 100 ms check it re-decides on focus, minimise / restore and window show / hide events (not on every move: a system-wide move hook also receives every cursor move and doubled Glassbar's CPU), Explorer's fullscreen notices (it registers as an appbar that reserves no space), Explorer restarts, display changes and resume from sleep. The decision itself is in `rust/src/sight.rs`, with unit tests; see [docs/TESTING.md](docs/TESTING.md). It draws nothing while hidden. Start / Search / Task View move the taskbar into a higher z-order band (6 instead of 1) that only signed uiAccess programs can use, so the meter can't be stacked above it then; instead the taskbar's look while Start is open (`start_look`) decides whether the meter shows through. Windows also drops the meter's owner link then; Glassbar keeps it stacked itself on every check. *Exit* gives the space back.
- **Transparency and clicks**: per-pixel alpha with `UpdateLayeredWindow`. Every pixel is drawn with at least alpha 1, so the whole meter takes its own clicks (right-click menu, double-click for Task Manager).
- **Taskbar style**: `SetWindowCompositionAttribute` accent policy, re-applied on window events and every `refresh_ms`. Going back to Explorer's own look is a `WM_DWMCOMPOSITIONCHANGED` to the taskbar, which makes it re-apply its accent without re-theming everything.
- **Temperatures**: the CPU's comes from the ACPI thermal zones (`Thermal Zone Information` counters, which also say when Windows is slowing the CPU down for heat): no driver or admin rights. NVIDIA cards are read through the driver's `nvml.dll`, but only if the card was busy since the last read (asking a sleeping laptop GPU wakes it up). NVML is loaded the first time that happens and adds about 21 MB of memory from then on; on PCs without an NVIDIA card, or whose card is never busy, it is never loaded. AMD and Intel graphics have no public way to read their temperature; built-in graphics share the CPU's thermal zone.
- **Data**: PDH counters (`Processor Information`, `GPU Engine`, `PhysicalDisk`, `Network Interface`); the cores, disks and adapters on screen follow the counters' instance lists. GPU adapters and their names/VRAM come from DXGI. Querying engines directly with `D3DKMTQueryStatistics` was measured and turned out more expensive than the counters on AMD drivers.

## Limitations

- Windows 10. Windows 11 draws its taskbar differently and isn't supported; [docs/TESTING-WIN11.md](docs/TESTING-WIN11.md) is a checklist and probe for finding out what works there. The graphs go on the main taskbar only and need it horizontal (they hide themselves on a vertical taskbar); transparency applies to every taskbar, including other screens.
- While Start / Search / Task View is open, the graphs can only show *through* the taskbar (see `start_look`), never above it: Windows puts the taskbar in a z-order band reserved for signed uiAccess apps.
- Relies on Explorer's internal taskbar window classes, so a future Windows update could break the docking.

## Licence

MIT, see [LICENSE](LICENSE).
