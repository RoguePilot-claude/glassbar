# Testing Glassbar on a Mac (early build)

The Mac version draws the graphs in the **menu bar** (top right). It has no taskbar look to change,
so it's only the graphs. It runs on macOS 11 or later, on Apple Silicon and Intel.

## Install

1. Download `Glassbar-mac.zip` and double-click it to unzip. Move `Glassbar.app` to Applications.
2. Open it. This build isn't notarised by Apple yet, so macOS blocks it the first time:
   - macOS 15 or later: click **Done**, then System Settings > Privacy & Security, scroll down,
     **Open Anyway** next to Glassbar, and confirm.
   - macOS 14 or earlier: right-click the app > **Open** > **Open**.
3. The graphs appear in the menu bar. There is no Dock icon. Click the graphs for the menu.

## Check

| # | Do this | Expect |
|---|---|---|
| 1 | Look at the menu bar | CPU, GPU and NET graphs, sharp (not blurry) on a Retina screen |
| 2 | Click the graphs | Menu with live CPU / GPU / network numbers, Settings…, Show Log, Quit |
| 3 | Leave the menu open for a few seconds | Numbers keep changing |
| 4 | Run something heavy (a video export, a game) | CPU / GPU graphs rise, roughly like Activity Monitor |
| 5 | Download a big file | NET graph and number rise |
| 6 | Settings…, change `order = cpu,gpu,net` to `cpu,ram,disk,net` and save | Graphs change within a second or two |
| 7 | Light and dark mode (System Settings > Appearance) | Graphs readable in both |
| 8 | Mac with a notch: open an app with a lot of menus | Graphs hidden by the notch? Note it |
| 9 | Activity Monitor: find Glassbar | CPU (should be well under 1%) and memory |
| 10 | Quit from the menu | Graphs gone, app no longer in Activity Monitor |

## Send back

- Your notes from the table and a screenshot of the menu bar
- The log: menu > **Show Log** (or `~/Library/Logs/Glassbar.log`). It lists your Mac's model, chip,
  macOS version, GPUs, drives and network adapters. For more detail, set `log = true` under
  `[debug]` in Settings, use it for a minute, then send the log.

## Not in this build yet

Hover details, peak dots, temperature warnings, battery, a drive symbol, start at login.
