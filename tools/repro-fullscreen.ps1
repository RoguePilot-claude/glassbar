# Drives fullscreen / maximise / minimise / Alt+Tab transitions with test windows and checks after
# each one that the Glassbar meter shows exactly when the taskbar can be seen.
#   powershell -ExecutionPolicy Bypass -File tools\repro-fullscreen.ps1 [-Cycles 3] [-SettleMs 1500]
# A step passes when the expected state is reached within SettleMs and still holds 500 ms later.
# Glassbar must be running. The test windows briefly cover the primary screen.
param([int]$Cycles = 3, [int]$SettleMs = 1500)

Add-Type -Path (Join-Path $PSScriptRoot 'zprobe.cs')
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class Fg {
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    // A tapped Alt lets a background process take the foreground, as Alt+Tab would.
    public static void Activate(IntPtr h) {
        keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
        SetForegroundWindow(h);
    }
}
'@

$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
function New-TestWindow([string]$title, [string]$kind) {
    $f = New-Object System.Windows.Forms.Form
    $f.Text = $title; $f.ShowInTaskbar = $true; $f.StartPosition = 'Manual'
    switch ($kind) {
        'fullscreen' { $f.FormBorderStyle = 'None'; $f.BackColor = [System.Drawing.Color]::FromArgb(20, 20, 40); $f.Bounds = $screen }
        'maximized'  { $f.BackColor = [System.Drawing.Color]::FromArgb(40, 60, 40); $f.Bounds = New-Object System.Drawing.Rectangle(100, 100, 800, 500); $f.WindowState = 'Maximized' }
        default      { $f.BackColor = [System.Drawing.Color]::FromArgb(60, 40, 40); $f.Bounds = New-Object System.Drawing.Rectangle(200, 200, 700, 400) }
    }
    $f.Show(); [System.Windows.Forms.Application]::DoEvents()
    $f
}
function Pump([int]$ms) { $end = [DateTime]::Now.AddMilliseconds($ms); while ([DateTime]::Now -lt $end) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 15 } }

$results = New-Object System.Collections.ArrayList
function Check([string]$step, [bool]$wantMeter) {
    $t0 = [DateTime]::Now; $ok = $false
    while (([DateTime]::Now - $t0).TotalMilliseconds -lt $SettleMs) {
        if ([ZProbe]::MeterShowing() -eq $wantMeter) { $ok = $true; break }
        Pump 20
    }
    $ms = [int]([DateTime]::Now - $t0).TotalMilliseconds
    if ($ok) { Pump 500; $ok = [ZProbe]::MeterShowing() -eq $wantMeter }   # must stay put
    $covered = [ZProbe]::TaskbarCovered(); $tbTop = [ZProbe]::TaskbarTopmost()
    $line = '{0,-4} {1,-52} want meter {2,-5} got {3,-5} after {4,4} ms | taskbar topmost {5,-5} covered {6}' -f ($(if ($ok) { 'ok' } else { 'FAIL' })), $step, $wantMeter, ([ZProbe]::MeterShowing()), $ms, $tbTop, $covered
    $line
    [void]$results.Add([pscustomobject]@{ Step = $step; Ok = $ok })
    if (-not $ok) { [ZProbe]::Snapshot() | ForEach-Object { "      $_" } }
}

if (-not (Get-Process Glassbar -ErrorAction SilentlyContinue)) { 'Glassbar is not running'; exit 2 }

$other = New-TestWindow 'Glassbar test: other app' 'normal'
[Fg]::Activate($other.Handle); Check 'baseline: normal window in front' $true
for ($c = 1; $c -le $Cycles; $c++) {
    "-- cycle $c"
    $video = New-TestWindow "Glassbar test: video $c" 'fullscreen'
    [Fg]::Activate($video.Handle); Check 'new fullscreen window opened' $false
    [Fg]::ShowWindow($video.Handle, 6) | Out-Null; Check 'fullscreen window minimised' $true
    [Fg]::ShowWindow($video.Handle, 9) | Out-Null; [Fg]::Activate($video.Handle); Check 'fullscreen window restored' $false
    [Fg]::Activate($other.Handle); Check 'Alt+Tab away from fullscreen' $true
    [Fg]::Activate($video.Handle); Check 'Alt+Tab back to fullscreen' $false
    $max = New-TestWindow "Glassbar test: maximised $c" 'maximized'
    [Fg]::Activate($max.Handle); Check 'maximised (not fullscreen) window opened over it' $true
    [Fg]::Activate($video.Handle); Check 'Alt+Tab back to fullscreen over maximised' $false
    $video.Close(); Pump 50; [Fg]::Activate($max.Handle); Check 'fullscreen window closed' $true
    $max.Close(); Pump 50; [Fg]::Activate($other.Handle); Check 'maximised window closed' $true
}
$other.Close(); Pump 100

$fail = @($results | Where-Object { -not $_.Ok }).Count
"`n$($results.Count - $fail)/$($results.Count) steps ok"
exit [int]($fail -gt 0)
