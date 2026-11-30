#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod decorations;
mod entities;
mod gpu_overlay;
mod renderer;
mod tray;
mod win32_windows;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
};

use config::{MIN_DECORATED_H, MIN_DECORATED_W};
use decorations::ParticleField;
use entities::{EntityKind, EntityManager};
use gpu_overlay::{MonitorOverlay, SharedGpu, DISPLAY_CHANGED, MAT_IDENTITY};
use renderer::{draw_window_frame, punch_window_occlusion, WindowGeomCache};
use tray::{get_settings, TrayIcon, QUIT_REQUESTED, SPAWN_REQUEST, TRAY_SETTINGS_DIRTY};
use win32_windows::{
    enable_per_monitor_dpi, enumerate_visible_windows, fast_update_entry, get_foreground_hwnd_id,
    get_monitors, is_left_mouse_down, MonitorInfo, WinEventHooks, WindowEntry, DRAG_HWND,
    DRAG_MOVED, NEEDS_FULL_SYNC,
};

/// Physique amortie (pendule) par fenêtre : fait balancer les boules & le pompon au déplacement
struct WindowPhysics {
    prev_x: f32,
    smooth_vx: f32,
    sway: f32,
    sway_vel: f32,
}

impl WindowPhysics {
    fn new(x: f32) -> Self {
        Self {
            prev_x: x,
            smooth_vx: 0.0,
            sway: 0.0,
            sway_vel: 0.0,
        }
    }

    fn step(&mut self, cur_x: f32, dt: f32) -> f32 {
        let dt = dt.clamp(0.001, 0.033);
        let inst_vx = ((cur_x - self.prev_x) / dt).clamp(-4500.0, 4500.0);
        self.prev_x = cur_x;

        let alpha = 1.0 - (-dt * 28.0).exp();
        let new_vx = self.smooth_vx + (inst_vx - self.smooth_vx) * alpha;
        let ax = ((new_vx - self.smooth_vx) / dt).clamp(-14000.0, 14000.0);
        self.smooth_vx = new_vx;

        let acc = -28.0 * self.sway - 5.2 * self.sway_vel - ax * 0.00016;
        self.sway_vel = (self.sway_vel + acc * dt).clamp(-5.5, 5.5);
        self.sway = (self.sway + self.sway_vel * dt).clamp(-0.52, 0.52);
        self.sway
    }
}

struct ScreenState {
    overlay: MonitorOverlay,
    particles: ParticleField,
    last_render: Instant,
}

fn build_screens(gpu: &SharedGpu) -> (Vec<ScreenState>, HashMap<String, MonitorInfo>) {
    let monitors = get_monitors();
    let mut by_dev = HashMap::new();
    let mut screens = Vec::new();
    let now_inst = Instant::now();

    for (idx, mon) in monitors.into_iter().enumerate() {
        by_dev.insert(mon.device.clone(), mon.clone());
        let w = mon.w.max(1) as f32;
        let h = mon.h.max(1) as f32;
        if let Ok(overlay) = MonitorOverlay::new(gpu, mon) {
            screens.push(ScreenState {
                overlay,
                particles: ParticleField::new(w, h, idx + 1),
                last_render: now_inst,
            });
        }
    }
    (screens, by_dev)
}

fn pump_messages() -> bool {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    !QUIT_REQUESTED.load(Ordering::Relaxed)
}

#[inline]
fn rect_overlaps_mon(l: i32, t: i32, r: i32, b: i32, mon: &MonitorInfo) -> bool {
    r > mon.x && l < mon.x + mon.w && b > mon.y && t < mon.y + mon.h
}

fn main() {
    enable_per_monitor_dpi();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        timeBeginPeriod(1);
    }

    let res = run_app();

    unsafe {
        timeEndPeriod(1);
        CoUninitialize();
    }

    if let Err(e) = res {
        eprintln!("Erreur fatale : {e:?}");
    }
}

fn run_app() -> windows::core::Result<()> {
    let gpu = SharedGpu::new()?;
    let _tray = TrayIcon::new()?;
    let _hooks = WinEventHooks::install();

    let (mut screens, mut monitors_by_device) = build_screens(&gpu);
    let mut entries: Vec<WindowEntry> = Vec::new();
    let mut physics: HashMap<usize, WindowPhysics> = HashMap::new();
    let mut geom_cache = WindowGeomCache::new();
    let mut entity_mgr = EntityManager::new();

    let start_time = Instant::now();
    let mut prev_frame = Instant::now();
    let mut last_full_sync = Instant::now() - Duration::from_secs(1);
    let mut last_motion = Instant::now() - Duration::from_secs(1);
    let mut last_fg_hwnd: usize = 0;

    loop {
        if !pump_messages() {
            break;
        }

        if DISPLAY_CHANGED.swap(false, Ordering::Relaxed) {
            let (new_screens, new_map) = build_screens(&gpu);
            screens = new_screens;
            monitors_by_device = new_map;
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }

        let settings = get_settings();
        if TRAY_SETTINGS_DIRTY.swap(false, Ordering::Relaxed) {
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }

        if settings.paused {
            for sc in &mut screens {
                sc.overlay.set_visible(false);
            }
            std::thread::sleep(Duration::from_millis(33));
            prev_frame = Instant::now();
            continue;
        }

        // Détecte immédiatement tout changement de fenêtre active (Z-order exact dès la 1re frame)
        let fg_hwnd = get_foreground_hwnd_id();
        if fg_hwnd != last_fg_hwnd {
            last_fg_hwnd = fg_hwnd;
            DRAG_HWND.store(0, Ordering::Relaxed);
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }

        let lbutton = is_left_mouse_down();
        let mut drag_h = DRAG_HWND.load(Ordering::Relaxed);

        // Libère automatiquement DRAG_HWND si la fenêtre n'a pas bougé depuis 250 ms (ex: Electron/Chrome)
        if drag_h != 0 && !lbutton && last_motion.elapsed() > Duration::from_millis(250) {
            DRAG_HWND.store(0, Ordering::Relaxed);
            drag_h = 0;
            NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
        }

        let active_drag_mode =
            drag_h != 0 || lbutton || last_motion.elapsed() < Duration::from_millis(200);
        let periodic_due =
            !active_drag_mode && last_full_sync.elapsed() >= Duration::from_millis(120);

        let mut did_full_sync = false;
        if NEEDS_FULL_SYNC.swap(false, Ordering::Relaxed) || periodic_due {
            let own_hwnds: HashSet<usize> = screens.iter().map(|s| s.overlay.hwnd_id()).collect();
            entries = enumerate_visible_windows(
                &own_hwnds,
                &monitors_by_device,
                MIN_DECORATED_W,
                MIN_DECORATED_H,
                settings.all_windows,
            );
            last_full_sync = Instant::now();
            did_full_sync = true;

            let alive: HashSet<usize> = entries.iter().map(|e| e.hwnd).collect();
            physics.retain(|h, _| alive.contains(h));
        }

        // Fast-path 1000 Hz : échantillonne immédiatement la fenêtre tenue ou en mouvement
        let track_hwnd = if drag_h != 0 {
            drag_h
        } else if lbutton && fg_hwnd != 0 {
            fg_hwnd
        } else {
            0
        };

        let mut window_moved_now = false;
        let mut old_drag_rect: Option<(i32, i32, i32, i32)> = None;
        let mut new_drag_rect: Option<(i32, i32, i32, i32)> = None;

        if track_hwnd != 0 {
            let _ = DRAG_MOVED.swap(false, Ordering::Relaxed);
            if let Some(e) = entries.iter_mut().find(|e| e.hwnd == track_hwnd) {
                let prev_r = (e.left, e.top, e.right, e.bottom);
                let (valid, changed) = fast_update_entry(e, &monitors_by_device);
                if !valid {
                    DRAG_HWND.store(0, Ordering::Relaxed);
                    NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
                } else if changed {
                    window_moved_now = true;
                    last_motion = Instant::now();
                    old_drag_rect = Some(prev_r);
                    new_drag_rect = Some((e.left, e.top, e.right, e.bottom));
                    if drag_h == 0 {
                        DRAG_HWND.store(track_hwnd, Ordering::Relaxed);
                    }
                }
            } else if !did_full_sync {
                NEEDS_FULL_SYNC.store(true, Ordering::Relaxed);
            }
        }

        let in_fast_drag = last_motion.elapsed() < Duration::from_millis(200) || (lbutton && drag_h != 0);

        // Pendant un drag rapide sans nouveau mouvement depuis < 4 ms, on attend 1 ms sans saturer le GPU
        let frame_start = Instant::now();
        let since_prev = prev_frame.elapsed();
        if in_fast_drag && !window_moved_now && !did_full_sync && since_prev < Duration::from_micros(4000) {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }

        let now = start_time.elapsed().as_secs_f32();
        let dt = since_prev.as_secs_f32().clamp(0.001, 0.05);
        prev_frame = frame_start;

        // Mise à jour physique (inertie douce)
        let mut sways: HashMap<usize, f32> = HashMap::with_capacity(entries.len());
        for e in &entries {
            if e.decorate {
                let st = physics
                    .entry(e.hwnd)
                    .or_insert_with(|| WindowPhysics::new(e.left as f32));
                sways.insert(e.hwnd, st.step(e.left as f32, dt));
            }
        }

        // Mise à jour des petites entités animées (Père Noël, renne, lutin, yéti, schtroumpf, Jack, Nami)
        let req = SPAWN_REQUEST.swap(0, Ordering::Relaxed);
        if settings.show_entities {
            if req != 0 {
                let forced = if req == 255 { None } else { EntityKind::from_u8(req) };
                entity_mgr.spawn_now(forced, &entries, fg_hwnd, &monitors_by_device);
            }
            entity_mgr.update(dt, &entries, &sways, fg_hwnd, &monitors_by_device);
        } else {
            entity_mgr.clear();
        }

        let mut any_visible = false;
        for sc in &mut screens {
            let mon = &sc.overlay.mon;

            // Pendant un drag, ne redessine pas inutilement l'autre écran à 500 Hz s'il n'est pas touché
            if in_fast_drag && !did_full_sync && window_moved_now {
                let touched = old_drag_rect
                    .map(|(l, t, r, b)| rect_overlaps_mon(l, t, r, b, mon))
                    .unwrap_or(false)
                    || new_drag_rect
                        .map(|(l, t, r, b)| rect_overlaps_mon(l, t, r, b, mon))
                        .unwrap_or(false);
                if !touched && sc.last_render.elapsed() < Duration::from_millis(16) {
                    if sc.overlay.visible {
                        any_visible = true;
                    }
                    continue;
                }
            }

            let mx = mon.x;
            let my = mon.y;
            let mw = mon.w;
            let mh = mon.h;

            let mut local_indices: Vec<usize> = Vec::with_capacity(entries.len());
            let mut has_decorated = false;

            for (idx, e) in entries.iter().enumerate() {
                if e.right <= mx || e.left >= mx + mw || e.bottom <= my || e.top >= my + mh {
                    continue;
                }
                local_indices.push(idx);
                if e.decorate {
                    has_decorated = true;
                }
                if !e.decorate
                    && e.left <= mx
                    && e.top <= my
                    && e.right >= mx + mw
                    && e.bottom >= my + mh
                {
                    break;
                }
            }

            if !has_decorated {
                sc.overlay.set_visible(false);
                continue;
            }

            any_visible = true;
            sc.overlay.set_visible(true);

            let mon_dt = sc.last_render.elapsed().as_secs_f32().clamp(0.001, 0.05);
            sc.last_render = Instant::now();

            unsafe {
                sc.overlay.d2d_ctx.BeginDraw();
                sc.overlay.d2d_rt.SetTransform(&MAT_IDENTITY);
                sc.overlay.d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));

                for &idx in local_indices.iter().rev() {
                    let e = &entries[idx];
                    let lx = (e.left - mx) as f32;
                    let ly = (e.top - my) as f32;
                    let lw = (e.right - e.left) as f32;
                    let lh = (e.bottom - e.top) as f32;

                    punch_window_occlusion(
                        &sc.overlay,
                        lx,
                        ly,
                        lw,
                        lh,
                        e.maximized,
                        e.decorate,
                        e.scale,
                    );

                    if e.decorate {
                        let sway = sways.get(&e.hwnd).copied().unwrap_or(0.0);
                        draw_window_frame(
                            &gpu,
                            &sc.overlay,
                            &mut geom_cache,
                            lx,
                            ly,
                            lw,
                            lh,
                            e.maximized,
                            e.scale,
                            e.hwnd,
                            now,
                            sway,
                            &settings,
                        );
                        if settings.show_entities {
                            entity_mgr.draw_for_window(
                                &gpu,
                                &sc.overlay,
                                e.hwnd,
                                lx,
                                ly,
                                lw,
                                lh,
                                e.scale,
                                now,
                            );
                        }
                    }
                }

                if settings.show_particles {
                    sc.particles
                        .update_and_draw(&sc.overlay, mon_dt, now, sc.overlay.mon.dpi_scale);
                }

                let _ = sc.overlay.d2d_ctx.EndDraw(None, None);
            }

            sc.overlay.present();
        }

        // Cadencement adaptatif :
        // - En drag : sleep(1ms) -> suivi quasi-instantané (DWM récupère toujours la dernière frame)
        // - Au repos : DwmFlush() -> verrouillé VBlank, zéro tearing, < 1% CPU
        if !any_visible {
            std::thread::sleep(Duration::from_millis(33));
        } else if in_fast_drag {
            std::thread::sleep(Duration::from_millis(1));
        } else {
            let dwm_ok = unsafe { DwmFlush().is_ok() };
            if !dwm_ok {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
    }

    Ok(())
}
