// Shared by zprobe.ps1 and repro-fullscreen.ps1: reads the taskbar / Glassbar meter state.
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ZProbe {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowW(string c, string n);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr h, int i);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    const int GWL_EXSTYLE = -20; const int TOPMOST = 0x8;

    static string Cls(IntPtr h) { var s = new StringBuilder(128); GetClassNameW(h, s, 128); return s.ToString(); }
    static string Txt(IntPtr h) { var s = new StringBuilder(60); GetWindowTextW(h, s, 60); return s.ToString(); }
    static bool Top(IntPtr h) { return (GetWindowLongW(h, GWL_EXSTYLE) & TOPMOST) != 0; }
    static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0; }
    static string Desc(IntPtr h) {
        RECT r; GetWindowRect(h, out r);
        return string.Format("0x{0:X} {1} \"{2}\" [{3},{4} {5}x{6}]{7}{8}", h.ToInt64(), Cls(h), Txt(h), r.L, r.T, r.R - r.L, r.B - r.T,
            Top(h) ? " TOPMOST" : "", IsIconic(h) ? " MIN" : "");
    }

    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    // the meter is the GlassbarMeter window owned by the taskbar (the tooltip shares the class, owned by the meter)
    public static IntPtr Meter(IntPtr tb) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { if (Cls(h) == "GlassbarMeter" && GetWindow(h, 4 /*GW_OWNER*/) == tb) { found = h; return false; } return true; }, IntPtr.Zero);
        return found;
    }
    public static bool TaskbarTopmost() { return Top(FindWindowW("Shell_TrayWnd", null)); }
    public static bool MeterVisible() { IntPtr m = Meter(FindWindowW("Shell_TrayWnd", null)); return m != IntPtr.Zero && IsWindowVisible(m); }
    // meter can be seen: visible and stacked above the taskbar
    public static bool MeterShowing() {
        IntPtr tb = FindWindowW("Shell_TrayWnd", null), m = Meter(tb);
        if (m == IntPtr.Zero || !IsWindowVisible(m)) return false;
        for (IntPtr h = GetWindow(m, 2); h != IntPtr.Zero; h = GetWindow(h, 2)) if (h == tb) return true;
        return false;
    }
    // first visible window above the taskbar that covers its whole monitor (what hides the taskbar)
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint f);
    [DllImport("user32.dll")] static extern bool GetMonitorInfoW(IntPtr m, ref MONITORINFO mi);
    [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public int cb; public RECT mon, work; public uint flags; }
    public static bool TaskbarCovered() {
        IntPtr tb = FindWindowW("Shell_TrayWnd", null);
        var mi = new MONITORINFO(); mi.cb = Marshal.SizeOf(mi);
        GetMonitorInfoW(MonitorFromWindow(tb, 2), ref mi);
        for (IntPtr h = GetWindow(tb, 3); h != IntPtr.Zero; h = GetWindow(h, 3)) {
            if (!IsWindowVisible(h) || IsIconic(h) || Cloaked(h)) continue;
            int ex = GetWindowLongW(h, GWL_EXSTYLE); if ((ex & (0x20 | 0x80 | 0x08000000)) != 0) continue;
            RECT r; GetWindowRect(h, out r);
            if (r.L <= mi.mon.L && r.T <= mi.mon.T && r.R >= mi.mon.R && r.B >= mi.mon.B) return true;
        }
        return false;
    }

    public static string Snapshot() {
        var sb = new StringBuilder();
        IntPtr tb = FindWindowW("Shell_TrayWnd", null);
        IntPtr meter = Meter(tb);
        IntPtr fg = GetForegroundWindow();
        bool meterAbove = false;
        sb.AppendFormat("taskbar: {0}{1}\n", tb == IntPtr.Zero ? "none" : (IsWindowVisible(tb) ? "visible" : "HIDDEN"), Top(tb) ? " topmost" : " NOT topmost");
        sb.AppendFormat("meter:   {0}{1}\n", meter == IntPtr.Zero ? "none" : (IsWindowVisible(meter) ? "visible" : "HIDDEN"), Top(meter) ? " topmost" : " NOT topmost");
        sb.AppendFormat("fg:      {0}\n", fg == IntPtr.Zero ? "none" : Desc(fg));
        sb.Append("visible windows above the taskbar (top first):\n");
        int n = 0;
        for (IntPtr h = GetTopWindow(IntPtr.Zero); h != IntPtr.Zero && n < 5000; h = GetWindow(h, 2 /*GW_HWNDNEXT*/), n++) {
            if (h == tb) { sb.Append("  == taskbar ==\n"); break; }
            if (h == meter) { meterAbove = true; sb.Append("  -> meter\n"); continue; }
            if (!IsWindowVisible(h) || Cloaked(h)) continue;
            sb.Append("  ").Append(Desc(h)).Append('\n');
        }
        sb.AppendFormat("meter above taskbar: {0}\n", meterAbove);
        return sb.ToString();
    }
}
