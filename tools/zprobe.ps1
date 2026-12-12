# Glassbar z-order probe: prints the taskbar / meter state and every visible window stacked above
# the taskbar, so a stale show/hide state can be seen as it happens.
#   powershell -ExecutionPolicy Bypass -File tools\zprobe.ps1            (one snapshot)
#   powershell -ExecutionPolicy Bypass -File tools\zprobe.ps1 -Watch     (print on every change)
param([switch]$Watch, [int]$IntervalMs = 100)

Add-Type -Path (Join-Path $PSScriptRoot 'zprobe.cs')

if (-not $Watch) { [ZProbe]::Snapshot(); return }
$last = ''
while ($true) {
    $s = [ZProbe]::Snapshot()
    if ($s -ne $last) { "---- $(Get-Date -Format 'HH:mm:ss.fff')"; $s; $last = $s }
    Start-Sleep -Milliseconds $IntervalMs
}
