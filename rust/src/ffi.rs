//! Hand-written Win32 bindings (only what Glassbar uses). Handles are plain isize.
#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::upper_case_acronyms)]

use core::ffi::c_void;

pub type HWND = isize;
pub type HANDLE = isize;
pub type HDC = isize;
pub type BOOL = i32;
pub type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct RECT { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
impl RECT {
    pub fn w(&self) -> i32 { self.right - self.left }
    pub fn h(&self) -> i32 { self.bottom - self.top }
    pub fn contains(&self, x: i32, y: i32) -> bool { x >= self.left && x < self.right && y >= self.top && y < self.bottom }
}
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct POINT { pub x: i32, pub y: i32 }
#[repr(C)] pub struct SIZE { pub cx: i32, pub cy: i32 }
#[repr(C)]
pub struct MSG { pub hwnd: HWND, pub message: u32, pub wparam: usize, pub lparam: isize, pub time: u32, pub pt: POINT, pub private: u32 }

pub type WNDPROC = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;
pub type HOOKPROC = unsafe extern "system" fn(i32, usize, isize) -> isize;
pub type WNDENUMPROC = unsafe extern "system" fn(HWND, isize) -> BOOL;
pub type WINEVENTPROC = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32, pub style: u32, pub lpfnWndProc: Option<WNDPROC>, pub cbClsExtra: i32, pub cbWndExtra: i32,
    pub hInstance: HANDLE, pub hIcon: HANDLE, pub hCursor: HANDLE, pub hbrBackground: HANDLE,
    pub lpszMenuName: *const u16, pub lpszClassName: *const u16, pub hIconSm: HANDLE,
}
#[repr(C)] pub struct BLENDFUNCTION { pub op: u8, pub flags: u8, pub alpha: u8, pub format: u8 }
#[repr(C)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32, pub biWidth: i32, pub biHeight: i32, pub biPlanes: u16, pub biBitCount: u16, pub biCompression: u32,
    pub biSizeImage: u32, pub biXPelsPerMeter: i32, pub biYPelsPerMeter: i32, pub biClrUsed: u32, pub biClrImportant: u32,
}
#[repr(C)] pub struct BITMAPINFO { pub header: BITMAPINFOHEADER, pub colors: [u32; 1] }
#[repr(C)] pub struct MONITORINFO { pub cbSize: u32, pub monitor: RECT, pub work: RECT, pub flags: u32 }
#[repr(C)] #[derive(Default)] pub struct MEMORYSTATUSEX { pub dwLength: u32, pub dwMemoryLoad: u32, pub rest: [u64; 7] }
#[repr(C)] pub struct MSLLHOOKSTRUCT { pub pt: POINT, pub mouse_data: u32, pub flags: u32, pub time: u32, pub extra: usize }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct PointF { pub x: f32, pub y: f32 }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct RectF { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
#[repr(C)] pub struct GdiplusStartupInput { pub version: u32, pub callback: usize, pub suppress_bg: BOOL, pub suppress_codecs: BOOL }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct PdhFmtValue { pub cstatus: u32, pub pad: u32, pub value: f64 }
#[repr(C)] pub struct GUID { pub d1: u32, pub d2: u16, pub d3: u16, pub d4: [u8; 8] }

// ---- constants
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_NULL: u32 = 0x0000;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const WM_APP: u32 = 0x8000;
pub const GWL_EXSTYLE: i32 = -20;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x80;
pub const WS_EX_LAYERED: u32 = 0x8_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const SWP_NOZORDER: u32 = 0x4;
pub const SWP_NOACTIVATE: u32 = 0x10;
pub const SWP_SHOWWINDOW: u32 = 0x40;
pub const MF_STRING: u32 = 0x0;
pub const MF_CHECKED: u32 = 0x8;
pub const MF_SEPARATOR: u32 = 0x800;
pub const TPM_RIGHTBUTTON: u32 = 0x2;
pub const TPM_NONOTIFY: u32 = 0x80;
pub const TPM_RETURNCMD: u32 = 0x100;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;

windows_targets::link!("user32.dll" "system" fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16);
windows_targets::link!("user32.dll" "system" fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: Ptr) -> HWND);
windows_targets::link!("user32.dll" "system" fn DestroyWindow(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn DefWindowProcW(h: HWND, m: u32, w: usize, l: isize) -> isize);
windows_targets::link!("user32.dll" "system" fn GetMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32) -> BOOL);
windows_targets::link!("user32.dll" "system" fn TranslateMessage(msg: *const MSG) -> BOOL);
windows_targets::link!("user32.dll" "system" fn DispatchMessageW(msg: *const MSG) -> isize);
windows_targets::link!("user32.dll" "system" fn PostQuitMessage(code: i32));
windows_targets::link!("user32.dll" "system" fn PostMessageW(h: HWND, m: u32, w: usize, l: isize) -> BOOL);
windows_targets::link!("user32.dll" "system" fn SetTimer(h: HWND, id: usize, ms: u32, f: Ptr) -> usize);
windows_targets::link!("user32.dll" "system" fn FindWindowW(class: *const u16, name: *const u16) -> HWND);
windows_targets::link!("user32.dll" "system" fn FindWindowExW(parent: HWND, after: HWND, class: *const u16, name: *const u16) -> HWND);
windows_targets::link!("user32.dll" "system" fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL);
windows_targets::link!("user32.dll" "system" fn MoveWindow(h: HWND, x: i32, y: i32, w: i32, ht: i32, repaint: BOOL) -> BOOL);
windows_targets::link!("user32.dll" "system" fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, ht: i32, flags: u32) -> BOOL);
windows_targets::link!("user32.dll" "system" fn GetParent(h: HWND) -> HWND);
windows_targets::link!("user32.dll" "system" fn IsWindow(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn IsWindowVisible(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn IsIconic(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn IsZoomed(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn ShowWindow(h: HWND, cmd: i32) -> BOOL);
windows_targets::link!("user32.dll" "system" fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL);
windows_targets::link!("user32.dll" "system" fn GetWindowLongW(h: HWND, i: i32) -> i32);
windows_targets::link!("user32.dll" "system" fn UpdateLayeredWindow(h: HWND, dst: HDC, pdst: *const POINT, size: *const SIZE, src: HDC, psrc: *const POINT, key: u32, blend: *const BLENDFUNCTION, flags: u32) -> BOOL);
windows_targets::link!("user32.dll" "system" fn GetDC(h: HWND) -> HDC);
windows_targets::link!("user32.dll" "system" fn ReleaseDC(h: HWND, dc: HDC) -> i32);
windows_targets::link!("user32.dll" "system" fn SetForegroundWindow(h: HWND) -> BOOL);
windows_targets::link!("user32.dll" "system" fn GetForegroundWindow() -> HWND);
windows_targets::link!("user32.dll" "system" fn CreatePopupMenu() -> HANDLE);
windows_targets::link!("user32.dll" "system" fn AppendMenuW(m: HANDLE, flags: u32, id: usize, text: *const u16) -> BOOL);
windows_targets::link!("user32.dll" "system" fn TrackPopupMenu(m: HANDLE, flags: u32, x: i32, y: i32, res: i32, h: HWND, r: *const RECT) -> BOOL);
windows_targets::link!("user32.dll" "system" fn DestroyMenu(m: HANDLE) -> BOOL);
windows_targets::link!("user32.dll" "system" fn EndMenu() -> BOOL);
windows_targets::link!("user32.dll" "system" fn SetWindowsHookExW(id: i32, f: Option<HOOKPROC>, module: HANDLE, tid: u32) -> HANDLE);
windows_targets::link!("user32.dll" "system" fn UnhookWindowsHookEx(h: HANDLE) -> BOOL);
windows_targets::link!("user32.dll" "system" fn CallNextHookEx(h: HANDLE, code: i32, w: usize, l: isize) -> isize);
windows_targets::link!("user32.dll" "system" fn GetCursorPos(p: *mut POINT) -> BOOL);
windows_targets::link!("user32.dll" "system" fn GetDoubleClickTime() -> u32);
windows_targets::link!("user32.dll" "system" fn WindowFromPoint(p: POINT) -> HWND);
windows_targets::link!("user32.dll" "system" fn GetClassNameW(h: HWND, buf: *mut u16, max: i32) -> i32);
windows_targets::link!("user32.dll" "system" fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32);
windows_targets::link!("user32.dll" "system" fn EnumWindows(f: Option<WNDENUMPROC>, l: isize) -> BOOL);
windows_targets::link!("user32.dll" "system" fn MonitorFromWindow(h: HWND, flags: u32) -> HANDLE);
windows_targets::link!("user32.dll" "system" fn GetMonitorInfoW(m: HANDLE, mi: *mut MONITORINFO) -> BOOL);
windows_targets::link!("user32.dll" "system" fn SetWinEventHook(min: u32, max: u32, module: HANDLE, f: Option<WINEVENTPROC>, pid: u32, tid: u32, flags: u32) -> HANDLE);
windows_targets::link!("user32.dll" "system" fn UnhookWinEvent(h: HANDLE) -> BOOL);

windows_targets::link!("gdi32.dll" "system" fn CreateCompatibleDC(dc: HDC) -> HDC);
windows_targets::link!("gdi32.dll" "system" fn SelectObject(dc: HDC, obj: HANDLE) -> HANDLE);
windows_targets::link!("gdi32.dll" "system" fn DeleteObject(obj: HANDLE) -> BOOL);
windows_targets::link!("gdi32.dll" "system" fn CreateDIBSection(dc: HDC, bmi: *const BITMAPINFO, usage: u32, bits: *mut Ptr, section: HANDLE, offset: u32) -> HANDLE);
windows_targets::link!("gdi32.dll" "system" fn GetDeviceCaps(dc: HDC, index: i32) -> i32);
windows_targets::link!("gdi32.dll" "system" fn GdiFlush() -> BOOL);

windows_targets::link!("kernel32.dll" "system" fn GetModuleHandleW(name: *const u16) -> HANDLE);
windows_targets::link!("kernel32.dll" "system" fn CreateMutexW(attr: Ptr, owner: BOOL, name: *const u16) -> HANDLE);
windows_targets::link!("kernel32.dll" "system" fn GetLastError() -> u32);
windows_targets::link!("kernel32.dll" "system" fn GlobalMemoryStatusEx(m: *mut MEMORYSTATUSEX) -> BOOL);
windows_targets::link!("ntdll.dll" "system" fn NtQuerySystemInformation(class: u32, info: Ptr, len: u32, ret: *mut u32) -> i32);
windows_targets::link!("kernel32.dll" "system" fn LoadLibraryW(name: *const u16) -> HANDLE);
windows_targets::link!("kernel32.dll" "system" fn GetProcAddress(module: HANDLE, name: *const u8) -> usize);
windows_targets::link!("kernel32.dll" "system" fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE);
windows_targets::link!("kernel32.dll" "system" fn QueryFullProcessImageNameW(p: HANDLE, flags: u32, buf: *mut u16, len: *mut u32) -> BOOL);
windows_targets::link!("kernel32.dll" "system" fn CloseHandle(h: HANDLE) -> BOOL);
windows_targets::link!("kernel32.dll" "system" fn SetProcessWorkingSetSize(p: HANDLE, min: usize, max: usize) -> BOOL);
windows_targets::link!("kernel32.dll" "system" fn GetCurrentProcess() -> HANDLE);

windows_targets::link!("advapi32.dll" "system" fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, sam: u32, out: *mut isize) -> i32);
windows_targets::link!("advapi32.dll" "system" fn RegQueryValueExW(key: isize, name: *const u16, res: *mut u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> i32);
windows_targets::link!("advapi32.dll" "system" fn RegSetValueExW(key: isize, name: *const u16, res: u32, ty: u32, data: *const u8, len: u32) -> i32);
windows_targets::link!("advapi32.dll" "system" fn RegDeleteValueW(key: isize, name: *const u16) -> i32);
windows_targets::link!("advapi32.dll" "system" fn RegCloseKey(key: isize) -> i32);

windows_targets::link!("dwmapi.dll" "system" fn DwmGetWindowAttribute(h: HWND, attr: u32, val: Ptr, size: u32) -> i32);
#[repr(C)]
pub struct APPBARDATA { pub cbSize: u32, pub hWnd: HWND, pub uCallbackMessage: u32, pub uEdge: u32, pub rc: RECT, pub lParam: isize }
windows_targets::link!("shell32.dll" "system" fn SHAppBarMessage(msg: u32, data: *mut APPBARDATA) -> usize);
windows_targets::link!("user32.dll" "system" fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize);
windows_targets::link!("user32.dll" "system" fn RegisterWindowMessageW(name: *const u16) -> u32);
windows_targets::link!("shell32.dll" "system" fn ShellExecuteW(h: HWND, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> HANDLE);

windows_targets::link!("pdh.dll" "system" fn PdhOpenQueryW(src: *const u16, user: usize, q: *mut isize) -> u32);
windows_targets::link!("pdh.dll" "system" fn PdhAddEnglishCounterW(q: isize, path: *const u16, user: usize, c: *mut isize) -> u32);
windows_targets::link!("pdh.dll" "system" fn PdhCollectQueryData(q: isize) -> u32);
windows_targets::link!("pdh.dll" "system" fn PdhCloseQuery(q: isize) -> u32);
windows_targets::link!("pdh.dll" "system" fn PdhGetFormattedCounterValue(c: isize, fmt: u32, ty: *mut u32, v: *mut PdhFmtValue) -> u32);
windows_targets::link!("pdh.dll" "system" fn PdhGetFormattedCounterArrayW(c: isize, fmt: u32, size: *mut u32, count: *mut u32, buf: *mut u8) -> u32);

windows_targets::link!("gdiplus.dll" "system" fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCreateBitmapFromScan0(w: i32, h: i32, stride: i32, format: i32, scan0: *mut u8, bmp: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipBitmapSetResolution(bmp: Ptr, x: f32, y: f32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipGetImageGraphicsContext(img: Ptr, g: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDeleteGraphics(g: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDisposeImage(img: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipGraphicsClear(g: Ptr, color: u32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipSetSmoothingMode(g: Ptr, mode: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipSetTextRenderingHint(g: Ptr, hint: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCreateSolidFill(color: u32, brush: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDeleteBrush(brush: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipSetPenLineJoin(pen: Ptr, join: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDeletePen(pen: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipFillRectangle(g: Ptr, brush: Ptr, x: f32, y: f32, w: f32, h: f32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDrawRectangle(g: Ptr, pen: Ptr, x: f32, y: f32, w: f32, h: f32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDrawLine(g: Ptr, pen: Ptr, x1: f32, y1: f32, x2: f32, y2: f32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipFillPolygon(g: Ptr, brush: Ptr, pts: *const PointF, count: i32, mode: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDrawLines(g: Ptr, pen: Ptr, pts: *const PointF, count: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipSetClipRect(g: Ptr, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipResetClip(g: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipTranslateWorldTransform(g: Ptr, dx: f32, dy: f32, order: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipScaleWorldTransform(g: Ptr, sx: f32, sy: f32, order: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipResetWorldTransform(g: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCreateFontFamilyFromName(name: *const u16, coll: Ptr, fam: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDeleteFontFamily(fam: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCreateFont(fam: Ptr, size: f32, style: i32, unit: i32, font: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDeleteFont(font: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipGetFontHeight(font: Ptr, g: Ptr, h: *mut f32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipStringFormatGetGenericTypographic(fmt: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipCloneStringFormat(fmt: Ptr, out: *mut Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipSetStringFormatFlags(fmt: Ptr, flags: i32) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipDrawString(g: Ptr, s: *const u16, len: i32, font: Ptr, r: *const RectF, fmt: Ptr, brush: Ptr) -> i32);
windows_targets::link!("gdiplus.dll" "system" fn GdipMeasureString(g: Ptr, s: *const u16, len: i32, font: Ptr, r: *const RectF, fmt: Ptr, bbox: *mut RectF, chars: *mut i32, lines: *mut i32) -> i32);

/// NUL-terminated UTF-16 for Win32 calls.
pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

/// Look up an export that the import libraries don't cover (undocumented or optional APIs).
pub unsafe fn proc_address(dll: &str, name: &[u8]) -> usize {
    let m = LoadLibraryW(wide(dll).as_ptr());
    if m == 0 { 0 } else { GetProcAddress(m, name.as_ptr()) }
}

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), 64) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

#[repr(C)] #[derive(Clone, Copy, Default)]
pub struct SYSTEMTIME { pub year: u16, pub month: u16, pub dow: u16, pub day: u16, pub hour: u16, pub minute: u16, pub second: u16, pub ms: u16 }
windows_targets::link!("kernel32.dll" "system" fn GetLocalTime(t: *mut SYSTEMTIME));
windows_targets::link!("user32.dll" "system" fn GetWindowTextW(h: HWND, buf: *mut u16, n: i32) -> i32);

pub fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 80];
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), 80) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
windows_targets::link!("user32.dll" "system" fn GetWindow(h: HWND, cmd: u32) -> HWND);

// ---- 1.2: tooltip, peaks, battery, temperatures
pub const WS_EX_TOPMOST: u32 = 0x8;
pub const WS_EX_TRANSPARENT: u32 = 0x20;
#[repr(C)] #[derive(Clone, Copy, Default)]
pub struct SYSTEM_POWER_STATUS { pub ac: u8, pub flags: u8, pub percent: u8, pub saver: u8, pub life_secs: u32, pub full_secs: u32 }
#[repr(C)] pub struct TRACKMOUSEEVENT { pub cbSize: u32, pub flags: u32, pub hwnd: HWND, pub hover: u32 }
windows_targets::link!("kernel32.dll" "system" fn GetSystemPowerStatus(s: *mut SYSTEM_POWER_STATUS) -> BOOL);
windows_targets::link!("user32.dll" "system" fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL);
windows_targets::link!("user32.dll" "system" fn KillTimer(h: HWND, id: usize) -> BOOL);
windows_targets::link!("gdiplus.dll" "system" fn GdipFillEllipse(g: Ptr, b: Ptr, x: f32, y: f32, w: f32, h: f32) -> i32);
windows_targets::link!("kernel32.dll" "system" fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> HANDLE);
