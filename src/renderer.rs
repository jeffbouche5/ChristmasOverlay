use std::collections::HashMap;
use std::f32::consts::TAU;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER, D2D1_ROUNDED_RECT,
    ID2D1PathGeometry,
};

use crate::config::{
    rgba, AppSettings, LightMode, BLINK_SPEED, BULB_COLORS, BULB_SPACING, CHASE_SPEED,
    CORNER_RADIUS, HALO_RADIUS, MIXED_CYCLE_SEC, PINE_NEEDLE_A, PINE_NEEDLE_B, SHADOW_DEPTH,
    SNOW_SHADOW, SNOW_WHITE, SPARKLE_SPEED, WALL_THICKNESS, WAVE_SPEED,
};
use crate::decorations::draw_window_decorations;
use crate::gpu_overlay::{mat_translate, MonitorOverlay, SharedGpu, MAT_IDENTITY};

#[inline]
fn hash_u32(k: u32) -> u32 {
    (k.wrapping_mul(2654435761) >> 7) & 0xFF
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn bulb_intensity(now: f32, idx: usize, seed: usize, mut mode: LightMode) -> f32 {
    if mode == LightMode::Mixed {
        let cycle = ((now / MIXED_CYCLE_SEC) as usize) % 4;
        mode = match cycle {
            0 => LightMode::Sparkle,
            1 => LightMode::Wave,
            2 => LightMode::Blink,
            _ => LightMode::Chase,
        };
    }

    let seed_off = (seed % 17) as f32 * 0.17;
    let i = idx as f32;

    match mode {
        LightMode::Steady => 0.85 + 0.15 * (now * 1.6 + i * 0.4 + seed_off).sin(),
        LightMode::Blink => {
            let phase =
                (now * BLINK_SPEED + seed_off + if idx % 2 == 1 { 0.5 } else { 0.0 }) % 1.0;
            let rise = smoothstep(0.0, 0.07, phase);
            let fall = 1.0 - smoothstep(0.43, 0.50, phase);
            rise * fall
        }
        LightMode::Sparkle => {
            let h1 = hash_u32((idx * 13 + seed) as u32) as f32 / 255.0;
            let h2 = hash_u32((idx * 29 + seed * 3) as u32) as f32 / 255.0;
            let freq = SPARKLE_SPEED * (0.65 + h1 * 0.9);
            let s = 0.5 + 0.5 * (now * freq + h2 * TAU).sin();
            smoothstep(0.38, 0.86, s)
        }
        LightMode::Wave => {
            let s = 0.5 + 0.5 * (now * WAVE_SPEED - i * 0.42 + seed_off).sin();
            0.12 + 0.88 * (s * s)
        }
        LightMode::Chase => {
            let mut pos = (now * CHASE_SPEED * 2.2 - i * 0.30 + seed_off) % 1.0;
            if pos < 0.0 {
                pos += 1.0;
            }
            smoothstep(0.0, 0.14, pos) * (1.0 - smoothstep(0.24, 0.72, pos))
        }
        LightMode::Mixed => 1.0,
    }
}

/// Géométries pré-compilées par taille de fenêtre : pendant un drag, 100 % cache hit (0 allocation!)
pub struct CachedWindowGeom {
    pub pine_a: Option<ID2D1PathGeometry>,
    pub pine_b: Option<ID2D1PathGeometry>,
    pub snow_shadow: Option<ID2D1PathGeometry>,
    pub snow_body: Option<ID2D1PathGeometry>,
    pub snow_glints: Vec<(f32, f32, u32)>,
    pub bulbs: Vec<(f32, f32)>,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GeomKey {
    w: i32,
    h: i32,
    maximized: bool,
    u_centi: i32,
}

pub struct WindowGeomCache {
    map: HashMap<GeomKey, CachedWindowGeom>,
}

impl WindowGeomCache {
    pub fn new() -> Self {
        Self {
            map: HashMap::with_capacity(32),
        }
    }

    pub fn get_or_build(
        &mut self,
        gpu: &SharedGpu,
        w: f32,
        h: f32,
        maximized: bool,
        u: f32,
    ) -> &CachedWindowGeom {
        let key = GeomKey {
            w: w.round() as i32,
            h: h.round() as i32,
            maximized,
            u_centi: (u * 100.0).round() as i32,
        };
        if self.map.len() >= 48 && !self.map.contains_key(&key) {
            self.map.clear();
        }
        self.map
            .entry(key)
            .or_insert_with(|| build_window_geom(gpu, w, h, maximized, u))
    }
}

fn build_window_geom(
    gpu: &SharedGpu,
    w: f32,
    h: f32,
    maximized: bool,
    u: f32,
) -> CachedWindowGeom {
    let t = WALL_THICKNESS * u;
    let r = if maximized { 0.0 } else { CORNER_RADIUS * u };
    let c = t * 0.5;
    let step = 11.0 * u;
    let len = 4.2 * u;

    // 1) Aiguilles de pin combinées en 2 géométries seulement (au lieu de 250 DrawLine/frame)
    let (pine_a, pine_b) = unsafe {
        let build_pine = |parity: u32| -> Option<ID2D1PathGeometry> {
            let path = gpu.d2d_factory.CreatePathGeometry().ok()?;
            let sink = path.Open().ok()?;
            let dir = if parity == 0 { 1.0 } else { -1.0 };

            let mut x = t + 4.0 * u;
            let mut idx = 0u32;
            while x < w - t - 4.0 * u {
                if idx % 2 == parity {
                    sink.BeginFigure(D2D_POINT_2F { x, y: c }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F {
                        x: x + dir * len * 0.75,
                        y: c + dir * len * 0.65,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);

                    sink.BeginFigure(D2D_POINT_2F { x, y: h - c }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F {
                        x: x - dir * len * 0.75,
                        y: h - c - dir * len * 0.65,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                x += step;
                idx += 1;
            }

            let mut y = t + 4.0 * u;
            idx = 0;
            while y < h - t - 4.0 * u {
                if idx % 2 == parity {
                    sink.BeginFigure(D2D_POINT_2F { x: c, y }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F {
                        x: c + dir * len * 0.65,
                        y: y + dir * len * 0.75,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);

                    sink.BeginFigure(D2D_POINT_2F { x: w - c, y }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F {
                        x: w - c - dir * len * 0.65,
                        y: y - dir * len * 0.75,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                y += step;
                idx += 1;
            }

            sink.Close().ok()?;
            Some(path.into())
        };
        (build_pine(0), build_pine(1))
    };

    // 2) Congères de neige combinées en 2 géométries seulement (ombre + neige)
    let mut snow_glints = Vec::new();
    let (snow_shadow, snow_body) = unsafe {
        let p_sh = gpu.d2d_factory.CreatePathGeometry().ok();
        let p_bd = gpu.d2d_factory.CreatePathGeometry().ok();
        if let (Some(sh), Some(bd)) = (&p_sh, &p_bd) {
            if let (Ok(s_sh), Ok(s_bd)) = (sh.Open(), bd.Open()) {
                let mut k = 0u32;
                loop {
                    let x0 = (k as f32 * 108.0 + (hash_u32(k) % 38) as f32) * u;
                    if x0 > w {
                        break;
                    }
                    let pw = (42.0 + (hash_u32(k + 1000) % 58) as f32) * u;
                    let hgt = (3.0 + (hash_u32(k + 2000) % 38) as f32 / 10.0) * u;
                    let x1 = x0 + pw;
                    k += 1;

                    if hash_u32(k * 7) % 4 == 0 {
                        continue;
                    }
                    if x0 < r + 6.0 * u || x1 > w - r - 6.0 * u {
                        continue;
                    }

                    s_sh.BeginFigure(
                        D2D_POINT_2F { x: x0, y: 1.4 * u },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    s_sh.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: D2D_POINT_2F {
                            x: x0 + pw * 0.14,
                            y: hgt * 1.55 + 1.4 * u,
                        },
                        point2: D2D_POINT_2F {
                            x: x1 - pw * 0.14,
                            y: hgt * 1.55 + 1.4 * u,
                        },
                        point3: D2D_POINT_2F { x: x1, y: 1.4 * u },
                    });
                    s_sh.EndFigure(D2D1_FIGURE_END_CLOSED);

                    s_bd.BeginFigure(
                        D2D_POINT_2F { x: x0, y: -0.5 * u },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    s_bd.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: D2D_POINT_2F {
                            x: x0 + pw * 0.12,
                            y: hgt * 1.48,
                        },
                        point2: D2D_POINT_2F {
                            x: x1 - pw * 0.12,
                            y: hgt * 1.48,
                        },
                        point3: D2D_POINT_2F { x: x1, y: -0.5 * u },
                    });
                    s_bd.EndFigure(D2D1_FIGURE_END_CLOSED);

                    let gx = x0 + pw * (0.25 + (hash_u32(k * 17) as f32 / 255.0) * 0.5);
                    let gy = hgt * 0.45;
                    snow_glints.push((gx, gy, k));
                }
                let _ = s_sh.Close();
                let _ = s_bd.Close();
            }
        }
        (p_sh.map(Into::into), p_bd.map(Into::into))
    };

    // 3) Positions des ampoules précalculées
    let pw = (w - t).max(1.0);
    let ph = (h - t).max(1.0);
    let perim = 2.0 * (pw + ph);
    let n = ((perim / (BULB_SPACING * u)).round() as usize).max(8);
    let bstep = perim / n as f32;
    let mut bulbs = Vec::with_capacity(n);
    for i in 0..n {
        let d = i as f32 * bstep;
        let pt = if d < pw {
            (c + d, c)
        } else if d < pw + ph {
            (c + pw, c + (d - pw))
        } else if d < 2.0 * pw + ph {
            (c + pw - (d - pw - ph), c + ph)
        } else {
            (c, c + ph - (d - 2.0 * pw - ph))
        };
        bulbs.push(pt);
    }

    CachedWindowGeom {
        pine_a,
        pine_b,
        snow_shadow,
        snow_body,
        snow_glints,
        bulbs,
    }
}

pub fn punch_window_occlusion(
    ov: &MonitorOverlay,
    wx: f32,
    wy: f32,
    w: f32,
    h: f32,
    maximized: bool,
    decorate: bool,
    u: f32,
) {
    let r = if maximized || !decorate {
        0.0
    } else {
        CORNER_RADIUS * u
    };
    unsafe {
        ov.d2d_rt.SetTransform(&MAT_IDENTITY);
        ov.d2d_ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        ov.solid_brush.SetColor(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        });
        ov.d2d_ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: wx,
                    top: wy,
                    right: wx + w,
                    bottom: wy + h,
                },
                radiusX: r,
                radiusY: r,
            },
            &ov.solid_brush,
        );
        ov.d2d_ctx
            .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
    }
}

pub fn draw_window_frame(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    cache: &mut WindowGeomCache,
    wx: f32,
    wy: f32,
    w: f32,
    h: f32,
    maximized: bool,
    u: f32,
    seed: usize,
    now: f32,
    sway: f32,
    settings: &AppSettings,
) {
    if w < 44.0 || h < 44.0 {
        return;
    }

    let t = WALL_THICKNESS * u;
    let r = if maximized { 0.0 } else { CORNER_RADIUS * u };
    let ri = (r - t).max(0.0);
    let s = (SHADOW_DEPTH * u).min(((w.min(h) - 2.0 * t) * 0.5).max(0.0));
    let geom = cache.get_or_build(gpu, w, h, maximized, u);

    unsafe {
        // Rendu en coordonnées locales (0..w, 0..h) via transform GPU
        ov.d2d_rt.SetTransform(&mat_translate(wx, wy));

        // 1) Ombre portée intérieure (pinceaux pré-alloués)
        if s > 1.0 {
            ov.brushes.shadow_top.SetStartPoint(D2D_POINT_2F { x: 0.0, y: t });
            ov.brushes
                .shadow_top
                .SetEndPoint(D2D_POINT_2F { x: 0.0, y: t + s });
            ov.d2d_ctx.FillRectangle(
                &D2D_RECT_F {
                    left: t,
                    top: t,
                    right: w - t,
                    bottom: t + s,
                },
                &ov.brushes.shadow_top,
            );

            ov.brushes
                .shadow_left
                .SetStartPoint(D2D_POINT_2F { x: t, y: 0.0 });
            ov.brushes
                .shadow_left
                .SetEndPoint(D2D_POINT_2F { x: t + s, y: 0.0 });
            ov.d2d_ctx.FillRectangle(
                &D2D_RECT_F {
                    left: t,
                    top: t,
                    right: t + s,
                    bottom: h - t,
                },
                &ov.brushes.shadow_left,
            );

            ov.brushes
                .shadow_dim
                .SetStartPoint(D2D_POINT_2F { x: 0.0, y: h - t });
            ov.brushes
                .shadow_dim
                .SetEndPoint(D2D_POINT_2F { x: 0.0, y: h - t - s });
            ov.d2d_ctx.FillRectangle(
                &D2D_RECT_F {
                    left: t,
                    top: h - t - s,
                    right: w - t,
                    bottom: h - t,
                },
                &ov.brushes.shadow_dim,
            );

            ov.brushes
                .shadow_dim
                .SetStartPoint(D2D_POINT_2F { x: w - t, y: 0.0 });
            ov.brushes
                .shadow_dim
                .SetEndPoint(D2D_POINT_2F { x: w - t - s, y: 0.0 });
            ov.d2d_ctx.FillRectangle(
                &D2D_RECT_F {
                    left: w - t - s,
                    top: t,
                    right: w - t,
                    bottom: h - t,
                },
                &ov.brushes.shadow_dim,
            );
        }

        // 2) Cadre vert sapin plaqué contre la bordure (léger recouvrement 0.5px = zéro interstice)
        let bleed = if maximized { 0.0 } else { 0.5 * u };
        let stroke_t = t + bleed;
        let half_s = stroke_t * 0.5;
        let frame_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: half_s - bleed,
                top: half_s - bleed,
                right: w - half_s + bleed,
                bottom: h - half_s + bleed,
            },
            radiusX: (r - half_s + bleed).max(0.0),
            radiusY: (r - half_s + bleed).max(0.0),
        };
        ov.brushes.frame_green.SetStartPoint(D2D_POINT_2F { x: 0.0, y: 0.0 });
        ov.brushes.frame_green.SetEndPoint(D2D_POINT_2F { x: w, y: h });
        ov.d2d_ctx
            .DrawRoundedRectangle(&frame_rr, &ov.brushes.frame_green, stroke_t, None);

        // 3) Aiguilles de sapin (2 draw calls seulement)
        let needle_w = (1.15 * u).max(1.0);
        if let Some(pa) = &geom.pine_a {
            ov.solid_brush.SetColor(&PINE_NEEDLE_A);
            ov.d2d_ctx
                .DrawGeometry(pa, &ov.solid_brush, needle_w, &gpu.round_stroke);
        }
        if let Some(pb) = &geom.pine_b {
            ov.solid_brush.SetColor(&PINE_NEEDLE_B);
            ov.d2d_ctx
                .DrawGeometry(pb, &ov.solid_brush, needle_w, &gpu.round_stroke);
        }

        // 4) Filet or champagne animé (sans réallocation)
        let shift = ((now * 1.4 + (seed % 11) as f32).sin() * 0.35) * w;
        ov.brushes
            .gold_shimmer
            .SetStartPoint(D2D_POINT_2F { x: shift, y: 0.0 });
        ov.brushes
            .gold_shimmer
            .SetEndPoint(D2D_POINT_2F { x: w + shift, y: h });
        let inner_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: t,
                top: t,
                right: w - t,
                bottom: h - t,
            },
            radiusX: ri,
            radiusY: ri,
        };
        ov.d2d_ctx
            .DrawRoundedRectangle(&inner_rr, &ov.brushes.gold_shimmer, (1.1 * u).max(1.0), None);

        // 5) Éclat givré léger dans les 4 coins (pinceau pré-alloué)
        if settings.show_snow {
            let fr = 22.0 * u;
            ov.brushes.frost_corner.SetRadiusX(fr);
            ov.brushes.frost_corner.SetRadiusY(fr);
            for (cx, cy) in [(t, t), (w - t, t), (t, h - t), (w - t, h - t)] {
                let pt = D2D_POINT_2F { x: cx, y: cy };
                ov.brushes.frost_corner.SetCenter(pt);
                ov.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt,
                        radiusX: fr,
                        radiusY: fr,
                    },
                    &ov.brushes.frost_corner,
                );
            }
        }

        // 6) Guirlande LED volumétrique (positions cachées + 5 pinceaux radiaux pré-alloués)
        let halo_r = HALO_RADIUS * u;
        for (i, &(lx, ly)) in geom.bulbs.iter().enumerate() {
            let pt = D2D_POINT_2F { x: lx, y: ly };
            let color_idx = i % BULB_COLORS.len();
            let col = BULB_COLORS[color_idx];
            let intensity = bulb_intensity(now, i, seed, settings.light_mode);

            ov.solid_brush.SetColor(&D2D1_COLOR_F {
                r: col.r * 0.24,
                g: col.g * 0.24,
                b: col.b * 0.24,
                a: 0.85,
            });
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt,
                    radiusX: 2.55 * u,
                    radiusY: 2.55 * u,
                },
                &ov.solid_brush,
            );

            if intensity > 0.03 {
                let hr = halo_r * (0.85 + 0.25 * intensity);
                let gbrush = &ov.brushes.bulb_glows[color_idx];
                gbrush.SetCenter(pt);
                gbrush.SetRadiusX(hr);
                gbrush.SetRadiusY(hr);
                gbrush.SetOpacity(intensity);
                ov.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt,
                        radiusX: hr,
                        radiusY: hr,
                    },
                    gbrush,
                );

                ov.solid_brush.SetColor(&D2D1_COLOR_F {
                    r: (col.r * 0.7 + 0.3).min(1.0),
                    g: (col.g * 0.7 + 0.3).min(1.0),
                    b: (col.b * 0.7 + 0.3).min(1.0),
                    a: intensity,
                });
                ov.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt,
                        radiusX: 2.8 * u,
                        radiusY: 2.8 * u,
                    },
                    &ov.solid_brush,
                );

                ov.solid_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.92 * intensity,
                });
                ov.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: lx - 0.75 * u,
                            y: ly - 0.75 * u,
                        },
                        radiusX: 1.1 * u,
                        radiusY: 1.1 * u,
                    },
                    &ov.solid_brush,
                );
            }
        }

        // 7) Congères de neige cachées (2 draw calls seulement)
        if settings.show_snow {
            if let Some(sh) = &geom.snow_shadow {
                ov.solid_brush.SetColor(&SNOW_SHADOW);
                ov.d2d_ctx.FillGeometry(sh, &ov.solid_brush, None);
            }
            if let Some(bd) = &geom.snow_body {
                ov.solid_brush.SetColor(&SNOW_WHITE);
                ov.d2d_ctx.FillGeometry(bd, &ov.solid_brush, None);
            }
            for &(gx, gy, k) in &geom.snow_glints {
                let glint = 0.5 + 0.5 * (now * 3.1 + k as f32 * 1.9).sin();
                if glint > 0.78 {
                    let a = (((glint - 0.78) / 0.22) * 235.0) as u8;
                    ov.solid_brush.SetColor(&rgba(255, 255, 255, a));
                    ov.d2d_ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: gx, y: gy },
                            radiusX: 1.3 * u,
                            radiusY: 1.3 * u,
                        },
                        &ov.solid_brush,
                    );
                }
            }
        }

        ov.d2d_rt.SetTransform(&MAT_IDENTITY);

        // 8) Décorations animées (sapin, bonnet, boules à inertie, cadeau)
        if settings.show_decorations {
            draw_window_decorations(gpu, ov, wx, wy, w, h, t, maximized, u, seed, now, sway);
        }
    }
}
