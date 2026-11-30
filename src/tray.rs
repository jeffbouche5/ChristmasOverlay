use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use windows::core::{w, PCWSTR, Result};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GetCursorPos, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, TrackPopupMenu, HICON, HMENU, ICONINFO, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

use crate::config::{AppSettings, LightMode};

const WM_TRAY_ICON: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1001;

const ID_MODE_MIXED: u32 = 101;
const ID_MODE_SPARKLE: u32 = 102;
const ID_MODE_WAVE: u32 = 103;
const ID_MODE_BLINK: u32 = 104;
const ID_MODE_CHASE: u32 = 105;
const ID_MODE_STEADY: u32 = 106;

const ID_ALL_WINDOWS: u32 = 201;
const ID_SHOW_SNOW: u32 = 202;
const ID_SHOW_PARTICLES: u32 = 203;
const ID_SHOW_DECOS: u32 = 204;
const ID_SHOW_ENTITIES: u32 = 205;
const ID_PAUSE: u32 = 206;

const ID_SPAWN_RANDOM: u32 = 300;
const ID_SPAWN_SANTA: u32 = 301;
const ID_SPAWN_REINDEER: u32 = 302;
const ID_SPAWN_ELF: u32 = 303;
const ID_SPAWN_YETI: u32 = 304;
const ID_SPAWN_SMURF: u32 = 305;
const ID_SPAWN_JACK: u32 = 306;
const ID_SPAWN_NAMI: u32 = 307;

const ID_QUIT: u32 = 999;

pub static TRAY_SETTINGS_DIRTY: AtomicBool = AtomicBool::new(false);
pub static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
/// 0 = rien, 255 = aléatoire, 1..=7 = EntityKind précis
pub static SPAWN_REQUEST: AtomicU8 = AtomicU8::new(0);

thread_local! {
    static SHARED_SETTINGS: RefCell<AppSettings> = RefCell::new(AppSettings::default());
}

pub fn get_settings() -> AppSettings {
    SHARED_SETTINGS.with(|s| s.borrow().clone())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn append_item(menu: HMENU, label: &str, id: u32, checked: bool) {
    let w = to_wide(label);
    let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
    unsafe {
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
    }
}

fn show_context_menu(hwnd: HWND) {
    let cur = get_settings();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let Ok(lights) = CreatePopupMenu() else {
            let _ = DestroyMenu(menu);
            return;
        };
        let Ok(spawn_menu) = CreatePopupMenu() else {
            let _ = DestroyMenu(lights);
            let _ = DestroyMenu(menu);
            return;
        };

        append_item(lights, "Féerie de Noël (auto)", ID_MODE_MIXED, cur.light_mode == LightMode::Mixed);
        append_item(lights, "Étincelles chaudes", ID_MODE_SPARKLE, cur.light_mode == LightMode::Sparkle);
        append_item(lights, "Vague lumineuse", ID_MODE_WAVE, cur.light_mode == LightMode::Wave);
        append_item(lights, "Clignotement alterné", ID_MODE_BLINK, cur.light_mode == LightMode::Blink);
        append_item(lights, "Chenillard", ID_MODE_CHASE, cur.light_mode == LightMode::Chase);
        append_item(lights, "Lueur douce (fixe)", ID_MODE_STEADY, cur.light_mode == LightMode::Steady);

        append_item(spawn_menu, "Aléatoire !", ID_SPAWN_RANDOM, false);
        let _ = AppendMenuW(spawn_menu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(spawn_menu, "Père Noël", ID_SPAWN_SANTA, false);
        append_item(spawn_menu, "Renne (Rudolph)", ID_SPAWN_REINDEER, false);
        append_item(spawn_menu, "Lutin de Noël", ID_SPAWN_ELF, false);
        append_item(spawn_menu, "Yéti", ID_SPAWN_YETI, false);
        append_item(spawn_menu, "Schtroumpf", ID_SPAWN_SMURF, false);
        append_item(spawn_menu, "Jack (This is Halloween)", ID_SPAWN_JACK, false);
        append_item(spawn_menu, "Nami (One Piece)", ID_SPAWN_NAMI, false);

        let w_lights = to_wide("Mode des lumières");
        let _ = AppendMenuW(menu, MF_POPUP, lights.0 as usize, PCWSTR(w_lights.as_ptr()));
        let w_spawn = to_wide("Faire apparaître une entité...");
        let _ = AppendMenuW(menu, MF_POPUP, spawn_menu.0 as usize, PCWSTR(w_spawn.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        append_item(menu, "Toutes les fenêtres", ID_ALL_WINDOWS, cur.all_windows);
        append_item(menu, "Neige sur les cadres", ID_SHOW_SNOW, cur.show_snow);
        append_item(menu, "Flocons & poussière dorée", ID_SHOW_PARTICLES, cur.show_particles);
        append_item(menu, "Décorations (sapin, boules...)", ID_SHOW_DECOS, cur.show_decorations);
        append_item(menu, "Petites entités animées", ID_SHOW_ENTITIES, cur.show_entities);
        append_item(menu, "Pause", ID_PAUSE, cur.paused);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(menu, "Quitter", ID_QUIT, false);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        let cmd_id = cmd.0 as u32;
        if cmd_id == 0 {
            return;
        }
        if cmd_id == ID_QUIT {
            QUIT_REQUESTED.store(true, Ordering::Relaxed);
            PostQuitMessage(0);
            return;
        }

        match cmd_id {
            ID_SPAWN_RANDOM => {
                SPAWN_REQUEST.store(255, Ordering::Relaxed);
                return;
            }
            ID_SPAWN_SANTA..=ID_SPAWN_NAMI => {
                SPAWN_REQUEST.store((cmd_id - 300) as u8, Ordering::Relaxed);
                return;
            }
            _ => {}
        }

        SHARED_SETTINGS.with(|s| {
            let mut st = s.borrow_mut();
            match cmd_id {
                ID_MODE_MIXED => st.light_mode = LightMode::Mixed,
                ID_MODE_SPARKLE => st.light_mode = LightMode::Sparkle,
                ID_MODE_WAVE => st.light_mode = LightMode::Wave,
                ID_MODE_BLINK => st.light_mode = LightMode::Blink,
                ID_MODE_CHASE => st.light_mode = LightMode::Chase,
                ID_MODE_STEADY => st.light_mode = LightMode::Steady,
                ID_ALL_WINDOWS => st.all_windows = !st.all_windows,
                ID_SHOW_SNOW => st.show_snow = !st.show_snow,
                ID_SHOW_PARTICLES => st.show_particles = !st.show_particles,
                ID_SHOW_DECOS => st.show_decorations = !st.show_decorations,
                ID_SHOW_ENTITIES => st.show_entities = !st.show_entities,
                ID_PAUSE => st.paused = !st.paused,
                _ => {}
            }
        });
        TRAY_SETTINGS_DIRTY.store(true, Ordering::Relaxed);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_ICON {
        let ev = (lparam.0 & 0xFFFF) as u32;
        if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
            show_context_menu(hwnd);
            return LRESULT(0);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn create_tree_icon() -> Result<HICON> {
    const S: i32 = 32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: S,
            biHeight: -S,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbm_color =
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)?;
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (S * S * 4) as usize);
        pixels.fill(0);

        let set_px = |px: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8, a: u8| {
            if x >= 0 && x < S && y >= 0 && y < S {
                let idx = ((y * S + x) * 4) as usize;
                px[idx] = b;
                px[idx + 1] = g;
                px[idx + 2] = r;
                px[idx + 3] = a;
            }
        };

        for y in 6..26 {
            let half = ((y - 6) * 11) / 20 + 1;
            for x in (16 - half)..=(16 + half) {
                set_px(pixels, x, y, 22, 138, 72, 255);
            }
        }
        for y in 26..30 {
            for x in 14..=18 {
                set_px(pixels, x, y, 125, 74, 40, 255);
            }
        }
        for y in 2..=7 {
            for x in 13..=19 {
                let dx = x - 16;
                let dy = y - 5;
                if dx * dx + dy * dy <= 7 {
                    set_px(pixels, x, y, 255, 220, 75, 255);
                }
            }
        }
        let balls = [
            (13, 14, 255u8, 70, 80),
            (19, 17, 90, 175, 255),
            (12, 22, 255, 215, 70),
            (20, 23, 255, 70, 80),
        ];
        for (bx, by, r, g, b) in balls {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    set_px(pixels, bx + dx, by + dy, r, g, b, 255);
                }
            }
        }

        let hbm_mask = CreateBitmap(S, S, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii)?;
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        Ok(icon)
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    nid: NOTIFYICONDATAW,
}

impl TrayIcon {
    pub fn new() -> Result<Self> {
        unsafe {
            let hmod = GetModuleHandleW(None)?;
            let hinst: HINSTANCE = hmod.into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst,
                lpszClassName: w!("NoelTrayHostClass"),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("NoelTrayHostClass"),
                w!("Noel Tray"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND::default(),
                None,
                hinst,
                None,
            )?;

            let icon = create_tree_icon()?;
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_UID,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: WM_TRAY_ICON,
                hIcon: icon,
                ..Default::default()
            };
            let tip = to_wide("Cadres de Noël (GPU 240Hz)");
            let n = tip.len().min(nid.szTip.len());
            nid.szTip[..n].copy_from_slice(&tip[..n]);

            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            Ok(Self { hwnd, icon, nid })
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
            let _ = DestroyIcon(self.icon);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
