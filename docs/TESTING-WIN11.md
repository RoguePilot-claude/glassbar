# Windows 11 check

Glassbar 1.3.x is built for the Windows 10 taskbar. It docks by shrinking the Win32 task-button
strip (`ReBarWindow32` > `MSTaskSwWClass`) and sitting in the gap before the tray, and it makes the
taskbar see-through with `SetWindowCompositionAttribute`. Windows 11 draws its taskbar in XAML, so
either of these may do nothing. This check finds out what works, using a read-only probe and the
debug log.

You need the `tools` folder (`win11probe.ps1` + `win11probe.cs`) and `Glassbar.exe` 1.3.1 on the
Windows 11 PC.

## 1. Probe without Glassbar (read-only, changes nothing)

1. Make sure Glassbar is **not** running.
2. Taskbar settings: leave them as they are (centred is the Windows 11 default).
3. Run:
   ```
   powershell -ExecutionPolicy Bypass -File tools\win11probe.ps1
   ```
   It saves `tools\win11probe-<PC>-<time>.txt` and prints the path.
4. Settings > Personalisation > Taskbar > Taskbar behaviours > **Alignment: Left**, then run the
   probe again. Put the alignment back to how you had it.

## 2. Glassbar itself

1. Next to `Glassbar.exe`, create `Glassbar.ini` with just these lines so it logs from the first
   moment (every other setting uses its default):
   ```
   [debug]
   log = true
   ```
2. Start `Glassbar.exe` and note the time.

| # | Look for | Note |
|---|---|---|
| 1 | Does the taskbar turn see-through? | yes / no / only part of it |
| 2 | Do the graphs appear? Where? | missing / next to the tray / on top of buttons / somewhere else |
| 3 | Task buttons still clickable, and do new apps' buttons show? | |
| 4 | Right-click the graphs (if they appear): does the menu open? | |
| 5 | Press **Win** to open Start, then close it | taskbar look; graphs visible? |
| 6 | Fullscreen a video, then press Esc | graphs gone, then back? |
| 7 | Alignment Left (if you changed it back, change it again) | anything different? |
| 8 | Run the probe again **while Glassbar is running** | |
| 9 | Right-click > Exit (or Task Manager if there's no menu) | taskbar back to normal? |

If the taskbar looks wrong after you exit, restart Windows Explorer from Task Manager.

## 3. Send back

Put these in `C:\ClaudeCode\downloads` on the main PC:

- the `win11probe-*.txt` files (3)
- `Glassbar.log`
- your notes from the table, with a screenshot of the taskbar if something looks odd

The probe files list window titles and taskbar button names (such as open app names), so skim them
before sharing them anywhere else.
