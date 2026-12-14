// Used by win11probe.ps1: read-only dump of the taskbar windows Glassbar depends on.
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class W11Probe {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr after, string c, string n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr h, int i);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll", EntryPoint="GetWindowBand")] static extern bool GetWindowBand(IntPtr h, out uint band);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("shell32.dll")] static extern UIntPtr SHAppBarMessage(uint msg, ref APPBARDATA d);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] struct APPBARDATA { public uint cbSize; public IntPtr hWnd; public uint msg; public uint edge; public RECT rc; public IntPtr lParam; }

    static string Cls(IntPtr h) { var s = new StringBuilder(128); GetClassNameW(h, s, 128); return s.ToString(); }
    static string Txt(IntPtr h) { var s = new StringBuilder(60); GetWindowTextW(h, s, 60); return s.ToString(); }
    static string Band(IntPtr h) { try { uint b; return GetWindowBand(h, out b) ? b.ToString() : "?"; } catch { return "n/a"; } }

    public static string Desc(IntPtr h) {
        if (h == IntPtr.Zero) return "(not found)";
        RECT r; GetWindowRect(h, out r);
        int st = GetWindowLongW(h, -16), ex = GetWindowLongW(h, -20);
        return string.Format("0x{0:X} {1} \"{2}\" [{3},{4} {5}x{6}] {7} style 0x{8:X8} ex 0x{9:X8} band {10} dpi {11}",
            h.ToInt64(), Cls(h), Txt(h), r.L, r.T, r.R - r.L, r.B - r.T,
            IsWindowVisible(h) ? "visible" : "HIDDEN", st, ex, Band(h), GetDpiForWindow(h));
    }

    /// Every window under `root`, indented by depth (direct children via FindWindowEx, so order = z-order).
    public static string Tree(IntPtr root) {
        var sb = new StringBuilder();
        Walk(root, 0, sb);
        return sb.ToString();
    }
    static void Walk(IntPtr h, int depth, StringBuilder sb) {
        if (depth > 8) return;
        sb.Append(new string(' ', depth * 2)).Append(Desc(h)).Append("\r\n");
        IntPtr c = IntPtr.Zero;
        for (int i = 0; i < 200; i++) {
            c = FindWindowExW(h, c, null, null);
            if (c == IntPtr.Zero) break;
            Walk(c, depth + 1, sb);
        }
    }

    /// What Glassbar 1.3.x looks up to dock itself.
    public static string Anchors(IntPtr tb) {
        IntPtr bar = FindWindowExW(tb, IntPtr.Zero, "ReBarWindow32", null);
        IntPtr min = bar == IntPtr.Zero ? IntPtr.Zero : FindWindowExW(bar, IntPtr.Zero, "MSTaskSwWClass", null);
        IntPtr list = min == IntPtr.Zero ? IntPtr.Zero : FindWindowExW(min, IntPtr.Zero, "MSTaskListWClass", null);
        IntPtr tray = FindWindowExW(tb, IntPtr.Zero, "TrayNotifyWnd", null);
        IntPtr xaml = FindWindowExW(tb, IntPtr.Zero, "Windows.UI.Composition.DesktopWindowContentBridge", null);
        return "  ReBarWindow32    " + Desc(bar) + "\r\n" +
               "  MSTaskSwWClass   " + Desc(min) + "\r\n" +
               "  MSTaskListWClass " + Desc(list) + "\r\n" +
               "  TrayNotifyWnd    " + Desc(tray) + "\r\n" +
               "  XAML bridge      " + Desc(xaml) + "\r\n";
    }

    public static string AppBar() {
        var d = new APPBARDATA(); d.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA));
        uint state = (uint)SHAppBarMessage(4 /* ABM_GETSTATE */, ref d);
        var p = new APPBARDATA(); p.cbSize = d.cbSize;
        SHAppBarMessage(5 /* ABM_GETTASKBARPOS */, ref p);
        string[] edges = { "left", "top", "right", "bottom" };
        return string.Format("auto-hide {0}, always-on-top {1}, edge {2}, rect [{3},{4} {5}x{6}]",
            (state & 1) != 0, (state & 2) != 0, p.edge < 4 ? edges[p.edge] : p.edge.ToString(),
            p.rc.L, p.rc.T, p.rc.R - p.rc.L, p.rc.B - p.rc.T);
    }
}
