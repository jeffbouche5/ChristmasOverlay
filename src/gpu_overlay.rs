use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{w, Interface, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_FLAT,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_SOLID,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap1,
    ID2D1Device, ID2D1DeviceContext, ID2D1Factory, ID2D1Factory1, ID2D1LinearGradientBrush,
    ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIDevice1, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_DISPLAYCHANGE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::config::{
    rgba, BULB_COLORS, FRAME_GREEN_DARK, FRAME_GREEN_LIGHT, FROST_GLOW, GOLD_BRIGHT, GOLD_WARM,
};
use crate::win32_windows::MonitorInfo;

pub static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

pub const MAT_IDENTITY: Matrix3x2 = Matrix3x2 {
    M11: 1.0,
    M12: 0.0,
    M21: 0.0,
    M22: 1.0,
    M31: 0.0,
    M32: 0.0,
};

#[inline]
pub fn mat_translate(tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: tx,
        M32: ty,
    }
}

#[inline]
pub fn mat_scale_translate(s: f32, tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: s,
        M12: 0.0,
        M21: 0.0,
        M22: s,
        M31: tx,
        M32: ty,
    }
}

#[inline]
pub fn mat_rot_scale_translate(angle: f32, s: f32, tx: f32, ty: f32) -> Matrix3x2 {
    let c = angle.cos() * s;
    let sn = angle.sin() * s;
    Matrix3x2 {
        M11: c,
        M12: sn,
        M21: -sn,
        M22: c,
        M31: tx,
        M32: ty,
    }
}

#[inline]
pub fn mat_rot_scale_xy_translate(angle: f32, sx: f32, sy: f32, tx: f32, ty: f32) -> Matrix3x2 {
    let c = angle.cos();
    let sn = angle.sin();
    Matrix3x2 {
        M11: sx * c,
        M12: sx * sn,
        M21: -sy * sn,
        M22: sy * c,
        M31: tx,
        M32: ty,
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DISPLAYCHANGE {
        DISPLAY_CHANGED.store(true, Ordering::Relaxed);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_class_registered() -> Result<HINSTANCE> {
    unsafe {
        let hmod = GetModuleHandleW(None)?;
        let hinst: HINSTANCE = hmod.into();
        if !CLASS_REGISTERED.swap(true, Ordering::SeqCst) {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinst,
                lpszClassName: w!("NoelGpuOverlayClass"),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
        Ok(hinst)
    }
}

/// Géométries unitaires pré-compilées UNE SEULE FOIS au démarrage (0 allocation par frame)
#[allow(dead_code)]
pub struct StaticGeoms {
    pub tree_tiers: [ID2D1PathGeometry; 3],
    pub tree_garlands: [ID2D1PathGeometry; 3],
    pub star_5: ID2D1PathGeometry,
    pub star_4: ID2D1PathGeometry,
    pub santa_hat: ID2D1PathGeometry,
    pub holly_leaf: ID2D1PathGeometry,
    pub candy_cane: ID2D1PathGeometry,
    pub elf_hat: ID2D1PathGeometry,
    pub smurf_hat: ID2D1PathGeometry,
    pub bat_bowtie: ID2D1PathGeometry,
}

fn build_star_geom(factory: &ID2D1Factory1, points: usize, r_inner_ratio: f32) -> Result<ID2D1PathGeometry> {
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        let step = PI / points as f32;
        let start = -PI * 0.5;
        for i in 0..(points * 2) {
            let r = if i % 2 == 0 { 1.0 } else { r_inner_ratio };
            let a = start + i as f32 * step;
            let pt = D2D_POINT_2F {
                x: a.cos() * r,
                y: a.sin() * r,
            };
            if i == 0 {
                sink.BeginFigure(pt, D2D1_FIGURE_BEGIN_FILLED);
            } else {
                sink.AddLine(pt);
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(path.into())
    }
}

fn build_static_geoms(factory: &ID2D1Factory1) -> Result<StaticGeoms> {
    unsafe {
        // 3 étages du sapin (coordonnées locales à scale = 1.0)
        let tier_specs = [
            (-6.0f32, -20.0f32, 16.0f32),
            (-15.5, -29.5, 13.0),
            (-24.5, -38.0, 9.5),
        ];
        let mut tiers_vec: Vec<ID2D1PathGeometry> = Vec::with_capacity(3);
        for (y_bot, y_top, hw) in tier_specs {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: y_top }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F {
                    x: -hw * 0.35,
                    y: y_top + (y_bot - y_top) * 0.55,
                },
                point2: D2D_POINT_2F {
                    x: -hw * 0.78,
                    y: y_bot - 1.5,
                },
                point3: D2D_POINT_2F { x: -hw, y: y_bot },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F {
                    x: -hw * 0.4,
                    y: y_bot + 2.2,
                },
                point2: D2D_POINT_2F {
                    x: hw * 0.4,
                    y: y_bot + 2.2,
                },
                point3: D2D_POINT_2F { x: hw, y: y_bot },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F {
                    x: hw * 0.78,
                    y: y_bot - 1.5,
                },
                point2: D2D_POINT_2F {
                    x: hw * 0.35,
                    y: y_top + (y_bot - y_top) * 0.55,
                },
                point3: D2D_POINT_2F { x: 0.0, y: y_top },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            tiers_vec.push(path.into());
        }

        // 3 guirlandes dorées du sapin
        let garland_specs = [
            ((-10.5f32, -10.5f32), (0.0f32, -7.5f32), (9.5f32, -12.0f32)),
            ((-8.0, -19.5), (0.5, -16.8), (7.5, -21.0)),
            ((-5.2, -28.0), (0.0, -26.2), (4.8, -29.0)),
        ];
        let mut garlands_vec: Vec<ID2D1PathGeometry> = Vec::with_capacity(3);
        for ((x0, y0), (xc, yc), (x1, y1)) in garland_specs {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: x0, y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: xc, y: yc },
                point2: D2D_POINT_2F { x: xc, y: yc },
                point3: D2D_POINT_2F { x: x1, y: y1 },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            garlands_vec.push(path.into());
        }

        // Bonnet de Père Noël (scale = 1.0)
        let santa_hat = factory.CreatePathGeometry()?;
        {
            let sink = santa_hat.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: -4.5, y: 2.2 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: -1.0, y: -15.5 },
                point2: D2D_POINT_2F { x: 12.5, y: -20.5 },
                point3: D2D_POINT_2F { x: 21.5, y: -10.0 },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 15.5, y: -5.5 },
                point2: D2D_POINT_2F { x: 16.5, y: 1.0 },
                point3: D2D_POINT_2F { x: 17.5, y: 3.2 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        // Feuille de houx (scale = 1.0)
        let holly_leaf = factory.CreatePathGeometry()?;
        {
            let sink = holly_leaf.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 4.5, y: -6.0 },
                point2: D2D_POINT_2F { x: 12.0, y: -4.5 },
                point3: D2D_POINT_2F { x: 16.0, y: 0.0 },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 12.0, y: 4.5 },
                point2: D2D_POINT_2F { x: 4.5, y: 6.0 },
                point3: D2D_POINT_2F { x: 0.0, y: 0.0 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        // Sucre d'orge (scale = 1.0)
        let candy_cane = factory.CreatePathGeometry()?;
        {
            let sink = candy_cane.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: 0.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(D2D_POINT_2F { x: 0.0, y: -18.0 });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 0.0, y: -25.0 },
                point2: D2D_POINT_2F { x: 8.8, y: -25.0 },
                point3: D2D_POINT_2F { x: 8.8, y: -18.0 },
            });
            sink.AddLine(D2D_POINT_2F { x: 8.8, y: -15.5 });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
        }

        // Bonnet pointu de lutin (base centrée à y=0, pointe recourbée en haut-gauche)
        let elf_hat = factory.CreatePathGeometry()?;
        {
            let sink = elf_hat.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: -7.5, y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: -5.5, y: -9.5 },
                point2: D2D_POINT_2F { x: -1.0, y: -15.0 },
                point3: D2D_POINT_2F { x: -10.5, y: -14.5 },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 2.5, y: -17.0 },
                point2: D2D_POINT_2F { x: 6.5, y: -8.5 },
                point3: D2D_POINT_2F { x: 7.5, y: 0.0 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        // Bonnet phrygien blanc de Schtroumpf (arrondi et retombant vers l'avant)
        let smurf_hat = factory.CreatePathGeometry()?;
        {
            let sink = smurf_hat.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: -7.2, y: 0.5 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: -10.0, y: -8.5 },
                point2: D2D_POINT_2F { x: -3.5, y: -16.5 },
                point3: D2D_POINT_2F { x: 5.5, y: -13.5 },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 11.5, y: -11.5 },
                point2: D2D_POINT_2F { x: 10.5, y: -5.0 },
                point3: D2D_POINT_2F { x: 6.8, y: -5.2 },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 7.4, y: -2.6 },
                point2: D2D_POINT_2F { x: 7.4, y: -0.8 },
                point3: D2D_POINT_2F { x: 7.0, y: 0.5 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        // Nœud papillon chauve-souris de Jack Skellington (centré en 0,0)
        let bat_bowtie = factory.CreatePathGeometry()?;
        {
            let sink = bat_bowtie.Open()?;
            sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: -1.4 }, D2D1_FIGURE_BEGIN_FILLED);
            // Aile droite
            sink.AddLine(D2D_POINT_2F { x: 9.5, y: -4.2 });
            sink.AddLine(D2D_POINT_2F { x: 7.8, y: 0.5 });
            sink.AddLine(D2D_POINT_2F { x: 9.2, y: 3.2 });
            sink.AddLine(D2D_POINT_2F { x: 5.2, y: 1.8 });
            sink.AddLine(D2D_POINT_2F { x: 2.0, y: 2.6 });
            // Bas centre
            sink.AddLine(D2D_POINT_2F { x: 0.0, y: 1.6 });
            // Aile gauche
            sink.AddLine(D2D_POINT_2F { x: -2.0, y: 2.6 });
            sink.AddLine(D2D_POINT_2F { x: -5.2, y: 1.8 });
            sink.AddLine(D2D_POINT_2F { x: -9.2, y: 3.2 });
            sink.AddLine(D2D_POINT_2F { x: -7.8, y: 0.5 });
            sink.AddLine(D2D_POINT_2F { x: -9.5, y: -4.2 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        let star_5 = build_star_geom(factory, 5, 0.43)?;
        let star_4 = build_star_geom(factory, 4, 0.18)?;

        let tree_tiers: [ID2D1PathGeometry; 3] = tiers_vec.try_into().unwrap();
        let tree_garlands: [ID2D1PathGeometry; 3] = garlands_vec.try_into().unwrap();
        Ok(StaticGeoms {
            tree_tiers,
            tree_garlands,
            star_5,
            star_4,
            santa_hat: santa_hat.into(),
            holly_leaf: holly_leaf.into(),
            candy_cane: candy_cane.into(),
            elf_hat: elf_hat.into(),
            smurf_hat: smurf_hat.into(),
            bat_bowtie: bat_bowtie.into(),
        })
    }
}

/// Pinceaux GPU pré-alloués UNE SEULE FOIS par moniteur (0 allocation par frame)
pub struct MonitorBrushes {
    pub frame_green: ID2D1LinearGradientBrush,
    pub gold_shimmer: ID2D1LinearGradientBrush,
    pub shadow_top: ID2D1LinearGradientBrush,
    pub shadow_left: ID2D1LinearGradientBrush,
    pub shadow_dim: ID2D1LinearGradientBrush,
    pub frost_corner: ID2D1RadialGradientBrush,
    pub bulb_glows: [ID2D1RadialGradientBrush; 5],
    pub tree_tiers: [ID2D1LinearGradientBrush; 3],
    pub santa_red: ID2D1LinearGradientBrush,
    pub star_glow: ID2D1RadialGradientBrush,
    pub bauble_spheres: [ID2D1RadialGradientBrush; 3],
    pub bauble_glows: [ID2D1RadialGradientBrush; 3],
}

fn make_linear(
    rt: &ID2D1RenderTarget,
    stops: &[D2D1_GRADIENT_STOP],
    start: D2D_POINT_2F,
    end: D2D_POINT_2F,
) -> Result<ID2D1LinearGradientBrush> {
    unsafe {
        let sc = rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let lp = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: start,
            endPoint: end,
        };
        rt.CreateLinearGradientBrush(&lp, None, &sc)
    }
}

fn make_radial(
    rt: &ID2D1RenderTarget,
    stops: &[D2D1_GRADIENT_STOP],
    radius: f32,
) -> Result<ID2D1RadialGradientBrush> {
    unsafe {
        let sc = rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let rp = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: D2D_POINT_2F { x: 0.0, y: 0.0 },
            gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
            radiusX: radius,
            radiusY: radius,
        };
        rt.CreateRadialGradientBrush(&rp, None, &sc)
    }
}

fn build_monitor_brushes(rt: &ID2D1RenderTarget) -> Result<MonitorBrushes> {
    let p0 = D2D_POINT_2F { x: 0.0, y: 0.0 };
    let p1 = D2D_POINT_2F { x: 100.0, y: 100.0 };

    let frame_green = make_linear(
        rt,
        &[
            D2D1_GRADIENT_STOP { position: 0.0, color: FRAME_GREEN_LIGHT },
            D2D1_GRADIENT_STOP { position: 1.0, color: FRAME_GREEN_DARK },
        ],
        p0,
        p1,
    )?;

    let gold_shimmer = make_linear(
        rt,
        &[
            D2D1_GRADIENT_STOP { position: 0.0, color: GOLD_WARM },
            D2D1_GRADIENT_STOP { position: 0.5, color: GOLD_BRIGHT },
            D2D1_GRADIENT_STOP { position: 1.0, color: GOLD_WARM },
        ],
        p0,
        p1,
    )?;

    let make_shadow = |a0: u8| {
        make_linear(
            rt,
            &[
                D2D1_GRADIENT_STOP { position: 0.0, color: rgba(0, 0, 0, a0) },
                D2D1_GRADIENT_STOP { position: 0.42, color: rgba(0, 0, 0, a0 / 3) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba(0, 0, 0, 0) },
            ],
            p0,
            p1,
        )
    };
    let shadow_top = make_shadow(155)?;
    let shadow_left = make_shadow(125)?;
    let shadow_dim = make_shadow(70)?;

    let frost_corner = make_radial(
        rt,
        &[
            D2D1_GRADIENT_STOP { position: 0.0, color: FROST_GLOW },
            D2D1_GRADIENT_STOP { position: 1.0, color: rgba(205, 235, 255, 0) },
        ],
        22.0,
    )?;

    let mut bulb_vec = Vec::with_capacity(5);
    for col in BULB_COLORS {
        bulb_vec.push(make_radial(
            rt,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: D2D1_COLOR_F { r: col.r, g: col.g, b: col.b, a: 0.88 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.30,
                    color: D2D1_COLOR_F { r: col.r, g: col.g, b: col.b, a: 0.42 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.68,
                    color: D2D1_COLOR_F { r: col.r, g: col.g, b: col.b, a: 0.12 },
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: D2D1_COLOR_F { r: col.r, g: col.g, b: col.b, a: 0.0 },
                },
            ],
            15.0,
        )?);
    }

    let tree_tier_specs = [
        (-20.0f32, -6.0f32, 8.0f32, rgba(20, 122, 64, 255), rgba(8, 62, 34, 255)),
        (-29.5, -15.5, 6.5, rgba(28, 142, 74, 255), rgba(11, 78, 42, 255)),
        (-38.0, -24.5, 4.8, rgba(38, 162, 86, 255), rgba(16, 94, 50, 255)),
    ];
    let mut tree_vec = Vec::with_capacity(3);
    for (y0, y1, hw, c0, c1) in tree_tier_specs {
        tree_vec.push(make_linear(
            rt,
            &[
                D2D1_GRADIENT_STOP { position: 0.0, color: c0 },
                D2D1_GRADIENT_STOP { position: 1.0, color: c1 },
            ],
            D2D_POINT_2F { x: -hw, y: y0 },
            D2D_POINT_2F { x: hw, y: y1 },
        )?);
    }

    let santa_red = make_linear(
        rt,
        &[
            D2D1_GRADIENT_STOP { position: 0.0, color: rgba(242, 46, 58, 255) },
            D2D1_GRADIENT_STOP { position: 0.65, color: rgba(196, 22, 34, 255) },
            D2D1_GRADIENT_STOP { position: 1.0, color: rgba(132, 12, 22, 255) },
        ],
        D2D_POINT_2F { x: -2.0, y: -16.0 },
        D2D_POINT_2F { x: 16.0, y: 4.0 },
    )?;

    let star_glow = make_radial(
        rt,
        &[
            D2D1_GRADIENT_STOP { position: 0.0, color: rgba(255, 240, 145, 225) },
            D2D1_GRADIENT_STOP { position: 0.42, color: rgba(255, 205, 65, 95) },
            D2D1_GRADIENT_STOP { position: 1.0, color: rgba(255, 190, 40, 0) },
        ],
        12.0,
    )?;

    let bauble_cols: [(u8, u8, u8); 3] = [(232, 42, 58), (242, 188, 48), (64, 158, 250)];
    let mut sphere_vec = Vec::with_capacity(3);
    let mut bglow_vec = Vec::with_capacity(3);
    for (cr, cg, cb) in bauble_cols {
        sphere_vec.push(make_radial(
            rt,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(
                        cr.saturating_add(90),
                        cg.saturating_add(90),
                        cb.saturating_add(90),
                        255,
                    ),
                },
                D2D1_GRADIENT_STOP { position: 0.42, color: rgba(cr, cg, cb, 255) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba(cr / 3, cg / 3, cb / 3, 255) },
            ],
            8.0,
        )?);
        bglow_vec.push(make_radial(
            rt,
            &[
                D2D1_GRADIENT_STOP { position: 0.0, color: rgba(cr, cg, cb, 60) },
                D2D1_GRADIENT_STOP { position: 0.45, color: rgba(cr, cg, cb, 22) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba(cr, cg, cb, 0) },
            ],
            12.0,
        )?);
    }

    Ok(MonitorBrushes {
        frame_green,
        gold_shimmer,
        shadow_top,
        shadow_left,
        shadow_dim,
        frost_corner,
        bulb_glows: bulb_vec.try_into().unwrap(),
        tree_tiers: tree_vec.try_into().unwrap(),
        santa_red,
        star_glow,
        bauble_spheres: sphere_vec.try_into().unwrap(),
        bauble_glows: bglow_vec.try_into().unwrap(),
    })
}

pub struct SharedGpu {
    pub d3d_device: ID3D11Device,
    pub dxgi_factory: IDXGIFactory2,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub dcomp_device: IDCompositionDevice,
    pub round_stroke: ID2D1StrokeStyle,
    pub cane_dash_stroke: ID2D1StrokeStyle,
    pub geoms: StaticGeoms,
}

impl SharedGpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut d3d_device: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            )?;
            let d3d_device = d3d_device.unwrap();
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            // Latence GPU maximale réduite à 1 frame (supprime l'écart de retard au drag)
            if let Ok(dxgi_dev1) = d3d_device.cast::<IDXGIDevice1>() {
                let _ = dxgi_dev1.SetMaximumFrameLatency(1);
            }

            let adapter: IDXGIAdapter = dxgi_device.GetAdapter()?;
            let dxgi_factory: IDXGIFactory2 = adapter.GetParent()?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device: ID2D1Device = d2d_factory.CreateDevice(&dxgi_device)?;
            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;

            let round_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let round_stroke = ID2D1Factory::CreateStrokeStyle(&d2d_factory, &round_props, None)?;

            let dash_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                dashOffset: 0.0,
            };
            let cane_dash_stroke =
                ID2D1Factory::CreateStrokeStyle(&d2d_factory, &dash_props, Some(&[1.4, 1.4]))?;

            let geoms = build_static_geoms(&d2d_factory)?;

            Ok(Self {
                d3d_device,
                dxgi_factory,
                d2d_factory,
                d2d_device,
                dcomp_device,
                round_stroke,
                cane_dash_stroke,
                geoms,
            })
        }
    }
}

pub struct MonitorOverlay {
    pub mon: MonitorInfo,
    pub hwnd: HWND,
    pub visible: bool,
    pub swap_chain: IDXGISwapChain1,
    pub d2d_ctx: ID2D1DeviceContext,
    pub d2d_rt: ID2D1RenderTarget,
    pub solid_brush: ID2D1SolidColorBrush,
    pub brushes: MonitorBrushes,
    _target_bitmap: ID2D1Bitmap1,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
}

impl MonitorOverlay {
    pub fn new(gpu: &SharedGpu, mon: MonitorInfo) -> Result<Self> {
        let hinst = ensure_class_registered()?;
        let ex_style = WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;

        unsafe {
            let hwnd = CreateWindowExW(
                ex_style,
                w!("NoelGpuOverlayClass"),
                w!("Noel Overlay"),
                WS_POPUP,
                mon.x,
                mon.y,
                mon.w.max(1),
                mon.h.max(1),
                HWND::default(),
                None,
                hinst,
                None,
            )?;

            // FLIP_DISCARD + 3 buffers : DWM affiche toujours la frame la plus récente sans bloquer
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: mon.w.max(1) as u32,
                Height: mon.h.max(1) as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };

            let swap_chain = gpu
                .dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &desc, None)?;

            let dcomp_target = gpu.dcomp_device.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = gpu.dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            gpu.dcomp_device.Commit()?;

            let d2d_ctx = gpu
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d_ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let surface: IDXGISurface = swap_chain.GetBuffer(0)?;
            let bmp_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target_bitmap =
                d2d_ctx.CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props))?;
            d2d_ctx.SetTarget(&target_bitmap);

            let d2d_rt: ID2D1RenderTarget = d2d_ctx.cast()?;
            let solid_brush = d2d_rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )?;
            let brushes = build_monitor_brushes(&d2d_rt)?;

            Ok(Self {
                mon,
                hwnd,
                visible: false,
                swap_chain,
                d2d_ctx,
                d2d_rt,
                solid_brush,
                brushes,
                _target_bitmap: target_bitmap,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
            })
        }
    }

    pub fn hwnd_id(&self) -> usize {
        self.hwnd.0 as usize
    }

    pub fn set_visible(&mut self, show: bool) {
        if self.visible == show {
            return;
        }
        self.visible = show;
        unsafe {
            if show {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.mon.x,
                    self.mon.y,
                    self.mon.w,
                    self.mon.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
                );
            } else {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn present(&self) {
        unsafe {
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0));
        }
    }
}

impl Drop for MonitorOverlay {
    fn drop(&mut self) {
        unsafe {
            self.d2d_ctx.SetTarget(None);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
