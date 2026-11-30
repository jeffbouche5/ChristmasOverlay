use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows::Win32::Foundation::{BOOL, HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, IsIconic, IsWindowVisible, IsZoomed, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, GWL_EXSTYLE, GWL_STYLE, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
    WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    WS_THICKFRAME,
};

pub static NEEDS_FULL_SYNC: AtomicBool = AtomicBool::new(true);
pub static DRAG_HWND: AtomicUsize = AtomicUsize::new(0);
pub static DRAG_MOVED: AtomicBool = AtomicBool::new(false);

const DESKTOP_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "SysShadow",
    "EdgeUiInputTopWndClass",
    "DummyDWMListenerWindow",
];

const OCCLUDE_ONLY_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TaskListThumbnailWnd",
    "MultitaskingViewFrame",
    "XamlExplorerHostIslandWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "#32768",
    "ComboLBox",
];

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub device: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: i32,
    pub work_h: i32,
    pub dpi_scale: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowEntry {
    pub hwnd: usize,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
    pub scale: f32,
    pub decorate: bool,
    pub dwm_inset: (i32, i32, i32, i32),
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[inline]
pub fn get_foreground_hwnd_id() -> usize {
    unsafe { GetForegroundWindow().0 as usize }
}

#[inline]
pub fn is_left_mouse_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

fn get_monitor_dpi_scale(hmon: HMONITOR) -> f32 {
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    unsafe {
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0 {
            return dpi_x as f32 / 96.0;
        }
    }
    1.0
}

fn device_name_from_slice(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        let r = mi.monitorInfo.rcMonitor;
        let w = mi.monitorInfo.rcWork;
        out.push(MonitorInfo {
            device: device_name_from_slice(&mi.szDevice),
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
            work_x: w.left,
            work_y: w.top,
            work_w: w.right - w.left,
            work_h: w.bottom - w.top,
            dpi_scale: get_monitor_dpi_scale(hmon),
        });
    }
    BOOL(1)
}

pub fn get_monitors() -> Vec<MonitorInfo> {
    let mut monitors = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(monitor_enum_proc),
            LPARAM(&mut monitors as *mut Vec<MonitorInfo> as isize),
        );
    }
    monitors
}

fn get_visual_rect_and_inset(hwnd: HWND) -> (RECT, (i32, i32, i32, i32)) {
    let mut wr = RECT::default();
    let mut er = RECT::default();
    unsafe {
        let has_wr = GetWindowRect(hwnd, &mut wr).is_ok();
        let has_er = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut er as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        if has_er && has_wr {
            let inset = (
                er.left - wr.left,
                er.top - wr.top,
                er.right - wr.right,
                er.bottom - wr.bottom,
            );
            (er, inset)
        } else if has_er {
            (er, (0, 0, 0, 0))
        } else {
            (wr, (0, 0, 0, 0))
        }
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
    cloaked != 0
}

fn monitor_for_hwnd<'a>(
    hwnd: HWND,
    monitors_by_device: &'a HashMap<String, MonitorInfo>,
) -> Option<&'a MonitorInfo> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon == HMONITOR::default() {
            return None;
        }
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let dev = device_name_from_slice(&mi.szDevice);
            return monitors_by_device.get(&dev);
        }
    }
    None
}

/// Fast-path 1000 Hz : lit GetWindowRect (synchrone noyau, zéro latence DWM) + inset mis en cache.
/// Retourne (still_valid, changed).
pub fn fast_update_entry(
    entry: &mut WindowEntry,
    monitors_by_device: &HashMap<String, MonitorInfo>,
) -> (bool, bool) {
    let hwnd = HWND(entry.hwnd as *mut c_void);
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return (false, false);
        }

        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return (false, false);
        }

        let mon = monitor_for_hwnd(hwnd, monitors_by_device);
        let scale = mon.map(|m| m.dpi_scale).unwrap_or(entry.scale);
        let maximized = IsZoomed(hwnd).as_bool();

        let prev_w = entry.right - entry.left;
        let prev_h = entry.bottom - entry.top;
        let (dl, dt, dr, db) = entry.dwm_inset;
        let cand_w = (wr.right + dr) - (wr.left + dl);
        let cand_h = (wr.bottom + db) - (wr.top + dt);

        // Si le DPI, l'état maximisé ou la taille change, on recalcule l'inset DWM exact
        let (mut left, mut top, mut right, mut bottom) = if (scale - entry.scale).abs() > 0.01
            || maximized != entry.maximized
            || cand_w != prev_w
            || cand_h != prev_h
        {
            let (rect, inset) = get_visual_rect_and_inset(hwnd);
            entry.dwm_inset = inset;
            (rect.left, rect.top, rect.right, rect.bottom)
        } else {
            (wr.left + dl, wr.top + dt, wr.right + dr, wr.bottom + db)
        };

        if right - left <= 2 || bottom - top <= 2 {
            return (false, false);
        }

        if maximized {
            if let Some(m) = mon {
                left = left.max(m.work_x);
                top = top.max(m.work_y);
                right = right.min(m.work_x + m.work_w);
                bottom = bottom.min(m.work_y + m.work_h);
            }
        }

        let changed = left != entry.left
            || top != entry.top
            || right != entry.right
            || bottom != entry.bottom
            || maximized != entry.maximized
            || (scale - entry.scale).abs() > 0.01;

        entry.left = left;
        entry.top = top;
        entry.right = right;
        entry.bottom = bottom;
        entry.maximized = maximized;
        entry.scale = scale;
        (true, changed)
    }
}

struct EnumContext<'a> {
    own_hwnds: &'a HashSet<usize>,
    monitors_by_device: &'a HashMap<String, MonitorInfo>,
    fg_hwnd: usize,
    min_w: f32,
    min_h: f32,
    all_windows: bool,
    entries: Vec<WindowEntry>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumContext);
    let h_id = hwnd.0 as usize;

    if ctx.own_hwnds.contains(&h_id) {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
    if (ex_style & (WS_EX_TRANSPARENT.0 as i32)) != 0 {
        return BOOL(1);
    }
    if is_cloaked(hwnd) {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 256];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let cls = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };

    if DESKTOP_CLASSES.contains(&cls.as_str()) {
        return BOOL(1);
    }
    if cls == "Windows.UI.Core.CoreWindow" && h_id != ctx.fg_hwnd {
        return BOOL(1);
    }

    let (rect, inset) = get_visual_rect_and_inset(hwnd);
    let mut w = rect.right - rect.left;
    let mut h = rect.bottom - rect.top;
    if w <= 2 || h <= 2 {
        return BOOL(1);
    }

    let mon = monitor_for_hwnd(hwnd, ctx.monitors_by_device);
    let scale = mon.map(|m| m.dpi_scale).unwrap_or(1.0);

    if OCCLUDE_ONLY_CLASSES.contains(&cls.as_str()) || cls == "Windows.UI.Core.CoreWindow" {
        ctx.entries.push(WindowEntry {
            hwnd: h_id,
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            maximized: false,
            scale,
            decorate: false,
            dwm_inset: inset,
        });
        return BOOL(1);
    }

    if let Some(m) = mon {
        let is_fs = rect.left <= m.x + 1
            && rect.top <= m.y + 1
            && rect.right >= m.x + m.w - 1
            && rect.bottom >= m.y + m.h - 1;
        if is_fs {
            ctx.entries.push(WindowEntry {
                hwnd: h_id,
                left: m.x,
                top: m.y,
                right: m.x + m.w,
                bottom: m.y + m.h,
                maximized: false,
                scale,
                decorate: false,
                dwm_inset: inset,
            });
            return BOOL(1);
        }
    }

    let maximized = IsZoomed(hwnd).as_bool();
    let (mut left, mut top, mut right, mut bottom) = (rect.left, rect.top, rect.right, rect.bottom);

    if maximized {
        if let Some(m) = mon {
            left = left.max(m.work_x);
            top = top.max(m.work_y);
            right = right.min(m.work_x + m.work_w);
            bottom = bottom.min(m.work_y + m.work_h);
            w = right - left;
            h = bottom - top;
            if w <= 0 || h <= 0 {
                return BOOL(1);
            }
        }
    }

    let is_tool = (ex_style & (WS_EX_TOOLWINDOW.0 as i32)) != 0
        && (ex_style & (WS_EX_APPWINDOW.0 as i32)) == 0;
    let is_noactivate = (ex_style & (WS_EX_NOACTIVATE.0 as i32)) != 0;
    let has_title = GetWindowTextLengthW(hwnd) > 0;
    let style = GetWindowLongW(hwnd, GWL_STYLE);
    let has_frame = (style & ((WS_CAPTION.0 | WS_THICKFRAME.0) as i32)) != 0;

    let mut decorate = !is_tool
        && !is_noactivate
        && (has_title || has_frame)
        && w >= (ctx.min_w * scale) as i32
        && h >= (ctx.min_h * scale) as i32;

    if !ctx.all_windows && h_id != ctx.fg_hwnd {
        decorate = false;
    }

    if !decorate && !has_title && (w < 40 || h < 40) {
        return BOOL(1);
    }

    ctx.entries.push(WindowEntry {
        hwnd: h_id,
        left,
        top,
        right,
        bottom,
        maximized,
        scale,
        decorate,
        dwm_inset: inset,
    });
    BOOL(1)
}

pub fn enumerate_visible_windows(
    own_hwnds: &HashSet<usize>,
    monitors_by_device: &HashMap<String, MonitorInfo>,
    min_w: f32,
    min_h: f32,
    all_windows: bool,
) -> Vec<WindowEntry> {
    let fg_hwnd = unsafe { GetForegroundWindow().0 as usize };
    let mut ctx = EnumContext {
        own_hwnds,
        monitors_by_device,
        fg_hwnd,
        min_w,
        min_h,
        all_windows,
        entries: Vec::with_capacity(32),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut ctx as *mut EnumContext as isize),
        );
    }
    ctx.entries
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event >= 0x8000 && id_object != OBJID_WINDOW.0 {
        return;
    }
    let h = hwnd.0 as usize;
    match event {
        EVENT_SYSTEM_MOVESIZESTART => {
            DRAG_HWND.store(h, Ordering::Relaxed);
            DRAG_MOVED.store(true, Ordering::Relaxed);
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            DRAG_HWND.store(0, Ordering::Relaxed);
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            let fg = GetForegroundWindow().0 as usize;
            if h == fg || h == DRAG_HWND.load(Ordering::Relaxed) {
                DRAG_HWND.store(h, Ordering::Relaxed);
                DRAG_MOVED.store(true, Ordering::Relaxed);
            } else {
                NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
            }
        }
        _ => {
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }
    }
}

pub struct WinEventHooks {
    hooks: Vec<HWINEVENTHOOK>,
}

impl WinEventHooks {
    pub fn install() -> Self {
        let events = [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_MOVESIZESTART,
            EVENT_SYSTEM_MOVESIZEEND,
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZEEND,
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_REORDER,
            EVENT_OBJECT_LOCATIONCHANGE,
        ];
        let mut hooks = Vec::with_capacity(events.len());
        unsafe {
            for ev in events {
                let h = SetWinEventHook(
                    ev,
                    ev,
                    HMODULE::default(),
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                if h != HWINEVENTHOOK::default() {
                    hooks.push(h);
                }
            }
        }
        Self { hooks }
    }
}

impl Drop for WinEventHooks {
    fn drop(&mut self) {
        unsafe {
            for h in self.hooks.drain(..) {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}
