// Glassbar - tiny CPU / GPU / disk / network history graphs docked inside the
// Windows 10 taskbar, just left of the tray. Build with build.cmd (uses the C# compiler
// that ships with Windows, C# 5 syntax only). Look is configured in Glassbar.ini.
// Keep this file ASCII-only (use \uXXXX escapes) - csc reads it in the ANSI codepage.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace Glassbar
{
    static class Program
    {
        [STAThread]
        static void Main()
        {
            bool created;
            using (var mutex = new Mutex(true, "Local\\Glassbar_single_instance", out created))
            {
                if (!created) return;
                try { Native.SetProcessDpiAwareness(2); }
                catch { try { Native.SetProcessDPIAware(); } catch { } }
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                var app = new App();
                Application.ThreadException += (s, e) => app.Log(e.Exception);
                Application.Run(app);
                GC.KeepAlive(mutex);
            }
        }
    }

    // ------------------------------------------------------------------ Win32
    static class Native
    {
        [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
        [StructLayout(LayoutKind.Sequential)] public struct SIZE { public int cx, cy; }
        [StructLayout(LayoutKind.Sequential, Pack = 1)]
        public struct BLENDFUNCTION { public byte BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat; }
        [StructLayout(LayoutKind.Sequential)]
        public struct MEMORYSTATUSEX
        {
            public uint dwLength, dwMemoryLoad;
            public ulong ullTotalPhys, ullAvailPhys, ullTotalPageFile, ullAvailPageFile,
                         ullTotalVirtual, ullAvailVirtual, ullAvailExtendedVirtual;
        }

        public const int GWL_STYLE = -16;
        public const int WS_CHILD = 0x40000000;
        public const int WS_POPUP = unchecked((int)0x80000000);
        public const int WS_EX_TOOLWINDOW = 0x80, WS_EX_LAYERED = 0x80000, WS_EX_NOACTIVATE = 0x08000000;
        public const uint SWP_NOZORDER = 0x4, SWP_NOACTIVATE = 0x10, SWP_SHOWWINDOW = 0x40;

        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string name);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool repaint);
        [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int ht, uint flags);
        [DllImport("user32.dll")] public static extern IntPtr SetParent(IntPtr child, IntPtr parent);
        [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongW")] public static extern int GetWindowLong(IntPtr h, int i);
        [DllImport("user32.dll", EntryPoint = "SetWindowLongW")] public static extern int SetWindowLong(IntPtr h, int i, int v);
        [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
        [DllImport("shcore.dll")] public static extern int SetProcessDpiAwareness(int v);
        [DllImport("kernel32.dll")] public static extern bool GlobalMemoryStatusEx(ref MEMORYSTATUSEX m);

        [DllImport("user32.dll", SetLastError = true)]
        public static extern bool UpdateLayeredWindow(IntPtr hwnd, IntPtr hdcDst, IntPtr pptDst, ref SIZE psize,
            IntPtr hdcSrc, ref POINT pptSrc, int crKey, ref BLENDFUNCTION pblend, int dwFlags);
        [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
        [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
        [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr dc);
        [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr dc);
        [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
        [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    }

    // ------------------------------------------------------------------ GPU names via DXGI (one-off at startup)
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct DXGI_ADAPTER_DESC1
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Description;
        public uint VendorId, DeviceId, SubSysId, Revision;
        public UIntPtr DedicatedVideoMemory, DedicatedSystemMemory, SharedSystemMemory;
        public uint LuidLow;
        public int LuidHigh;
        public uint Flags;
    }

    [ComImport, Guid("29038f61-3839-4626-91fd-086879011a05"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDXGIAdapter1
    {
        void SetPrivateData(); void SetPrivateDataInterface(); void GetPrivateData(); void GetParent();
        void EnumOutputs(); void GetDesc(); void CheckInterfaceSupport();
        [PreserveSig] int GetDesc1(out DXGI_ADAPTER_DESC1 desc);
    }

    [ComImport, Guid("770aae78-f26f-4dba-a829-253c83d1b387"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDXGIFactory1
    {
        void SetPrivateData(); void SetPrivateDataInterface(); void GetPrivateData(); void GetParent();
        void EnumAdapters(); void MakeWindowAssociation(); void GetWindowAssociation(); void CreateSwapChain(); void CreateSoftwareAdapter();
        [PreserveSig] int EnumAdapters1(uint index, out IDXGIAdapter1 adapter);
    }

    sealed class GpuInfo { public string Key, Name; public ulong Vram; public uint LuidLow; public int LuidHigh; }

    static class Gpus
    {
        [DllImport("dxgi.dll")] static extern int CreateDXGIFactory1(ref Guid riid, out IDXGIFactory1 f);

        // Hardware adapters, discrete (most VRAM) first. Key matches the "luid_0x..._0x..." part of GPU Engine counters.
        public static List<GpuInfo> List()
        {
            var list = new List<GpuInfo>();
            try
            {
                Guid iid = typeof(IDXGIFactory1).GUID;
                IDXGIFactory1 f;
                if (CreateDXGIFactory1(ref iid, out f) != 0) return list;
                for (uint i = 0; ; i++)
                {
                    IDXGIAdapter1 a;
                    if (f.EnumAdapters1(i, out a) != 0) break;
                    DXGI_ADAPTER_DESC1 d;
                    if (a.GetDesc1(out d) == 0 && (d.Flags & 2) == 0)   // skip DXGI_ADAPTER_FLAG_SOFTWARE
                    {
                        string key = string.Format("luid_0x{0:X8}_0x{1:X8}", d.LuidHigh, d.LuidLow);
                        bool dup = false;
                        foreach (var g in list) if (g.Key == key) dup = true;
                        if (!dup) list.Add(new GpuInfo { Key = key, Name = d.Description, Vram = d.DedicatedVideoMemory.ToUInt64(), LuidLow = d.LuidLow, LuidHigh = d.LuidHigh });
                    }
                    Marshal.ReleaseComObject(a);
                }
                Marshal.ReleaseComObject(f);
            }
            catch { }
            list.Sort((x, y) => y.Vram.CompareTo(x.Vram));
            return list;
        }
    }

    // ------------------------------------------------------------------ PDH (perf counters, no .NET PerformanceCounter overhead)
    sealed class PdhQuery : IDisposable
    {
        [StructLayout(LayoutKind.Explicit, Size = 16)]
        struct FmtValue { [FieldOffset(0)] public uint CStatus; [FieldOffset(8)] public double Value; }

        [DllImport("pdh.dll", CharSet = CharSet.Unicode)] static extern uint PdhOpenQuery(string src, IntPtr user, out IntPtr q);
        [DllImport("pdh.dll", CharSet = CharSet.Unicode)] static extern uint PdhAddEnglishCounter(IntPtr q, string path, IntPtr user, out IntPtr c);
        [DllImport("pdh.dll")] static extern uint PdhCollectQueryData(IntPtr q);
        [DllImport("pdh.dll")] static extern uint PdhCloseQuery(IntPtr q);
        [DllImport("pdh.dll")] static extern uint PdhGetFormattedCounterValue(IntPtr c, uint fmt, out uint type, out FmtValue v);
        [DllImport("pdh.dll", CharSet = CharSet.Unicode)] static extern uint PdhGetFormattedCounterArray(IntPtr c, uint fmt, ref uint size, out uint count, IntPtr buf);

        const uint FMT = 0x200 | 0x8000;          // PDH_FMT_DOUBLE | PDH_FMT_NOCAP100
        const uint PDH_MORE_DATA = 0x800007D2;
        const int ITEM = 24;                      // sizeof(PDH_FMT_COUNTERVALUE_ITEM_W) on x86 and x64

        IntPtr q, buf;
        uint bufSize;

        public PdhQuery() { PdhOpenQuery(null, IntPtr.Zero, out q); }

        public IntPtr Add(string path)
        {
            IntPtr c;
            return (q != IntPtr.Zero && PdhAddEnglishCounter(q, path, IntPtr.Zero, out c) == 0) ? c : IntPtr.Zero;
        }

        public void Collect() { if (q != IntPtr.Zero) PdhCollectQueryData(q); }

        public double Value(IntPtr c)
        {
            if (c == IntPtr.Zero) return double.NaN;
            uint t; FmtValue v;
            if (PdhGetFormattedCounterValue(c, FMT, out t, out v) != 0 || v.CStatus > 1) return double.NaN;
            return v.Value;
        }

        // Fills the shared buffer with all instances of a wildcard counter; returns the count.
        public int Array(IntPtr c)
        {
            if (c == IntPtr.Zero) return 0;
            uint size = bufSize, count;
            uint r = PdhGetFormattedCounterArray(c, FMT, ref size, out count, buf);
            if (r == PDH_MORE_DATA)
            {
                if (buf != IntPtr.Zero) Marshal.FreeHGlobal(buf);
                bufSize = size + 8192;
                buf = Marshal.AllocHGlobal((int)bufSize);
                size = bufSize;
                r = PdhGetFormattedCounterArray(c, FMT, ref size, out count, buf);
            }
            return r == 0 ? (int)count : 0;
        }

        public string Name(int i) { return Marshal.PtrToStringUni(Marshal.ReadIntPtr(buf, i * ITEM)); }

        public double Item(int i)
        {
            if ((uint)Marshal.ReadInt32(buf, i * ITEM + 8) > 1) return double.NaN;
            return BitConverter.Int64BitsToDouble(Marshal.ReadInt64(buf, i * ITEM + 16));
        }

        public void Dispose()
        {
            if (q != IntPtr.Zero) { PdhCloseQuery(q); q = IntPtr.Zero; }
            if (buf != IntPtr.Zero) { Marshal.FreeHGlobal(buf); buf = IntPtr.Zero; }
        }
    }

    sealed class Sampler : IDisposable
    {
        readonly PdhQuery q = new PdhQuery();
        readonly IntPtr cpu, cores, gpu, disk, rx, tx;
        readonly Dictionary<string, double> gpuEngines = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
        readonly string[] netExclude;
        readonly bool wantRam;

        public double Cpu, Disk, Rx, Tx, Ram;
        public readonly double[] Cores;      // per logical processor
        public readonly List<GpuInfo> GpuList;
        public readonly double[] Gpu;        // per adapter, same order as GpuList

        public Sampler(ICollection<string> ids, bool perCore, string[] netExclude)
        {
            this.netExclude = netExclude;
            Cores = new double[0];
            GpuList = new List<GpuInfo>();
            if (ids.Contains("cpu"))
            {
                cpu = q.Add(@"\Processor Information(_Total)\% Processor Utility");   // what Task Manager shows
                if (cpu == IntPtr.Zero) cpu = q.Add(@"\Processor(_Total)\% Processor Time");
                if (perCore)
                {
                    cores = q.Add(@"\Processor Information(*)\% Processor Utility");
                    if (cores == IntPtr.Zero) cores = q.Add(@"\Processor(*)\% Processor Time");
                    if (cores != IntPtr.Zero) Cores = new double[Environment.ProcessorCount];
                }
            }
            if (ids.Contains("gpu"))
            {
                // Note: the GPU Engine counters are kept by the graphics kernel itself and turned out cheaper
                // than querying engines directly (D3DKMTQueryStatistics), which is slow on AMD drivers.
                gpu = q.Add(@"\GPU Engine(*)\Utilization Percentage");
                GpuList = Gpus.List();
                if (GpuList.Count == 0) GpuList.Add(new GpuInfo { Key = "", Name = "GPU" });   // fallback: all adapters combined
            }
            Gpu = new double[GpuList.Count];
            if (ids.Contains("disk")) disk = q.Add(@"\PhysicalDisk(*)\% Idle Time");
            if (ids.Contains("net"))
            {
                rx = q.Add(@"\Network Interface(*)\Bytes Received/sec");
                tx = q.Add(@"\Network Interface(*)\Bytes Sent/sec");
            }
            wantRam = ids.Contains("ram");
            q.Collect();
        }

        static double Clamp(double v) { return double.IsNaN(v) ? 0 : Math.Max(0, Math.Min(100, v)); }

        public void Sample()
        {
            q.Collect();
            if (cpu != IntPtr.Zero) Cpu = Clamp(q.Value(cpu));

            if (cores != IntPtr.Zero)
            {
                int n = q.Array(cores);
                for (int i = 0; i < n; i++)
                {
                    string name = q.Name(i);
                    if (name.IndexOf("_total", StringComparison.OrdinalIgnoreCase) >= 0) continue;
                    int group = 0, idx, comma = name.IndexOf(',');
                    if (comma >= 0) { int.TryParse(name.Substring(0, comma), out group); int.TryParse(name.Substring(comma + 1), out idx); }
                    else if (!int.TryParse(name, out idx)) continue;
                    int k = group * 64 + idx;
                    if (k >= 0 && k < Cores.Length) Cores[k] = Clamp(q.Item(i));
                }
            }

            if (gpu != IntPtr.Zero)
            {
                // Like Task Manager: sum each engine across processes, then each adapter shows its busiest engine.
                gpuEngines.Clear();
                int n = q.Array(gpu);
                for (int i = 0; i < n; i++)
                {
                    double v = q.Item(i);
                    if (double.IsNaN(v) || v <= 0) continue;
                    string name = q.Name(i);
                    int k = name.IndexOf("luid_", StringComparison.OrdinalIgnoreCase);
                    string key = k >= 0 ? name.Substring(k) : name;
                    double cur;
                    gpuEngines.TryGetValue(key, out cur);
                    gpuEngines[key] = cur + v;
                }
                for (int a = 0; a < Gpu.Length; a++) Gpu[a] = 0;
                foreach (var kv in gpuEngines)
                    for (int a = 0; a < Gpu.Length; a++)
                        if (kv.Key.StartsWith(GpuList[a].Key, StringComparison.OrdinalIgnoreCase))
                        {
                            if (kv.Value > Gpu[a]) Gpu[a] = kv.Value;
                            break;
                        }
                for (int a = 0; a < Gpu.Length; a++) Gpu[a] = Clamp(Gpu[a]);
            }

            if (disk != IntPtr.Zero)
            {
                // Busiest physical disk's active time.
                double minIdle = 100;
                int n = q.Array(disk);
                for (int i = 0; i < n; i++)
                {
                    if (q.Name(i) == "_Total") continue;
                    double v = q.Item(i);
                    if (!double.IsNaN(v) && v < minIdle) minIdle = v;
                }
                Disk = Clamp(100 - minIdle);
            }

            if (rx != IntPtr.Zero) Rx = SumNet(rx);
            if (tx != IntPtr.Zero) Tx = SumNet(tx);

            if (wantRam)
            {
                var m = new Native.MEMORYSTATUSEX();
                m.dwLength = (uint)Marshal.SizeOf(typeof(Native.MEMORYSTATUSEX));
                if (Native.GlobalMemoryStatusEx(ref m)) Ram = m.dwMemoryLoad;
            }
        }

        double SumNet(IntPtr c)
        {
            double sum = 0;
            int n = q.Array(c);
            for (int i = 0; i < n; i++)
            {
                double v = q.Item(i);
                if (double.IsNaN(v) || v <= 0) continue;
                if (netExclude.Length > 0)
                {
                    string name = q.Name(i);
                    bool skip = false;
                    foreach (string ex in netExclude)
                        if (name.IndexOf(ex, StringComparison.OrdinalIgnoreCase) >= 0) { skip = true; break; }
                    if (skip) continue;
                }
                sum += v;
            }
            return sum;
        }

        public void Dispose() { q.Dispose(); }
    }

    // ------------------------------------------------------------------ config
    sealed class Config
    {
        readonly Dictionary<string, string> v = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

        public static Config Load(string path)
        {
            var c = new Config();
            string sec = "";
            foreach (string raw in File.ReadAllLines(path))
            {
                string line = raw;
                int sc = line.IndexOf(';');
                if (sc >= 0) line = line.Substring(0, sc);
                line = line.Trim();
                if (line.Length == 0) continue;
                if (line.StartsWith("[") && line.EndsWith("]")) { sec = line.Substring(1, line.Length - 2).Trim(); continue; }
                int eq = line.IndexOf('=');
                if (eq <= 0) continue;
                c.v[sec + "." + line.Substring(0, eq).Trim()] = line.Substring(eq + 1).Trim();
            }
            return c;
        }

        public string Str(string key, string def) { string s; return v.TryGetValue(key, out s) ? s : def; }

        public double Num(string key, double def, double min, double max)
        {
            double d;
            if (!double.TryParse(Str(key, ""), NumberStyles.Float, CultureInfo.InvariantCulture, out d)) d = def;
            return Math.Max(min, Math.Min(max, d));
        }

        public int Int(string key, int def, int min, int max) { return (int)Math.Round(Num(key, def, min, max)); }

        public bool Bool(string key, bool def)
        {
            string s = Str(key, "").ToLowerInvariant();
            if (s == "true" || s == "yes" || s == "1" || s == "on") return true;
            if (s == "false" || s == "no" || s == "0" || s == "off") return false;
            return def;
        }

        public Color Col(string key, string def)
        {
            Color c;
            return TryColor(Str(key, def), out c) ? c : (TryColor(def, out c) ? c : Color.Empty);
        }

        public List<Color> Cols(string key, string def)
        {
            var list = new List<Color>();
            foreach (string s in Str(key, def).Split(','))
            {
                Color c;
                if (TryColor(s, out c)) list.Add(c);
            }
            if (list.Count == 0) foreach (string s in def.Split(',')) { Color c; if (TryColor(s, out c)) list.Add(c); }
            return list;
        }

        static bool TryColor(string s, out Color c)
        {
            c = Color.Empty;
            s = s.Trim();
            if (s.Equals("none", StringComparison.OrdinalIgnoreCase)) return true;
            if (s.StartsWith("#")) s = s.Substring(1);
            uint x;
            if (!uint.TryParse(s, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out x)) return false;
            if (s.Length == 6) { c = Color.FromArgb((int)(0xFF000000 | x)); return true; }
            if (s.Length == 8) { c = Color.FromArgb((int)x); return true; }
            return false;
        }
    }

    sealed class Look : IDisposable
    {
        public int Width, PadX, PadY, Gap, OffsetX, SampleMs, Samples, GridLines, FillAlpha, Style; // Style: 0 filled, 1 line, 2 bars
        public Color Background, GraphBg, Border, Grid, TextColor, ShadowColor;
        public float LineWidth, CoreLineWidth, Opacity;
        public bool Antialias, ShowLabels, ColoredValues, PerCore, NetBits, NetLog;
        public StringAlignment TextV;
        public Font Font;
        public string[] NetExclude, Order;
        public double NetMinScale;
        public Dictionary<string, string> Labels = new Dictionary<string, string>();
        public Color CpuColor, CoreFrom, CoreTo, DiskColor, RamColor, NetDown, NetUp;
        public List<Color> GpuColors;
        public string TbStyle;
        public Color TbColor;
        public bool TbNormalForShell, TbNormalForMax;
        public int TbRefreshMs;

        public static Look From(Config c)
        {
            var L = new Look();
            L.Width = c.Int("layout.width", 440, 40, 600);
            L.PadX = c.Int("layout.padding_x", 2, 0, 50);
            L.PadY = c.Int("layout.padding_y", 4, 0, 50);
            L.Gap = c.Int("layout.gap", 4, 0, 100);
            L.OffsetX = c.Int("layout.offset_x", 0, -2000, 2000);
            var order = new List<string>();
            foreach (string s in c.Str("layout.order", "cpu,gpu,disk,net").Split(','))
            {
                string id = s.Trim().ToLowerInvariant();
                if ((id == "cpu" || id == "gpu" || id == "disk" || id == "net" || id == "ram") && !order.Contains(id)) order.Add(id);
            }
            L.Order = order.ToArray();

            L.Background = c.Col("look.background", "none");
            L.GraphBg = c.Col("look.graph_background", "#121212");
            L.Border = c.Col("look.border", "#3A3A3A");
            L.Grid = c.Col("look.grid", "#2A2A2A");
            L.GridLines = c.Int("look.grid_lines", 3, 0, 20);
            L.Opacity = (float)c.Num("look.graph_opacity", 70, 0, 100) / 100f;
            string st = c.Str("look.style", "filled").ToLowerInvariant();
            L.Style = st == "line" ? 1 : st == "bars" ? 2 : 0;
            L.FillAlpha = c.Int("look.fill_alpha", 90, 0, 255);
            L.LineWidth = (float)c.Num("look.line_width", 1.5, 0.5, 10);
            L.Antialias = c.Bool("look.antialias", true);

            string fontName = c.Str("text.font", "Segoe UI");
            float fontSize = (float)c.Num("text.font_size", 7.5, 4, 40);
            var fs = c.Bool("text.bold", true) ? FontStyle.Bold : FontStyle.Regular;
            try { L.Font = new Font(fontName, fontSize, fs); } catch { L.Font = new Font("Segoe UI", fontSize, fs); }
            L.TextColor = c.Col("text.color", "#FFFFFF");
            L.ShadowColor = c.Col("text.shadow", "#E0000000");
            string tv = c.Str("text.position", "top").ToLowerInvariant();
            L.TextV = tv == "bottom" ? StringAlignment.Far : tv == "center" ? StringAlignment.Center : StringAlignment.Near;
            L.ShowLabels = c.Bool("text.show_labels", true);
            L.ColoredValues = c.Bool("text.colored_values", true);

            L.SampleMs = c.Int("timing.sample_ms", 1000, 250, 10000);
            int hist = c.Int("timing.history_seconds", 60, 5, 3600);
            L.Samples = Math.Max(2, Math.Min(2000, hist * 1000 / L.SampleMs));

            L.Labels["cpu"] = c.Str("cpu.label", "CPU");
            L.Labels["gpu"] = c.Str("gpu.label", "GPU");
            L.Labels["disk"] = c.Str("disk.label", "SSD");
            L.Labels["net"] = c.Str("net.label", "NET");
            L.Labels["ram"] = c.Str("ram.label", "RAM");

            L.CpuColor = c.Col("cpu.color", "#4FC3F7");
            L.PerCore = c.Bool("cpu.per_core", true);
            L.CoreFrom = c.Col("cpu.core_color_from", "#4FC3F7");
            L.CoreTo = c.Col("cpu.core_color_to", "#B388FF");
            L.CoreLineWidth = (float)c.Num("cpu.core_line_width", 1, 0.5, 10);
            L.GpuColors = c.Cols("gpu.colors", "#81C784,#FFF176,#4DB6AC,#F48FB1");
            L.DiskColor = c.Col("disk.color", "#FFB74D");
            L.RamColor = c.Col("ram.color", "#E57373");
            L.NetDown = c.Col("net.color", "#BA68C8");
            L.NetUp = c.Col("net.color_up", "#F06292");
            L.NetBits = c.Str("net.units", "bytes").ToLowerInvariant().StartsWith("bit");
            L.NetLog = c.Str("net.scale", "linear").ToLowerInvariant().StartsWith("log");
            L.NetMinScale = c.Num("net.min_scale_kb", 10, 0.1, 10000000) * 1024;
            var ex = new List<string>();
            foreach (string s in c.Str("net.exclude", "").Split(','))
                if (s.Trim().Length > 0) ex.Add(s.Trim());
            L.NetExclude = ex.ToArray();

            L.TbStyle = c.Str("taskbar.style", "normal");
            L.TbColor = c.Col("taskbar.color", "#00000000");
            L.TbNormalForShell = c.Bool("taskbar.normal_when_start_open", true);
            L.TbNormalForMax = c.Bool("taskbar.normal_when_maximized", true);
            L.TbRefreshMs = c.Int("taskbar.refresh_ms", 100, 20, 5000);
            return L;
        }

        public void Dispose() { if (Font != null) Font.Dispose(); }
    }

    // ------------------------------------------------------------------ data
    sealed class Series
    {
        public double[] Data;
        public Color Color;
        public bool Fill = true, Line = true;
        public float Width;
    }

    sealed class Meter
    {
        public string Id, Label;
        public readonly List<Series> Series = new List<Series>();
        public int Head, N;
        public bool IsRate;
        // Text shown at the right: one value per entry, optionally in its series' colour.
        public readonly List<string> Values = new List<string>();
        public readonly List<Color> ValueColors = new List<Color>();

        public Series Add(Color c, float width)
        {
            var s = new Series { Data = new double[N], Color = c, Width = width };
            Series.Add(s);
            return s;
        }
        public void Set(int i, double v) { if (i < Series.Count) Series[i].Data[Head] = v; }
        public void Advance() { Head = (Head + 1) % N; }
    }

    // ------------------------------------------------------------------ the docked window (per-pixel alpha, layered child)
    sealed class MeterForm : Form
    {
        readonly App app;
        readonly ContextMenuStrip menu = new ContextMenuStrip();
        readonly ToolStripMenuItem autoStart = new ToolStripMenuItem("Start with Windows");
        readonly StringFormat measure = (StringFormat)StringFormat.GenericTypographic.Clone();
        PointF[] poly = new PointF[0], line = new PointF[0];
        Bitmap bmp;
        bool warned;

        public MeterForm(App app)
        {
            this.app = app;
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            StartPosition = FormStartPosition.Manual;
            Location = new Point(-32000, -32000);
            Size = new Size(1, 1);
            measure.FormatFlags |= StringFormatFlags.MeasureTrailingSpaces | StringFormatFlags.NoWrap;

            menu.Items.Add("Edit look (Glassbar.ini)", null, (s, e) => app.EditConfig());
            menu.Items.Add("Reload config", null, (s, e) => app.LoadConfig());
            autoStart.Click += (s, e) => App.SetAutoStart(!autoStart.Checked);
            menu.Items.Add(autoStart);
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add("Task Manager", null, (s, e) => App.OpenTaskManager());
            menu.Items.Add("Exit", null, (s, e) => app.Quit());
            menu.Opening += (s, e) => autoStart.Checked = App.IsAutoStart();
            menu.Opened += (s, e) => MenuOpen = true;
            menu.Closed += (s, e) => MenuOpen = false;
        }

        protected override CreateParams CreateParams
        {
            get
            {
                var cp = base.CreateParams;
                cp.ExStyle |= Native.WS_EX_TOOLWINDOW | Native.WS_EX_NOACTIVATE | Native.WS_EX_LAYERED;
                return cp;
            }
        }

        protected override bool ShowWithoutActivation { get { return true; } }
        protected override void OnPaintBackground(PaintEventArgs e) { }
        protected override void OnPaint(PaintEventArgs e) { }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            if (e.Button == MouseButtons.Right) ShowMenu(Cursor.Position);
        }

        public volatile bool MenuOpen;
        public Rectangle MenuBounds { get { return menu.Bounds; } }
        public void CloseMenu() { if (MenuOpen) menu.Close(ToolStripDropDownCloseReason.AppClicked); }

        public void ShowMenu(Point p)
        {
            menu.Show(p);
            Native.SetForegroundWindow(menu.Handle);   // active menu = closes on Esc or a click elsewhere
        }

        protected override void OnMouseDoubleClick(MouseEventArgs e)
        {
            base.OnMouseDoubleClick(e);
            if (e.Button == MouseButtons.Left) App.OpenTaskManager();
        }

        public void Render(int w, int h)
        {
            if (w <= 0 || h <= 0 || !IsHandleCreated) return;
            if (bmp == null || bmp.Width != w || bmp.Height != h)
            {
                if (bmp != null) bmp.Dispose();
                bmp = new Bitmap(w, h, PixelFormat.Format32bppPArgb);
            }
            using (var g = Graphics.FromImage(bmp)) Draw(g, w, h);
            Present();
        }

        void Present()
        {
            IntPtr screen = Native.GetDC(IntPtr.Zero);
            IntPtr mem = Native.CreateCompatibleDC(screen);
            IntPtr hb = bmp.GetHbitmap(Color.FromArgb(0));
            IntPtr old = Native.SelectObject(mem, hb);
            try
            {
                var size = new Native.SIZE { cx = bmp.Width, cy = bmp.Height };
                var src = new Native.POINT();
                var blend = new Native.BLENDFUNCTION { BlendOp = 0, BlendFlags = 0, SourceConstantAlpha = 255, AlphaFormat = 1 };
                if (!Native.UpdateLayeredWindow(Handle, screen, IntPtr.Zero, ref size, mem, ref src, 0, ref blend, 2) && !warned)
                {
                    warned = true;
                    app.Log(new Win32Exception(Marshal.GetLastWin32Error(), "UpdateLayeredWindow failed"));
                }
            }
            finally
            {
                Native.SelectObject(mem, old);
                Native.DeleteObject(hb);
                Native.DeleteDC(mem);
                Native.ReleaseDC(IntPtr.Zero, screen);
            }
        }

        Color Op(Color c) { return Color.FromArgb((int)(c.A * app.Look.Opacity), c); }

        void Draw(Graphics g, int width, int height)
        {
            var L = app.Look;
            g.Clear(L.Background.A > 0 ? L.Background : Color.Transparent);
            var meters = app.Meters;
            int n = meters.Count;
            if (n == 0) return;
            g.SmoothingMode = L.Antialias ? SmoothingMode.AntiAlias : SmoothingMode.None;
            g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;   // ClearType can't blend onto transparency

            float w = (width - 2 * L.PadX - L.Gap * (n - 1)) / (float)n;
            int h = height - 2 * L.PadY;
            if (w < 4 || h < 4) return;
            for (int i = 0; i < n; i++)
            {
                int x0 = (int)Math.Round(L.PadX + i * (w + L.Gap));
                int x1 = (int)Math.Round(L.PadX + i * (w + L.Gap) + w);
                DrawMeter(g, new Rectangle(x0, L.PadY, x1 - x0, h), meters[i], L);
            }
        }

        void DrawMeter(Graphics g, Rectangle r, Meter m, Look L)
        {
            if (L.GraphBg.A > 0) using (var b = new SolidBrush(Op(L.GraphBg))) g.FillRectangle(b, r);
            if (L.GridLines > 0 && L.Grid.A > 0)
                using (var p = new Pen(Op(L.Grid)))
                    for (int j = 1; j <= L.GridLines; j++)
                    {
                        int y = r.Top + r.Height * j / (L.GridLines + 1);
                        g.DrawLine(p, r.Left, y, r.Right - 1, y);
                    }

            double scale = 100;
            if (m.IsRate)
            {
                scale = L.NetMinScale;   // autoscale to the highest value in the visible history
                foreach (var s in m.Series) foreach (double v in s.Data) if (v > scale) scale = v;
            }

            g.SetClip(r);
            foreach (var s in m.Series) DrawSeries(g, r, s, m, scale, L);
            g.ResetClip();

            if (L.Border.A > 0)
                using (var p = new Pen(Op(L.Border))) g.DrawRectangle(p, r.Left, r.Top, r.Width - 1, r.Height - 1);

            DrawText(g, r, m, L);
        }

        void DrawSeries(Graphics g, Rectangle r, Series s, Meter m, double scale, Look L)
        {
            int n = m.N;
            if (line.Length != n) { line = new PointF[n]; poly = new PointF[n + 2]; }
            float dx = (r.Width - 1) / (float)(n - 1);
            float bottom = r.Bottom - 1, span = r.Height - 2;
            bool log = m.IsRate && L.NetLog;
            double logMax = Math.Log10(1 + scale / 1024);
            for (int i = 0; i < n; i++)
            {
                double v = s.Data[(m.Head + i) % n];
                double f = log ? Math.Log10(1 + Math.Max(0, v) / 1024) / logMax : v / scale;
                f = Math.Max(0, Math.Min(1, f));
                line[i] = new PointF(r.Left + i * dx, bottom - (float)f * span);
            }

            Color c = Op(s.Color);
            if (L.Style == 2)
            {
                if (!s.Fill && !s.Line) return;
                using (var b = new SolidBrush(s.Line ? c : Color.FromArgb(L.FillAlpha * c.A / 255, c)))
                {
                    var old = g.SmoothingMode;
                    g.SmoothingMode = SmoothingMode.None;
                    for (int i = 0; i < n; i++)
                        if (line[i].Y < bottom) g.FillRectangle(b, line[i].X, line[i].Y, Math.Max(1f, dx - 0.5f), bottom - line[i].Y + 1);
                    g.SmoothingMode = old;
                }
                return;
            }
            if (s.Fill && L.Style == 0 && L.FillAlpha > 0)
            {
                System.Array.Copy(line, poly, n);
                poly[n] = new PointF(line[n - 1].X, bottom + 1);
                poly[n + 1] = new PointF(line[0].X, bottom + 1);
                using (var b = new SolidBrush(Color.FromArgb(L.FillAlpha * c.A / 255, c))) g.FillPolygon(b, poly);
            }
            if (s.Line)
                using (var p = new Pen(c, s.Width)) { p.LineJoin = LineJoin.Round; g.DrawLines(p, line); }
        }

        void DrawText(Graphics g, Rectangle r, Meter m, Look L)
        {
            var font = L.Font;
            const float space = 3;
            float[] widths = new float[m.Values.Count];
            float total = 0, th = font.GetHeight(g);
            for (int i = 0; i < widths.Length; i++)
            {
                widths[i] = g.MeasureString(m.Values[i], font, PointF.Empty, measure).Width;
                total += widths[i] + (i > 0 ? space : 0);
            }
            float y = L.TextV == StringAlignment.Near ? r.Top + 1
                    : L.TextV == StringAlignment.Far ? r.Bottom - th - 1
                    : r.Top + (r.Height - th) / 2;
            float x = r.Right - 3 - total;
            for (int i = 0; i < widths.Length; i++)
            {
                Color c = L.ColoredValues && m.ValueColors[i].A > 0 ? Lighten(m.ValueColors[i]) : L.TextColor;
                Label(g, m.Values[i], x, y, c, L);
                x += widths[i] + space;
            }
            if (L.ShowLabels && !string.IsNullOrEmpty(m.Label))
            {
                float lw = g.MeasureString(m.Label, font, PointF.Empty, measure).Width;
                if (r.Left + 3 + lw + space <= r.Right - 3 - total) Label(g, m.Label, r.Left + 3, y, L.TextColor, L);
            }
        }

        static Color Lighten(Color c)   // series colours a bit brighter so the numbers stay readable
        {
            return Color.FromArgb(255, c.R + (255 - c.R) / 3, c.G + (255 - c.G) / 3, c.B + (255 - c.B) / 3);
        }

        void Label(Graphics g, string s, float x, float y, Color c, Look L)
        {
            if (L.ShadowColor.A > 0)
                using (var b = new SolidBrush(L.ShadowColor)) g.DrawString(s, L.Font, b, x + 1, y + 1, measure);
            using (var b = new SolidBrush(c)) g.DrawString(s, L.Font, b, x, y, measure);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing) { menu.Dispose(); measure.Dispose(); if (bmp != null) bmp.Dispose(); }
            base.Dispose(disposing);
        }
    }

    // ------------------------------------------------------------------ taskbar transparency (replaces TranslucentTB)
    sealed class TaskbarStyler : IDisposable
    {
        [StructLayout(LayoutKind.Sequential)] struct AccentPolicy { public int State, Flags, Color, AnimationId; }
        [StructLayout(LayoutKind.Sequential)] struct WinCompAttrData { public int Attrib; public IntPtr Data; public int Size; }
        [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public int Size; public Native.RECT Monitor, Work; public int Flags; }
        delegate void WinEventProc(IntPtr hook, uint ev, IntPtr hwnd, int obj, int child, uint thread, uint time);
        delegate bool EnumProc(IntPtr h, IntPtr l);

        [DllImport("user32.dll")] static extern bool SetWindowCompositionAttribute(IntPtr h, ref WinCompAttrData d);
        [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint min, uint max, IntPtr mod, WinEventProc proc, uint pid, uint tid, uint flags);
        [DllImport("user32.dll")] static extern bool UnhookWinEvent(IntPtr hook);
        [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder sb, int max);
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
        [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr l);
        [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
        [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
        [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
        [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr mon, ref MonitorInfo mi);
        [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int val, int size);

        const int WCA_ACCENT_POLICY = 19, GWL_EXSTYLE = -20, DWMWA_CLOAKED = 14;
        const uint WM_THEMECHANGED = 0x031A, MONITOR_DEFAULTTONEAREST = 2;

        readonly WinEventProc proc;        // keep delegates alive while hooked
        readonly EnumProc enumProc;
        readonly IntPtr hook;
        readonly System.Text.StringBuilder cls = new System.Text.StringBuilder(64);
        readonly List<IntPtr> bars = new List<IntPtr>();
        readonly HashSet<IntPtr> applied = new HashSet<IntPtr>();       // taskbars currently wearing our style
        readonly HashSet<IntPtr> busyMonitors = new HashSet<IntPtr>();  // monitors with a maximised/fullscreen window
        int state = -1, color;             // -1 = normal (leave explorer alone)
        bool normalForShell, normalForMax, shellOpen, scanDue = true;
        int ticks;
        public IntPtr Ignore;              // our own meter window

        public TaskbarStyler()
        {
            proc = OnWinEvent;
            enumProc = OnEnumWindow;
            // foreground changes, move/resize end, minimise/restore: the moments explorer resets its look
            // and when maximised windows come and go
            hook = SetWinEventHook(0x0003, 0x0017, IntPtr.Zero, proc, 0, 0, 0 /* WINEVENT_OUTOFCONTEXT */);
        }

        public void Configure(string style, Color c, bool normalWhenShellOpen, bool normalWhenMaximized)
        {
            int s;
            switch (style.ToLowerInvariant())
            {
                case "clear": s = 2; c = Color.FromArgb(0, 0, 0, 0); break;
                case "tint": s = 2; break;                                    // transparent gradient with colour
                case "opaque": s = 1; c = Color.FromArgb(255, c); break;
                case "blur": s = 3; break;
                case "acrylic": s = 4; if (c.A == 0) c = Color.FromArgb(1, c); break;   // alpha 0 glitches on acrylic
                default: s = -1; break;                                        // normal
            }
            state = s;
            color = (c.A << 24) | (c.B << 16) | (c.G << 8) | c.R;   // ABGR
            normalForShell = normalWhenShellOpen;
            normalForMax = normalWhenMaximized;
            foreach (IntPtr b in new List<IntPtr>(applied)) Restore(b);  // start clean with the new style
            scanDue = true;
            Apply();
        }

        void OnWinEvent(IntPtr h, uint ev, IntPtr hwnd, int obj, int child, uint thread, uint time)
        {
            try
            {
                if (ev == 0x0003) shellOpen = IsShellUi(GetForegroundWindow());
                scanDue = true;
                Apply();
            }
            catch { }
        }

        // Start menu, Search and Task View: show the normal taskbar while they are open (like TranslucentTB).
        bool IsShellUi(IntPtr w)
        {
            if (w == IntPtr.Zero) return false;
            string c = ClassOf(w);
            if (c == "MultitaskingViewFrame") return true;
            if (c != "Windows.UI.Core.CoreWindow") return false;
            uint pid;
            GetWindowThreadProcessId(w, out pid);
            try
            {
                using (var p = Process.GetProcessById((int)pid))
                {
                    string n = p.ProcessName;
                    return n.StartsWith("StartMenuExperienceHost", StringComparison.OrdinalIgnoreCase)
                        || n.StartsWith("Search", StringComparison.OrdinalIgnoreCase)
                        || n.StartsWith("ShellExperienceHost", StringComparison.OrdinalIgnoreCase);
                }
            }
            catch { return false; }
        }

        string ClassOf(IntPtr w)
        {
            cls.Length = 0;
            GetClassName(w, cls, cls.Capacity);
            return cls.ToString();
        }

        // Which monitors have a maximised or fullscreen window on them right now.
        void ScanMaximized()
        {
            scanDue = false;
            busyMonitors.Clear();
            if (normalForMax) EnumWindows(enumProc, IntPtr.Zero);
        }

        bool OnEnumWindow(IntPtr w, IntPtr l)
        {
            if (w == Ignore || !IsWindowVisible(w) || IsIconic(w)) return true;
            if ((Native.GetWindowLong(w, GWL_EXSTYLE) & Native.WS_EX_TOOLWINDOW) != 0) return true;
            int cloaked;
            if (DwmGetWindowAttribute(w, DWMWA_CLOAKED, out cloaked, 4) == 0 && cloaked != 0) return true;  // hidden UWP / other desktop
            string c = ClassOf(w);
            if (c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") return true;

            IntPtr mon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
            bool busy = IsZoomed(w);
            if (!busy)
            {
                var mi = new MonitorInfo { Size = Marshal.SizeOf(typeof(MonitorInfo)) };
                Native.RECT r;
                if (GetMonitorInfo(mon, ref mi) && Native.GetWindowRect(w, out r))
                    busy = r.Left <= mi.Monitor.Left && r.Top <= mi.Monitor.Top && r.Right >= mi.Monitor.Right && r.Bottom >= mi.Monitor.Bottom;
            }
            if (busy) busyMonitors.Add(mon);
            return true;
        }

        void FindBars()
        {
            bars.Clear();
            IntPtr main = Native.FindWindow("Shell_TrayWnd", null);
            if (main != IntPtr.Zero) bars.Add(main);
            IntPtr sec = IntPtr.Zero;
            while ((sec = Native.FindWindowEx(IntPtr.Zero, sec, "Shell_SecondaryTrayWnd", null)) != IntPtr.Zero) bars.Add(sec);
        }

        public void Apply()
        {
            if (state < 0 && applied.Count == 0) return;
            if (scanDue || ++ticks % 10 == 0) ScanMaximized();   // also catch maximise-button clicks within ~1s
            FindBars();
            applied.RemoveWhere(b => !Native.IsWindow(b));

            var policy = new AccentPolicy { State = state, Flags = 2, Color = color };
            int size = Marshal.SizeOf(typeof(AccentPolicy));
            IntPtr mem = Marshal.AllocHGlobal(size);
            try
            {
                Marshal.StructureToPtr(policy, mem, false);
                var data = new WinCompAttrData { Attrib = WCA_ACCENT_POLICY, Data = mem, Size = size };
                foreach (IntPtr b in bars)
                {
                    bool want = state >= 0 && !(normalForShell && shellOpen)
                                && !busyMonitors.Contains(MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST));
                    if (want) { SetWindowCompositionAttribute(b, ref data); applied.Add(b); }
                    else if (applied.Contains(b)) Restore(b);
                }
            }
            finally { Marshal.FreeHGlobal(mem); }
        }

        // Hand a taskbar back to explorer's own look.
        void Restore(IntPtr b)
        {
            applied.Remove(b);
            PostMessage(b, WM_THEMECHANGED, IntPtr.Zero, IntPtr.Zero);
        }

        public void Dispose()
        {
            if (hook != IntPtr.Zero) UnhookWinEvent(hook);
            foreach (IntPtr b in new List<IntPtr>(applied)) Restore(b);
        }
    }

    // ------------------------------------------------------------------ app: sampling, config, taskbar docking
    sealed class App : ApplicationContext
    {
        public Look Look;
        public List<Meter> Meters = new List<Meter>();

        readonly string cfgPath, logPath;
        readonly System.Windows.Forms.Timer layoutTimer = new System.Windows.Forms.Timer();
        readonly System.Windows.Forms.Timer sampleTimer = new System.Windows.Forms.Timer();
        readonly System.Windows.Forms.Timer styleTimer = new System.Windows.Forms.Timer();
        readonly TaskbarStyler styler = new TaskbarStyler();
        DateTime cfgTime;
        Sampler sampler;
        MeterForm form;
        IntPtr formHwnd, hTaskbar, hBar, hMin;
        Native.RECT placed;
        int ticks;

        public App()
        {
            string dir = AppDomain.CurrentDomain.BaseDirectory;
            cfgPath = Path.Combine(dir, "Glassbar.ini");
            logPath = Path.Combine(dir, "Glassbar.log");
            if (!File.Exists(cfgPath)) File.WriteAllText(cfgPath, DefaultIni);
            LoadConfig();
            if (Look == null) { Look = Look.From(new Config()); RebuildMeters(); }

            layoutTimer.Interval = 100;
            layoutTimer.Tick += (s, e) => Guard(OnLayoutTick);
            sampleTimer.Tick += (s, e) => Guard(OnSample);
            styleTimer.Tick += (s, e) => Guard(styler.Apply);   // explorer keeps resetting its look; put ours back
            styleTimer.Start();
            layoutTimer.Start();
            sampleTimer.Start();
            Guard(OnLayoutTick);
        }

        void Guard(Action a) { try { a(); } catch (Exception ex) { Log(ex); } }

        public void Log(Exception ex)
        {
            try { File.AppendAllText(logPath, DateTime.Now.ToString("s") + " " + ex + Environment.NewLine); } catch { }
        }

        public void LoadConfig()
        {
            try
            {
                var t = File.GetLastWriteTimeUtc(cfgPath);
                var c = Config.Load(cfgPath);
                cfgTime = t;
                var old = Look;
                Look = Look.From(c);
                RebuildMeters();
                if (old != null) old.Dispose();
                sampleTimer.Interval = Look.SampleMs;
                styleTimer.Interval = Look.TbRefreshMs;
                styler.Configure(Look.TbStyle, Look.TbColor, Look.TbNormalForShell, Look.TbNormalForMax);
                placed = new Native.RECT();          // force re-layout + redraw
            }
            catch (IOException) { }                   // file mid-save, retry next tick
        }

        void RebuildMeters()
        {
            if (sampler != null) sampler.Dispose();
            sampler = new Sampler(Look.Order, Look.PerCore, Look.NetExclude);
            var L = Look;
            var oldById = new Dictionary<string, Meter>();
            foreach (var m in Meters) oldById[m.Id] = m;

            var list = new List<Meter>();
            foreach (string id in L.Order)
            {
                var m = new Meter { Id = id, Label = L.Labels[id], N = L.Samples };
                switch (id)
                {
                    case "cpu":
                        var total = m.Add(L.CpuColor, L.LineWidth);
                        int cores = sampler.Cores.Length;
                        if (cores > 0) total.Line = false;                    // total = shaded area, cores = lines
                        for (int i = 0; i < cores; i++)
                        {
                            var s = m.Add(Lerp(L.CoreFrom, L.CoreTo, cores > 1 ? i / (float)(cores - 1) : 0), L.CoreLineWidth);
                            s.Fill = false;
                        }
                        break;
                    case "gpu":
                        for (int i = 0; i < sampler.GpuList.Count; i++) m.Add(L.GpuColors[i % L.GpuColors.Count], L.LineWidth);
                        break;
                    case "disk": m.Add(L.DiskColor, L.LineWidth); break;
                    case "ram": m.Add(L.RamColor, L.LineWidth); break;
                    case "net":
                        m.IsRate = true;
                        m.Add(L.NetDown, L.LineWidth);
                        m.Add(L.NetUp, L.LineWidth);
                        break;
                }
                // keep history across config reloads when the shape is unchanged
                Meter prev;
                if (oldById.TryGetValue(id, out prev) && prev.N == m.N && prev.Series.Count == m.Series.Count)
                {
                    for (int i = 0; i < m.Series.Count; i++) m.Series[i].Data = prev.Series[i].Data;
                    m.Head = prev.Head;
                    m.Values.AddRange(prev.Values);
                    m.ValueColors.AddRange(prev.ValueColors);
                }
                list.Add(m);
            }
            Meters = list;
        }

        static Color Lerp(Color a, Color b, float t)
        {
            return Color.FromArgb((int)(a.A + (b.A - a.A) * t), (int)(a.R + (b.R - a.R) * t),
                                  (int)(a.G + (b.G - a.G) * t), (int)(a.B + (b.B - a.B) * t));
        }

        static string Pct(double v) { return Math.Round(v).ToString(CultureInfo.InvariantCulture) + "%"; }

        void OnSample()
        {
            sampler.Sample();
            var L = Look;
            foreach (var m in Meters)
            {
                m.Values.Clear();
                m.ValueColors.Clear();
                switch (m.Id)
                {
                    case "cpu":
                        m.Set(0, sampler.Cpu);
                        for (int i = 0; i < sampler.Cores.Length; i++) m.Set(i + 1, sampler.Cores[i]);
                        m.Values.Add(Pct(sampler.Cpu)); m.ValueColors.Add(Color.Empty);
                        break;
                    case "gpu":
                        for (int i = 0; i < sampler.Gpu.Length; i++)
                        {
                            m.Set(i, sampler.Gpu[i]);
                            m.Values.Add(Pct(sampler.Gpu[i]));
                            m.ValueColors.Add(sampler.Gpu.Length > 1 ? m.Series[i].Color : Color.Empty);
                        }
                        break;
                    case "disk":
                        m.Set(0, sampler.Disk);
                        m.Values.Add(Pct(sampler.Disk)); m.ValueColors.Add(Color.Empty);
                        break;
                    case "ram":
                        m.Set(0, sampler.Ram);
                        m.Values.Add(Pct(sampler.Ram)); m.ValueColors.Add(Color.Empty);
                        break;
                    case "net":
                        m.Set(0, sampler.Rx);
                        m.Set(1, sampler.Tx);
                        m.Values.Add("\u2193" + Rate(sampler.Rx, L.NetBits)); m.ValueColors.Add(m.Series[0].Color);
                        m.Values.Add("\u2191" + Rate(sampler.Tx, L.NetBits)); m.ValueColors.Add(m.Series[1].Color);
                        break;
                }
                m.Advance();
            }
            Redraw();
        }

        static string Rate(double bytesPerSec, bool bits)
        {
            double v = bits ? bytesPerSec * 8 / 1000 : bytesPerSec / 1024;   // K
            var ci = CultureInfo.InvariantCulture;
            if (v < 1000) return v.ToString("0", ci) + "K";
            v /= bits ? 1000 : 1024;
            if (v < 10) return v.ToString("0.0", ci) + "M";
            if (v < 1000) return v.ToString("0", ci) + "M";
            return (v / (bits ? 1000 : 1024)).ToString("0.0", ci) + "G";
        }

        void Redraw()
        {
            if (form != null && !form.IsDisposed && placed.Right > placed.Left)
                form.Render(placed.Right - placed.Left, placed.Bottom - placed.Top);
        }

        void OnLayoutTick()
        {
            if (++ticks % 10 == 0)
            {
                try { if (File.GetLastWriteTimeUtc(cfgPath) != cfgTime) LoadConfig(); } catch { }
            }
            EnsureDocked();
            UpdateMouseHook();
        }

        void EnsureDocked()
        {
            IntPtr tb = Native.FindWindow("Shell_TrayWnd", null);
            if (tb == IntPtr.Zero) return;                     // explorer restarting

            bool ok = form != null && !form.IsDisposed && Native.IsWindow(formHwnd) && Native.GetParent(formHwnd) == tb
                      && Native.IsWindow(hMin);
            if (!ok)
            {
                if (form != null) { try { form.Dispose(); } catch { } form = null; }
                hBar = Native.FindWindowEx(tb, IntPtr.Zero, "ReBarWindow32", null);
                hMin = hBar == IntPtr.Zero ? IntPtr.Zero : Native.FindWindowEx(hBar, IntPtr.Zero, "MSTaskSwWClass", null);
                if (hMin == IntPtr.Zero) return;
                hTaskbar = tb;
                form = new MeterForm(this);
                form.Show();
                formHwnd = form.Handle;
                styler.Ignore = formHwnd;
                int st = Native.GetWindowLong(formHwnd, Native.GWL_STYLE);
                Native.SetWindowLong(formHwnd, Native.GWL_STYLE, (st & ~Native.WS_POPUP) | Native.WS_CHILD);
                Native.SetParent(formHwnd, tb);
                placed = new Native.RECT();
            }

            Native.RECT rTb, rBar, rMin;
            Native.GetWindowRect(hTaskbar, out rTb);
            Native.GetWindowRect(hBar, out rBar);
            Native.GetWindowRect(hMin, out rMin);

            if (rTb.Right - rTb.Left <= rTb.Bottom - rTb.Top)
            {   // vertical taskbar: not supported, step aside
                Native.ShowWindow(formHwnd, 0);
                placed = new Native.RECT();
                return;
            }

            // Shrink the task-button strip so there is a gap between it and the tray, then sit in the gap.
            int full = rBar.Right - rMin.Left;
            int want = Math.Min(Look.Width, Math.Max(0, full - 100));
            int taskW = full - want;
            if (rMin.Right - rMin.Left != taskW)
                Native.MoveWindow(hMin, rMin.Left - rBar.Left, rMin.Top - rBar.Top, taskW, rMin.Bottom - rMin.Top, true);

            var p = new Native.POINT { X = rMin.Left + taskW, Y = rBar.Top };
            Native.ScreenToClient(hTaskbar, ref p);
            var r = new Native.RECT { Left = p.X + Look.OffsetX, Top = p.Y, Right = p.X + Look.OffsetX + want, Bottom = p.Y + (rBar.Bottom - rBar.Top) };
            if (r.Left != placed.Left || r.Top != placed.Top || r.Right != placed.Right || r.Bottom != placed.Bottom)
            {
                Native.SetWindowPos(formHwnd, IntPtr.Zero, r.Left, r.Top, r.Right - r.Left, r.Bottom - r.Top,
                                    Native.SWP_NOZORDER | Native.SWP_NOACTIVATE | Native.SWP_SHOWWINDOW);
                placed = r;
                Redraw();
            }
        }

        void RestoreTaskbar()
        {
            if (!Native.IsWindow(hMin) || !Native.IsWindow(hBar)) return;
            Native.RECT rBar, rMin;
            Native.GetWindowRect(hBar, out rBar);
            Native.GetWindowRect(hMin, out rMin);
            Native.MoveWindow(hMin, rMin.Left - rBar.Left, rMin.Top - rBar.Top, rBar.Right - rMin.Left, rMin.Bottom - rMin.Top, true);
        }

        // ---- mouse: Windows doesn't hit-test layered child windows, so clicks would fall through to
        // the taskbar. While the cursor is over the graphs we watch the mouse with a low-level hook,
        // take right-clicks / double-clicks for ourselves, and unhook again as soon as it leaves.
        delegate IntPtr MouseProc(int code, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, MouseProc proc, IntPtr mod, uint tid);
        [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr h);
        [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr h, int code, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern bool GetCursorPos(out Native.POINT p);
        [DllImport("user32.dll")] static extern uint GetDoubleClickTime();
        [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string name);

        MouseProc mouseProc;
        IntPtr mouseHook;
        int lastLeftUp;

        bool OverMeter(int x, int y)
        {
            if (form == null || form.IsDisposed || !Native.IsWindow(formHwnd) || placed.Right <= placed.Left) return false;
            Native.RECT r;
            return Native.GetWindowRect(formHwnd, out r) && x >= r.Left && x < r.Right && y >= r.Top && y < r.Bottom;
        }

        void UpdateMouseHook()
        {
            Native.POINT p;
            bool over = (GetCursorPos(out p) && OverMeter(p.X, p.Y)) || (form != null && !form.IsDisposed && form.MenuOpen);
            if (over && mouseHook == IntPtr.Zero)
            {
                if (mouseProc == null) mouseProc = OnMouse;
                mouseHook = SetWindowsHookEx(14 /* WH_MOUSE_LL */, mouseProc, GetModuleHandle(null), 0);
            }
            else if (!over && mouseHook != IntPtr.Zero) RemoveMouseHook();
        }

        void RemoveMouseHook()
        {
            if (mouseHook != IntPtr.Zero) { UnhookWindowsHookEx(mouseHook); mouseHook = IntPtr.Zero; }
        }

        IntPtr OnMouse(int code, IntPtr wParam, IntPtr lParam)
        {
            if (code >= 0)
            {
                int x = Marshal.ReadInt32(lParam, 0), y = Marshal.ReadInt32(lParam, 4);
                int msg = wParam.ToInt32();
                if (form != null && form.MenuOpen && (msg == 0x201 || msg == 0x204 || msg == 0x207)
                    && !form.MenuBounds.Contains(x, y))
                {   // click outside the open menu: close it (the click still goes where it was aimed)
                    var f = form;
                    f.BeginInvoke(new Action(f.CloseMenu));
                    if (!OverMeter(x, y)) return CallNextHookEx(mouseHook, code, wParam, lParam);
                }
                if (msg >= 0x201 && msg <= 0x206 && OverMeter(x, y))
                {
                    if (msg == 0x205)                                     // right button up: our menu
                    {
                        var pt = new Point(x, y);
                        form.BeginInvoke(new Action(() => { if (form != null && !form.IsDisposed) form.ShowMenu(pt); }));
                    }
                    else if (msg == 0x202)                                // left up: double-click = Task Manager
                    {
                        int now = Environment.TickCount;
                        if (now - lastLeftUp <= GetDoubleClickTime()) { lastLeftUp = 0; OpenTaskManager(); }
                        else lastLeftUp = now;
                    }
                    return (IntPtr)1;                                     // swallow so the taskbar doesn't react
                }
            }
            return CallNextHookEx(mouseHook, code, wParam, lParam);
        }

        public void Quit()
        {
            RemoveMouseHook();
            layoutTimer.Stop();
            sampleTimer.Stop();
            styleTimer.Stop();
            try { styler.Dispose(); } catch { }
            try { RestoreTaskbar(); } catch { }
            if (form != null) { try { form.Dispose(); } catch { } }
            if (sampler != null) sampler.Dispose();
            ExitThread();
        }

        public void EditConfig() { try { Process.Start("notepad.exe", "\"" + cfgPath + "\""); } catch (Exception ex) { Log(ex); } }

        public static void OpenTaskManager() { try { Process.Start("taskmgr.exe"); } catch { } }

        const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";

        public static bool IsAutoStart()
        {
            using (var k = Registry.CurrentUser.OpenSubKey(RunKey))
                return k != null && k.GetValue("Glassbar") != null;
        }

        public static void SetAutoStart(bool on)
        {
            using (var k = Registry.CurrentUser.CreateSubKey(RunKey))
            {
                if (on) k.SetValue("Glassbar", "\"" + Application.ExecutablePath + "\"");
                else k.DeleteValue("Glassbar", false);
            }
        }

        const string DefaultIni =
@"; Glassbar look & feel. Save this file and the meter updates within a second.
; Colours are #RRGGBB or #AARRGGBB (AA = opacity, 00 clear .. FF solid), or none.
; Anything after a semicolon is a comment.

[taskbar]
style                  = clear      ; normal (leave Windows' look) | clear | tint | blur | acrylic | opaque
color                  = #00000000  ; #AARRGGBB tint for tint / blur / acrylic / opaque
normal_when_start_open = true       ; normal taskbar while Start, Search or Task View is open
normal_when_maximized  = true       ; normal taskbar while a maximised or fullscreen window is on that screen
refresh_ms             = 100        ; how quickly to re-apply when Windows resets it

[layout]
width      = 440        ; total width in pixels (max 600)
order      = cpu,gpu,disk,net   ; which graphs, left to right. Also available: ram
gap        = 4          ; pixels between graphs
padding_x  = 2          ; space at the left/right ends
padding_y  = 4          ; space above/below the graphs
offset_x   = 0          ; nudge the whole thing left (-) or right (+)

[look]
background       = none      ; behind everything; none = see-through to the taskbar
graph_opacity    = 70        ; % opacity of everything graph-related (100 = solid). Text stays solid.
graph_background = #121212
border           = #3A3A3A
grid             = #2A2A2A
grid_lines       = 3         ; horizontal guide lines per graph, 0 = none
style            = filled    ; filled | line | bars
fill_alpha       = 90        ; opacity of the fill under the line, 0-255
line_width       = 1.5
antialias        = true

[text]
font           = Segoe UI
font_size      = 7.5
bold           = true
color          = #FFFFFF
shadow         = #E0000000   ; none to turn off (helps readability over a see-through taskbar)
position       = top         ; top | center | bottom
show_labels    = true        ; CPU/GPU/SSD/NET names (hidden automatically if there is no room)
colored_values = true        ; multi-line graphs show each number in its line's colour

[timing]
sample_ms       = 1000       ; how often to measure
history_seconds = 60         ; how much history each graph shows

[cpu]
label              = CPU
color              = #4FC3F7 ; shaded area = total CPU
per_core           = true    ; one line per logical core (thread)
core_color_from    = #4FC3F7 ; core lines fade from this colour...
core_color_to      = #B388FF ; ...to this one
core_line_width    = 1

[gpu]
label  = GPU
colors = #81C784,#FFF176,#4DB6AC,#F48FB1   ; one per graphics card, discrete (most VRAM) first

[disk]
label = SSD
color = #FFB74D

[net]
label        = NET
color        = #BA68C8       ; download
color_up     = #F06292       ; upload
units        = bytes         ; bytes (KB/s, MB/s) or bits (Kb/s, Mb/s)
scale        = linear        ; linear = top of graph is the fastest speed in the visible history
                             ; log    = same top, but small traffic stays visible next to big spikes
min_scale_kb = 10            ; never zoom in further than this many KB/s (stops idle noise filling the graph)
exclude      = hamachi,vethernet,virtualbox,vmware   ; adapters to ignore (avoid double counting VPN/VM traffic)

[ram]
label = RAM
color = #E57373
";
    }
}
