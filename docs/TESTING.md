# Testing Glassbar's show / hide

The meter should show **exactly when the taskbar can be seen**. Two kinds of tests cover this.

## Automated

```
cd rust
cargo test --release
```

`src/sight.rs` holds the show/hide decision and its unit tests: fullscreen vs maximised, F11 vs a
maximised video, minimised fullscreen windows, Alt+Tab, Start over a video, overlays, cloaked
windows, auto-hide (bottom and top), multi-monitor layouts (including negative coordinates and a
window spanning both screens), and the z-order band the meter must share with the taskbar.

Optional live helpers (Glassbar must be running):

- `powershell -ExecutionPolicy Bypass -File tools\zprobe.ps1 -Watch` prints the taskbar and meter
  state, plus every window stacked above the taskbar, each time anything changes. Leave it open
  while you run the manual checks below.
- `tools\repro-fullscreen.ps1` drives test windows through the fullscreen transitions. Its
  Alt+Tab steps are unreliable: a background script can't always raise a window. Use it as a
  rough guide only.

## Manual checklist

Turn on **Debug log** (right-click the graphs). For each row, look at the taskbar and the meter
together. Pass = the meter is visible if and only if the taskbar is, within about 0.2 s, and it
stays that way. If a row fails, note the time and copy the matching lines from `Glassbar.log`.

### Fullscreen video (the 1.3.0 bug)

| # | Do this | Expect |
|---|---|---|
| 1 | Open a YouTube video and press **f** (fullscreen) | Taskbar and meter both gone |
| 2 | Press **Esc** | Both back |
| 3 | Open a *different* video and go fullscreen again | Both gone (1.3.0 left both on top) |
| 4 | While fullscreen, **minimise** the browser (Win+Down, or Win+D) | Both back, meter visible (1.3.0: meter stayed hidden) |
| 5 | Restore the browser (still fullscreen) | Both gone |
| 6 | While fullscreen, **Alt+Tab** to another app | Both back, meter visible |
| 7 | Alt+Tab back to the video | Both gone |
| 8 | While fullscreen, press **Win** and open an app from Start | Taskbar shows see-through with the graphs visible through it, no flash of the solid look; both back once the app opens |
| 8b | While fullscreen, open **Search / Start** and close it again (Esc) several times | Same as 8 each time, both hide when it closes; the log shows `taskbar z-order band 1 -> 6` and back, and no "(re)creating the meter" |
| 8c | Right-click the graphs > **Taskbar while Start is open**: try each choice, pressing Win over the plain desktop and over a maximised window | See-through: graphs visible. Dark tint: graphs dimmed. Windows look: solid, graphs hidden (but still see-through over a fullscreen video). The tick follows the choice; `start_look` in Glassbar.ini changes to match |
| 8d | Right-click menu | Menu opens **above** the graphs, not behind them |
| 9 | Repeat 3 to 8b three times in a row without pressing Win or taking a screenshot | Every step passes; nothing needs a "kick" |

**Known Windows limit:** whenever Start / Search / Task View is open, Windows moves the taskbar into
z-order band 6. Only signed uiAccess programs installed under Program Files can put windows there,
so the meter can't be stacked above the taskbar then; it shows *through* the taskbar instead, which
is what the `start_look` choice (see-through / tint / normal) controls.

### Similar windows

| # | Do this | Expect |
|---|---|---|
| 10 | Browser **F11** (whole browser fullscreen) | Both gone; back on F11 again |
| 11 | Video playing in a **maximised** (not fullscreen) browser | Both visible |
| 12 | Borderless-windowed game (or any borderless fullscreen app) | Both gone; back on Alt+Tab |
| 13 | Exclusive-fullscreen game | Both gone; back on Alt+Tab (one taskbar flicker is fine) |
| 14 | PowerPoint / slideshow, VLC fullscreen, Photos fullscreen | Both gone |
| 15 | NVIDIA overlay (Alt+Z) over the desktop | Meter stays visible (overlays don't count) |

### Multi-monitor (dock or second screen)

| # | Do this | Expect |
|---|---|---|
| 16 | Fullscreen video on the **second** monitor | Main taskbar and meter stay visible |
| 17 | Fullscreen video on the **main** monitor, mouse/focus on the second | Both stay gone on the main screen |
| 18 | Drag a fullscreen-capable window between monitors, then go fullscreen | Follows the screen the video is on |
| 19 | Unplug / replug the second monitor; change the main display | Meter re-docks in the right place within 1 s |
| 20 | Change scaling (100% to 125%) or resolution | Meter re-docks, right size |

### Taskbar settings and system events

| # | Do this | Expect |
|---|---|---|
| 21 | Turn on **auto-hide** | Meter hides when the taskbar slides away; shows when it slides in |
| 22 | Turn auto-hide back off | Meter stays visible |
| 23 | **Sleep** and resume (lid close / Start > Sleep) | Meter visible and correct after login; fullscreen tests 1 to 2 still pass |
| 24 | Lock (Win+L) and unlock | Meter visible |
| 25 | **Restart Explorer** (Task Manager > Windows Explorer > Restart) | Meter back within about 1 s; tests 1 to 2 still pass |
| 26 | Move the taskbar to the top | Meter docks at the top; hides with fullscreen windows |
| 27 | Taskbar on the left/right (vertical) | Meter steps aside (not supported); no flicker |
| 28 | Leave it running 10 minutes, then check `Glassbar.log` | "(re)creating the meter" only at start-up or after an Explorer restart; no "raising it failed"; note any "meter owner was ..." lines |
