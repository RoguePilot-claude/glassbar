# Glassbar

A tiny system monitor that lives **inside the Windows 10 taskbar**, just left of the tray, and also makes the taskbar transparent (no TranslucentTB needed).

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
| Executable | ~400 KB, single file |
| Private memory | ~6 MB |
| CPU | ~0.25% of one core (measuring once per second) |

Almost all of that CPU time is Windows' own performance counters producing the numbers. Drawing is GDI+ into a 32-bit bitmap shown with `UpdateLayeredWindow` once per second.

## Use

1. Download `Glassbar.exe` from [Releases](https://github.com/RoguePilot-claude/glassbar/releases/latest) (or build it) and put it in a folder you can write to.
2. Run it. It creates `Glassbar.ini` next to itself on first run.
3. **Right-click the graphs** for: *Edit look*, *Reload config*, *Start with Windows*, *Task Manager*, *Exit*.
   **Double-click** opens Task Manager.

If you were using TranslucentTB, quit it first, or set `[taskbar] style = normal` in the ini to leave the taskbar alone.

## Build

Needs the Rust toolchain ([rustup](https://rustup.rs)). The GNU toolchain is enough; Visual Studio is not required.

```
cd rust
cargo build --release
```

`rust\build.cmd` builds, copies the exe to the repo root and restarts it.

## How it works

- **Docking**: the window is created as a child of `Shell_TrayWnd`. The task-button strip (`MSTaskSwWClass`) is narrowed to leave a gap next to the tray, and Glassbar sits in it. This is re-checked every 100 ms in case Explorer re-lays out the taskbar, and the window is recreated if Explorer restarts. *Exit* gives the space back.
- **Transparency**: per-pixel alpha via a layered child window (needs the Windows 8+ manifest that `build.rs` embeds).
- **Clicks**: Windows doesn't hit-test layered child windows, so clicks would fall through to the taskbar. While the cursor is over the graphs (or the menu is open), a low-level mouse hook takes right-clicks and double-clicks; it is removed as soon as the cursor leaves.
- **Taskbar style**: `SetWindowCompositionAttribute` accent policy, re-applied on window events and every `refresh_ms`.
- **Data**: PDH counters (`Processor Information`, `GPU Engine`, `PhysicalDisk`, `Network Interface`); the cores, disks and adapters on screen follow the counters' instance lists. GPU adapters and their names/VRAM come from DXGI. Querying engines directly with `D3DKMTQueryStatistics` was measured and turned out more expensive than the counters on AMD drivers.

## Limitations

- Windows 10, horizontal taskbar on the primary screen (it hides itself on a vertical taskbar).
- Relies on Explorer's internal taskbar window classes, so a future Windows update could break the docking.

## `csharp/`

The original C# / WinForms version (built with the C# compiler that ships with Windows: `csharp\build.cmd`). It has the v1.0 features (no per-drive lines or hardware re-detection) and uses about 4x the memory.

## Licence

MIT, see [LICENSE](LICENSE).
