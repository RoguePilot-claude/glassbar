# Glassbar Windows 11 probe: read-only. Records the Windows version, taskbar settings, the taskbar's
# window tree, what Glassbar uses to dock itself, and (through UI Automation) where the task buttons,
# Start button and tray really are, then saves it all to a text file. Changes nothing.
#   powershell -ExecutionPolicy Bypass -File tools\win11probe.ps1
# Output: win11probe-<PC name>-<time>.txt next to this script (path printed at the end).
param([int]$UiaDepth = 7)

$ErrorActionPreference = 'Continue'
Add-Type -Path (Join-Path $PSScriptRoot 'win11probe.cs')
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$out = New-Object System.Text.StringBuilder
function Out-Line($s) { [void]$out.AppendLine($s) }

# --- Windows version
$cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$build = [int]$cv.CurrentBuild
Out-Line "Glassbar Windows 11 probe, $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
Out-Line "Windows: build $($cv.CurrentBuild).$($cv.UBR), $($cv.DisplayVersion), $($cv.EditionID) ($(if ($build -ge 22000) { 'Windows 11' } else { 'Windows 10' }))"
$exp = Get-Process explorer -ErrorAction SilentlyContinue | Select-Object -First 1
if ($exp) { Out-Line "explorer.exe $($exp.MainModule.FileVersionInfo.ProductVersion)" }
$gb = Get-Process Glassbar -ErrorAction SilentlyContinue
Out-Line "Glassbar running: $(if ($gb) { "yes, pid $($gb.Id -join ',') $($gb[0].Path)" } else { 'no' })"
Out-Line ''

# --- taskbar settings (missing values = Windows default)
$adv = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced' -ErrorAction SilentlyContinue
$srch = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Search' -ErrorAction SilentlyContinue
Out-Line 'Taskbar settings (registry; blank = default):'
foreach ($n in 'TaskbarAl', 'TaskbarSi', 'TaskbarSmallIcons', 'TaskbarDa', 'TaskbarMn', 'ShowTaskViewButton', 'TaskbarGlomLevel', 'MMTaskbarEnabled', 'MMTaskbarMode', 'TaskbarEndTask') {
    Out-Line ("  {0,-20} {1}" -f $n, $adv.$n)
}
Out-Line ("  {0,-20} {1}" -f 'SearchboxTaskbarMode', $srch.SearchboxTaskbarMode)
Out-Line "  appbar: $([W11Probe]::AppBar())"
Out-Line ''

# --- window tree
$tb = [W11Probe]::FindWindowW('Shell_TrayWnd', $null)
Out-Line 'What Glassbar 1.3.x docks to (needs ReBarWindow32 > MSTaskSwWClass):'
Out-Line ([W11Probe]::Anchors($tb))
Out-Line 'Main taskbar window tree:'
Out-Line ([W11Probe]::Tree($tb))
$sec = [IntPtr]::Zero
while ($true) {
    $sec = [W11Probe]::FindWindowExW([IntPtr]::Zero, $sec, 'Shell_SecondaryTrayWnd', $null)
    if ($sec -eq [IntPtr]::Zero) { break }
    Out-Line 'Secondary taskbar:'
    Out-Line ([W11Probe]::Tree($sec))
}

# --- UI Automation: the real (XAML on Windows 11) buttons. Names are trimmed; nothing is clicked.
Out-Line "UI Automation tree of the main taskbar (depth $UiaDepth):"
$walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
$script:count = 0
$script:tasks = @(); $script:tray = @(); $script:start = $null
function Walk-Uia($el, $depth) {
    if ($depth -gt $UiaDepth -or $script:count -ge 400) { return }
    $script:count++
    try {
        $c = $el.Current
        $r = $c.BoundingRectangle
        $name = $c.Name; if ($name.Length -gt 40) { $name = $name.Substring(0, 40) + '...' }
        $rect = if ($r.IsEmpty) { '[empty]' } else { "[{0},{1} {2}x{3}]" -f [int]$r.X, [int]$r.Y, [int]$r.Width, [int]$r.Height }
        Out-Line ("{0}{1} class={2} id={3} name=""{4}"" {5}" -f (' ' * ($depth * 2)), $c.ControlType.ProgrammaticName.Replace('ControlType.', ''), $c.ClassName, $c.AutomationId, $name, $rect)
        if (-not $r.IsEmpty -and $r.Width -gt 0) {
            if ($c.ClassName -like '*TaskListButton*') { $script:tasks += $r }
            if ($c.AutomationId -eq 'StartButton') { $script:start = $r }
            if ($c.ClassName -like 'SystemTray*' -or $c.ClassName -eq 'TrayNotifyWnd' -or $c.AutomationId -like 'SystemTray*') { $script:tray += $r }
        }
    } catch { Out-Line "$(' ' * ($depth * 2))(error: $($_.Exception.Message))"; return }
    $ch = $walker.GetFirstChild($el)
    while ($ch) { Walk-Uia $ch ($depth + 1); $ch = $walker.GetNextSibling($ch) }
}
if ($tb -ne [IntPtr]::Zero) {
    try { Walk-Uia ([System.Windows.Automation.AutomationElement]::FromHandle($tb)) 0 }
    catch { Out-Line "UI Automation failed: $($_.Exception.Message)" }
}
Out-Line ''

# --- free space between the task buttons and the tray: where the graphs could go
Out-Line 'Summary (screen pixels):'
if ($script:start) { Out-Line ("  Start button     x {0}..{1}" -f [int]$script:start.Left, [int]$script:start.Right) }
if ($script:tasks.Count) {
    $tl = ($script:tasks | Measure-Object -Property Left -Minimum).Minimum
    $tr = ($script:tasks | Measure-Object -Property Right -Maximum).Maximum
    Out-Line ("  task buttons     x {0}..{1} ({2} buttons)" -f [int]$tl, [int]$tr, $script:tasks.Count)
} else { Out-Line '  task buttons     none found through UI Automation' }
if ($script:tray.Count) {
    $yl = ($script:tray | Measure-Object -Property Left -Minimum).Minimum
    Out-Line ("  tray starts at   x {0}" -f [int]$yl)
    if ($script:tasks.Count) { Out-Line ("  free gap         {0} px between the last task button and the tray" -f [int]($yl - $tr)) }
} else { Out-Line '  tray             not found through UI Automation' }

$file = Join-Path $PSScriptRoot ("win11probe-{0}-{1}.txt" -f $env:COMPUTERNAME, (Get-Date -Format 'yyyyMMdd-HHmmss'))
$out.ToString() | Out-File -FilePath $file -Encoding utf8
$out.ToString()
"Saved to $file"
