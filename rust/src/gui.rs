//! Native Win32 GUI (no external crates). Minimal, professional, compact:
//! white background, near-black text, one accent, hairline borders,
//! no decorative panels, no gradients. Compact 520-wide logical window, 472 tall with log
//! collapsed, 586 with log open;
//! all coordinates/fonts scale by DPI so nothing clips. Dropdowns,
//! buttons, switches and the log view are custom-drawn in the same
//! design (no Windows-default control look).

use bootra::engine::{self, LogFn};
use bootra::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Hwnd = *mut c_void;
type Hdc = *mut c_void;
type Hfont = *mut c_void;
type Hbrush = *mut c_void;
type Hpen = *mut c_void;
type Wparam = usize;
type Lparam = isize;
type Lresult = isize;

const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_APP: u32 = 0x8000;
const MSG_LOG: u32 = WM_APP + 1;
const MSG_RESULT: u32 = WM_APP + 2;
const MSG_DISKS: u32 = WM_APP + 3;
const MSG_STATUS: u32 = WM_APP + 4;
const MSG_UPDATE_CHECK: u32 = WM_APP + 5;
const MSG_DL_PROGRESS: u32 = WM_APP + 6;
const MSG_DL_DONE: u32 = WM_APP + 7;
const MSG_SINGLE_PROGRESS: u32 = WM_APP + 8;

const WS_POPUP: u32 = 0x8000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;

const SS_LEFT: u32 = 0x0000;
const SS_CENTER: u32 = 0x0001;
const SS_NOPREFIX: u32 = 0x0080;
const ES_NUMBER: u32 = 0x2000;
const CBN_SELCHANGE: u32 = 1;
const BN_CLICKED: u32 = 0;

const CB_ADDSTRING: u32 = 0x0143;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETLBTEXT: u32 = 0x0148;
const CB_GETLBTEXTLEN: u32 = 0x0149;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const WM_DEVICECHANGE: u32 = 0x0219;
const WM_SETFONT: u32 = 0x0030;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;

const IDC_ARROW: usize = 32512;
const IDI_APPLICATION: usize = 32512;
const SW_SHOW: i32 = 5;
const TRANSPARENT: i32 = 1;
const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_WORDBREAK: u32 = 0x0010;
const DT_EXPANDTABS: u32 = 0x0040;
const DT_CALCRECT: u32 = 0x0400;

const ID_DISK_COMBO: i32 = 101;
const ID_REFRESH: i32 = 102;
const ID_STATUS: i32 = 103;
const ID_STYLE: i32 = 104;
const ID_BOOTMODE: i32 = 105;
const ID_TIMEOUT: i32 = 106;
const ID_BYPASS: i32 = 107;
const ID_VERIFY: i32 = 108;
const ID_PREPARE: i32 = 109;
const ID_UPDATE: i32 = 110;
const ID_LOG: i32 = 111;
const ID_LOG_COPY: i32 = 114;
const ID_LOG_TOGGLE: i32 = 115;
const ID_SECUREBOOT: i32 = 116;
const ID_ABOUT: i32 = 112;
const ID_CANCEL_DL: i32 = 113;
const ID_TAB_MULTI: i32 = 120;
const ID_TAB_SINGLE: i32 = 121;
// Single tab controls: fully separate IDs/state from Multi.
const ID_S_ISO_PATH: i32 = 301;
const ID_S_BROWSE: i32 = 302;
const ID_S_DISK_COMBO: i32 = 303;
const ID_S_REFRESH: i32 = 304;
const ID_S_STYLE: i32 = 305;
const ID_S_BOOTMODE: i32 = 306;
const ID_S_BYPASS: i32 = 307;
const ID_S_VERIFY: i32 = 308;
const ID_S_WRITE: i32 = 309;
const ID_S_LOG: i32 = 310;
const ID_S_LOG_COPY: i32 = 311;
const ID_S_LOG_TOGGLE: i32 = 312;
const ID_S_CANCEL: i32 = 313;
const MULTI_IDS: [i32; 14] = [ID_DISK_COMBO, ID_REFRESH, ID_STATUS, ID_STYLE, ID_BOOTMODE, ID_TIMEOUT, ID_BYPASS, ID_SECUREBOOT, ID_VERIFY, ID_PREPARE, ID_UPDATE, ID_LOG, ID_LOG_COPY, ID_LOG_TOGGLE];
const SINGLE_IDS: [i32; 13] = [ID_S_ISO_PATH, ID_S_BROWSE, ID_S_DISK_COMBO, ID_S_REFRESH, ID_S_STYLE, ID_S_BOOTMODE, ID_S_BYPASS, ID_S_VERIFY, ID_S_WRITE, ID_S_LOG, ID_S_LOG_COPY, ID_S_LOG_TOGGLE, ID_S_CANCEL];
const ID_MODAL_OK: i32 = 201;
const ID_MODAL_CANCEL: i32 = 202;
const ID_MODAL_LINK: i32 = 203;
const ID_MODAL_EXTRA: i32 = 204;

const WIN_W: i32 = 520;
/// Compact chic layout (KiA 2026-12-26): log collapsed by
/// default, window grows only when the log is opened.
const WIN_H_COLLAPSED: i32 = 540;
const WIN_H_EXPANDED: i32 = 654;
const MARGIN: i32 = 28;
const CONTENT_W: i32 = WIN_W - 2 * MARGIN;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: Hbrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    time: u32,
    pt: Point,
    l_private: u32,
}

#[repr(C)]
struct PaintStruct {
    hdc: Hdc,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(cls: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: Hwnd) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> Lresult;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> i32;
    fn PostThreadMessageW(thread_id: u32, msg: u32, w: Wparam, l: Lparam) -> i32;
    fn SendMessageW(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult;
    fn BeginPaint(hwnd: Hwnd, ps: *mut PaintStruct) -> Hdc;
    fn EndPaint(hwnd: Hwnd, ps: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn MoveWindow(hwnd: Hwnd, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn EnableWindow(hwnd: Hwnd, enable: i32) -> i32;
    fn IsWindowEnabled(hwnd: Hwnd) -> i32;
    fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetDlgItem(hwnd: Hwnd, id: i32) -> Hwnd;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn LoadCursorW(instance: *mut c_void, name: usize) -> *mut c_void;
    fn LoadIconW(instance: *mut c_void, name: usize) -> *mut c_void;
    fn SetTimer(hwnd: Hwnd, id: usize, elapse: u32, func: *mut c_void) -> usize;
    fn DrawTextW(hdc: Hdc, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn FillRect(hdc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    // Pre-Windows-10-1607 fallback for AdjustWindowRectExForDpi
    // (resolved dynamically below; never import the *ForDpi
    // functions statically or Bootra.exe will not even load on
    // Windows 8.1 / early Windows 10).
    fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex_style: u32) -> i32;
    fn IsWindow(hwnd: Hwnd) -> i32;
    fn IsDialogMessageW(hwnd: Hwnd, msg: *const Msg) -> i32;
    fn GetParent(hwnd: Hwnd) -> Hwnd;
    fn GetDlgCtrlID(hwnd: Hwnd) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn ReleaseCapture() -> i32;
    fn GetCapture() -> Hwnd;
    fn TrackMouseEvent(tm: *mut TrackMouse) -> i32;
    fn GetFocus() -> Hwnd;
    fn GetKeyState(vk: i32) -> i16;
    fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetDC(hwnd: Hwnd) -> Hdc;
    fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
    fn SetWindowRgn(hwnd: Hwnd, rgn: *mut c_void, redraw: i32) -> i32;
    fn OpenClipboard(hwnd: Hwnd) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, out: *mut c_void, flags: u32) -> i32;
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Hbrush;
    fn CreatePen(style: i32, width: i32, color: u32) -> Hpen;
    fn SelectObject(hdc: Hdc, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn RoundRect(hdc: Hdc, l: i32, t: i32, r: i32, b: i32, ew: i32, eh: i32) -> i32;
    fn SetTextColor(hdc: Hdc, color: u32) -> u32;
    fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
    fn SetBkColor(hdc: Hdc, color: u32) -> u32;
    fn MoveToEx(hdc: Hdc, x: i32, y: i32, pt: *mut Point) -> i32;
    fn LineTo(hdc: Hdc, x: i32, y: i32) -> i32;
    fn Ellipse(hdc: Hdc, l: i32, t: i32, r: i32, b: i32) -> i32;
    fn GetStockObject(index: i32) -> *mut c_void;
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> *mut c_void;
    fn GetTextExtentPoint32W(hdc: Hdc, text: *const u16, len: i32, size: *mut Point) -> i32;
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn CreateCompatibleBitmap(hdc: Hdc, w: i32, h: i32) -> *mut c_void;
    fn BitBlt(dst: Hdc, x: i32, y: i32, w: i32, h: i32, src: Hdc, sx: i32, sy: i32, rop: u32) -> i32;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn CreateDIBSection(hdc: Hdc, info: *const c_void, usage: u32,
                        bits: *mut *mut c_void, section: *mut c_void,
                        offset: u32) -> *mut c_void;
    fn GetDeviceCaps(hdc: Hdc, index: i32) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_family: u32,
        face: *const u16,
    ) -> Hfont;
}

#[link(name = "msimg32")]
extern "system" {
    fn AlphaBlend(dest: Hdc, dx: i32, dy: i32, dw: i32, dh: i32,
                  src: Hdc, sx: i32, sy: i32, sw: i32, sh: i32,
                  blend: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetCurrentThreadId() -> u32;
    fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(mem: *mut c_void) -> i32;
    fn GlobalFree(mem: *mut c_void) -> *mut c_void;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// --- DPI functions, resolved dynamically (v0.7.7) -------------------
// GetDpiForSystem / GetDpiForWindow / AdjustWindowRectExForDpi only
// exist on Windows 10 1607+. Importing them statically made
// Bootra.exe fail to load at all on Windows 8.1 and early
// Windows 10, although the manifest declares 8.1 support and the
// Storage cmdlets only need Windows 8+. Resolve them with
// GetProcAddress and fall back to the pre-1607 equivalents
// (system DPI via GetDeviceCaps, plain AdjustWindowRectEx).
// Host minimum is Windows 8.1 (see README); Windows 7 as the
// *host* is not supported (Rust std + Storage cmdlets), while
// installing Windows 7 from the USB drive still is.
fn user32_proc(name: &[u8]) -> usize {
    // Callers cache their own resolved pointer in a OnceLock.
    unsafe {
        let module = GetModuleHandleW(wide("user32.dll").as_ptr());
        if module.is_null() {
            return 0;
        }
        GetProcAddress(module, name.as_ptr()) as usize
    }
}

#[allow(non_snake_case)]
unsafe fn GetDpiForSystem() -> u32 {
    use std::sync::OnceLock;
    static PROC: OnceLock<usize> = OnceLock::new();
    let addr = *PROC.get_or_init(|| user32_proc(b"GetDpiForSystem\0"));
    if addr != 0 {
        let f: unsafe extern "system" fn() -> u32 = std::mem::transmute(addr);
        let dpi = f();
        if dpi != 0 {
            return dpi;
        }
    }
    // Fallback: LOGPIXELSX (88) of the screen DC.
    let dc = GetDC(std::ptr::null_mut());
    if dc.is_null() {
        return 96;
    }
    let dpi = GetDeviceCaps(dc, 88);
    ReleaseDC(std::ptr::null_mut(), dc);
    if dpi > 0 {
        dpi as u32
    } else {
        96
    }
}

#[allow(non_snake_case)]
unsafe fn GetDpiForWindow(hwnd: Hwnd) -> u32 {
    use std::sync::OnceLock;
    static PROC: OnceLock<usize> = OnceLock::new();
    let addr = *PROC.get_or_init(|| user32_proc(b"GetDpiForWindow\0"));
    if addr != 0 {
        let f: unsafe extern "system" fn(Hwnd) -> u32 = std::mem::transmute(addr);
        let dpi = f(hwnd);
        if dpi != 0 {
            return dpi;
        }
    }
    GetDpiForSystem()
}

#[allow(non_snake_case)]
unsafe fn AdjustWindowRectExForDpi(
    rect: *mut Rect,
    style: u32,
    menu: i32,
    ex_style: u32,
    dpi: u32,
) -> i32 {
    use std::sync::OnceLock;
    static PROC: OnceLock<usize> = OnceLock::new();
    let addr = *PROC.get_or_init(|| user32_proc(b"AdjustWindowRectExForDpi\0"));
    if addr != 0 {
        let f: unsafe extern "system" fn(*mut Rect, u32, i32, u32, u32) -> i32 =
            std::mem::transmute(addr);
        return f(rect, style, menu, ex_style, dpi);
    }
    // Pre-1607: frame metrics are system-DPI based; callers pass a
    // rect already scaled by sc(), so this is the correct fallback.
    AdjustWindowRectEx(rect, style, menu, ex_style)
}

fn current_dpi() -> u32 {
    let p = SCALE_PERMILLE.load(std::sync::atomic::Ordering::Relaxed);
    ((p * 96) / 1000).max(96) as u32
}

/// Cached solid brushes: WM_CTLCOLOR* must never allocate per call.
fn cached_brush(color: u32) -> Hbrush {
    use std::sync::OnceLock;
    static BG: OnceLock<usize> = OnceLock::new();
    static FIELD: OnceLock<usize> = OnceLock::new();
    let slot = if color == COL_FIELD { &FIELD } else { &BG };
    *slot.get_or_init(|| unsafe { CreateSolidBrush(color) as usize }) as Hbrush
}

fn work_area() -> Rect {
    let mut rect = Rect::default();
    let ok = unsafe { SystemParametersInfoW(0x0030, 0, &mut rect as *mut Rect as *mut c_void, 0) };
    if ok == 0 || rect.right <= rect.left || rect.bottom <= rect.top {
        rect = Rect {
            left: 0,
            top: 0,
            right: unsafe { GetSystemMetrics(0) },
            bottom: unsafe { GetSystemMetrics(1) },
        };
    }
    rect
}

fn centered_in_work(w: i32, h: i32) -> (i32, i32) {
    let work = work_area();
    let x = work.left + ((work.right - work.left - w) / 2).max(0);
    let y = work.top + ((work.bottom - work.top - h) / 2).max(0);
    (x, y)
}

/// Shrink the UI scale so the fixed-size window fits the work area
/// even at high scaling on small screens. Used at startup and on
/// every DPI change so a later scale reset cannot undo the fit.
fn fit_scale_to_work_area() {
    let work = work_area();
    let avail_h = (work.bottom - work.top).max(200);
    let avail_w = (work.right - work.left).max(200);
    let mut permille = SCALE_PERMILLE.load(std::sync::atomic::Ordering::Relaxed);
    let need_h = (WIN_H_EXPANDED + 40) * permille / 1000;
    let need_w = (WIN_W + 20) * permille / 1000;
    if need_h > avail_h {
        permille = permille * avail_h / need_h;
    }
    if need_w > avail_w {
        permille = permille * avail_w / need_w;
    }
    SCALE_PERMILLE.store(permille.max(500), std::sync::atomic::Ordering::Relaxed);
}

/// Minimal fatal-error surface for startup failures that previously
/// exited silently. MessageBoxW needs no registered classes, so it
/// still works when class/control creation itself failed.
fn fatal_box(message: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("Bootra").as_ptr(),
            0x0000_0010, // MB_OK | MB_ICONERROR
        );
    }
}

/// Post a boxed payload; on failure reclaim the box (no leak) and
/// retry briefly for the operation result so the UI cannot wedge.
fn post_boxed<T>(hwnd: usize, msg: u32, payload: T, retry: bool) {
    let raw = Box::into_raw(Box::new(payload));
    for attempt in 0..50 {
        if unsafe { PostMessageW(hwnd as Hwnd, msg, 0, raw as Lparam) } != 0 {
            return;
        }
        if !retry {
            break;
        }
        if attempt == 49 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    unsafe { drop(Box::from_raw(raw)) };
}

// BGR-packed colors. White, near-black, muted gray, hairline, one accent.
const COL_BG: u32 = 0x00FF_FFFF;
const COL_INK: u32 = 0x0011_1111;
const COL_MUTED: u32 = 0x0066_6666;
const COL_FAINT: u32 = 0x0099_9999;
const COL_LINE: u32 = 0x00EC_EC_EC;
const COL_FIELD: u32 = 0x00FA_FA_FA;
const COL_ACCENT: u32 = 0x0020_A0E8; // logo gold #E8A020
const COL_ACCENT_SOFT: u32 = 0x00E0_F3FD; // pale gold #FDF3E0, selection tint

static SCALE_PERMILLE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1000);

fn set_scale_dpi(dpi: u32) {
    let dpi = if dpi == 0 { 96 } else { dpi };
    SCALE_PERMILLE.store(
        (dpi as i32 * 1000) / 96,
        std::sync::atomic::Ordering::Relaxed,
    );
}
fn sc(v: i32) -> i32 {
    let p = SCALE_PERMILLE.load(std::sync::atomic::Ordering::Relaxed);
    if v >= 0 {
        (v * p + 500) / 1000
    } else {
        (v * p - 500) / 1000
    }
}

fn make_font(size: i32, weight: i32, face: &str) -> Hfont {
    unsafe {
        CreateFontW(
            -sc(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1, // DEFAULT_CHARSET (non-Latin device names)
            0,
            0,
            5, // CLEARTYPE_QUALITY
            0,
            wide(face).as_ptr(),
        )
    }
}

struct Fonts {
    title: Hfont,
    subtitle: Hfont,
    label: Hfont,
    normal: Hfont,
    small: Hfont,
    button: Hfont,
    button_small: Hfont,
    mono: Hfont,
}

impl Fonts {
    fn create() -> Fonts {
        Fonts {
            title: make_font(22, 600, "Segoe UI"),
            subtitle: make_font(13, 400, "Segoe UI"),
            label: make_font(10, 400, "Consolas"),
            normal: make_font(14, 400, "Segoe UI"),
            small: make_font(12, 400, "Segoe UI"),
            button: make_font(15, 600, "Segoe UI"),
            button_small: make_font(13, 600, "Segoe UI"),
            mono: make_font(11, 400, "Consolas"),
        }
    }
    fn delete(&self) {
        unsafe {
            for f in [
                self.title,
                self.subtitle,
                self.label,
                self.normal,
                self.small,
                self.button,
                self.button_small,
                self.mono,
            ] {
                DeleteObject(f);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Custom modern controls (same layout/design, no Windows-default look):
// dropdown (closed field + popup list), button, switch, log/text view.
// They emulate the CB_*/BM_* messages the app already uses, so settings
// wiring, defaults and safety logic are unchanged.
// ---------------------------------------------------------------------------

const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_CHAR: u32 = 0x0102;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_ENABLE: u32 = 0x000A;
const WM_GETDLGCODE: u32 = 0x0087;
const WM_NCDESTROY: u32 = 0x0082;
const WM_SETTEXT: u32 = 0x000C;
const WM_GETTEXT: u32 = 0x000D;
const DT_END_ELLIPSIS: u32 = 0x8000;
const DT_NOPREFIX: u32 = 0x0800;
const EN_SETFOCUS: u32 = 0x0100;
const EN_KILLFOCUS: u32 = 0x0200;
const MSG_SET_KIND: u32 = WM_APP + 20;
const MSG_LOG_APPEND: u32 = WM_APP + 21;
const MSG_LOG_COPY_ALL: u32 = WM_APP + 23;
const MSG_SET_WRAP: u32 = WM_APP + 22;
const MSG_POPUP_INIT: u32 = WM_APP + 23;

const COL_BORDER: u32 = 0x00E2_E2_E2;
const COL_BORDER_HOVER: u32 = 0x00C9_C9_C9;
const COL_HOVER_BG: u32 = 0x00F5_F5_F5;
const COL_ACCENT_DARK: u32 = 0x000A_7FC4; // darker gold #C47F0A (hover/pressed)
const COL_DANGER: u32 = 0x0018_23B4; // RGB(180,35,24)
const COL_DANGER_DARK: u32 = 0x0012_1B92; // RGB(146,27,18)
const COL_SWITCH_OFF: u32 = 0x00CC_CCCC;
const COL_THUMB: u32 = 0x00C4_C4C4;

#[repr(C)]
struct TrackMouse {
    cb_size: u32,
    flags: u32,
    hwnd: Hwnd,
    hover_time: u32,
}

fn read_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while len < 100_000 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

fn client_rect(hwnd: Hwnd) -> Rect {
    let mut rect = Rect::default();
    unsafe { GetClientRect(hwnd, &mut rect) };
    rect
}

fn track_leave(hwnd: Hwnd) {
    let mut tm = TrackMouse {
        cb_size: std::mem::size_of::<TrackMouse>() as u32,
        flags: 0x0000_0002, // TME_LEAVE
        hwnd,
        hover_time: 0,
    };
    unsafe { TrackMouseEvent(&mut tm) };
}

fn draw_round(hdc: Hdc, rect: Rect, radius: i32, bg: u32, border: u32, border_w: i32) {
    unsafe {
        let brush = CreateSolidBrush(bg);
        let pen = CreatePen(0, border_w.max(1), border);
        let old_b = SelectObject(hdc, brush);
        let old_p = SelectObject(hdc, pen);
        let d = (radius * 2).max(2);
        RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, d, d);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(brush);
        DeleteObject(pen);
    }
}

fn draw_seg(hdc: Hdc, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, width: i32) {
    unsafe {
        let pen = CreatePen(0, width.max(1), color);
        let old = SelectObject(hdc, pen);
        MoveToEx(hdc, x1, y1, std::ptr::null_mut());
        LineTo(hdc, x2, y2);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn text_in(hdc: Hdc, text: &str, mut rect: Rect, font: Hfont, color: u32, format: u32) {
    unsafe {
        // Restore the previous font afterwards: callers may delete a
        // temporary font (button subtext) right after painting, and
        // DeleteObject on a still-selected font fails and leaks it.
        let old_font = if font.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(hdc, font)
        };
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(
            hdc,
            wide(text).as_ptr(),
            -1,
            &mut rect,
            format | DT_NOPREFIX,
        );
        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
    }
}

fn paint_begin(hwnd: Hwnd) -> (Hdc, PaintStruct) {
    let mut ps = PaintStruct {
        hdc: std::ptr::null_mut(),
        f_erase: 0,
        rc_paint: Rect::default(),
        f_restore: 0,
        f_inc_update: 0,
        rgb_reserved: [0; 32],
    };
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    (hdc, ps)
}

/// Invalidate only the progress block (stage row + bar).
/// The busy timer fires every 120 ms; invalidating the whole
/// window there repainted every label and the logo each tick,
/// which looked like the window shaking/flickering during a
/// format. Controls repaint themselves on enable/disable.
fn invalidate_progress(app: &App) {
    // Only the progress block (stage row + bar) at its real
    // position per tab. The old fixed rect (388..432) sat over
    // the buttons after the compact redesign, repainting them
    // every tick - the flicker/jumping KiA reported - while the
    // bar itself updated in jumps.
    let prog_y = if app.mode == AppMode::Multi { 488 } else { 466 };
    let rect = Rect {
        left: sc(MARGIN),
        top: sc(prog_y - 4),
        right: sc(MARGIN + CONTENT_W),
        bottom: sc(prog_y + 36),
    };
    unsafe { InvalidateRect(app.hwnd, &rect, 0) };
}

fn notify_parent(hwnd: Hwnd, code: u32) {
    // PostMessage, never SendMessage (v0.7.7): every caller holds
    // a live &mut to its control state, and a synchronous
    // WM_COMMAND lets the parent re-enter the same control's
    // wndproc (CB_GETCURSEL, BM_GETCHECK, EnableWindow, ...),
    // creating a second &mut to the same state - aliasing UB.
    // Posting defers the notification until the caller has
    // returned; control state is always updated before notify,
    // so the parent reads the new value when it handles it.
    unsafe {
        let parent = GetParent(hwnd);
        if !parent.is_null() {
            let id = GetDlgCtrlID(hwnd) as usize & 0xFFFF;
            PostMessageW(
                parent,
                WM_COMMAND,
                (code as usize) << 16 | id,
                hwnd as Lparam,
            );
        }
    }
}

fn state_of<T>(hwnd: Hwnd) -> *mut T {
    unsafe { GetWindowLongPtrW(hwnd, -21) as *mut T }
}

fn ensure_state<T: Default>(hwnd: Hwnd) -> *mut T {
    let ptr = state_of::<T>(hwnd);
    if !ptr.is_null() {
        return ptr;
    }
    let boxed = Box::into_raw(Box::new(T::default()));
    unsafe { SetWindowLongPtrW(hwnd, -21, boxed as isize) };
    boxed
}

fn free_state<T>(hwnd: Hwnd) {
    let ptr = state_of::<T>(hwnd);
    if !ptr.is_null() {
        unsafe {
            SetWindowLongPtrW(hwnd, -21, 0);
            drop(Box::from_raw(ptr));
        }
    }
}

// --- Dropdown ---------------------------------------------------------------

#[derive(Default)]
struct DropState {
    items: Vec<String>,
    sel: i32,
    font: usize,
    hover: bool,
    focused: bool,
    open: bool,
    popup: usize,
}

impl DropState {
    fn font(&self) -> Hfont {
        self.font as Hfont
    }
}

fn drop_set_sel(hwnd: Hwnd, st: &mut DropState, index: i32, notify: bool) {
    if st.items.is_empty() {
        st.sel = -1;
        return;
    }
    let clamped = index.clamp(0, st.items.len() as i32 - 1);
    if clamped != st.sel {
        st.sel = clamped;
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
        if notify {
            notify_parent(hwnd, CBN_SELCHANGE);
        }
    }
}

fn drop_close_popup(hwnd: Hwnd, st: &mut DropState, refocus: bool) {
    if st.popup != 0 {
        let popup = st.popup as Hwnd;
        st.popup = 0;
        st.open = false;
        unsafe {
            if GetCapture() == popup {
                ReleaseCapture();
            }
            if IsWindow(popup) != 0 {
                DestroyWindow(popup);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            if refocus {
                SetFocus(hwnd);
            }
        }
    } else {
        st.open = false;
    }
}

fn drop_open_popup(hwnd: Hwnd, st: &mut DropState) {
    if st.items.is_empty() || st.open {
        return;
    }
    unsafe {
        let mut rect = Rect::default();
        GetWindowRect(hwnd, &mut rect);
        let width = rect.right - rect.left;
        let item_h = sc(36);
        let visible = (st.items.len() as i32).min(8);
        let height = visible * item_h + sc(8);
        let work = work_area();
        let mut y = rect.bottom + sc(4);
        if y + height > work.bottom && rect.top - sc(4) - height >= work.top {
            y = rect.top - sc(4) - height;
        }
        let popup = CreateWindowExW(
            0x0000_0008, // WS_EX_TOPMOST
            wide("BootraPopup").as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            rect.left,
            y,
            width,
            height,
            hwnd,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
        );
        if popup.is_null() {
            return;
        }
        let rgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, sc(8), sc(8));
        if !rgn.is_null() && SetWindowRgn(popup, rgn, 1) == 0 {
            // Ownership passes to the system only on success.
            DeleteObject(rgn);
        }
        let init = Box::into_raw(Box::new(PopupInit {
            owner: hwnd as usize,
            items: st.items.clone(),
            sel: st.sel,
            font: st.font,
        }));
        SendMessageW(popup, MSG_POPUP_INIT, 0, init as Lparam);
        st.popup = popup as usize;
        st.open = true;
        InvalidateRect(hwnd, std::ptr::null(), 0);
        ShowWindow(popup, SW_SHOW);
        UpdateWindow(popup);
        SetFocus(popup);
        SetCapture(popup);
    }
}

extern "system" fn drop_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        if msg == WM_NCDESTROY {
            let st = state_of::<DropState>(hwnd);
            if !st.is_null() && (*st).popup != 0 {
                let popup = (*st).popup as Hwnd;
                if IsWindow(popup) != 0 {
                    DestroyWindow(popup);
                }
            }
            free_state::<DropState>(hwnd);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let st = &mut *ensure_state::<DropState>(hwnd);
        match msg {
            WM_ERASEBKGND => 1,
            WM_GETDLGCODE => 0x0001 | 0x0080, // WANTARROWS | WANTCHARS
            WM_SETFONT => {
                st.font = w;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            CB_ADDSTRING => {
                st.items.push(read_wide(l as *const u16));
                if st.sel < 0 {
                    st.sel = 0;
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                (st.items.len() - 1) as Lresult
            }
            CB_RESETCONTENT => {
                drop_close_popup(hwnd, st, false);
                st.items.clear();
                st.sel = -1;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            CB_GETCURSEL => st.sel as Lresult,
            CB_SETCURSEL => {
                if st.items.is_empty() || (w as i32) < 0 {
                    st.sel = -1;
                } else {
                    st.sel = (w as i32).clamp(0, st.items.len() as i32 - 1);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                st.sel as Lresult
            }
            CB_GETLBTEXTLEN => match st.items.get(w) {
                Some(t) => t.encode_utf16().count() as Lresult,
                None => -1,
            },
            CB_GETLBTEXT => match st.items.get(w) {
                Some(t) => {
                    let units: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
                    std::ptr::copy_nonoverlapping(units.as_ptr(), l as *mut u16, units.len());
                    (units.len() - 1) as Lresult
                }
                None => -1,
            },
            WM_PAINT => {
                let (hdc, ps) = paint_begin(hwnd);
                let rect = client_rect(hwnd);
                let enabled = IsWindowEnabled(hwnd) != 0;
                // Clear corners to the window background first.
                let brush = CreateSolidBrush(COL_BG);
                FillRect(hdc, &rect, brush);
                DeleteObject(brush);
                let border = if !enabled {
                    COL_LINE
                } else if st.focused || st.open {
                    COL_ACCENT
                } else if st.hover {
                    COL_BORDER_HOVER
                } else {
                    COL_BORDER
                };
                let bg = if enabled { COL_BG } else { COL_FIELD };
                let field = Rect {
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                    ..rect
                };
                draw_round(
                    hdc,
                    field,
                    sc(8),
                    bg,
                    border,
                    if st.focused || st.open { 2 } else { 1 },
                );
                let text = if st.sel >= 0 {
                    st.items.get(st.sel as usize).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                let text_rect = Rect {
                    left: rect.left + sc(12),
                    top: rect.top,
                    right: rect.right - sc(34),
                    bottom: rect.bottom,
                };
                text_in(
                    hdc,
                    &text,
                    text_rect,
                    st.font(),
                    if enabled { COL_INK } else { COL_FAINT },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                // Chevron.
                let cx = rect.right - sc(20);
                let cy = (rect.top + rect.bottom) / 2;
                let color = if enabled { COL_MUTED } else { COL_FAINT };
                let (dy1, dy2) = if st.open {
                    (sc(2), -sc(3))
                } else {
                    (-sc(2), sc(3))
                };
                draw_seg(hdc, cx - sc(5), cy + dy1, cx, cy + dy2, color, sc(2).max(1));
                draw_seg(hdc, cx, cy + dy2, cx + sc(5), cy + dy1, color, sc(2).max(1));
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                if !st.hover {
                    st.hover = true;
                    track_leave(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                st.hover = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONDOWN => {
                if IsWindowEnabled(hwnd) == 0 {
                    return 0;
                }
                SetFocus(hwnd);
                if st.open {
                    drop_close_popup(hwnd, st, false);
                } else {
                    drop_open_popup(hwnd, st);
                }
                0
            }
            WM_SETFOCUS => {
                st.focused = true;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KILLFOCUS => {
                st.focused = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_ENABLE => {
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Alt combos belong to the system (Alt+F4 closes,
                // Alt+Space opens the system menu, Alt+Enter is not
                // activation): only Alt+Down/Up drive the dropdown,
                // everything else goes to DefWindowProc.
                let alt = msg == WM_SYSKEYDOWN || (l >> 29) & 1 != 0 || GetKeyState(0x12) < 0;
                if alt {
                    return match w as u32 {
                        0x28 => {
                            drop_open_popup(hwnd, st);
                            0
                        }
                        0x26 => {
                            drop_close_popup(hwnd, st, true);
                            0
                        }
                        _ => DefWindowProcW(hwnd, msg, w, l),
                    };
                }
                match w as u32 {
                    0x20 | 0x0D | 0x73 => {
                        // Space / Enter / F4; ignore auto-repeat so a
                        // held key does not flap the popup open/closed.
                        if (l >> 30) & 1 == 0 {
                            if st.open {
                                drop_close_popup(hwnd, st, true);
                            } else {
                                drop_open_popup(hwnd, st);
                            }
                        }
                        0
                    }
                    0x28 => {
                        drop_set_sel(hwnd, st, st.sel + 1, true);
                        0
                    }
                    0x26 => {
                        drop_set_sel(hwnd, st, st.sel - 1, true);
                        0
                    }
                    0x24 => {
                        drop_set_sel(hwnd, st, 0, true);
                        0
                    }
                    0x23 => {
                        drop_set_sel(hwnd, st, st.items.len() as i32 - 1, true);
                        0
                    }
                    _ => DefWindowProcW(hwnd, msg, w, l),
                }
            }
            WM_CHAR => {
                let ch = char::from_u32(w as u32)
                    .unwrap_or('\0')
                    .to_lowercase()
                    .next()
                    .unwrap_or('\0');
                if ch.is_alphanumeric() && !st.items.is_empty() {
                    let start = (st.sel + 1).max(0) as usize;
                    for offset in 0..st.items.len() {
                        let idx = (start + offset) % st.items.len();
                        if st.items[idx].to_lowercase().starts_with(ch) {
                            drop_set_sel(hwnd, st, idx as i32, true);
                            break;
                        }
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// --- Dropdown popup list ------------------------------------------------------

struct PopupInit {
    owner: usize,
    items: Vec<String>,
    sel: i32,
    font: usize,
}

#[derive(Default)]
struct PopupState {
    owner: usize,
    items: Vec<String>,
    sel: i32,
    hover: i32,
    scroll: i32,
    font: usize,
    drag_thumb: bool,
    drag_dy: i32,
}

impl PopupState {
    fn visible(&self, hwnd: Hwnd) -> i32 {
        let rect = client_rect(hwnd);
        (((rect.bottom - rect.top) - sc(8)) / sc(36).max(1)).max(1)
    }
    fn max_scroll(&self, hwnd: Hwnd) -> i32 {
        (self.items.len() as i32 - self.visible(hwnd)).max(0)
    }
    fn ensure_hover_visible(&mut self, hwnd: Hwnd) {
        let visible = self.visible(hwnd);
        if self.hover < self.scroll {
            self.scroll = self.hover;
        } else if self.hover >= self.scroll + visible {
            self.scroll = self.hover - visible + 1;
        }
        self.scroll = self.scroll.clamp(0, self.max_scroll(hwnd));
    }
}

fn popup_finish(hwnd: Hwnd, st: &PopupState, choose: bool) {
    unsafe {
        let owner = st.owner as Hwnd;
        let hover = st.hover;
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        // Detach from the owner state before destroying ourselves.
        if !owner.is_null() && IsWindow(owner) != 0 {
            let ost = state_of::<DropState>(owner);
            if !ost.is_null() {
                (*ost).popup = 0;
                (*ost).open = false;
                InvalidateRect(owner, std::ptr::null(), 0);
            }
        }
        DestroyWindow(hwnd);
        if !owner.is_null() && IsWindow(owner) != 0 {
            SetFocus(owner);
            if choose && hover >= 0 {
                let ost = state_of::<DropState>(owner);
                if !ost.is_null() {
                    drop_set_sel(owner, &mut *ost, hover, true);
                }
            }
        }
    }
}

extern "system" fn popup_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        if msg == WM_NCDESTROY {
            free_state::<PopupState>(hwnd);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let st = &mut *ensure_state::<PopupState>(hwnd);
        match msg {
            WM_ERASEBKGND => 1,
            MSG_POPUP_INIT => {
                let init = *Box::from_raw(l as *mut PopupInit);
                st.owner = init.owner;
                st.items = init.items;
                st.sel = init.sel;
                st.hover = init.sel.max(0);
                st.font = init.font;
                st.ensure_hover_visible(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_PAINT => {
                let (hdc, ps) = paint_begin(hwnd);
                let rect = client_rect(hwnd);
                let brush = CreateSolidBrush(COL_BG);
                FillRect(hdc, &rect, brush);
                DeleteObject(brush);
                let frame = Rect {
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                    ..rect
                };
                draw_round(hdc, frame, sc(10), COL_BG, COL_BORDER, 1);
                let item_h = sc(36);
                let visible = st.visible(hwnd);
                let scrollable = st.items.len() as i32 > visible;
                let text_right = rect.right - if scrollable { sc(18) } else { sc(30) };
                for row in 0..visible {
                    let idx = st.scroll + row;
                    if idx < 0 || idx as usize >= st.items.len() {
                        break;
                    }
                    let top = rect.top + sc(4) + row * item_h;
                    let item_rect = Rect {
                        left: rect.left + sc(4),
                        top,
                        right: rect.right - sc(4) - if scrollable { sc(8) } else { 0 },
                        bottom: top + item_h,
                    };
                    if idx == st.hover {
                        draw_round(
                            hdc,
                            item_rect,
                            sc(6),
                            if idx == st.sel {
                                COL_ACCENT_SOFT
                            } else {
                                COL_HOVER_BG
                            },
                            if idx == st.sel {
                                COL_ACCENT_SOFT
                            } else {
                                COL_HOVER_BG
                            },
                            1,
                        );
                    } else if idx == st.sel {
                        draw_round(hdc, item_rect, sc(6), COL_ACCENT_SOFT, COL_ACCENT_SOFT, 1);
                    }
                    if idx == st.sel {
                        // Accent bar + check on the right.
                        let bar = Rect {
                            left: item_rect.left,
                            top: top + sc(8),
                            right: item_rect.left + sc(3),
                            bottom: top + item_h - sc(8),
                        };
                        let b = CreateSolidBrush(COL_ACCENT);
                        FillRect(hdc, &bar, b);
                        DeleteObject(b);
                        let cx = rect.right - sc(20) - if scrollable { sc(8) } else { 0 };
                        let cy = top + item_h / 2;
                        draw_seg(
                            hdc,
                            cx - sc(5),
                            cy,
                            cx - sc(1),
                            cy + sc(4),
                            COL_ACCENT,
                            sc(2).max(1),
                        );
                        draw_seg(
                            hdc,
                            cx - sc(1),
                            cy + sc(4),
                            cx + sc(6),
                            cy - sc(5),
                            COL_ACCENT,
                            sc(2).max(1),
                        );
                    }
                    let text_rect = Rect {
                        left: rect.left + sc(14),
                        top,
                        right: text_right,
                        bottom: top + item_h,
                    };
                    text_in(
                        hdc,
                        &st.items[idx as usize],
                        text_rect,
                        st.font as Hfont,
                        COL_INK,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                if scrollable {
                    let track_top = rect.top + sc(6);
                    let track_h = (rect.bottom - rect.top) - sc(12);
                    let thumb_h = (track_h * visible / st.items.len() as i32).max(sc(24));
                    let max_scroll = st.max_scroll(hwnd).max(1);
                    let thumb_y = track_top + (track_h - thumb_h) * st.scroll / max_scroll;
                    let thumb = Rect {
                        left: rect.right - sc(10),
                        top: thumb_y,
                        right: rect.right - sc(5),
                        bottom: thumb_y + thumb_h,
                    };
                    draw_round(hdc, thumb, sc(2), COL_THUMB, COL_THUMB, 1);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let rect = client_rect(hwnd);
                if st.drag_thumb {
                    let visible = st.visible(hwnd);
                    let track_top = rect.top + sc(6);
                    let track_h = (rect.bottom - rect.top) - sc(12);
                    let thumb_h = (track_h * visible / st.items.len().max(1) as i32).max(sc(24));
                    let span = (track_h - thumb_h).max(1);
                    let pos = (y - st.drag_dy - track_top).clamp(0, span);
                    st.scroll = pos * st.max_scroll(hwnd) / span;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    return 0;
                }
                if x >= rect.left && x < rect.right && y >= rect.top + sc(4) {
                    let row = (y - rect.top - sc(4)) / sc(36).max(1);
                    // Bottom padding must not select an invisible row.
                    if row >= st.visible(hwnd) {
                        return 0;
                    }
                    let idx = st.scroll + row;
                    if idx >= 0 && (idx as usize) < st.items.len() && idx != st.hover {
                        st.hover = idx;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let rect = client_rect(hwnd);
                let inside = x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom;
                if !inside {
                    popup_finish(hwnd, st, false);
                    return 0;
                }
                let visible = st.visible(hwnd);
                if st.items.len() as i32 > visible && x >= rect.right - sc(14) {
                    let track_top = rect.top + sc(6);
                    let track_h = (rect.bottom - rect.top) - sc(12);
                    let thumb_h = (track_h * visible / st.items.len() as i32).max(sc(24));
                    let max_scroll = st.max_scroll(hwnd).max(1);
                    let thumb_y = track_top + (track_h - thumb_h) * st.scroll / max_scroll;
                    if y >= thumb_y && y < thumb_y + thumb_h {
                        st.drag_thumb = true;
                        st.drag_dy = y - thumb_y;
                    } else {
                        st.scroll = (st.scroll + if y < thumb_y { -visible } else { visible })
                            .clamp(0, st.max_scroll(hwnd));
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                if y < rect.top + sc(4) {
                    return 0; // top padding selects nothing
                }
                let row = (y - rect.top - sc(4)) / sc(36).max(1);
                // Bottom padding must not select an invisible row.
                if row < 0 || row >= visible {
                    return 0;
                }
                let idx = st.scroll + row;
                if idx >= 0 && (idx as usize) < st.items.len() {
                    st.hover = idx;
                    popup_finish(hwnd, st, true);
                }
                0
            }
            WM_LBUTTONUP => {
                st.drag_thumb = false;
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((w >> 16) & 0xFFFF) as i16 as i32;
                let step = if delta > 0 { -1 } else { 1 };
                st.scroll = (st.scroll + step).clamp(0, st.max_scroll(hwnd));
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_CLOSE | WM_DESTROY => {
                // Destroyed outside popup_finish (e.g. Alt+F4 via
                // DefWindowProc): detach the owner state so the
                // dropdown does not keep a stale popup/open flag.
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                let owner = st.owner as Hwnd;
                if !owner.is_null() && IsWindow(owner) != 0 {
                    let ost = state_of::<DropState>(owner);
                    if !ost.is_null() && (*ost).popup == hwnd as usize {
                        (*ost).popup = 0;
                        (*ost).open = false;
                        InvalidateRect(owner, std::ptr::null(), 0);
                    }
                }
                if msg == WM_CLOSE {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Alt combos (Alt+F4/Alt+Space/Alt+Enter) are the
                // system's, never popup activation.
                if msg == WM_SYSKEYDOWN || (l >> 29) & 1 != 0 {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                match w as u32 {
                    0x1B => popup_finish(hwnd, st, false),
                    0x0D | 0x20 => {
                        if (l >> 30) & 1 == 0 {
                            popup_finish(hwnd, st, true);
                        }
                    }
                    0x28 => {
                        st.hover = (st.hover + 1).min(st.items.len() as i32 - 1);
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0x26 => {
                        st.hover = (st.hover - 1).max(0);
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0x24 => {
                        st.hover = 0;
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0x23 => {
                        st.hover = st.items.len() as i32 - 1;
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0x21 => {
                        st.hover = (st.hover - st.visible(hwnd)).max(0);
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0x22 => {
                        st.hover = (st.hover + st.visible(hwnd)).min(st.items.len() as i32 - 1);
                        st.ensure_hover_visible(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    _ => return DefWindowProcW(hwnd, msg, w, l),
                }
                0
            }
            WM_CHAR => {
                let ch = char::from_u32(w as u32)
                    .unwrap_or('\0')
                    .to_lowercase()
                    .next()
                    .unwrap_or('\0');
                if ch.is_alphanumeric() && !st.items.is_empty() {
                    let start = (st.hover + 1).max(0) as usize;
                    for offset in 0..st.items.len() {
                        let idx = (start + offset) % st.items.len();
                        if st.items[idx].to_lowercase().starts_with(ch) {
                            st.hover = idx as i32;
                            st.ensure_hover_visible(hwnd);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                            break;
                        }
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// --- Button -------------------------------------------------------------------

struct ButtonState {
    text: String,
    font: usize,
    kind: i32, // -1 derive from id, 0 secondary, 1 primary, 2 danger, 3 ghost, 4 quiet
    hover: bool,
    pressed: bool,
    focused: bool,
}

impl Default for ButtonState {
    fn default() -> Self {
        ButtonState {
            text: String::new(),
            font: 0,
            kind: -1,
            hover: false,
            pressed: false,
            focused: false,
        }
    }
}

impl ButtonState {
    fn kind_of(&self, hwnd: Hwnd) -> i32 {
        if self.kind >= 0 {
            return self.kind;
        }
        match unsafe { GetDlgCtrlID(hwnd) } {
            ID_PREPARE | ID_MODAL_OK | ID_S_WRITE => 1,
            ID_ABOUT => 3,
            ID_REFRESH => 4,
            _ => 0,
        }
    }
}

extern "system" fn button_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        if msg == WM_NCDESTROY {
            free_state::<ButtonState>(hwnd);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let st = &mut *ensure_state::<ButtonState>(hwnd);
        match msg {
            WM_ERASEBKGND => 1,
            WM_GETDLGCODE => 0x2000, // BUTTON; arrows stay dialog navigation
            WM_SETTEXT => {
                st.text = read_wide(l as *const u16);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                1
            }
            WM_GETTEXT => {
                let units: Vec<u16> = st.text.encode_utf16().chain(std::iter::once(0)).collect();
                let n = units.len().min(w);
                if n > 0 {
                    std::ptr::copy_nonoverlapping(units.as_ptr(), l as *mut u16, n);
                }
                n.saturating_sub(1) as Lresult
            }
            WM_SETFONT => {
                st.font = w;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            MSG_SET_KIND => {
                st.kind = w as i32;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_PAINT => {
                let (hdc, ps) = paint_begin(hwnd);
                let rect = client_rect(hwnd);
                let brush = CreateSolidBrush(COL_BG);
                FillRect(hdc, &rect, brush);
                DeleteObject(brush);
                let enabled = IsWindowEnabled(hwnd) != 0;
                let kind = st.kind_of(hwnd);
                let (bg, fg, border) = if !enabled {
                    if kind == 3 {
                        (COL_BG, COL_FAINT, COL_BG)
                    } else {
                        (COL_FIELD, COL_FAINT, COL_LINE)
                    }
                } else if kind == 1 {
                    let c = if st.pressed || st.hover {
                        COL_ACCENT_DARK
                    } else {
                        COL_ACCENT
                    };
                    (c, COL_INK, c)
                } else if kind == 2 {
                    let c = if st.pressed || st.hover {
                        COL_DANGER_DARK
                    } else {
                        COL_DANGER
                    };
                    (c, COL_BG, c)
                } else if kind == 3 {
                    (COL_BG, if st.hover { COL_INK } else { COL_MUTED }, COL_BG)
                } else if kind == 4 {
                    // Quiet subordinate action (Refresh): muted label,
                    // hairline border, never competes with the field.
                    if st.pressed {
                        (COL_HOVER_BG, COL_INK, COL_BORDER_HOVER)
                    } else if st.hover {
                        (COL_FIELD, COL_INK, COL_BORDER_HOVER)
                    } else {
                        (COL_BG, COL_MUTED, COL_BORDER)
                    }
                } else if st.pressed {
                    (COL_HOVER_BG, COL_INK, COL_BORDER_HOVER)
                } else if st.hover {
                    (COL_FIELD, COL_INK, COL_BORDER_HOVER)
                } else {
                    (COL_BG, COL_INK, COL_BORDER)
                };
                let field = Rect {
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                    ..rect
                };
                if kind != 3 {
                    draw_round(hdc, field, sc(10), bg, border, 1);
                }
                if st.focused && enabled {
                    let ring = Rect {
                        left: rect.left + sc(3),
                        top: rect.top + sc(3),
                        right: rect.right - sc(3) - 1,
                        bottom: rect.bottom - sc(3) - 1,
                    };
                    let ring_color = if kind == 1 {
                        COL_INK
                    } else if kind == 2 {
                        COL_BG
                    } else {
                        COL_ACCENT
                    };
                    // Outline only: draw with bg-colored fill would hide
                    // the label, so use a hollow pen rectangle.
                    let pen = CreatePen(0, 1, ring_color);
                    let old_p = SelectObject(hdc, pen);
                    let old_b = SelectObject(hdc, GetStockObject(5)); // NULL_BRUSH
                    RoundRect(
                        hdc,
                        ring.left,
                        ring.top,
                        ring.right,
                        ring.bottom,
                        sc(10),
                        sc(10),
                    );
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                    DeleteObject(pen);
                }
                let mut text_rect = rect;
                if kind != 3 {
                    // Consistent label padding; text never touches the
                    // border or focus ring, even when ellipsized.
                    text_rect.left += sc(16);
                    text_rect.right -= sc(16);
                }
                if st.pressed && enabled {
                    text_rect.top += 1;
                    text_rect.bottom += 1;
                }
                let align = if kind == 3 { DT_RIGHT } else { DT_CENTER };
                if let Some((main, sub)) = st.text.clone().split_once('\n') {
                    // Two-part label (secondary action): main line in
                    // the button font, subtext smaller and muted so
                    // the hierarchy reads at a glance.
                    let cy = (text_rect.top + text_rect.bottom) / 2;
                    let main_rect = Rect {
                        top: cy - sc(19),
                        bottom: cy + sc(1),
                        ..text_rect
                    };
                    text_in(
                        hdc,
                        main,
                        main_rect,
                        st.font as Hfont,
                        fg,
                        align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let sub_font = make_font(11, 400, "Segoe UI");
                    let sub_color = if !enabled {
                        COL_FAINT
                    } else if kind == 1 || kind == 2 {
                        COL_BG
                    } else {
                        COL_MUTED
                    };
                    let sub_rect = Rect {
                        top: cy + sc(1),
                        bottom: cy + sc(17),
                        ..text_rect
                    };
                    text_in(
                        hdc,
                        sub,
                        sub_rect,
                        sub_font,
                        sub_color,
                        align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    DeleteObject(sub_font);
                } else {
                    text_in(
                        hdc,
                        &st.text.clone(),
                        text_rect,
                        st.font as Hfont,
                        fg,
                        align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                if !st.hover {
                    st.hover = true;
                    track_leave(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                st.hover = false;
                st.pressed = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONDOWN => {
                if IsWindowEnabled(hwnd) != 0 {
                    SetFocus(hwnd);
                    st.pressed = true;
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let was = st.pressed;
                st.pressed = false;
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let rect = client_rect(hwnd);
                if was
                    && IsWindowEnabled(hwnd) != 0
                    && x >= rect.left
                    && x < rect.right
                    && y >= rect.top
                    && y < rect.bottom
                {
                    notify_parent(hwnd, BN_CLICKED);
                }
                0
            }
            WM_SETFOCUS => {
                st.focused = true;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KILLFOCUS => {
                st.focused = false;
                st.pressed = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_ENABLE => {
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN => {
                if w == 0x20 || w == 0x0D {
                    // Ignore auto-repeat: a held key activates once.
                    if (l >> 30) & 1 == 0 && IsWindowEnabled(hwnd) != 0 {
                        st.pressed = true;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        notify_parent(hwnd, BN_CLICKED);
                        st.pressed = false;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    0
                } else {
                    DefWindowProcW(hwnd, msg, w, l)
                }
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// --- Switch (checkbox) --------------------------------------------------------

#[derive(Default)]
struct CheckState {
    text: String,
    font: usize,
    checked: bool,
    hover: bool,
    focused: bool,
    // Settings-row mode: the parent paints the label in its label
    // column and this control is just the switch in the control
    // column, so the text is kept but not drawn here.
    hide_text: bool,
}

extern "system" fn check_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        if msg == WM_NCDESTROY {
            free_state::<CheckState>(hwnd);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let st = &mut *ensure_state::<CheckState>(hwnd);
        match msg {
            WM_ERASEBKGND => 1,
            WM_GETDLGCODE => 0x0001 | 0x0080,
            WM_SETTEXT => {
                st.text = read_wide(l as *const u16);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                1
            }
            WM_SETFONT => {
                st.font = w;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            BM_GETCHECK => {
                if st.checked {
                    1
                } else {
                    0
                }
            }
            BM_SETCHECK => {
                st.checked = w != 0;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            MSG_SET_KIND => {
                st.hide_text = w != 0;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_PAINT => {
                let (hdc, ps) = paint_begin(hwnd);
                let rect = client_rect(hwnd);
                let brush = CreateSolidBrush(COL_BG);
                FillRect(hdc, &rect, brush);
                DeleteObject(brush);
                let enabled = IsWindowEnabled(hwnd) != 0;
                let cy = (rect.top + rect.bottom) / 2;
                let pill = Rect {
                    left: rect.left + sc(1),
                    top: cy - sc(10),
                    right: rect.left + sc(37),
                    bottom: cy + sc(10) - 1,
                };
                let track = if !enabled {
                    COL_LINE
                } else if st.checked {
                    if st.hover {
                        COL_ACCENT_DARK
                    } else {
                        COL_ACCENT
                    }
                } else if st.hover {
                    COL_BORDER_HOVER
                } else {
                    COL_SWITCH_OFF
                };
                draw_round(hdc, pill, sc(10), track, track, 1);
                let knob_cx = if st.checked {
                    pill.right - sc(10)
                } else {
                    pill.left + sc(10)
                };
                let knob = Rect {
                    left: knob_cx - sc(7),
                    top: cy - sc(7),
                    right: knob_cx + sc(7),
                    bottom: cy + sc(7),
                };
                let kb = CreateSolidBrush(COL_BG);
                let kp = CreatePen(0, 1, COL_BG);
                let old_b = SelectObject(hdc, kb);
                let old_p = SelectObject(hdc, kp);
                Ellipse(hdc, knob.left, knob.top, knob.right, knob.bottom);
                SelectObject(hdc, old_b);
                SelectObject(hdc, old_p);
                DeleteObject(kb);
                DeleteObject(kp);
                if st.focused && enabled {
                    let ring = Rect {
                        left: pill.left - sc(3),
                        top: pill.top - sc(3),
                        right: pill.right + sc(3),
                        bottom: pill.bottom + sc(3),
                    };
                    let pen = CreatePen(0, 1, COL_ACCENT);
                    let old_p = SelectObject(hdc, pen);
                    let old_b = SelectObject(hdc, GetStockObject(5));
                    RoundRect(
                        hdc,
                        ring.left,
                        ring.top,
                        ring.right,
                        ring.bottom,
                        sc(26),
                        sc(26),
                    );
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                    DeleteObject(pen);
                }
                if !st.hide_text {
                    let text_rect = Rect {
                        left: rect.left + sc(46),
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    };
                    text_in(
                        hdc,
                        &st.text.clone(),
                        text_rect,
                        st.font as Hfont,
                        if enabled { COL_INK } else { COL_FAINT },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                if !st.hover {
                    st.hover = true;
                    track_leave(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                st.hover = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONDOWN => {
                if IsWindowEnabled(hwnd) != 0 {
                    SetFocus(hwnd);
                    st.checked = !st.checked;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    notify_parent(hwnd, BN_CLICKED);
                }
                0
            }
            WM_SETFOCUS => {
                st.focused = true;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KILLFOCUS => {
                st.focused = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_ENABLE => {
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN => {
                if w == 0x20 || w == 0x0D {
                    // Ignore auto-repeat: a held key toggles once.
                    if (l >> 30) & 1 == 0 && IsWindowEnabled(hwnd) != 0 {
                        st.checked = !st.checked;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        notify_parent(hwnd, BN_CLICKED);
                    }
                    0
                } else if w == 0x25 || w == 0x27 {
                    // Left / Right set the switch directly.
                    if IsWindowEnabled(hwnd) != 0 {
                        let target = w == 0x27;
                        if st.checked != target {
                            st.checked = target;
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                            notify_parent(hwnd, BN_CLICKED);
                        }
                    }
                    0
                } else {
                    DefWindowProcW(hwnd, msg, w, l)
                }
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// --- Log / read-only text view -------------------------------------------------

#[derive(Default)]
struct LogState {
    lines: Vec<String>,
    font: usize,
    scroll: i32,
    wrap: bool,
    focused: bool,
    wrapped: Vec<String>,
    wrapped_width: i32,
    drag_thumb: bool,
    drag_dy: i32,
    /// Text selection as (display line, char) anchor/focus.
    sel_anchor: Option<(i32, i32)>,
    sel_focus: Option<(i32, i32)>,
    selecting: bool,
}

impl LogState {
    fn line_height(&self) -> i32 {
        if self.wrap {
            sc(20)
        } else {
            sc(16)
        }
    }
    fn visible(&self, hwnd: Hwnd) -> i32 {
        let rect = client_rect(hwnd);
        (((rect.bottom - rect.top) - sc(12)) / self.line_height().max(1)).max(1)
    }
    fn display_lines(&mut self, hwnd: Hwnd, hdc: Hdc) -> Vec<String> {
        if !self.wrap {
            return self.lines.clone();
        }
        let rect = client_rect(hwnd);
        let width = (rect.right - rect.left) - sc(36);
        if self.wrapped_width == width && !self.wrapped.is_empty() {
            return self.wrapped.clone();
        }
        let mut out: Vec<String> = Vec::new();
        for para in &self.lines {
            if para.is_empty() {
                out.push(String::new());
                continue;
            }
            let mut current = String::new();
            for word in para.split(' ') {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };
                if measure_text(hdc, self.font as Hfont, &candidate) <= width || current.is_empty()
                {
                    current = candidate;
                } else {
                    out.push(current);
                    current = word.to_string();
                }
                // Hard-split a single over-long word.
                while measure_text(hdc, self.font as Hfont, &current) > width
                    && current.chars().count() > 1
                {
                    let mut cut = current.len();
                    while cut > 1 && measure_text(hdc, self.font as Hfont, &current[..cut]) > width
                    {
                        cut -= 1;
                        while cut > 1 && !current.is_char_boundary(cut) {
                            cut -= 1;
                        }
                    }
                    out.push(current[..cut].to_string());
                    current = current[cut..].to_string();
                }
            }
            out.push(current);
        }
        self.wrapped = out.clone();
        self.wrapped_width = width;
        out
    }
    fn sel_range(&self) -> Option<((i32, i32), (i32, i32))> {
        match (self.sel_anchor, self.sel_focus) {
            (Some(a), Some(b)) if a != b => Some(if a < b { (a, b) } else { (b, a) }),
            _ => None,
        }
    }
    fn selected_text(&mut self, hwnd: Hwnd) -> Option<String> {
        let ((l1, c1), (l2, c2)) = self.sel_range()?;
        let hdc = unsafe { GetDC(hwnd) };
        let lines = self.display_lines(hwnd, hdc);
        unsafe { ReleaseDC(hwnd, hdc) };
        let mut parts: Vec<String> = Vec::new();
        for idx in l1..=l2 {
            let Some(line) = lines.get(idx as usize) else { continue };
            let chars: Vec<char> = line.chars().collect();
            let start = if idx == l1 { (c1.max(0) as usize).min(chars.len()) } else { 0 };
            let end = if idx == l2 { (c2.max(0) as usize).min(chars.len()) } else { chars.len() };
            parts.push(chars[start..end.max(start)].iter().collect());
        }
        Some(parts.join("\r\n"))
    }
    /// Map a mouse point to (display line, char) for selection.
    fn pos_at(&mut self, hwnd: Hwnd, x: i32, y: i32) -> (i32, i32) {
        let hdc = unsafe { GetDC(hwnd) };
        let lines = self.display_lines(hwnd, hdc);
        let row = ((y - sc(6)) / self.line_height().max(1)).max(0);
        let idx = (self.scroll + row).clamp(0, (lines.len() as i32 - 1).max(0));
        let line = lines.get(idx as usize).cloned().unwrap_or_default();
        let rel_x = x - sc(10);
        let mut col = line.chars().count() as i32;
        let mut prefix = String::new();
        for (i, ch) in line.chars().enumerate() {
            let w_before = measure_text(hdc, self.font as Hfont, &prefix);
            prefix.push(ch);
            let w_after = measure_text(hdc, self.font as Hfont, &prefix);
            if rel_x < (w_before + w_after) / 2 {
                col = i as i32;
                break;
            }
        }
        unsafe { ReleaseDC(hwnd, hdc) };
        (idx, col)
    }
    fn max_scroll(&mut self, hwnd: Hwnd, hdc: Hdc) -> i32 {
        let total = self.display_lines(hwnd, hdc).len() as i32;
        (total - self.visible(hwnd)).max(0)
    }
}

fn measure_text(hdc: Hdc, font: Hfont, text: &str) -> i32 {
    unsafe {
        let old_font = if font.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(hdc, font)
        };
        let mut size = Point::default();
        let units: Vec<u16> = text.encode_utf16().collect();
        GetTextExtentPoint32W(hdc, units.as_ptr(), units.len() as i32, &mut size);
        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
        size.x
    }
}

fn copy_to_clipboard(hwnd: Hwnd, text: &str) {
    unsafe {
        // Build the payload first so a failure cannot leave the
        // clipboard emptied; free it on every failure path (ownership
        // passes to the clipboard only when SetClipboardData succeeds).
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let mem = GlobalAlloc(0x0002, units.len() * 2); // GMEM_MOVEABLE
        if mem.is_null() {
            return;
        }
        let ptr = GlobalLock(mem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(mem);
            return;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        GlobalUnlock(mem);
        if OpenClipboard(hwnd) == 0 {
            GlobalFree(mem);
            return;
        }
        EmptyClipboard();
        if SetClipboardData(13, mem).is_null() {
            // CF_UNICODETEXT
            GlobalFree(mem);
        }
        CloseClipboard();
    }
}

extern "system" fn log_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        if msg == WM_NCDESTROY {
            free_state::<LogState>(hwnd);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let st = &mut *ensure_state::<LogState>(hwnd);
        match msg {
            WM_ERASEBKGND => 1,
            WM_GETDLGCODE => 0x0001 | 0x0080,
            WM_SETFONT => {
                st.font = w;
                st.wrapped.clear();
                st.wrapped_width = 0;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            MSG_SET_WRAP => {
                st.wrap = w != 0;
                st.wrapped.clear();
                st.wrapped_width = 0;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_SETTEXT => {
                let text = read_wide(l as *const u16);
                st.lines = if text.is_empty() {
                    Vec::new()
                } else {
                    text.replace("\r\n", "\n")
                        .split('\n')
                        .map(|s| s.to_string())
                        .collect()
                };
                st.scroll = 0;
                st.sel_anchor = None;
                st.sel_focus = None;
                st.wrapped.clear();
                st.wrapped_width = 0;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                1
            }
            MSG_LOG_APPEND => {
                let line = read_wide(l as *const u16);
                let hdc = GetDC(hwnd);
                let was_at_bottom = st.scroll >= st.max_scroll(hwnd, hdc);
                ReleaseDC(hwnd, hdc);
                st.lines.push(line);
                // Invalidate the wrap cache: without this the view
                // kept painting the first (empty) wrapped snapshot
                // forever while lines piled up unseen (KiA field
                // report: log box empty at 38% writing).
                st.wrapped.clear();
                st.wrapped_width = 0;
                if st.lines.len() > 2000 {
                    let drop_n = st.lines.len() - 2000;
                    st.lines.drain(..drop_n);
                    st.scroll = (st.scroll - drop_n as i32).max(0);
                    st.sel_anchor = None;
                    st.sel_focus = None;
                }
                if was_at_bottom {
                    let hdc = GetDC(hwnd);
                    st.scroll = st.max_scroll(hwnd, hdc);
                    ReleaseDC(hwnd, hdc);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            MSG_LOG_COPY_ALL => {
                copy_to_clipboard(hwnd, &st.lines.join("\r\n"));
                0
            }
            WM_PAINT => {
                let (hdc, ps) = paint_begin(hwnd);
                let rect = client_rect(hwnd);
                let brush = CreateSolidBrush(COL_BG);
                FillRect(hdc, &rect, brush);
                DeleteObject(brush);
                let field = Rect {
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                    ..rect
                };
                let border = if st.focused { COL_ACCENT } else { COL_BORDER };
                draw_round(hdc, field, sc(10), COL_FIELD, border, 1);
                let lines = st.display_lines(hwnd, hdc);
                if lines.is_empty() {
                    let hint = Rect {
                        left: rect.left + sc(10),
                        top: rect.top + sc(6),
                        right: rect.right - sc(16),
                        bottom: rect.top + sc(6) + st.line_height(),
                    };
                    text_in(hdc, "Log will appear here.", hint, st.font as Hfont, COL_FAINT,
                            DT_LEFT | DT_SINGLELINE);
                }
                let visible = st.visible(hwnd);
                let max_scroll = (lines.len() as i32 - visible).max(0);
                st.scroll = st.scroll.clamp(0, max_scroll);
                let lh = st.line_height();
                for row in 0..visible {
                    let idx = st.scroll + row;
                    if idx < 0 || idx as usize >= lines.len() {
                        break;
                    }
                    let top = rect.top + sc(6) + row * lh;
                    let text_rect = Rect {
                        left: rect.left + sc(10),
                        top,
                        right: rect.right - sc(16),
                        bottom: top + lh,
                    };
                    // Selection highlight behind the selected span.
                    if let Some(((l1, c1), (l2, c2))) = st.sel_range() {
                        if idx >= l1 && idx <= l2 {
                            let chars: Vec<char> = lines[idx as usize].chars().collect();
                            let start = if idx == l1 { (c1.max(0) as usize).min(chars.len()) } else { 0 };
                            let end = if idx == l2 { (c2.max(0) as usize).min(chars.len()) } else { chars.len() };
                            let pre: String = chars[..start].iter().collect();
                            let sel: String = chars[start..end.max(start)].iter().collect();
                            let sx = rect.left + sc(10) + measure_text(hdc, st.font as Hfont, &pre);
                            let sw = measure_text(hdc, st.font as Hfont, &sel).max(sc(3));
                            let hl = Rect { left: sx, top, right: (sx + sw).min(rect.right - sc(14)), bottom: top + lh };
                            let brush = CreateSolidBrush(COL_ACCENT_SOFT);
                            FillRect(hdc, &hl, brush);
                            DeleteObject(brush);
                        }
                    }
                    text_in(
                        hdc,
                        &lines[idx as usize].clone(),
                        text_rect,
                        st.font as Hfont,
                        COL_INK,
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                {
                    // Scrollbar track always visible; thumb when scrollable.
                    let track = Rect {
                        left: rect.right - sc(10),
                        top: rect.top + sc(6),
                        right: rect.right - sc(5),
                        bottom: rect.bottom - sc(6),
                    };
                    draw_round(hdc, track, sc(2), COL_LINE, COL_LINE, 1);
                }
                if max_scroll > 0 {
                    let track_top = rect.top + sc(6);
                    let track_h = (rect.bottom - rect.top) - sc(12);
                    let thumb_h = (track_h * visible / lines.len().max(1) as i32).max(sc(20));
                    let thumb_y = track_top + (track_h - thumb_h) * st.scroll / max_scroll.max(1);
                    let thumb = Rect {
                        left: rect.right - sc(10),
                        top: thumb_y,
                        right: rect.right - sc(5),
                        bottom: thumb_y + thumb_h,
                    };
                    draw_round(hdc, thumb, sc(2), COL_THUMB, COL_THUMB, 1);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_LBUTTONDOWN => {
                SetFocus(hwnd);
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let rect = client_rect(hwnd);
                if x >= rect.right - sc(14) {
                    let hdc = GetDC(hwnd);
                    let max_scroll = st.max_scroll(hwnd, hdc);
                    let total = st.display_lines(hwnd, hdc).len().max(1) as i32;
                    ReleaseDC(hwnd, hdc);
                    if max_scroll > 0 {
                        let visible = st.visible(hwnd);
                        let track_top = rect.top + sc(6);
                        let track_h = (rect.bottom - rect.top) - sc(12);
                        let thumb_h = (track_h * visible / total).max(sc(20));
                        let thumb_y =
                            track_top + (track_h - thumb_h) * st.scroll / max_scroll.max(1);
                        if y >= thumb_y && y < thumb_y + thumb_h {
                            st.drag_thumb = true;
                            st.drag_dy = y - thumb_y;
                            SetCapture(hwnd);
                        } else {
                            st.scroll = (st.scroll + if y < thumb_y { -visible } else { visible })
                                .clamp(0, max_scroll);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                } else {
                    let pos = st.pos_at(hwnd, x, y);
                    st.sel_anchor = Some(pos);
                    st.sel_focus = Some(pos);
                    st.selecting = true;
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSEMOVE => {
                if st.selecting {
                    let x = (l & 0xFFFF) as i16 as i32;
                    let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                    st.sel_focus = Some(st.pos_at(hwnd, x, y));
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                } else if st.drag_thumb {
                    let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                    let rect = client_rect(hwnd);
                    let hdc = GetDC(hwnd);
                    let max_scroll = st.max_scroll(hwnd, hdc);
                    let total = st.display_lines(hwnd, hdc).len().max(1) as i32;
                    ReleaseDC(hwnd, hdc);
                    let visible = st.visible(hwnd);
                    let track_top = rect.top + sc(6);
                    let track_h = (rect.bottom - rect.top) - sc(12);
                    let thumb_h = (track_h * visible / total).max(sc(20));
                    let span = (track_h - thumb_h).max(1);
                    let pos = (y - st.drag_dy - track_top).clamp(0, span);
                    st.scroll = pos * max_scroll / span;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                st.drag_thumb = false;
                st.selecting = false;
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((w >> 16) & 0xFFFF) as i16 as i32;
                let hdc = GetDC(hwnd);
                let max_scroll = st.max_scroll(hwnd, hdc);
                ReleaseDC(hwnd, hdc);
                let step = if delta > 0 { -3 } else { 3 };
                st.scroll = (st.scroll + step).clamp(0, max_scroll);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_SETFOCUS => {
                st.focused = true;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KILLFOCUS => {
                st.focused = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN => {
                let hdc = GetDC(hwnd);
                let max_scroll = st.max_scroll(hwnd, hdc);
                ReleaseDC(hwnd, hdc);
                let visible = st.visible(hwnd);
                match w as u32 {
                    0x26 => st.scroll = (st.scroll - 1).max(0),
                    0x28 => st.scroll = (st.scroll + 1).min(max_scroll),
                    0x21 => st.scroll = (st.scroll - visible).max(0),
                    0x22 => st.scroll = (st.scroll + visible).min(max_scroll),
                    0x24 => st.scroll = 0,
                    0x23 => st.scroll = max_scroll,
                    _ => return DefWindowProcW(hwnd, msg, w, l),
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_CHAR => {
                // Ctrl+C copies the selection, or the whole log
                // when nothing is selected. Ctrl+A selects all.
                if w == 3 {
                    let text = st.selected_text(hwnd).unwrap_or_else(|| st.lines.join("\r\n"));
                    copy_to_clipboard(hwnd, &text);
                } else if w == 1 {
                    let hdc = GetDC(hwnd);
                    let total = st.display_lines(hwnd, hdc).len() as i32;
                    ReleaseDC(hwnd, hdc);
                    if total > 0 {
                        st.sel_anchor = Some((0, 0));
                        st.sel_focus = Some((total - 1, i32::MAX / 2));
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn register_custom_classes() -> bool {
    use std::sync::OnceLock;
    static RESULT: OnceLock<bool> = OnceLock::new();
    *RESULT.get_or_init(|| unsafe {
        let classes: [(
            &str,
            extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult,
        ); 5] = [
            ("BootraDrop", drop_proc),
            ("BootraPopup", popup_proc),
            ("BootraButton", button_proc),
            ("BootraCheck", check_proc),
            ("BootraLog", log_proc),
        ];
        for (name, proc_) in classes {
            let class_name = wide(name);
            let class = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(proc_),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: GetModuleHandleW(std::ptr::null()),
                h_icon: std::ptr::null_mut(),
                h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 && GetLastError() != 1410 {
                // 1410 = ERROR_CLASS_ALREADY_EXISTS is harmless.
                return false;
            }
        }
        true
    })
}

fn is_custom_control(hwnd: Hwnd) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut buf = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return false;
    }
    String::from_utf16_lossy(&buf[..len as usize]).starts_with("Bootra")
}

struct App {
    hwnd: Hwnd,
    fonts: Fonts,
    disks: Vec<DiskInfo>,
    busy: bool,
    updating: bool,
    progress_tick: u32,
    status_text: String,
    refresh_gen: u64,
    status_gen: u64,
    /// Probe result for the current selection; None while a probe
    /// is running or none has run for this selection. Update is
    /// enabled only when this proves a Bootra-prepared drive.
    probe_state: Option<BootraProbe>,
    refreshing: bool,
    refresh_again: bool,
    selection_lost: bool,
    list_stale: bool,
    modal_depth: u32,
    timeout_focused: bool,
    pending: Vec<(u32, usize, isize)>,
    pending_dpi: Option<u32>,
    pending_update: Option<UpdateCheckOutcome>,
    download_cancel: Arc<AtomicBool>,
    /// Cooperative cancel for Single Write (KiA 2026-12-26).
    op_cancel: CancelFlag,
    cancelling: bool,
    download_pct: Option<u32>,
    /// Real Single Write percentage while writing (fix5).
    single_pct: Option<u32>,
    /// Stage label shown left of the percentage (fix6).
    progress_stage: &'static str,
    /// Smoothed bar position, eases toward the real percentage.
    display_pct: u32,
    // Two independent modes (v0.8.0): separate state per tab.
    mode: AppMode,
    single_iso: Option<String>,
    single_selection_lost: bool,
    op_single: bool,
    op_boot_mode: BootMode,
    op_secure_boot: bool,
    log_open: bool,
    copy_feedback_ticks: u32,
}

impl App {
    fn ctl(&self, id: i32) -> Hwnd {
        unsafe { GetDlgItem(self.hwnd, id) }
    }
    fn selected_disk(&self) -> Option<&DiskInfo> {
        let combo = self.ctl(ID_DISK_COMBO);
        if combo.is_null() {
            return None;
        }
        let idx = unsafe { SendMessageW(combo, CB_GETCURSEL, 0, 0) };
        if idx < 0 {
            None
        } else {
            self.disks.get(idx as usize)
        }
    }
    fn settings(&self) -> Result<Settings, String> {
        let timeout_text = get_text(self.ctl(ID_TIMEOUT));
        let timeout_sec: i64 = timeout_text
            .trim()
            .parse()
            .map_err(|_| "Menu timeout must be a number between 0 and 120 seconds.".to_string())?;
        if !(0..=120).contains(&timeout_sec) {
            return Err("Menu timeout must be between 0 and 120 seconds.".into());
        }
        let sel = |id: i32| unsafe { SendMessageW(self.ctl(id), CB_GETCURSEL, 0, 0) };
        Ok(Settings {
            boot_mode: match sel(ID_BOOTMODE) {
                1 => BootMode::Uefi,
                2 => BootMode::Legacy,
                _ => BootMode::Both,
            },
            partition_style: if sel(ID_STYLE) == 1 {
                PartitionStyle::Gpt
            } else {
                PartitionStyle::Mbr
            },
            timeout_sec,
            win11_bypass: unsafe { SendMessageW(self.ctl(ID_BYPASS), BM_GETCHECK, 0, 0) } == 1,
            verify_after_write: unsafe { SendMessageW(self.ctl(ID_VERIFY), BM_GETCHECK, 0, 0) }
                == 1,
            secure_boot: unsafe { SendMessageW(self.ctl(ID_SECUREBOOT), BM_GETCHECK, 0, 0) } == 1,
        })
    }
    fn selected_single_disk(&self) -> Option<&DiskInfo> {
        let combo = self.ctl(ID_S_DISK_COMBO);
        if combo.is_null() { return None; }
        let idx = unsafe { SendMessageW(combo, CB_GETCURSEL, 0, 0) };
        if idx < 0 { None } else { self.disks.get(idx as usize) }
    }
    fn settings_single(&self) -> Settings {
        let sel = |id: i32| unsafe { SendMessageW(self.ctl(id), CB_GETCURSEL, 0, 0) };
        let state = SingleState {
            settings: Settings {
                boot_mode: match sel(ID_S_BOOTMODE) { 1 => BootMode::Uefi, 2 => BootMode::Legacy, _ => BootMode::Both },
                partition_style: if sel(ID_S_STYLE) == 1 { PartitionStyle::Gpt } else { PartitionStyle::Mbr },
                timeout_sec: 0,
                win11_bypass: unsafe { SendMessageW(self.ctl(ID_S_BYPASS), BM_GETCHECK, 0, 0) } == 1,
                verify_after_write: unsafe { SendMessageW(self.ctl(ID_S_VERIFY), BM_GETCHECK, 0, 0) } == 1,
                secure_boot: true,
            },
            iso_path: self.single_iso.clone(),
        };
        state.effective_settings()
    }
    fn apply_mode(&self) {
        // Fully independent tabs: the other mode's controls are
        // hidden entirely, never just disabled.
        let multi = self.mode == AppMode::Multi;
        for id in MULTI_IDS { unsafe { ShowWindow(self.ctl(id), if multi { SW_SHOW } else { 0 }) }; }
        for id in SINGLE_IDS { unsafe { ShowWindow(self.ctl(id), if multi { 0 } else { SW_SHOW }) }; }
        // Cancel replaces Write only while a Single write runs.
        unsafe { ShowWindow(self.ctl(ID_S_CANCEL), if multi || !self.busy || !self.op_single { 0 } else { SW_SHOW }) };
        if !self.log_open {
            for id in [ID_LOG, ID_LOG_COPY, ID_S_LOG, ID_S_LOG_COPY] {
                unsafe { ShowWindow(self.ctl(id), 0) };
            }
        }
        unsafe {
            SendMessageW(self.ctl(ID_TAB_MULTI), MSG_SET_KIND, if multi { 1 } else { 4 }, 0);
            SendMessageW(self.ctl(ID_TAB_SINGLE), MSG_SET_KIND, if multi { 4 } else { 1 }, 0);
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
        }
        self.refresh_action_state();
        // Multi is one toggle row taller than Single.
        resize_to_content(self);
    }
    fn log(&mut self, line: &str) {
        // In-app log only (KiA: no log file anywhere).
        append_log(self.ctl(if self.mode == AppMode::Single { ID_S_LOG } else { ID_LOG }), line);
    }
    fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        for id in [
            ID_REFRESH,
            ID_DISK_COMBO,
            ID_STYLE,
            ID_BOOTMODE,
            ID_TIMEOUT,
            ID_BYPASS,
            ID_SECUREBOOT,
            ID_VERIFY,
            ID_ABOUT,
            ID_TAB_MULTI,
            ID_TAB_SINGLE,
            ID_S_BROWSE,
            ID_S_DISK_COMBO,
            ID_S_REFRESH,
            ID_S_STYLE,
            ID_S_BOOTMODE,
            ID_S_BYPASS,
            ID_S_VERIFY,
        ] {
            unsafe { EnableWindow(self.ctl(id), if busy { 0 } else { 1 }) };
        }
        self.refresh_action_state();
        invalidate_progress(self);
    }
    /// Prepare only with a fresh list and a selected disk.
    /// Update additionally only when the read-only probe proved
    /// the selected drive is one Bootra prepared earlier - a
    /// plain, Ventoy, Rufus or RAW flash drive has nothing to
    /// update, so its Update button stays visibly disabled.
    /// While probing (probe_state None), busy, refreshing, stale
    /// or with no selection, Update is disabled too. The custom
    /// button paints its disabled state greyed (COL_FIELD /
    /// COL_FAINT); EnableWindow also blocks clicks and keyboard.
    fn refresh_action_state(&self) {
        let has_selection = self.selected_disk().is_some();
        let prepare = prepare_button_enabled(
            self.busy,
            self.refreshing,
            self.list_stale,
            has_selection,
        );
        let update = update_button_enabled(
            self.busy,
            self.refreshing,
            self.list_stale,
            has_selection,
            self.probe_state,
        );
        let write = !self.busy && !self.refreshing && !self.list_stale
            && self.selected_single_disk().is_some() && self.single_iso.is_some();
        unsafe {
            EnableWindow(self.ctl(ID_PREPARE), if prepare { 1 } else { 0 });
            EnableWindow(self.ctl(ID_UPDATE), if update { 1 } else { 0 });
            EnableWindow(self.ctl(ID_S_WRITE), if write { 1 } else { 0 });
        }
    }
    /// Drop any probe result and make in-flight probe results
    /// stale, so they can never enable Update for a selection or
    /// drive they were not started for.
    fn invalidate_probe(&mut self) {
        self.status_gen += 1;
        self.probe_state = None;
        // Never leave the previous drive's status on screen while
        // the new probe is still running.
        self.status_text = "Bootra on device: checking...".into();
        let ctl = self.ctl(ID_STATUS);
        if !ctl.is_null() {
            unsafe { SetWindowTextW(ctl, wide(&self.status_text).as_ptr()) };
        }
    }
}

fn get_text(hwnd: Hwnd) -> String {
    unsafe {
        let len = SendMessageW(hwnd, WM_GETTEXTLENGTH, 0, 0);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn append_log(edit: Hwnd, line: &str) {
    // Multi-line messages (full error detail) become separate log
    // lines so nothing is hidden inside one truncated entry.
    for part in line.replace("\r\n", "\n").split('\n') {
        unsafe {
            SendMessageW(edit, MSG_LOG_APPEND, 0, wide(part).as_ptr() as Lparam);
        }
    }
}

fn mk(parent: Hwnd, class: &str, text: &str, style: u32, id: i32, font: Hfont) -> Hwnd {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            10,
            10,
            parent,
            id as isize as *mut c_void,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
        );
        SendMessageW(hwnd, WM_SETTEXT, 0, wide(text).as_ptr() as Lparam);
        SendMessageW(hwnd, WM_SETFONT, font as Wparam, 1);
        hwnd
    }
}

fn combo(parent: Hwnd, id: i32, font: Hfont, items: &[&str], selected: usize) -> Hwnd {
    let hwnd = mk(parent, "BootraDrop", "", WS_TABSTOP, id, font);
    unsafe {
        for item in items {
            SendMessageW(hwnd, CB_ADDSTRING, 0, wide(item).as_ptr() as Lparam);
        }
        SendMessageW(hwnd, CB_SETCURSEL, selected, 0);
    }
    hwnd
}

fn place(hwnd: Hwnd, x: i32, y: i32, w: i32, h: i32) {
    unsafe { MoveWindow(hwnd, sc(x), sc(y), sc(w), sc(h), 1) };
}

/// Compact chic layout (KiA 2026-12-26): 24px margins, tight
/// rows, small inline header, collapsible log. Hierarchy:
/// Prepare is the dominant primary action, Update a narrower
/// secondary with muted subtext, Refresh quiet beside the drive
/// selector, About a discreet ghost link aligned with the subtitle.
fn win_h(app: &App) -> i32 {
    // Multi has one extra toggle row (Secure Boot support).
    let extra = if app.mode == AppMode::Multi { 36 } else { 0 };
    (if app.log_open { WIN_H_EXPANDED } else { WIN_H_COLLAPSED }) + extra
}

/// Resize the window to the current (collapsed/expanded) height,
/// keeping its position inside the work area.
fn resize_to_content(app: &App) {
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = Rect { left: 0, top: 0, right: sc(WIN_W), bottom: sc(win_h(&app)) };
    unsafe { AdjustWindowRectExForDpi(&mut rect, style, 0, 0, current_dpi()) };
    let (outer_w, outer_h) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut cur = Rect::default();
    unsafe { GetWindowRect(app.hwnd, &mut cur) };
    let work = work_area();
    let x = cur.left.clamp(work.left, (work.right - outer_w).max(work.left));
    let y = cur.top.clamp(work.top, (work.bottom - outer_h).max(work.top));
    unsafe { SetWindowPos(app.hwnd, std::ptr::null_mut(), x, y, outer_w, outer_h, 0x0014) };
    layout(app);
}

fn layout(app: &App) {
    let x = MARGIN;
    let w = CONTENT_W;
    place(app.ctl(ID_ABOUT), x + w - 52, 40, 52, 18);
    // Mode tabs: Multi | Single, fully independent.
    let tab_w = (w - 8) / 2;
    place(app.ctl(ID_TAB_MULTI), x, 72, tab_w, 36);
    place(app.ctl(ID_TAB_SINGLE), x + tab_w + 8, 72, tab_w, 36);
    let col_w = (w - 12) / 2;
    // Multi tab.
    place(app.ctl(ID_DISK_COMBO), x, 140, w - 92, 36);
    place(app.ctl(ID_REFRESH), x + w - 84, 140, 84, 36);
    place(app.ctl(ID_STATUS), x, 184, w, 16);
    place(app.ctl(ID_STYLE), x, 226, col_w, 36);
    place(app.ctl(ID_BOOTMODE), x + col_w + 12, 226, col_w, 36);
    place(app.ctl(ID_TIMEOUT), x + w - 118, 276, 52, 24);
    place(app.ctl(ID_BYPASS), x + w - 44, 312, 44, 28);
    place(app.ctl(ID_SECUREBOOT), x + w - 44, 348, 44, 28);
    place(app.ctl(ID_VERIFY), x + w - 44, 384, 44, 28);
    place(app.ctl(ID_PREPARE), x, 428, 262, 46);
    place(app.ctl(ID_UPDATE), x + 274, 428, w - 274, 46);
    place(app.ctl(ID_CANCEL_DL), x + 274, 428, w - 274, 46);
    // Single tab: ISO picker, own drive selector, own settings.
    place(app.ctl(ID_S_ISO_PATH), x, 140, w - 104, 36);
    place(app.ctl(ID_S_BROWSE), x + w - 96, 140, 96, 36);
    place(app.ctl(ID_S_DISK_COMBO), x, 208, w - 92, 36);
    place(app.ctl(ID_S_REFRESH), x + w - 84, 208, 84, 36);
    place(app.ctl(ID_S_STYLE), x, 276, col_w, 36);
    place(app.ctl(ID_S_BOOTMODE), x + col_w + 12, 276, col_w, 36);
    place(app.ctl(ID_S_BYPASS), x + w - 44, 326, 44, 28);
    place(app.ctl(ID_S_VERIFY), x + w - 44, 362, 44, 28);
    place(app.ctl(ID_S_WRITE), x, 406, w, 46);
    place(app.ctl(ID_S_CANCEL), x, 406, w, 46);
    // Log toggle row + collapsible log panel (both tabs).
    let log_y = if app.mode == AppMode::Multi { 524 } else { 502 };
    for (toggle, copy, log) in [
        (ID_LOG_TOGGLE, ID_LOG_COPY, ID_LOG),
        (ID_S_LOG_TOGGLE, ID_S_LOG_COPY, ID_S_LOG),
    ] {
        place(app.ctl(toggle), x, log_y, 96, 24);
        place(app.ctl(copy), x + w - 76, log_y, 76, 24);
        place(app.ctl(log), x, log_y + 30, w, 106);
        unsafe {
            SetWindowTextW(
                app.ctl(toggle),
                wide(if app.log_open { "Hide log" } else { "Show log" }).as_ptr(),
            );
        }
    }
    unsafe { InvalidateRect(app.hwnd, std::ptr::null(), 1) };
}

fn draw_text(
    hdc: Hdc,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: Hfont,
    color: u32,
    format: u32,
) {
    unsafe {
        let old_font = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        let mut rect = Rect {
            left: sc(x),
            top: sc(y),
            right: sc(x + w),
            bottom: sc(y + h),
        };
        DrawTextW(hdc, wide(text).as_ptr(), -1, &mut rect, format);
        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
    }
}

fn fill(hdc: Hdc, x: i32, y: i32, w: i32, h: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let rect = Rect {
            left: sc(x),
            top: sc(y),
            right: sc(x + w),
            bottom: sc(y + h),
        };
        FillRect(hdc, &rect, brush);
        DeleteObject(brush);
    }
}


/// Window icon from the exe resource (id 1, embedded by build.rs);
/// falls back to the stock application icon if it cannot load.
fn app_icon() -> *mut c_void {
    unsafe {
        let icon = LoadIconW(GetModuleHandleW(std::ptr::null()), 1);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

/// Draw the embedded transparent logo (256x256 premultiplied
/// BGRA, derived from bootra-logo-4k-transparent.png) scaled into
/// a square at logical (x, y), alpha-blended over whatever is
/// behind it - no white box on any background.
fn draw_logo(hdc: Hdc, x: i32, y: i32, size: i32) {
    const LOGO_BGRA: &[u8] = include_bytes!("../assets/bootra-logo.bgra");
    const SIDE: i32 = 256;
    if LOGO_BGRA.len() != (SIDE * SIDE * 4) as usize {
        return;
    }
    // BITMAPINFOHEADER: 32bpp, negative height = top-down rows.
    let mut info = [0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&SIDE.to_le_bytes());
    info[8..12].copy_from_slice(&(-SIDE).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    unsafe {
        let mem_dc = CreateCompatibleDC(hdc);
        if mem_dc.is_null() {
            return;
        }
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(
            mem_dc,
            info.as_ptr() as *const c_void,
            0, // DIB_RGB_COLORS
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if dib.is_null() || bits.is_null() {
            if !dib.is_null() {
                DeleteObject(dib);
            }
            DeleteDC(mem_dc);
            return;
        }
        std::ptr::copy_nonoverlapping(
            LOGO_BGRA.as_ptr(),
            bits as *mut u8,
            LOGO_BGRA.len(),
        );
        let old = SelectObject(mem_dc, dib);
        // BLENDFUNCTION: AC_SRC_OVER, SourceConstantAlpha=255,
        // AC_SRC_ALPHA (per-pixel alpha, premultiplied).
        let blend: u32 = (1 << 24) | (255 << 16);
        AlphaBlend(
            hdc, sc(x), sc(y), sc(size), sc(size),
            mem_dc, 0, 0, SIDE, SIDE, blend,
        );
        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
    }
}

fn hairline(hdc: Hdc, x: i32, y: i32, w: i32) {
    fill(hdc, x, y, w, 1, COL_LINE);
}

fn paint(app: &App) {
    let mut ps = PaintStruct {
        hdc: std::ptr::null_mut(),
        f_erase: 0,
        rc_paint: Rect::default(),
        f_restore: 0,
        f_inc_update: 0,
        rgb_reserved: [0; 32],
    };
    let real_hdc = unsafe { BeginPaint(app.hwnd, &mut ps) };
    // Double-buffered: draw the whole frame off-screen, blit
    // only the invalidated rect. No flicker on progress ticks.
    let (mem_dc, mem_bmp, old_bmp) = unsafe {
        let dc = CreateCompatibleDC(real_hdc);
        let bmp = CreateCompatibleBitmap(real_hdc, sc(WIN_W), sc(win_h(app)));
        let old = if dc.is_null() || bmp.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(dc, bmp)
        };
        (dc, bmp, old)
    };
    let buffered = !mem_dc.is_null() && !mem_bmp.is_null();
    let hdc = if buffered { mem_dc } else { real_hdc };
    let f = &app.fonts;
    let x = MARGIN;
    let w = CONTENT_W;
    let col_w = (w - 10) / 2;

    fill(hdc, 0, 0, WIN_W, win_h(app), COL_BG);
    // Compact header: small logo, title + subtitle inline,
    // version/About right-aligned.
    draw_logo(hdc, x, 14, 44);
    draw_text(hdc, "Bootra", x + 56, 14, 200, 26, f.title, COL_INK,
              DT_LEFT | DT_SINGLELINE);
    draw_text(hdc, &format!("v{APP_VERSION}"), x + w - 120, 16, 120, 16,
              f.label, COL_FAINT, DT_RIGHT | DT_SINGLELINE);
    draw_text(hdc, if app.mode == AppMode::Multi { "Prepare a USB drive. Copy ISO files onto it." } else { "Write one ISO to a USB drive." },
              x + 56, 41, w - 110, 16, f.subtitle, COL_MUTED,
              DT_LEFT | DT_SINGLELINE);
    if app.mode == AppMode::Multi {
        draw_text(hdc, "USB drive", x, 122, w, 14, f.label, COL_FAINT,
                  DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "Partition style", x, 208, col_w, 14, f.label,
                  COL_FAINT, DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "Boot mode", x + col_w + 12, 208, col_w, 14,
                  f.label, COL_FAINT, DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "Menu timeout", x, 274, 300, 28, f.normal, COL_INK,
                  DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(hdc, "seconds", x + w - 60, 274, 60, 28, f.small, COL_MUTED,
                  DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    } else {
        draw_text(hdc, "ISO file", x, 122, w, 14, f.label, COL_FAINT,
                  DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "USB drive", x, 190, w, 14, f.label, COL_FAINT,
                  DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "Partition style", x, 258, col_w, 14, f.label,
                  COL_FAINT, DT_LEFT | DT_SINGLELINE);
        draw_text(hdc, "Boot mode", x + col_w + 12, 258, col_w, 14,
                  f.label, COL_FAINT, DT_LEFT | DT_SINGLELINE);
    }
    // Toggle rows (shared positions, compact).
    let bypass_y = if app.mode == AppMode::Multi { 312 } else { 326 };
    draw_text(hdc, "Bypass Windows 11 checks", x, bypass_y, 300, 28,
              f.normal, COL_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    hairline(hdc, x, bypass_y + 34, w);
    if app.mode == AppMode::Multi {
        draw_text(hdc, "Secure Boot support", x, bypass_y + 36, 300, 28,
                  f.normal, COL_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        hairline(hdc, x, bypass_y + 70, w);
        draw_text(hdc, "Verify drive after writing", x, bypass_y + 74, 340, 24,
                  f.normal, COL_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    } else {
        draw_text(hdc, "Verify drive after writing", x, bypass_y + 38, 340, 24,
                  f.normal, COL_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    }

    // Timeout field frame (Multi only).
    if app.mode == AppMode::Multi {
        let frame = Rect {
            left: sc(x + w - 128),
            top: sc(274),
            right: sc(x + w - 58) - 1,
            bottom: sc(302) - 1,
        };
        let border = if app.timeout_focused { COL_ACCENT } else { COL_BORDER };
        draw_round(hdc, frame, sc(10), COL_FIELD, border,
                   if app.timeout_focused { 2 } else { 1 });
    }

    // Progress block: stage + percentage, rounded bar below.
    let shown_pct = app.single_pct.or(app.download_pct);
    let stage = if shown_pct.is_some() || app.busy { app.progress_stage } else { "Ready" };
    let prog_y = if app.mode == AppMode::Multi { 488 } else { 466 };
    draw_text(hdc, stage, x, prog_y, w - 90, 20, f.button_small, COL_INK,
              DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    if shown_pct.is_some() {
        draw_text(hdc, &format!("{}%", app.display_pct), x + w - 90, prog_y - 2, 90, 22,
                  f.button, COL_INK, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    }
    let track = Rect { left: sc(x), top: sc(prog_y + 24), right: sc(x + w), bottom: sc(prog_y + 32) };
    draw_round(hdc, track, sc(6), COL_FIELD, COL_LINE, 1);
    if shown_pct.is_some() {
        let fill_w = (w * app.display_pct.min(100) as i32 / 100).max(if app.display_pct > 0 { 12 } else { 0 });
        if fill_w > 0 {
            let bar = Rect { left: sc(x), top: sc(prog_y + 24), right: sc(x + fill_w), bottom: sc(prog_y + 32) };
            draw_round(hdc, bar, sc(6), COL_ACCENT, COL_ACCENT, 1);
        }
    } else if app.busy {
        let seg = 110;
        let travel = w + seg;
        let pos = ((app.progress_tick * 10) as i32) % travel - seg;
        let sx = pos.max(0);
        let ex = (pos + seg).min(w);
        if ex > sx {
            let bar = Rect { left: sc(x + sx), top: sc(prog_y + 24), right: sc(x + ex), bottom: sc(prog_y + 32) };
            draw_round(hdc, bar, sc(6), COL_ACCENT, COL_ACCENT, 1);
        }
    }
    if buffered {
        unsafe {
            let r = ps.rc_paint;
            BitBlt(real_hdc, r.left, r.top, r.right - r.left,
                   r.bottom - r.top, mem_dc, r.left, r.top, 0x00CC0020);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(mem_bmp);
            DeleteDC(mem_dc);
        }
    }
    unsafe { EndPaint(app.hwnd, &ps) };
}

fn log_fn_for(hwnd: Hwnd) -> LogFn {
    let target = hwnd as usize;
    Arc::new(move |line: &str| {
        post_boxed(target, MSG_LOG, line.to_string(), false);
    })
}

fn refresh_disks(app: &mut App) {
    if app.refreshing {
        // Never run two listings at once; remember to run one more
        // when the current finishes (e.g. a device change arrived
        // mid-refresh and must not be dropped).
        app.refresh_again = true;
        return;
    }
    app.refresh_gen += 1;
    let generation = app.refresh_gen;
    app.refreshing = true;
    // The list is about to change; any earlier probe result no
    // longer describes the selection. Re-probed when the fresh
    // list lands (MSG_DISKS), disabled until then.
    app.invalidate_probe();
    app.refresh_action_state();
    let target = app.hwnd as usize;
    let log = log_fn_for(app.hwnd);
    std::thread::spawn(move || {
        // catch_unwind guards unwind builds; the release profile is
        // panic=abort, so the gui-side worker body is also kept
        // panic-free by construction (no unwrap/indexing here).
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine::list_usb_disks(&log)
        }))
        .unwrap_or_else(|_| Err("Listing USB drives failed unexpectedly.".to_string()));
        post_boxed(target, MSG_DISKS, (generation, result), true);
    });
}

/// Read-only probe of the selected drive (strict Bootra layout +
/// marker; never writes, never changes drive letters). Update
/// stays disabled until the result lands and proves this exact
/// drive is a Bootra drive. Called on startup (via the first
/// refresh), refresh, selection change and device change (via
/// refresh), and after every operation (via refresh).
fn request_status(app: &mut App) {
    app.invalidate_probe();
    let Some(disk) = app.selected_disk().cloned() else {
        app.refresh_action_state();
        return;
    };
    let generation = app.status_gen;
    let snapshot = disk_snapshot(&disk);
    app.refresh_action_state();
    let target = app.hwnd as usize;
    std::thread::spawn(move || {
        let probe = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine::probe_bootra(&snapshot)
        }))
        .unwrap_or(BootraProbe::Unavailable);
        post_boxed(target, MSG_STATUS, (generation, snapshot, probe), false);
    });
}


// ---------------------------------------------------------------------------
// Update check + opening links (no console, no user data sent)
// ---------------------------------------------------------------------------

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(hwnd: Hwnd, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> *mut c_void;
}

fn open_url(url: &str) {
    // Only ever called with our own https://github.com/ URLs.
    if !url.starts_with("https://github.com/") {
        return;
    }
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOW,
        );
    }
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(connect: *mut c_void, verb: *const u16, object: *const u16, version: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetTimeouts(handle: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpSendRequest(request: *mut c_void, headers: *const u16, headers_len: u32, optional: *mut c_void, optional_len: u32, total_len: u32, context: usize) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(request: *mut c_void, info: u32, name: *const u16, buffer: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpReadData(request: *mut c_void, buffer: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}

/// GET the GitHub latest-release JSON. Only called after the user
/// picks "Update" at startup. Any failure (offline, DNS, HTTP
/// error, oversize) is reported as Failed, never silently retried.
fn fetch_latest_release() -> UpdateCheckOutcome {
    unsafe {
        let session = WinHttpOpen(
            wide(&format!("Bootra/{APP_VERSION}")).as_ptr(),
            0, // WINHTTP_ACCESS_TYPE_DEFAULT_PROXY
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return UpdateCheckOutcome::Failed;
        }
        let result = (|| {
            WinHttpSetTimeouts(session, 3000, 3000, 3000, 5000);
            let connect = WinHttpConnect(session, wide("api.github.com").as_ptr(), 443, 0);
            if connect.is_null() {
                return UpdateCheckOutcome::Failed;
            }
            let request = WinHttpOpenRequest(
                connect,
                wide("GET").as_ptr(),
                wide("/repos/kiaashkan/Bootra/releases/latest").as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0x0080_0000, // WINHTTP_FLAG_SECURE
            );
            if request.is_null() {
                WinHttpCloseHandle(connect);
                return UpdateCheckOutcome::Failed;
            }
            let headers = wide("Accept: application/vnd.github+json\r\n");
            let mut body: Option<Vec<u8>> = None;
            if WinHttpSendRequest(request, headers.as_ptr(), u32::MAX, std::ptr::null_mut(), 0, 0, 0) != 0
                && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0
            {
                let mut status: u32 = 0;
                let mut len: u32 = 4;
                // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
                if WinHttpQueryHeaders(request, 19 | 0x2000_0000, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut len, std::ptr::null_mut()) != 0
                    && status == 200
                {
                    let mut data = Vec::new();
                    loop {
                        let mut chunk = [0u8; 8192];
                        let mut read: u32 = 0;
                        if WinHttpReadData(request, chunk.as_mut_ptr() as *mut c_void, chunk.len() as u32, &mut read) == 0 {
                            break;
                        }
                        if read == 0 {
                            body = Some(data);
                            break;
                        }
                        data.extend_from_slice(&chunk[..read as usize]);
                        if data.len() > 1_000_000 {
                            break; // oversize: give up silently
                        }
                    }
                }
            }
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            let text = body.and_then(|b| String::from_utf8(b).ok());
            classify_latest_release(text.as_deref(), APP_VERSION)
        })();
        WinHttpCloseHandle(session);
        result
    }
}

fn start_update_check(hwnd: Hwnd) {
    let target = hwnd as usize;
    std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(fetch_latest_release)
            .unwrap_or(UpdateCheckOutcome::Failed);
        post_boxed(target, MSG_UPDATE_CHECK, outcome, false);
    });
}


/// Download the update exe inside the app (never the browser).
/// WinHTTP follows GitHub's redirect to its file host; the bytes
/// are verified against size/SHA-256 before anything is replaced.
fn download_exe(
    info: &UpdateInfo,
    cancel: &AtomicBool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, String> {
    let rest = info
        .url
        .strip_prefix("https://github.com/")
        .ok_or("Update address is not on github.com.")?;
    let path = format!("/{rest}");
    unsafe {
        let session = WinHttpOpen(
            wide(&format!("Bootra/{APP_VERSION}")).as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err("Could not start the download.".into());
        }
        let result = (|| {
            WinHttpSetTimeouts(session, 5000, 5000, 5000, 15000);
            let connect = WinHttpConnect(session, wide("github.com").as_ptr(), 443, 0);
            if connect.is_null() {
                return Err("Could not connect to GitHub.".into());
            }
            let request = WinHttpOpenRequest(
                connect,
                wide("GET").as_ptr(),
                wide(&path).as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0x0080_0000, // WINHTTP_FLAG_SECURE
            );
            if request.is_null() {
                WinHttpCloseHandle(connect);
                return Err("Could not start the download.".into());
            }
            let mut outcome: Result<Vec<u8>, String> =
                Err("Download failed. Check your internet connection.".into());
            if WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) != 0
                && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0
            {
                let mut status: u32 = 0;
                let mut len: u32 = 4;
                if WinHttpQueryHeaders(request, 19 | 0x2000_0000, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut len, std::ptr::null_mut()) != 0
                    && status == 200
                {
                    let mut data: Vec<u8> = Vec::new();
                    let mut last_pct = 0u32;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            outcome = Err("Download cancelled.".into());
                            break;
                        }
                        let mut chunk = [0u8; 65536];
                        let mut read: u32 = 0;
                        if WinHttpReadData(request, chunk.as_mut_ptr() as *mut c_void, chunk.len() as u32, &mut read) == 0 {
                            outcome = Err("Download failed. Check your internet connection.".into());
                            break;
                        }
                        if read == 0 {
                            outcome = Ok(data);
                            break;
                        }
                        data.extend_from_slice(&chunk[..read as usize]);
                        if data.len() > 64_000_000 {
                            outcome = Err("Downloaded file is unexpectedly large.".into());
                            break;
                        }
                        if info.size > 0 {
                            let pct = (data.len() as u64 * 100 / info.size).min(100) as u32;
                            if pct != last_pct {
                                last_pct = pct;
                                progress(pct);
                            }
                        }
                    }
                }
            }
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            outcome
        })();
        WinHttpCloseHandle(session);
        result
    }
}

fn start_self_update(app: &mut App, info: UpdateInfo) {
    app.download_cancel.store(false, Ordering::Relaxed);
    app.download_pct = Some(0);
    app.set_busy(true);
    unsafe { ShowWindow(app.ctl(ID_CANCEL_DL), SW_SHOW) };
    invalidate_progress(app);
    let cancel = app.download_cancel.clone();
    let target = app.hwnd as usize;
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let data = download_exe(&info, &cancel, &|pct| {
                unsafe { PostMessageW(target as Hwnd, MSG_DL_PROGRESS, pct as Wparam, 0) };
            })?;
            verify_download(&info, &data)?;
            let current = std::env::current_exe()
                .map_err(|e| format!("Could not find the running Bootra: {e}"))?;
            let staged = new_exe_path(&current);
            std::fs::write(&staged, &data)
                .map_err(|e| format!("Could not save the download next to Bootra: {e}"))?;
            if let Err(e) = replace_exe(&current, &staged) {
                let _ = std::fs::remove_file(&staged);
                return Err(e);
            }
            Ok(info.version.clone())
        }))
        .unwrap_or_else(|_| Err("The update failed unexpectedly.".to_string()));
        post_boxed(target, MSG_DL_DONE, result, true);
    });
}

fn maybe_show_update(app: &mut App) {
    if app.busy || app.modal_depth > 0 {
        return; // deferred; shown after the operation/modal ends
    }
    // The user already chose "Update" at startup, so a newer
    // release goes straight to its download; otherwise say so.
    match app.pending_update.take() {
        Some(UpdateCheckOutcome::Newer(info)) => {
            app.log(&format!(
                "Bootra v{} is available (you have v{APP_VERSION}). Downloading...",
                info.version
            ));
            start_self_update(app, info);
        }
        Some(UpdateCheckOutcome::UpToDate) => {
            message_box(
                app,
                &format!("Bootra is up to date (v{APP_VERSION})."),
                "Bootra",
            );
        }
        Some(UpdateCheckOutcome::Failed) => {
            message_box(
                app,
                "Could not check for updates. Check your internet connection and try again from About.",
                "Bootra",
            );
        }
        None => {}
    }
}

// ---------------------------------------------------------------------------
// Modal dialogs (format confirmation, update confirmation, About)
// ---------------------------------------------------------------------------

struct ModalState {
    result: bool,
    /// Extra footer button chosen (About: Check for updates).
    extra: bool,
    done: bool,
    /// About dialog: draw the logo centered above the text.
    logo: bool,
}

extern "system" fn modal_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        let state_ptr = GetWindowLongPtrW(hwnd, -21) as *mut ModalState;
        match msg {
            WM_COMMAND => {
                let id = (w & 0xFFFF) as i32;
                let code = ((w >> 16) & 0xFFFF) as u32;
                if code == BN_CLICKED && id == ID_MODAL_LINK {
                    open_url(GITHUB_URL);
                    return 0;
                }
                if (code == BN_CLICKED
                    && (id == ID_MODAL_OK || id == ID_MODAL_CANCEL || id == ID_MODAL_EXTRA))
                    || id == 2
                {
                    let id = if id == 2 { ID_MODAL_CANCEL } else { id };
                    if !state_ptr.is_null() {
                        (*state_ptr).result = id == ID_MODAL_OK;
                        (*state_ptr).extra = id == ID_MODAL_EXTRA;
                        (*state_ptr).done = true;
                    }
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_PAINT if !state_ptr.is_null() && (*state_ptr).logo => {
                let (hdc, ps) = paint_begin(hwnd);
                let mut client = Rect::default();
                GetClientRect(hwnd, &mut client);
                fill(hdc, 0, 0, unscale(client.right), unscale(client.bottom), COL_BG);
                draw_logo(hdc, (unscale(client.right) - 56) / 2, 16, 56);
                EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                SetTextColor(w as Hdc, COL_INK);
                SetBkColor(w as Hdc, COL_BG);
                cached_brush(COL_BG) as Lresult
            }
            WM_CLOSE => {
                if !state_ptr.is_null() {
                    (*state_ptr).done = true;
                }
                DestroyWindow(hwnd);
                PostThreadMessageW(GetCurrentThreadId(), 0, 0, 0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

/// Device pixels back to logical (96-DPI) units at the current scale.
fn unscale(v: i32) -> i32 {
    let p = SCALE_PERMILLE.load(std::sync::atomic::Ordering::Relaxed).max(1);
    (v * 1000 + p / 2) / p
}

/// Measure dialog body text with the real font: the natural
/// (unwrapped, longest-paragraph) width and the wrapped height at
/// `wrap_w` logical px. Both returned in logical px so dialog sizing
/// stays DPI-correct through the usual sc() placement.
fn dialog_text_metrics(parent: Hwnd, font: Hfont, body: &str, wrap_w: i32) -> (i32, i32) {
    unsafe {
        let hdc = GetDC(parent);
        if hdc.is_null() {
            return (wrap_w, 20);
        }
        let old_font = SelectObject(hdc, font);
        let units = wide(body);
        let base = DT_LEFT | DT_NOPREFIX | DT_EXPANDTABS | DT_CALCRECT;
        let mut natural = Rect {
            left: 0,
            top: 0,
            right: sc(10_000),
            bottom: sc(10_000),
        };
        DrawTextW(hdc, units.as_ptr(), -1, &mut natural, base);
        let mut wrapped = Rect {
            left: 0,
            top: 0,
            right: sc(wrap_w.max(40)),
            bottom: sc(10_000),
        };
        DrawTextW(hdc, units.as_ptr(), -1, &mut wrapped, base | DT_WORDBREAK);
        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
        ReleaseDC(parent, hdc);
        (
            unscale(natural.right - natural.left),
            unscale(wrapped.bottom - wrapped.top),
        )
    }
}

/// Wrapped line count exactly as the BootraLog view wraps (same word
/// split and hard-split of over-long words), so a scrollable dialog
/// can be sized to its content. Stops early once far past any cap.
fn log_wrap_lines(parent: Hwnd, font: Hfont, body: &str, inner_w: i32) -> i32 {
    unsafe {
        let hdc = GetDC(parent);
        if hdc.is_null() {
            return body.lines().count().max(1) as i32;
        }
        let width = sc(inner_w.max(40));
        let mut count: i32 = 0;
        for para in body.replace("\r\n", "\n").split('\n') {
            if para.is_empty() {
                count += 1;
                continue;
            }
            let mut current = String::new();
            for word in para.split(' ') {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };
                if measure_text(hdc, font, &candidate) <= width || current.is_empty() {
                    current = candidate;
                } else {
                    count += 1;
                    current = word.to_string();
                }
                while measure_text(hdc, font, &current) > width && current.chars().count() > 1 {
                    let mut cut = current.len();
                    while cut > 1 && measure_text(hdc, font, &current[..cut]) > width {
                        cut -= 1;
                        while cut > 1 && !current.is_char_boundary(cut) {
                            cut -= 1;
                        }
                    }
                    count += 1;
                    current = current[cut..].to_string();
                    if count > 400 {
                        ReleaseDC(parent, hdc);
                        return count;
                    }
                }
            }
            count += 1;
            if count > 400 {
                break;
            }
        }
        ReleaseDC(parent, hdc);
        count.max(1)
    }
}

/// Center on the parent window (work-area center when there is no
/// parent), clamped inside the work area. Device pixels in/out.
fn centered_on_parent(parent: Hwnd, w: i32, h: i32) -> (i32, i32) {
    let work = work_area();
    let (mut x, mut y) = centered_in_work(w, h);
    if !parent.is_null() && unsafe { IsWindow(parent) } != 0 {
        let mut rect = Rect::default();
        if unsafe { GetWindowRect(parent, &mut rect) } != 0 {
            x = rect.left + (rect.right - rect.left - w) / 2;
            y = rect.top + (rect.bottom - rect.top - h) / 2;
        }
    }
    x = x.clamp(work.left, (work.right - w).max(work.left));
    y = y.clamp(work.top, (work.bottom - h).max(work.top));
    (x, y)
}

fn show_modal(
    parent: Hwnd,
    title: &str,
    body: &str,
    ok_text: &str,
    cancel_text: Option<&str>,
    fonts: &Fonts,
) -> bool {
    show_modal_inner(parent, title, body, ok_text, cancel_text, fonts, false, 1, None, None) == 1
}

fn show_modal_danger(
    parent: Hwnd,
    title: &str,
    body: &str,
    ok_text: &str,
    cancel_text: Option<&str>,
    fonts: &Fonts,
) -> bool {
    show_modal_inner(parent, title, body, ok_text, cancel_text, fonts, false, 2, None, None) == 1
}

fn show_modal_inner(
    parent: Hwnd,
    title: &str,
    body: &str,
    ok_text: &str,
    cancel_text: Option<&str>,
    fonts: &Fonts,
    scrollable: bool,
    ok_kind: i32,
    link_text: Option<&str>,
    extra_text: Option<&str>,
) -> i32 {
    // 1 = OK/action, 3 = extra footer button, 0 = cancel/close.
    if !register_custom_classes() {
        return 0;
    }
    unsafe {
        let class_name = wide("BootraModal");
        let class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(modal_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: GetModuleHandleW(std::ptr::null()),
            h_icon: app_icon(),
            h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbr_background: cached_brush(COL_BG),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        // Registering an existing class fails harmlessly; the cached
        // brush means nothing leaks either way.
        RegisterClassW(&class);
        // Auto-size compactly to the content (logical px): measure the
        // wrapped body text with the real font, cap the width at the
        // old 480 and the height at a sensible maximum, and switch
        // over-long bodies to the scrollable view instead of clipping
        // or leaving a huge empty window around a short message.
        const PAD_X: i32 = 24;
        const PAD_TOP: i32 = 20;
        const GAP: i32 = 18;
        const BTN_H: i32 = 40;
        const PAD_BOTTOM: i32 = 20;
        let work = work_area();
        let max_w = 480.min(unscale(work.right - work.left) - 32).max(280);
        let min_w = if extra_text.is_some() {
            452
        } else if cancel_text.is_some() {
            380
        } else {
            320
        }
        .min(max_w);
        let (natural_w, _) = dialog_text_metrics(parent, fonts.normal, body, max_w - 2 * PAD_X);
        let w = (natural_w + 2 * PAD_X).clamp(min_w, max_w);
        let text_w = w - 2 * PAD_X;
        // About (the only modal with a link) gets a logo header.
        let header_h = if link_text.is_some() { 72 } else { 0 };
        let max_client_h = (unscale(work.bottom - work.top) - 72).clamp(240, 480);
        let max_text_h =
            (max_client_h - PAD_TOP - header_h - GAP - BTN_H - PAD_BOTTOM).max(60);
        let mut scrollable = scrollable;
        let text_h = if scrollable {
            // BootraLog wraps inside text_w - 36 at 20px lines + padding.
            let lines = log_wrap_lines(parent, fonts.normal, body, text_w - 36);
            (lines * 20 + 12).clamp(32, max_text_h)
        } else {
            let (_, wrapped_h) = dialog_text_metrics(parent, fonts.normal, body, text_w);
            let needed = (wrapped_h + 2).max(20);
            if needed > max_text_h {
                scrollable = true;
                max_text_h
            } else {
                needed
            }
        };
        let h = PAD_TOP + header_h + text_h + GAP + BTN_H + PAD_BOTTOM;
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: sc(w),
            bottom: sc(h),
        };
        AdjustWindowRectExForDpi(&mut rect, style, 0, 0, current_dpi());
        let (outer_w, outer_h) = (rect.right - rect.left, rect.bottom - rect.top);
        let (pos_x, pos_y) = centered_on_parent(parent, outer_w, outer_h);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide(title).as_ptr(),
            style,
            pos_x,
            pos_y,
            outer_w,
            outer_h,
            parent,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return 0;
        }
        let mut state = Box::new(ModalState {
            result: false,
            extra: false,
            done: false,
            logo: link_text.is_some(),
        });
        SetWindowLongPtrW(hwnd, -21, &mut *state as *mut ModalState as isize);

        let text = if scrollable {
            let view = mk(hwnd, "BootraLog", "", WS_TABSTOP, -1, fonts.normal);
            SendMessageW(view, MSG_SET_WRAP, 1, 0);
            SendMessageW(view, WM_SETTEXT, 0, wide(body).as_ptr() as Lparam);
            view
        } else {
            mk(
                hwnd,
                "STATIC",
                body,
                (if link_text.is_some() { SS_CENTER } else { SS_LEFT }) | SS_NOPREFIX,
                -1,
                fonts.normal,
            )
        };
        place(text, PAD_X, PAD_TOP + header_h, text_w, text_h);
        // Create Cancel before the action so keyboard order matches the
        // visual left-to-right order of the right-aligned button group.
        let cancel = cancel_text.map(|t| {
            mk(
                hwnd,
                "BootraButton",
                t,
                WS_TABSTOP,
                ID_MODAL_CANCEL,
                fonts.normal,
            )
        });
        let ok = mk(
            hwnd,
            "BootraButton",
            ok_text,
            WS_TABSTOP,
            ID_MODAL_OK,
            fonts.button_small,
        );
        SendMessageW(ok, MSG_SET_KIND, ok_kind as Wparam, 0);
        if text.is_null() || ok.is_null() || cancel.map(|c| c.is_null()).unwrap_or(false) {
            SetWindowLongPtrW(hwnd, -21, 0);
            DestroyWindow(hwnd);
            return 0;
        }
        // Conventional dialog footer: one right-aligned group, shared
        // 40px height, 12px gap, 24px margins. Cancel is the quieter,
        // narrower button; the action is wider but no longer sprawling.
        let btn_y = h - PAD_BOTTOM - BTN_H;
        if let Some(cancel) = cancel {
            place(cancel, w - PAD_X - 168 - 12 - 112, btn_y, 112, BTN_H);
            place(ok, w - PAD_X - 168, btn_y, 168, BTN_H);
        } else {
            place(ok, w - PAD_X - 112, btn_y, 112, BTN_H);
        }
        let link = link_text.map(|t| mk(hwnd, "BootraButton", t, WS_TABSTOP, ID_MODAL_LINK, fonts.normal));
        if let Some(link) = link {
            place(link, PAD_X, btn_y, 112, BTN_H);
        }
        if let Some(t) = extra_text {
            let extra = mk(hwnd, "BootraButton", t, WS_TABSTOP, ID_MODAL_EXTRA, fonts.normal);
            // Between the link (left) and Close (right); wider label.
            place(extra, PAD_X + 112 + 12, btn_y, 168, BTN_H);
        }
        // Modal guard lives here so EVERY modal (confirmations,
        // About, message boxes) queues worker/device/DPI messages
        // in wnd_proc instead of handling them re-entrantly. The
        // depth counter keeps nested modals from re-enabling the
        // parent early. Focus is saved and restored around the modal.
        let prev_focus = GetFocus();
        let app_ptr = if parent.is_null() {
            std::ptr::null_mut()
        } else {
            GetWindowLongPtrW(parent, -21) as *mut App
        };
        if !app_ptr.is_null() {
            let depth = std::ptr::addr_of_mut!((*app_ptr).modal_depth);
            *depth = (*depth).saturating_add(1);
        }
        if !parent.is_null() {
            EnableWindow(parent, 0);
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        // Safe default: Cancel gets focus, so Enter/Space cannot format.
        SetFocus(cancel.unwrap_or(ok));
        let mut msg = Msg::default();
        let mut quit = false;
        loop {
            if state.done {
                break;
            }
            let got = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if got == 0 {
                quit = true;
                break;
            }
            if got < 0 {
                break;
            }
            if msg.message == WM_KEYDOWN && msg.w_param == 0x0D && is_custom_control(GetFocus()) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Never leave an orphan modal pointing at freed state.
        if IsWindow(hwnd) != 0 {
            SetWindowLongPtrW(hwnd, -21, 0);
            DestroyWindow(hwnd);
        }
        let mut depth_after = 0;
        if !app_ptr.is_null() {
            let depth = std::ptr::addr_of_mut!((*app_ptr).modal_depth);
            *depth = (*depth).saturating_sub(1);
            depth_after = *depth;
        }
        if !parent.is_null() && depth_after == 0 {
            EnableWindow(parent, 1);
        }
        if !prev_focus.is_null()
            && IsWindow(prev_focus) != 0
            && IsWindowEnabled(prev_focus) != 0
        {
            SetFocus(prev_focus);
        } else if !parent.is_null() && depth_after == 0 {
            SetFocus(parent);
        }
        if quit {
            PostQuitMessage(0);
        }
        if state.extra {
            3
        } else if state.result {
            1
        } else {
            0
        }
    }
}

fn message_box(app: &mut App, text: &str, caption: &str) {
    let parent = app.hwnd;
    show_modal_inner(parent, caption, text, "OK", None, &app.fonts, false, 1, None, None);
    // Messages queued while this modal was open must not sit stuck
    // until some later modal happens to drain them.
    drain_pending(app);
}

/// After a modal closes, re-post messages that arrived while it was
/// open (result/disks/status/log) so they are handled in order by the
/// main loop instead of re-entering handlers under the modal.
fn drain_pending(app: &mut App) -> bool {
    if app.modal_depth > 0 {
        return false; // an outer modal is still open; keep queueing
    }
    let pending = std::mem::take(&mut app.pending);
    let device_changed = pending.iter().any(|(msg, _, _)| *msg == WM_DEVICECHANGE);
    for (msg, w, l) in pending {
        let mut posted = false;
        for _ in 0..50 {
            if unsafe { PostMessageW(app.hwnd, msg, w, l) } != 0 {
                posted = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !posted {
            // Queue is full/gone: leaking one payload is safer than
            // dropping it with the wrong type.
            let _ = l;
        }
    }
    if let Some(dpi) = app.pending_dpi.take() {
        apply_dpi(app, dpi, None);
    }
    device_changed
}

fn settings_summary(settings: &Settings) -> String {
    format!(
        "Boot mode: {} - timeout {}s - Windows 11 bypass {} - verify {}",
        match settings.boot_mode {
            BootMode::Both => "UEFI + Legacy",
            BootMode::Uefi => "UEFI only",
            BootMode::Legacy => "Legacy only",
        },
        settings.timeout_sec,
        if settings.win11_bypass { "on" } else { "off" },
        if settings.verify_after_write {
            "on"
        } else {
            "off"
        }
    )
}

fn single_settings_summary(settings: &Settings) -> String {
    format!(
        "Boot mode: {} - Windows 11 bypass {} - verify {}",
        match settings.boot_mode {
            BootMode::Both => "UEFI + Legacy",
            BootMode::Uefi => "UEFI only",
            BootMode::Legacy => "Legacy only",
        },
        if settings.win11_bypass { "on" } else { "off" },
        if settings.verify_after_write {
            "on"
        } else {
            "off"
        }
    )
}

fn start_operation(app: &mut App, update: bool) {
    if app.busy {
        return;
    }
    if update
        && !update_button_enabled(
            app.busy,
            app.refreshing,
            app.list_stale,
            app.selected_disk().is_some(),
            app.probe_state,
        )
    {
        // The button is disabled in this state; this is only a
        // second line behind it (the engine re-checks the drive
        // itself before writing anything, too).
        app.log("Update is only available for a drive Bootra prepared earlier.");
        return;
    }
    let Some(disk) = app.selected_disk().cloned() else {
        message_box(app, "Select a USB drive first.", "Bootra");
        return;
    };
    let settings = match app.settings() {
        Ok(settings) => settings,
        Err(e) => {
            message_box(app, &e, "Bootra");
            return;
        }
    };
    let snapshot = disk_snapshot(&disk);
    let size_gb = disk.size as f64 / 1_000_000_000.0;

    if update {
        let body = format!(
            "Update boot files on this drive?\n\n{}\n{:.1} GB - serial {}\n{}\n\nISOs kept. Nothing formatted. MBR/GPT unchanged.",
            disk.friendly_name,
            size_gb,
            sanitize_display_id(&disk.serial_number),
            settings_summary(&settings)
        );
        let confirmed = show_modal(
            app.hwnd,
            "Update?",
            &body,
            "Update",
            Some("Cancel"),
            &app.fonts,
        );
        let device_changed = drain_pending(app);
        if !confirmed {
            app.log("Update cancelled.");
            return;
        }
        if device_changed {
            app.log("Drive changed while confirming. Check the selection and try again.");
            return;
        }
    } else {
        let body = format!(
            "Are you sure you want to format this drive?\n\n{}\n{:.1} GB - serial {}\nPartition style: {} - {}\n\nEverything on this drive will be erased. This cannot be undone.",
            disk.friendly_name,
            size_gb,
            sanitize_display_id(&disk.serial_number),
            settings.partition_style.as_str(),
            settings_summary(&settings)
        );
        let confirmed = show_modal_danger(
            app.hwnd,
            "Format USB drive?",
            &body,
            "Format drive",
            Some("Cancel"),
            &app.fonts,
        );
        let device_changed = drain_pending(app);
        if !confirmed {
            app.log("Prepare cancelled.");
            return;
        }
        if device_changed {
            app.log("Drive changed while confirming. Check the selection and try again.");
            return;
        }
    }

    app.updating = update;
    app.op_single = false;
    app.op_boot_mode = settings.boot_mode;
    app.op_secure_boot = settings.secure_boot;
    app.display_pct = 0;
    app.progress_stage = if update { "Updating boot files" } else { "Preparing drive" };
    // No probe result may land mid-operation or enable Update
    // afterwards; the post-operation refresh re-probes.
    app.invalidate_probe();
    app.set_busy(true);
    app.log(if update {
        "Updating boot files..."
    } else {
        "Preparing USB drive..."
    });
    let target = app.hwnd as usize;
    let log = log_fn_for(app.hwnd);
    std::thread::spawn(move || {
        // See refresh_disks: catch_unwind for unwind builds, and a
        // panic-free gui-side body for the panic=abort release build,
        // so a worker failure posts an Err instead of wedging the UI
        // in the busy state (wherever unwinding is available).
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if update {
                engine::update_boot_files(&snapshot, &settings, &log)
            } else {
                engine::prepare(&snapshot, &settings, &log)
            }
        }))
        .unwrap_or_else(|_| Err("The operation failed unexpectedly.".to_string()));
        post_boxed(target, MSG_RESULT, result, true);
    });
}


#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: Hwnd,
    h_instance: *mut c_void,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *mut c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}
#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

/// Single mode ISO picker: .iso files only, must exist.
fn pick_iso_file(owner: Hwnd) -> Option<String> {
    let filter: Vec<u16> = "ISO files (*.iso)\0*.iso\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let mut buf = vec![0u16; 32768];
    let title = wide("Select ISO file");
    let def_ext = wide("iso");
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: owner,
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buf.as_mut_ptr(),
        n_max_file: buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        // OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER
        flags: 0x0000_1000 | 0x0000_0800 | 0x0000_0008 | 0x0008_0000,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn start_single_operation(app: &mut App) {
    if app.busy || app.mode != AppMode::Single {
        return;
    }
    let Some(iso_path) = app.single_iso.clone() else {
        message_box(app, "Select an ISO file first.", "Bootra");
        return;
    };
    let Some(disk) = app.selected_single_disk().cloned() else {
        message_box(app, "Select a USB drive first.", "Bootra");
        return;
    };
    let settings = app.settings_single();
    let iso_name = iso_path.rsplit(['\\', '/']).next().unwrap_or(&iso_path).to_string();
    let size_gb = disk.size as f64 / 1_000_000_000.0;
    let body = format!(
        "Write this ISO to the drive?\n\n{iso_name}\n\n{}\n{:.1} GB - serial {}\nPartition style: {} - {}\n\nEverything on this drive will be erased and the ISO files extracted onto it. This cannot be undone.",
        disk.friendly_name,
        size_gb,
        sanitize_display_id(&disk.serial_number),
        settings.partition_style.as_str(),
        single_settings_summary(&settings)
    );
    let confirmed = show_modal_danger(
        app.hwnd,
        "Format USB drive?",
        &body,
        "Write ISO",
        Some("Cancel"),
        &app.fonts,
    );
    let device_changed = drain_pending(app);
    if !confirmed {
        app.log("Write cancelled.");
        return;
    }
    if device_changed {
        app.log("Drive changed while confirming. Check the selection and try again.");
        return;
    }
    let snapshot = disk_snapshot(&disk);
    app.updating = false;
    app.op_single = true;
    app.op_boot_mode = settings.boot_mode;
    app.op_secure_boot = true;
    app.invalidate_probe();
    app.single_pct = Some(0);
    app.display_pct = 0;
    app.progress_stage = "Preparing";
    app.op_cancel.store(false, Ordering::Relaxed);
    app.cancelling = false;
    app.set_busy(true);
    unsafe {
        SetWindowTextW(app.ctl(ID_S_CANCEL), wide("Cancel").as_ptr());
        EnableWindow(app.ctl(ID_S_CANCEL), 1);
        ShowWindow(app.ctl(ID_S_CANCEL), SW_SHOW);
        ShowWindow(app.ctl(ID_S_WRITE), 0);
    }
    app.log("Writing ISO to USB drive...");
    let target = app.hwnd as usize;
    let log = log_fn_for(app.hwnd);
    let progress: engine::ProgressFn = std::sync::Arc::new(move |pct: u32, stage: u32| {
        unsafe { PostMessageW(target as Hwnd, MSG_SINGLE_PROGRESS, pct as Wparam, stage as Lparam) };
    });
    let cancel = app.op_cancel.clone();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine::prepare_single(&snapshot, &settings, &iso_path, &log, &progress, &cancel)
        }))
        .unwrap_or_else(|_| Err("The operation failed unexpectedly.".to_string()));
        post_boxed(target, MSG_RESULT, result, true);
    });
}

/// Visible Copy feedback (KiA: button felt unclicked): gold
/// "Copied \u{2713}" for ~1.5s, then back to plain Copy.
fn copy_feedback(app: &mut App) {
    app.copy_feedback_ticks = 13; // 13 x 120ms timer ticks
    for id in [ID_LOG_COPY, ID_S_LOG_COPY] {
        unsafe {
            SetWindowTextW(app.ctl(id), wide("Copied \u{2713}").as_ptr());
            SendMessageW(app.ctl(id), MSG_SET_KIND, 1, 0);
            InvalidateRect(app.ctl(id), std::ptr::null(), 1);
        }
    }
}

fn on_command(app: &mut App, id: i32, code: u32) {
    match (id, code) {
        (ID_REFRESH, BN_CLICKED) => {
            app.log("Refreshing USB drive list...");
            refresh_disks(app);
        }
        (ID_DISK_COMBO, CBN_SELCHANGE) => {
            app.selection_lost = false;
            app.refresh_action_state();
            request_status(app);
        }
        (ID_CANCEL_DL, BN_CLICKED) => {
            app.download_cancel.store(true, Ordering::Relaxed);
            app.log("Cancelling download...");
        }
        (ID_TAB_MULTI, BN_CLICKED) => {
            if !app.busy && app.mode != AppMode::Multi {
                app.mode = AppMode::Multi;
                app.apply_mode();
                // Fresh list for the tab just shown; a drive plugged
                // in while the other tab was up must appear here.
                refresh_disks(app);
            }
        }
        (ID_TAB_SINGLE, BN_CLICKED) => {
            if !app.busy && app.mode != AppMode::Single {
                app.mode = AppMode::Single;
                app.apply_mode();
                refresh_disks(app);
            }
        }
        (ID_S_BROWSE, BN_CLICKED) => {
            if !app.busy {
                if let Some(path) = pick_iso_file(app.hwnd) {
                    app.single_iso = Some(path.clone());
                    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
                    unsafe { SetWindowTextW(app.ctl(ID_S_ISO_PATH), wide(&name).as_ptr()) };
                    app.log(&format!("Selected ISO: {name}"));
                    app.refresh_action_state();
                }
            }
        }
        (ID_S_REFRESH, BN_CLICKED) => {
            app.log("Refreshing USB drive list...");
            refresh_disks(app);
        }
        (ID_S_DISK_COMBO, CBN_SELCHANGE) => {
            app.single_selection_lost = false;
            app.refresh_action_state();
        }
        (ID_S_WRITE, BN_CLICKED) => start_single_operation(app),
        (ID_S_CANCEL, BN_CLICKED) => {
            if app.busy && app.op_single && !app.cancelling {
                app.cancelling = true;
                app.op_cancel.store(true, Ordering::Relaxed);
                app.progress_stage = "Cancelling...";
                unsafe {
                    SetWindowTextW(app.ctl(ID_S_CANCEL), wide("Cancelling...").as_ptr());
                    EnableWindow(app.ctl(ID_S_CANCEL), 0);
                }
                app.log("Cancelling... stopping at the next safe point.");
                invalidate_progress(app);
            }
        }
        (ID_LOG_TOGGLE, BN_CLICKED) | (ID_S_LOG_TOGGLE, BN_CLICKED) => {
            app.log_open = !app.log_open;
            resize_to_content(app);
            app.apply_mode();
        }
        (ID_LOG_COPY, BN_CLICKED) => {
            unsafe { SendMessageW(app.ctl(ID_LOG), MSG_LOG_COPY_ALL, 0, 0) };
            copy_feedback(app);
            app.log("Log copied to clipboard.");
        }
        (ID_S_LOG_COPY, BN_CLICKED) => {
            unsafe { SendMessageW(app.ctl(ID_S_LOG), MSG_LOG_COPY_ALL, 0, 0) };
            copy_feedback(app);
            app.log("Log copied to clipboard.");
        }
        (ID_PREPARE, BN_CLICKED) => start_operation(app, false),
        (ID_UPDATE, BN_CLICKED) => start_operation(app, true),
        (ID_ABOUT, BN_CLICKED) => {
            if app.busy {
                return;
            }
            let choice = show_modal_inner(
                app.hwnd,
                "About Bootra",
                &about_text(),
                "Close",
                None,
                &app.fonts,
                false,
                0,
                Some("GitHub"),
                Some("Check for updates"),
            );
            drain_pending(app);
            if choice == 3 {
                app.log("Checking GitHub for a newer version...");
                start_update_check(app.hwnd);
            }
        }
        (ID_TIMEOUT, EN_SETFOCUS) => {
            app.timeout_focused = true;
            unsafe { InvalidateRect(app.hwnd, std::ptr::null(), 0) };
        }
        (ID_TIMEOUT, EN_KILLFOCUS) => {
            app.timeout_focused = false;
            unsafe { InvalidateRect(app.hwnd, std::ptr::null(), 0) };
        }
        _ => {}
    }
}

fn apply_fonts(app: &App) {
    for id in [
        ID_DISK_COMBO,
        ID_REFRESH,
        ID_STATUS,
        ID_STYLE,
        ID_BOOTMODE,
        ID_TIMEOUT,
        ID_BYPASS,
        ID_SECUREBOOT,
        ID_VERIFY,
        ID_PREPARE,
        ID_UPDATE,
        ID_LOG,
        ID_LOG_COPY,
        ID_LOG_TOGGLE,
        ID_ABOUT,
        ID_TAB_MULTI,
        ID_TAB_SINGLE,
        ID_S_ISO_PATH,
        ID_S_BROWSE,
        ID_S_DISK_COMBO,
        ID_S_REFRESH,
        ID_S_STYLE,
        ID_S_BOOTMODE,
        ID_S_BYPASS,
        ID_S_VERIFY,
        ID_S_WRITE,
        ID_S_CANCEL,
        ID_S_LOG,
        ID_S_LOG_COPY,
        ID_S_LOG_TOGGLE,
    ] {
        let font = match id {
            ID_STATUS | ID_ABOUT | ID_BYPASS | ID_SECUREBOOT | ID_VERIFY | ID_REFRESH | ID_LOG_COPY | ID_S_LOG_COPY | ID_LOG_TOGGLE | ID_S_LOG_TOGGLE | ID_S_ISO_PATH | ID_S_BROWSE | ID_S_REFRESH | ID_S_BYPASS | ID_S_VERIFY => {
                app.fonts.small
            }
            ID_PREPARE | ID_S_WRITE => app.fonts.button,
            ID_UPDATE | ID_TAB_MULTI | ID_TAB_SINGLE => app.fonts.button_small,
            ID_LOG | ID_S_LOG => app.fonts.mono,
            _ => app.fonts.normal,
        };
        unsafe { SendMessageW(app.ctl(id), WM_SETFONT, font as Wparam, 1) };
    }
}

fn apply_dpi(app: &mut App, dpi: u32, suggested: Option<Rect>) {
    for id in [ID_DISK_COMBO, ID_STYLE, ID_BOOTMODE, ID_S_DISK_COMBO, ID_S_STYLE, ID_S_BOOTMODE] {
        let ctl = app.ctl(id);
        let st = state_of::<DropState>(ctl);
        if !st.is_null() {
            drop_close_popup(ctl, unsafe { &mut *st }, false);
        }
    }
    set_scale_dpi(dpi);
    fit_scale_to_work_area();
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: sc(WIN_W),
        bottom: sc(win_h(&app)),
    };
    unsafe { AdjustWindowRectExForDpi(&mut rect, style, 0, 0, current_dpi()) };
    let (outer_w, outer_h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (x, y) = match suggested {
        // Trust the system-suggested position (it may be on another
        // monitor); only the scale/size are fitted above.
        Some(r) => (r.left, r.top),
        None => {
            let mut cur = Rect::default();
            unsafe { GetWindowRect(app.hwnd, &mut cur) };
            // Keep the resized window inside the work area.
            let work = work_area();
            (
                cur.left.clamp(work.left, (work.right - outer_w).max(work.left)),
                cur.top.clamp(work.top, (work.bottom - outer_h).max(work.top)),
            )
        }
    };
    unsafe {
        SetWindowPos(
            app.hwnd,
            std::ptr::null_mut(),
            x,
            y,
            outer_w,
            outer_h,
            0x0014, // NOZORDER | NOACTIVATE
        )
    };
    let old = std::mem::replace(&mut app.fonts, Fonts::create());
    apply_fonts(app);
    old.delete();
    layout(app);
}

extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Lresult {
    unsafe {
        let app_ptr = GetWindowLongPtrW(hwnd, -21) as *mut App;
        if app_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // While a modal dialog is open, queue worker messages instead
        // of handling them re-entrantly under the modal.
        if std::ptr::addr_of!((*app_ptr).modal_depth).read() > 0 {
            match msg {
                MSG_LOG | MSG_DISKS | MSG_STATUS | MSG_RESULT | MSG_UPDATE_CHECK | MSG_DL_PROGRESS | MSG_DL_DONE | MSG_SINGLE_PROGRESS | WM_DEVICECHANGE => {
                    (*std::ptr::addr_of_mut!((*app_ptr).pending)).push((msg, w, l));
                    return 0;
                }
                WM_DPICHANGED => {
                    *std::ptr::addr_of_mut!((*app_ptr).pending_dpi) = Some((w & 0xFFFF) as u32);
                    return 0;
                }
                WM_COMMAND | WM_CLOSE | WM_TIMER => return 0,
                _ => {}
            }
        }
        let app = &mut *app_ptr;
        match msg {
            WM_PAINT => {
                paint(app);
                0
            }
            WM_ERASEBKGND => 1,
            WM_DPICHANGED => {
                let suggested = *(l as *const Rect);
                apply_dpi(app, (w & 0xFFFF) as u32, Some(suggested));
                0
            }
            WM_DEVICECHANGE => {
                if !app.busy {
                    app.list_stale = true;
                    app.refresh_action_state();
                    // If a refresh is already running this sets the
                    // refresh-again flag instead of being dropped.
                    refresh_disks(app);
                }
                0
            }
            WM_TIMER => {
                if app.copy_feedback_ticks > 0 {
                    app.copy_feedback_ticks -= 1;
                    if app.copy_feedback_ticks == 0 {
                        for id in [ID_LOG_COPY, ID_S_LOG_COPY] {
                            SetWindowTextW(app.ctl(id), wide("Copy").as_ptr());
                            SendMessageW(app.ctl(id), MSG_SET_KIND, (-1i32) as Wparam, 0);
                            InvalidateRect(app.ctl(id), std::ptr::null(), 1);
                        }
                    }
                }
                if app.busy {
                    app.progress_tick = app.progress_tick.wrapping_add(1);
                    if let Some(target) = app.single_pct.or(app.download_pct) {
                        // Smooth and monotonic: ease toward the
                        // target, never jump backward.
                        if app.display_pct < target {
                            let step = ((target - app.display_pct) / 4).max(1);
                            app.display_pct = (app.display_pct + step).min(target);
                        }
                    }
                    invalidate_progress(app);
                }
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let color = if GetDlgCtrlID(l as Hwnd) == ID_STATUS {
                    COL_MUTED
                } else {
                    COL_INK
                };
                SetTextColor(w as Hdc, color);
                SetBkColor(w as Hdc, COL_BG);
                cached_brush(COL_BG) as Lresult
            }
            WM_CTLCOLOREDIT => {
                SetTextColor(w as Hdc, COL_INK);
                SetBkColor(w as Hdc, COL_FIELD);
                cached_brush(COL_FIELD) as Lresult
            }
            WM_COMMAND => {
                let id = (w & 0xFFFF) as i32;
                let code = ((w >> 16) & 0xFFFF) as u32;
                on_command(app, id, code);
                0
            }
            MSG_LOG => {
                let line = *Box::from_raw(l as *mut String);
                app.log(&line);
                0
            }
            MSG_DISKS => {
                let (generation, result) =
                    *Box::from_raw(l as *mut (u64, Result<Vec<DiskInfo>, String>));
                if generation != app.refresh_gen {
                    return 0; // stale refresh, a newer one is in flight
                }
                app.refreshing = false;
                match result {
                    Ok(disks) => {
                        app.list_stale = false;
                        // Preserve the user's selection by disk identity,
                        // never silently jump to a different drive.
                        let previous = app.selected_disk().cloned();
                        let previous_single = app.selected_single_disk().cloned();
                        app.disks = disks;
                        let combo = app.ctl(ID_DISK_COMBO);
                        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
                        for disk in &app.disks {
                            let text = format!(
                                "{} - {:.1} GB - {}",
                                disk.friendly_name,
                                disk.size as f64 / 1_000_000_000.0,
                                sanitize_display_id(&disk.serial_number)
                            );
                            SendMessageW(combo, CB_ADDSTRING, 0, wide(&text).as_ptr() as Lparam);
                        }
                        // Single tab combo: same list, own selection.
                        {
                            let scombo = app.ctl(ID_S_DISK_COMBO);
                            SendMessageW(scombo, CB_RESETCONTENT, 0, 0);
                            for disk in &app.disks {
                                let text = format!(
                                    "{} - {:.1} GB - {}",
                                    disk.friendly_name,
                                    disk.size as f64 / 1_000_000_000.0,
                                    sanitize_display_id(&disk.serial_number)
                                );
                                SendMessageW(scombo, CB_ADDSTRING, 0, wide(&text).as_ptr() as Lparam);
                            }
                            let found_s = previous_single.as_ref().and_then(|prev| {
                                app.disks.iter().position(|d| {
                                    (!prev.serial_number.is_empty() || !prev.unique_id.is_empty())
                                        && d.number == prev.number
                                        && d.size == prev.size
                                        && d.serial_number == prev.serial_number
                                        && d.unique_id == prev.unique_id
                                })
                            });
                            match found_s {
                                Some(index) => {
                                    app.single_selection_lost = false;
                                    SendMessageW(scombo, CB_SETCURSEL, index, 0);
                                }
                                None if previous_single.is_some() || app.single_selection_lost => {
                                    app.single_selection_lost = true;
                                    SendMessageW(scombo, CB_SETCURSEL, -1isize as Wparam, 0);
                                }
                                None if !app.disks.is_empty() => {
                                    SendMessageW(scombo, CB_SETCURSEL, 0, 0);
                                }
                                None => {}
                            }
                        }
                        if app.disks.is_empty() {
                            if previous.is_some() {
                                app.selection_lost = true;
                            }
                            // Invalidate any in-flight probe result.
                            app.invalidate_probe();
                            app.log("No USB drive found. Plug one in and click Refresh.");
                            app.status_text = "Bootra on device: -".into();
                            SetWindowTextW(app.ctl(ID_STATUS), wide(&app.status_text).as_ptr());
                        } else {
                            let found = previous.as_ref().and_then(|prev| {
                                app.disks.iter().position(|d| {
                                    // Preserve only with a real identity:
                                    // empty serial+uid would match any
                                    // same-size stick on the same number.
                                    (!prev.serial_number.is_empty()
                                        || !prev.unique_id.is_empty())
                                        && d.number == prev.number
                                        && d.size == prev.size
                                        && d.serial_number == prev.serial_number
                                        && d.unique_id == prev.unique_id
                                })
                            });
                            app.log(&format!("Found {} USB drive(s).", app.disks.len()));
                            match found {
                                Some(index) => {
                                    app.selection_lost = false;
                                    SendMessageW(combo, CB_SETCURSEL, index, 0);
                                    request_status(app);
                                }
                                None if previous.is_some() || app.selection_lost => {
                                    // The selected drive vanished: never
                                    // silently jump to a different drive.
                                    // Leave no selection until the user
                                    // picks one explicitly.
                                    app.selection_lost = true;
                                    app.invalidate_probe();
                                    SendMessageW(combo, CB_SETCURSEL, -1isize as Wparam, 0);
                                    app.status_text = "Bootra on device: -".into();
                                    SetWindowTextW(
                                        app.ctl(ID_STATUS),
                                        wide(&app.status_text).as_ptr(),
                                    );
                                    app.log(
                                        "The previously selected drive is no longer present; select a drive.",
                                    );
                                }
                                None => {
                                    SendMessageW(combo, CB_SETCURSEL, 0, 0);
                                    request_status(app);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        app.invalidate_probe();
                        app.list_stale = true;
                        app.status_text = "Bootra on device: could not list drives".into();
                        SetWindowTextW(app.ctl(ID_STATUS), wide(&app.status_text).as_ptr());
                        app.log(&format!("Error listing USB drives: {e}"));
                    }
                }
                app.refresh_action_state();
                if app.refresh_again {
                    app.refresh_again = false;
                    refresh_disks(app);
                }
                0
            }
            MSG_STATUS => {
                let (generation, snapshot, probe) =
                    *Box::from_raw(l as *mut (u64, DiskSnapshot, BootraProbe));
                // Stale results (selection changed, drive unplugged,
                // refresh/device change since the probe started)
                // are dropped: they must never enable Update for
                // the wrong disk.
                let selected = app.selected_disk().map(disk_snapshot);
                if probe_result_applies(
                    generation,
                    app.status_gen,
                    &snapshot,
                    selected.as_ref(),
                ) {
                    app.probe_state = Some(probe);
                    app.status_text = status_text_for_probe(probe).into();
                    SetWindowTextW(app.ctl(ID_STATUS), wide(&app.status_text).as_ptr());
                    app.refresh_action_state();
                }
                0
            }
            MSG_UPDATE_CHECK => {
                let outcome = *Box::from_raw(l as *mut UpdateCheckOutcome);
                if app.pending_update.is_none() {
                    app.pending_update = Some(outcome);
                }
                maybe_show_update(app);
                0
            }
            MSG_DL_PROGRESS => {
                let pct = (w as u32).min(100);
                if app.download_pct != Some(pct) {
                    app.download_pct = Some(pct);
                    app.progress_stage = "Downloading update";
                    invalidate_progress(app);
                }
                0
            }
            MSG_SINGLE_PROGRESS => {
                let pct = (w as u32).min(100);
                let stage = single_stage_label(l as u32);
                let changed = app.single_pct != Some(pct.max(app.single_pct.unwrap_or(0)))
                    || (!app.cancelling && app.progress_stage != stage);
                app.single_pct = Some(pct.max(app.single_pct.unwrap_or(0)));
                if !app.cancelling {
                    app.progress_stage = stage;
                }
                if changed {
                    invalidate_progress(app);
                }
                0
            }
            MSG_DL_DONE => {
                let result = *Box::from_raw(l as *mut Result<String, String>);
                app.download_pct = None;
                ShowWindow(app.ctl(ID_CANCEL_DL), 0); // SW_HIDE
                app.set_busy(false);
                match result {
                    Ok(version) => {
                        app.log(&format!("Updated to Bootra v{version}. Restarting..."));
                        // Relaunch the new exe; it waits for this
                        // copy's single-instance mutex to clear.
                        engine::relaunch_self();
                        DestroyWindow(hwnd);
                    }
                    Err(e) => {
                        app.log(&format!("Update: {e}"));
                        message_box(app, &e, "Bootra update");
                        maybe_show_update(app);
                    }
                }
                0
            }
            MSG_RESULT => {
                if app.single_pct == Some(100) {
                    app.progress_stage = "Done";
                }
                app.single_pct = None;
                app.cancelling = false;
                unsafe {
                    ShowWindow(app.ctl(ID_S_CANCEL), 0);
                    if app.mode == AppMode::Single {
                        ShowWindow(app.ctl(ID_S_WRITE), SW_SHOW);
                    }
                }
                invalidate_progress(app);
                let result = *Box::from_raw(l as *mut Result<(), String>);
                // The drive just changed (or may have); Update
                // stays disabled until the refresh below re-probes.
                app.invalidate_probe();
                app.set_busy(false);
                match result {
                    Ok(()) => {
                        app.log("Finished.");
                        let sb_on = app.op_secure_boot;
                        let has_uefi = app.op_boot_mode != BootMode::Legacy;
                        let text = if app.op_single {
                            single_done_text().to_string()
                        } else if app.updating {
                            multi_updated_text(has_uefi, sb_on)
                        } else {
                            multi_prepared_text(has_uefi, sb_on)
                        };
                        message_box(app, &text, "Your drive is ready \u{2713}");
                    }
                    Err(e) if is_cancelled_error(&e) => {
                        app.progress_stage = "Cancelled";
                        app.log("Cancelled by user.");
                        message_box(
                            app,
                            "Cancelled.\n\nThe drive may be incomplete and not bootable yet. Run Single Write again to rewrite it, or safely remove the drive.",
                            "Bootra",
                        );
                    }
                    Err(e) => {
                        app.log(&format!("ERROR: {e}"));
                        message_box(app, &e, "Bootra - operation failed");
                    }
                }
                refresh_disks(app);
                maybe_show_update(app);
                0
            }
            WM_CLOSE => {
                if app.busy {
                    message_box(
                        app,
                        if app.op_single {
                            "Writing is still running. Use the Cancel button to stop it safely."
                        } else {
                            "An operation is still running. Wait for it to finish."
                        },
                        "Bootra",
                    );
                    0
                } else {
                    DestroyWindow(hwnd);
                    0
                }
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn create_controls(app: &App) -> bool {
    let parent = app.hwnd;
    let f = &app.fonts;
    // Created first so tab order follows the visual layout (About is
    // top-right); initial focus is set to the disk combo in run().
    mk(
        parent,
        "BootraButton",
        "About",
        WS_TABSTOP,
        ID_ABOUT,
        f.small,
    );
    combo(parent, ID_DISK_COMBO, f.normal, &[], 0);
    mk(
        parent,
        "BootraButton",
        "Refresh",
        WS_TABSTOP,
        ID_REFRESH,
        f.small,
    );
    mk(
        parent,
        "STATIC",
        "Bootra on device: -",
        SS_LEFT,
        ID_STATUS,
        f.small,
    );
    combo(parent, ID_STYLE, f.normal, &["MBR", "GPT"], 0);
    combo(
        parent,
        ID_BOOTMODE,
        f.normal,
        &["UEFI + Legacy (both)", "UEFI only", "Legacy only"],
        0,
    );
    mk(
        parent,
        "EDIT",
        "10",
        WS_TABSTOP | ES_NUMBER,
        ID_TIMEOUT,
        f.normal,
    );
    mk(
        parent,
        "BootraCheck",
        "Bypass Windows 11 checks (TPM/Secure Boot/RAM/CPU/Storage)",
        WS_TABSTOP,
        ID_BYPASS,
        f.small,
    );
    mk(
        parent,
        "BootraCheck",
        "Secure Boot support",
        WS_TABSTOP,
        ID_SECUREBOOT,
        f.small,
    );
    mk(
        parent,
        "BootraCheck",
        "Verify drive after writing",
        WS_TABSTOP,
        ID_VERIFY,
        f.small,
    );
    unsafe {
        SendMessageW(app.ctl(ID_VERIFY), BM_SETCHECK, 1, 0);
        SendMessageW(app.ctl(ID_SECUREBOOT), BM_SETCHECK, 1, 0);
        SendMessageW(app.ctl(ID_SECUREBOOT), MSG_SET_KIND, 1, 0);
        // Settings-row mode: labels are painted in the label column,
        // the controls are only the switches in the control column.
        SendMessageW(app.ctl(ID_BYPASS), MSG_SET_KIND, 1, 0);
        SendMessageW(app.ctl(ID_VERIFY), MSG_SET_KIND, 1, 0);
    }
    mk(
        parent,
        "BootraButton",
        "Start",
        WS_TABSTOP,
        ID_PREPARE,
        f.button,
    );
    mk(
        parent,
        "BootraButton",
        "Update\nKeep ISOs - no format",
        WS_TABSTOP,
        ID_UPDATE,
        f.button_small,
    );
    mk(parent, "BootraLog", "", WS_TABSTOP, ID_LOG, f.mono);
    mk(parent, "BootraButton", "Copy", WS_TABSTOP, ID_LOG_COPY, f.small);
    mk(parent, "BootraButton", "Show log", WS_TABSTOP, ID_LOG_TOGGLE, f.small);
    // Log lines wrap: a long error must be fully readable, never
    // cut off at the right edge (v0.8.0 field report).
    unsafe { SendMessageW(app.ctl(ID_LOG), MSG_SET_WRAP, 1, 0) };
    // Shown only while a self-update download runs (over the
    // Update button's place); hidden the rest of the time.
    mk(
        parent,
        "BootraButton",
        "Cancel download",
        WS_TABSTOP,
        ID_CANCEL_DL,
        f.button_small,
    );
    unsafe { ShowWindow(app.ctl(ID_CANCEL_DL), 0) }; // SW_HIDE
    mk(parent, "BootraButton", "Multi", WS_TABSTOP, ID_TAB_MULTI, f.button_small);
    mk(parent, "BootraButton", "Single", WS_TABSTOP, ID_TAB_SINGLE, f.button_small);
    mk(parent, "STATIC", "No ISO selected", SS_LEFT, ID_S_ISO_PATH, f.small);
    mk(parent, "BootraButton", "Select ISO", WS_TABSTOP, ID_S_BROWSE, f.small);
    combo(parent, ID_S_DISK_COMBO, f.normal, &[], 0);
    mk(parent, "BootraButton", "Refresh", WS_TABSTOP, ID_S_REFRESH, f.small);
    combo(parent, ID_S_STYLE, f.normal, &["MBR", "GPT"], 0);
    combo(parent, ID_S_BOOTMODE, f.normal, &["UEFI + Legacy (both)", "UEFI only", "Legacy only"], 0);
    mk(parent, "BootraCheck", "Bypass Windows 11 checks", WS_TABSTOP, ID_S_BYPASS, f.small);
    mk(parent, "BootraCheck", "Verify drive after writing", WS_TABSTOP, ID_S_VERIFY, f.small);
    unsafe {
        SendMessageW(app.ctl(ID_S_VERIFY), BM_SETCHECK, 1, 0);
        SendMessageW(app.ctl(ID_S_BYPASS), MSG_SET_KIND, 1, 0);
        SendMessageW(app.ctl(ID_S_VERIFY), MSG_SET_KIND, 1, 0);
    }
    mk(parent, "BootraButton", "Write", WS_TABSTOP, ID_S_WRITE, f.button);
    // Shown only while Single Write runs, in Write's place.
    mk(parent, "BootraButton", "Cancel", WS_TABSTOP, ID_S_CANCEL, f.button);
    unsafe { ShowWindow(app.ctl(ID_S_CANCEL), 0) }; // SW_HIDE
    mk(parent, "BootraLog", "", WS_TABSTOP, ID_S_LOG, f.mono);
    mk(parent, "BootraButton", "Copy", WS_TABSTOP, ID_S_LOG_COPY, f.small);
    mk(parent, "BootraButton", "Show log", WS_TABSTOP, ID_S_LOG_TOGGLE, f.small);
    unsafe { SendMessageW(app.ctl(ID_S_LOG), MSG_SET_WRAP, 1, 0) };
    unsafe {
        SendMessageW(app.ctl(ID_TIMEOUT), EM_SETLIMITTEXT, 3, 0);
    }
    [
        ID_DISK_COMBO,
        ID_REFRESH,
        ID_STATUS,
        ID_STYLE,
        ID_BOOTMODE,
        ID_TIMEOUT,
        ID_BYPASS,
        ID_SECUREBOOT,
        ID_VERIFY,
        ID_PREPARE,
        ID_UPDATE,
        ID_LOG,
        ID_LOG_COPY,
        ID_ABOUT,
        ID_TAB_MULTI,
        ID_TAB_SINGLE,
        ID_S_ISO_PATH,
        ID_S_BROWSE,
        ID_S_DISK_COMBO,
        ID_S_REFRESH,
        ID_S_STYLE,
        ID_S_BOOTMODE,
        ID_S_BYPASS,
        ID_S_VERIFY,
        ID_S_WRITE,
        ID_S_LOG,
        ID_S_LOG_COPY,
    ]
    .iter()
    .all(|id| !app.ctl(*id).is_null())
}

pub fn run() {
    unsafe {
        // Remove the previous version left by a self-update.
        if let Ok(exe) = std::env::current_exe() {
            cleanup_old_exe(&exe);
        }
        // Single instance: two elevated copies must never operate on
        // the same drive at once. After a self-update relaunch the
        // old copy may still be exiting, so wait briefly for it.
        let relaunched = std::env::args().any(|a| a == "--bootra-updated");
        let mut mutex = std::ptr::null_mut();
        let mut mutex_err = 0;
        for attempt in 0..50 {
            mutex = CreateMutexW(
                std::ptr::null_mut(),
                0,
                wide("Local\\BootraSingleInstance").as_ptr(),
            );
            mutex_err = GetLastError();
            let taken = (!mutex.is_null() && mutex_err == 183)
                || (mutex.is_null() && mutex_err == 5);
            if !taken || !relaunched || attempt == 49 {
                break;
            }
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // 183 = ERROR_ALREADY_EXISTS; a NULL handle with
        // 5 = ERROR_ACCESS_DENIED means another (e.g. elevated)
        // instance owns the mutex. Both mean already running.
        if (!mutex.is_null() && mutex_err == 183) || (mutex.is_null() && mutex_err == 5) {
            set_scale_dpi(GetDpiForSystem());
            let fonts = Fonts::create();
            show_modal_inner(
                std::ptr::null_mut(),
                "Bootra",
                "Bootra is already running.",
                "OK",
                None,
                &fonts,
                false,
                1,
                None,
                None,
            );
            fonts.delete();
            return;
        }
        if !register_custom_classes() {
            fatal_box("Bootra could not register its window classes and cannot start.");
            return;
        }
        set_scale_dpi(GetDpiForSystem());
        fit_scale_to_work_area();
        let fonts = Fonts::create();
        let class_name = wide("BootraMain");
        let class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: GetModuleHandleW(std::ptr::null()),
            h_icon: app_icon(),
            h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbr_background: cached_brush(COL_BG),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 && GetLastError() != 1410 {
            fatal_box("Bootra could not register its main window class and cannot start.");
            return;
        }

        let mut app = Box::new(App {
            hwnd: std::ptr::null_mut(),
            fonts,
            disks: Vec::new(),
            busy: false,
            updating: false,
            progress_tick: 0,
            status_text: "Bootra on device: -".into(),
            refresh_gen: 0,
            status_gen: 0,
            probe_state: None,
            refreshing: false,
            refresh_again: false,
            selection_lost: false,
            list_stale: true,
            modal_depth: 0,
            timeout_focused: false,
            pending: Vec::new(),
            pending_dpi: None,
            pending_update: None,
            download_cancel: Arc::new(AtomicBool::new(false)),
            op_cancel: Arc::new(AtomicBool::new(false)),
            cancelling: false,
            download_pct: None,
            single_pct: None,
            progress_stage: "Ready",
            display_pct: 0,
            mode: AppMode::Multi,
            single_iso: None,
            single_selection_lost: false,
            op_single: false,
            op_boot_mode: BootMode::Both,
            op_secure_boot: true,
            log_open: false,
            copy_feedback_ticks: 0,
        });

        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: sc(WIN_W),
            bottom: sc(win_h(&app)),
        };
        AdjustWindowRectExForDpi(&mut rect, style, 0, 0, current_dpi());
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let (pos_x, pos_y) = centered_in_work(w, h);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide(&format!("Bootra {APP_VERSION}")).as_ptr(),
            style,
            pos_x,
            pos_y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            fatal_box(&format!(
                "Bootra could not create its main window (error {}).",
                GetLastError()
            ));
            return;
        }
        app.hwnd = hwnd;
        let window_dpi = GetDpiForWindow(hwnd);
        if window_dpi != 0 && sc(96) != window_dpi as i32 {
            set_scale_dpi(window_dpi);
            fit_scale_to_work_area();
            let old = std::mem::replace(&mut app.fonts, Fonts::create());
            old.delete();
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: sc(WIN_W),
                bottom: sc(win_h(&app)),
            };
            AdjustWindowRectExForDpi(&mut rect, style, 0, 0, current_dpi());
            let (w2, h2) = (rect.right - rect.left, rect.bottom - rect.top);
            let (pos_x, pos_y) = centered_in_work(w2, h2);
            SetWindowPos(hwnd, std::ptr::null_mut(), pos_x, pos_y, w2, h2, 0x0014);
        }
        SetWindowLongPtrW(hwnd, -21, &mut *app as *mut App as isize);
        if !create_controls(&app) {
            let err = GetLastError();
            SetWindowLongPtrW(hwnd, -21, 0);
            DestroyWindow(hwnd);
            fatal_box(&format!(
                "Bootra could not create its controls (error {err})."
            ));
            return;
        }
        layout(&app);
        app.apply_mode();
        // No list and no probe yet: both actions start disabled,
        // Update until a probe proves a Bootra drive.
        app.refresh_action_state();
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetFocus(app.ctl(ID_DISK_COMBO));
        SetTimer(hwnd, 1, 120, std::ptr::null_mut());

        app.log(&format!("Bootra {APP_VERSION} started."));
        app.log("Only USB drives are listed; internal disks are never touched.");
        refresh_disks(&mut app);
        // Ask only on the very first launch (KiA): later launches
        // never prompt and never touch the network; About has a
        // manual "Check for updates". The marker is written either
        // way, so the question comes exactly once.
        let marker = update_asked_path(std::env::var("LOCALAPPDATA").ok().as_deref());
        let marker_exists = marker.as_ref().map(|p| p.exists()).unwrap_or(false);
        if should_ask_update(marker_exists) {
            let update = show_modal(
                hwnd,
                "Update Bootra?",
                "Check GitHub for a newer Bootra version and update if one is available?\n\nYou can check again anytime from About.",
                "Update",
                Some("Not now"),
                &app.fonts,
            );
            drain_pending(&mut app);
            if let Some(path) = &marker {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(path, "asked\n");
            }
            if update {
                app.log("Checking GitHub for a newer version...");
                start_update_check(hwnd);
            }
        }
        // The first listing ran under the modal; run one more now
        // that the main window is live so the drive list can never
        // be lost to modal message queueing.
        refresh_disks(&mut app);

        let mut msg = Msg::default();
        loop {
            let got = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if got <= 0 {
                break;
            }
            if msg.message == WM_KEYDOWN && msg.w_param == 0x0D && is_custom_control(GetFocus()) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        drop(app);
    }
}
