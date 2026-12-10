# Glassbar

A tiny system monitor docked in the **Windows 10 taskbar**, just left of the tray, that also makes the taskbar transparent (no TranslucentTB needed).

![Glassbar in the taskbar](docs/screenshot.png)

- **CPU**: total usage as a shaded area plus one line per logical core
- **GPU**: one line and one % per graphics card (discrete first), measured like Task Manager (busiest engine)
- **SSD**: one line and % per drive (SSD or HDD), labelled by drive letter
- **NET**: download and upload lines with live speeds; linear or log scale, auto-scaled to the last minute
- **RAM**: optional
- **Works with any hardware**: cores, drives and graphics cards are discovered at start-up from Windows' own lists and re-checked while running. USB drives get a line when plugged in, and >64-thread CPUs are handled
- 60 seconds of history per graph, so you can see the spikes that happened while you weren't looking
- **Transparent taskbar**: `clear`, `tint`, `blur`, `acrylic` or `opaque`; switches back to the normal look while Start / Search / Task View is open or a window is maximised or fullscreen on that screen
- Everything is styled from a plain `Glassbar.ini` (colours, opacity, sizes, fonts, graph style, history length...) and **reloads live** when you save it

## How light is it?

Written in Rust directly on the Win32 API (no runtime, no UI framework):

| | |
|---|---|
| Executable | ~450 KB, single file |
| Private memory | ~6 MB |
| CPU | ~0.25% of one core (measuring once per second) |

Almost all of that CPU time is Windows' own performance counters producing the numbers. Drawing is GDI+ into a 32-bit bitmap shown with `UpdateLayeredWindow` once per second. (With the debug log on it is roughly double.)

## Use

1. Download `Glassbar.exe` from [Releases](https://github.com/RoguePilot-claude/glassbar/releases/latest) (or build it) and put it in a folder you can write to.
2. Run it. It creates `Glassbar.ini` next to itself on first run. Windows SmartScreen may warn because the exe isn't signed: *More info → Run anyway*.
3. **Right-click the graphs** for: *Edit look*, *Reload config*, *Start with Windows*, *Task Manager*, *Debug log*, *Exit*.
   **Double-click** opens Task Manager.

If you were using TranslucentTB, quit it first, or set `[taskbar] style = normal` in the ini to leave the taskbar alone.

**Upgrading**: *Exit* from the menu, replace `Glassbar.exe`, start it again. Your `Glassbar.ini` is kept; settings added in newer versions use their defaults until you add them.

**Uninstalling**: untick *Start with Windows*, then *Exit* (this gives the taskbar its space and look back), then delete the folder.

## Settings

*Edit look* opens `Glassbar.ini`; every key is commented in the file. Save it and the change shows within a second.

| Section | What it controls |
|---|---|
| `[taskbar]` | transparency style and tint colour, whether to go back to normal for Start / maximised windows, how often to re-apply |
| `[layout]` | total width (max 600 px), which graphs and in what order (`cpu,gpu,disk,net`, plus `ram`), gaps, padding, horizontal nudge |
| `[look]` | background, graph opacity, graph background / border / grid colours, `filled`, `line` or `bars`, line width, antialiasing |
| `[text]` | font, size, bold, colour, shadow, position, labels on/off, numbers coloured per line |
| `[timing]` | how often to measure, how many seconds of history |
| `[cpu]` `[gpu]` `[disk]` `[net]` `[ram]` | labels and colours; per-core lines and their colour fade; network units (bytes or bits), scale (linear or log), minimum scale, adapters to ignore |
| `[debug]` | `log = true` writes a debug log (below) |

Colours are `#RRGGBB` or `#AARRGGBB` (AA = opacity) or `none`.

## Troubleshooting

### Debug log

Tick **Debug log** in the right-click menu (or set `[debug] log = true`) and Glassbar writes `Glassbar.log` next to itself, with millisecond timestamps:

- each time the taskbar switches between see-through and normal, and why (Start open, or which maximised/fullscreen window);
- the window events that triggered it;
- right-clicks on the graphs and the menu opening and closing;
- task-button strip resizes and meter placement;
- `SLOW:` lines whenever Glassbar's thread was busy for 30 ms or more;
- a summary every minute.

If something goes wrong, note the time and look at the lines just before it. The log rolls over to `Glassbar.old.log` at 5 MB. *Open debug log* in the menu opens it. The log includes window titles (e.g. browser tab names), so check it before sharing it.

### Common problems

- **Taskbar stops responding to clicks** (versions before 1.1.1): update. Older versions put the graphs inside the taskbar's own window, which could make Explorer freeze it for up to a few minutes.
- **The taskbar flickers between looks / isn't transparent**: another tool (TranslucentTB, StartIsBack, ...) is also setting the taskbar style. Quit it, or set `[taskbar] style = normal`.
- **Graphs missing after Explorer restarts**: they come back within a fraction of a second; if not, *Exit* and start Glassbar again.
- **A network adapter is counted twice** (VPN, virtual machines): add part of its name to `[net] exclude`.

## Build

Needs the Rust toolchain ([rustup](https://rustup.rs)). The GNU toolchain is enough; Visual Studio is not required.

```
cd rust
cargo build --release
```

`rust\build.cmd` builds, copies the exe to the repo root and restarts it.

Release builds are made by [GitHub Actions](.github/workflows/build.yml) from the tagged commit, with the MSVC toolchain and a statically linked C runtime (no Visual C++ Redistributable needed). Each release has `Glassbar.exe.sha256` next to the exe, and the workflow run shows the same hash, so you can check the download was built from this source.

## How it works

- **Docking**: the task-button strip (`MSTaskSwWClass`) is narrowed to leave a gap next to the tray, and Glassbar's window sits in it. The window is a layered popup *owned by* `Shell_TrayWnd` and kept directly above it, not a child inside it: as a child, Explorer's taskbar thread could get stuck repainting around it and freeze the taskbar (no clicks, no redraw) for up to minutes. Position is re-checked every 100 ms in case Explorer re-lays out the taskbar, and the window is recreated if Explorer restarts. *Exit* gives the space back.
- **Transparency and clicks**: per-pixel alpha with `UpdateLayeredWindow`. Every pixel is drawn with at least alpha 1, so the whole meter takes its own clicks (right-click menu, double-click for Task Manager).
- **Taskbar style**: `SetWindowCompositionAttribute` accent policy, re-applied on window events and every `refresh_ms`. Going back to Explorer's own look is a `WM_DWMCOMPOSITIONCHANGED` to the taskbar, which makes it re-apply its accent without re-theming everything.
- **Data**: PDH counters (`Processor Information`, `GPU Engine`, `PhysicalDisk`, `Network Interface`); the cores, disks and adapters on screen follow the counters' instance lists. GPU adapters and their names/VRAM come from DXGI. Querying engines directly with `D3DKMTQueryStatistics` was measured and turned out more expensive than the counters on AMD drivers.

## Limitations

- Windows 10. The graphs go on the main taskbar only and need it horizontal (they hide themselves on a vertical taskbar); transparency applies to every taskbar, including other screens.
- Relies on Explorer's internal taskbar window classes, so a future Windows update could break the docking.

## Licence

MIT, see [LICENSE](LICENSE).
