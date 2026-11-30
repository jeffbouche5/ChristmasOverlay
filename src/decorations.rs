use std::f32::consts::TAU;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT};

use crate::config::rgba;
use crate::gpu_overlay::{
    mat_rot_scale_translate, mat_scale_translate, MonitorOverlay, SharedGpu, MAT_IDENTITY,
};

/// Dessine toutes les décorations animées avec ZÉRO allocation GPU par frame
pub fn draw_window_decorations(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    wx: f32,
    wy: f32,
    w: f32,
    h: f32,
    t: f32,
    maximized: bool,
    u: f32,
    seed: usize,
    now: f32,
    sway: f32,
) {
    if w < 220.0 * u || h < 150.0 * u {
        return;
    }

    let phase = (seed % 31) as f32 * 0.41;

    if !maximized {
        draw_santa_hat(gpu, ov, wx, wy, u, now, phase, sway);
    } else {
        draw_holly(gpu, ov, wx + 18.0 * u, wy + 18.0 * u, u, now, phase);
    }

    if w >= 390.0 * u {
        draw_hanging_baubles(gpu, ov, wx, wy, w, t, u, now, phase, sway);
    }

    draw_christmas_tree(gpu, ov, wx + 25.0 * u, wy + h - 4.0 * u, u, now, phase);

    if w >= 310.0 * u {
        draw_gift_and_cane(gpu, ov, wx + w - 27.0 * u, wy + h - 4.0 * u, u, now, phase, sway);
    }

    unsafe {
        ov.d2d_rt.SetTransform(&MAT_IDENTITY);
    }
}

fn draw_christmas_tree(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    cx: f32,
    base_y: f32,
    u: f32,
    now: f32,
    phase: f32,
) {
    unsafe {
        ov.d2d_rt.SetTransform(&mat_scale_translate(u, cx, base_y));

        // Ombre douce au pied
        ov.solid_brush.SetColor(&rgba(0, 0, 0, 95));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 0.0, y: -0.5 },
                radiusX: 14.0,
                radiusY: 3.0,
            },
            &ov.solid_brush,
        );

        // Tronc
        ov.solid_brush.SetColor(&rgba(116, 68, 36, 255));
        ov.d2d_ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: -3.2,
                    top: -7.5,
                    right: 3.2,
                    bottom: 0.0,
                },
                radiusX: 1.2,
                radiusY: 1.2,
            },
            &ov.solid_brush,
        );

        // 3 étages de branches (géométries & pinceaux pré-compilés)
        let snow_tips = [(-6.0f32, 16.0f32), (-15.5, 13.0), (-24.5, 9.5)];
        for i in 0..3 {
            ov.d2d_ctx
                .FillGeometry(&gpu.geoms.tree_tiers[i], &ov.brushes.tree_tiers[i], None);

            let (y_bot, hw) = snow_tips[i];
            ov.solid_brush.SetColor(&rgba(242, 250, 255, 195));
            ov.d2d_ctx.DrawLine(
                D2D_POINT_2F { x: -hw * 0.90, y: y_bot - 0.5 },
                D2D_POINT_2F { x: -hw * 0.42, y: y_bot + 0.6 },
                &ov.solid_brush,
                1.6,
                &gpu.round_stroke,
            );
            ov.d2d_ctx.DrawLine(
                D2D_POINT_2F { x: hw * 0.42, y: y_bot + 0.6 },
                D2D_POINT_2F { x: hw * 0.90, y: y_bot - 0.5 },
                &ov.solid_brush,
                1.6,
                &gpu.round_stroke,
            );
        }

        // Guirlandes dorées
        ov.solid_brush.SetColor(&rgba(255, 224, 128, 215));
        for g in &gpu.geoms.tree_garlands {
            ov.d2d_ctx
                .DrawGeometry(g, &ov.solid_brush, 1.15, &gpu.round_stroke);
        }

        // Mini-boules LED réutilisant les 5 halos radiaux du moniteur
        let ornaments: [(f32, f32, usize, (u8, u8, u8), f32); 7] = [
            (-6.5, -10.5, 0, (255, 68, 82), 0.0),
            (5.8, -11.8, 3, (86, 182, 255), 1.3),
            (0.0, -14.8, 1, (255, 214, 72), 2.5),
            (-4.2, -20.5, 1, (255, 214, 72), 0.7),
            (4.0, -21.8, 0, (255, 68, 82), 2.1),
            (-1.8, -28.2, 3, (86, 182, 255), 3.4),
            (2.2, -30.0, 2, (92, 236, 142), 4.2),
        ];
        for (ox, oy, cidx, (r, g, b), off) in ornaments {
            let tw = 0.35 + 0.65 * (0.5 + 0.5 * (now * 3.6 + phase + off).sin());
            let pt = D2D_POINT_2F { x: ox, y: oy };
            let glow = &ov.brushes.bulb_glows[cidx];
            glow.SetCenter(pt);
            glow.SetRadiusX(4.8);
            glow.SetRadiusY(4.8);
            glow.SetOpacity(0.75 * tw);
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt,
                    radiusX: 4.8,
                    radiusY: 4.8,
                },
                glow,
            );

            ov.solid_brush
                .SetColor(&rgba(r, g, b, (150.0 + 105.0 * tw) as u8));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt,
                    radiusX: 1.65,
                    radiusY: 1.65,
                },
                &ov.solid_brush,
            );
            ov.solid_brush
                .SetColor(&rgba(255, 255, 255, (185.0 * tw) as u8));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: ox - 0.5,
                        y: oy - 0.5,
                    },
                    radiusX: 0.6,
                    radiusY: 0.6,
                },
                &ov.solid_brush,
            );
        }

        // Étoile dorée pulsante + rayons tournants
        let star_y = -39.5f32;
        let pulse = 0.5 + 0.5 * (now * 3.0 + phase).sin();
        let gr = 9.5 + 3.5 * pulse;
        let spt = D2D_POINT_2F { x: 0.0, y: star_y };
        ov.brushes.star_glow.SetCenter(spt);
        ov.brushes.star_glow.SetRadiusX(gr);
        ov.brushes.star_glow.SetRadiusY(gr);
        ov.brushes.star_glow.SetOpacity(0.75 + 0.25 * pulse);
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: spt,
                radiusX: gr,
                radiusY: gr,
            },
            &ov.brushes.star_glow,
        );

        let star_sx = cx;
        let star_sy = base_y + star_y * u;
        ov.d2d_rt.SetTransform(&mat_rot_scale_translate(
            now * 0.55 + phase,
            (6.8 + 1.2 * pulse) * u,
            star_sx,
            star_sy,
        ));
        ov.solid_brush
            .SetColor(&rgba(255, 248, 205, (140.0 + 70.0 * pulse) as u8));
        ov.d2d_ctx
            .FillGeometry(&gpu.geoms.star_4, &ov.solid_brush, None);

        ov.d2d_rt
            .SetTransform(&mat_scale_translate((4.6 + 0.45 * pulse) * u, star_sx, star_sy));
        ov.solid_brush.SetColor(&rgba(255, 226, 98, 255));
        ov.d2d_ctx
            .FillGeometry(&gpu.geoms.star_5, &ov.solid_brush, None);
    }
}

fn draw_santa_hat(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    wx: f32,
    wy: f32,
    u: f32,
    now: f32,
    phase: f32,
    sway: f32,
) {
    let hat_ang = -0.28 + sway * 0.22 + (now * 2.1 + phase).sin() * 0.03;
    let pom_dx = (now * 2.2 + phase).sin() * 1.4 + sway * 6.0;
    let pom_dy = (now * 2.2 + phase).cos() * 0.5 + sway.abs() * 2.0;

    unsafe {
        ov.d2d_rt.SetTransform(&mat_rot_scale_translate(
            hat_ang,
            u,
            wx + 2.5 * u,
            wy + 2.5 * u,
        ));

        ov.d2d_ctx
            .FillGeometry(&gpu.geoms.santa_hat, &ov.brushes.santa_red, None);

        let puffs = [-4.2f32, -0.4, 3.6, 7.6, 11.6, 15.6, 17.8];
        for (idx, &px) in puffs.iter().enumerate() {
            let r = 3.1 + if idx % 2 == 0 { 0.45 } else { 0.0 };
            ov.solid_brush.SetColor(&rgba(165, 185, 210, 125));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px, y: 4.2 },
                    radiusX: r,
                    radiusY: r * 0.85,
                },
                &ov.solid_brush,
            );
            ov.solid_brush.SetColor(&rgba(252, 253, 255, 255));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px, y: 3.1 },
                    radiusX: r,
                    radiusY: r * 0.85,
                },
                &ov.solid_brush,
            );
        }

        ov.solid_brush.SetColor(&rgba(170, 190, 215, 140));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: 22.0 + pom_dx,
                    y: -8.5 + pom_dy,
                },
                radiusX: 3.9,
                radiusY: 3.9,
            },
            &ov.solid_brush,
        );
        ov.solid_brush.SetColor(&rgba(253, 254, 255, 255));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: 22.0 + pom_dx,
                    y: -9.5 + pom_dy,
                },
                radiusX: 3.7,
                radiusY: 3.7,
            },
            &ov.solid_brush,
        );
    }
}

fn draw_holly(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    cx: f32,
    cy: f32,
    u: f32,
    now: f32,
    phase: f32,
) {
    let wobble = (now * 1.9 + phase).sin() * 0.06;
    unsafe {
        for base_ang in [-0.62f32, 0.45f32] {
            ov.d2d_rt
                .SetTransform(&mat_rot_scale_translate(base_ang + wobble, u, cx, cy));
            ov.solid_brush.SetColor(&rgba(24, 142, 68, 250));
            ov.d2d_ctx
                .FillGeometry(&gpu.geoms.holly_leaf, &ov.solid_brush, None);
            ov.solid_brush.SetColor(&rgba(145, 232, 165, 110));
            ov.d2d_ctx.DrawLine(
                D2D_POINT_2F { x: 1.0, y: 0.0 },
                D2D_POINT_2F { x: 13.5, y: 0.0 },
                &ov.solid_brush,
                0.9,
                &gpu.round_stroke,
            );
        }

        ov.d2d_rt.SetTransform(&mat_scale_translate(u, cx, cy));
        for (bx, by) in [(-2.4f32, 1.7f32), (2.4, 1.7), (0.0, -1.8)] {
            ov.solid_brush.SetColor(&rgba(225, 32, 46, 255));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: bx, y: by },
                    radiusX: 2.5,
                    radiusY: 2.5,
                },
                &ov.solid_brush,
            );
            ov.solid_brush.SetColor(&rgba(255, 225, 225, 220));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: bx - 0.75,
                        y: by - 0.75,
                    },
                    radiusX: 0.75,
                    radiusY: 0.75,
                },
                &ov.solid_brush,
            );
        }
    }
}

fn draw_hanging_baubles(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    wx: f32,
    wy: f32,
    w: f32,
    t: f32,
    u: f32,
    now: f32,
    phase: f32,
    sway: f32,
) {
    let specs: [(f32, f32, f32, usize, f32, f32); 3] = [
        (0.25, 13.5, 6.8, 0, 2.0, 0.0),
        (0.49, 18.0, 7.6, 1, 1.65, 1.7),
        (0.69, 12.5, 6.4, 2, 2.25, 3.2),
    ];
    let max_x = w - 170.0 * u;

    unsafe {
        for (frac, len, radius, idx, freq, off) in specs {
            let ax = w * frac;
            if ax > max_x || ax < 70.0 * u {
                continue;
            }
            let ambient = (now * freq + phase + off).sin() * 0.11;
            let angle = (ambient + sway * 0.95).clamp(-0.62, 0.62);

            ov.d2d_rt
                .SetTransform(&mat_rot_scale_translate(angle, u, wx + ax, wy + t * 0.65));

            let cy = len + radius;
            let center = D2D_POINT_2F { x: 0.0, y: cy };

            // Fil doré
            ov.solid_brush.SetColor(&rgba(246, 212, 118, 225));
            ov.d2d_ctx.DrawLine(
                D2D_POINT_2F { x: 0.0, y: 0.0 },
                D2D_POINT_2F { x: 0.0, y: len },
                &ov.solid_brush,
                1.2,
                &gpu.round_stroke,
            );

            // Capuchon doré
            ov.solid_brush.SetColor(&rgba(242, 202, 96, 255));
            ov.d2d_ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: -2.4,
                        top: len - 1.6,
                        right: 2.4,
                        bottom: len + 1.4,
                    },
                    radiusX: 0.8,
                    radiusY: 0.8,
                },
                &ov.solid_brush,
            );

            // Halo subtil pré-alloué
            let bglow = &ov.brushes.bauble_glows[idx];
            bglow.SetCenter(center);
            bglow.SetRadiusX(radius * 1.65);
            bglow.SetRadiusY(radius * 1.65);
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: radius * 1.65,
                    radiusY: radius * 1.65,
                },
                bglow,
            );

            // Sphère 3D pré-allouée
            let sphere = &ov.brushes.bauble_spheres[idx];
            sphere.SetCenter(center);
            sphere.SetGradientOriginOffset(D2D_POINT_2F {
                x: -radius * 0.32,
                y: -radius * 0.34,
            });
            sphere.SetRadiusX(radius * 1.12);
            sphere.SetRadiusY(radius * 1.12);
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: radius,
                    radiusY: radius,
                },
                sphere,
            );

            // Bande dorée équatoriale
            ov.solid_brush.SetColor(&rgba(255, 236, 160, 185));
            ov.d2d_ctx.DrawLine(
                D2D_POINT_2F { x: -radius * 0.85, y: cy },
                D2D_POINT_2F { x: radius * 0.85, y: cy },
                &ov.solid_brush,
                1.3,
                &gpu.round_stroke,
            );

            // Reflet spéculaire
            ov.solid_brush.SetColor(&rgba(255, 255, 255, 205));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: -radius * 0.32,
                        y: cy - radius * 0.34,
                    },
                    radiusX: radius * 0.24,
                    radiusY: radius * 0.17,
                },
                &ov.solid_brush,
            );
        }
    }
}

fn draw_gift_and_cane(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    cx: f32,
    base_y: f32,
    u: f32,
    now: f32,
    phase: f32,
    sway: f32,
) {
    unsafe {
        // Sucre d'orge pré-compilé
        let cane_ang = 0.24 + (now * 2.0 + phase).sin() * 0.04 + sway * 0.12;
        ov.d2d_rt.SetTransform(&mat_rot_scale_translate(
            cane_ang,
            u,
            cx + 9.0 * u,
            base_y - 2.0 * u,
        ));
        ov.solid_brush.SetColor(&rgba(252, 252, 255, 255));
        ov.d2d_ctx.DrawGeometry(
            &gpu.geoms.candy_cane,
            &ov.solid_brush,
            3.6,
            &gpu.round_stroke,
        );
        ov.solid_brush.SetColor(&rgba(228, 36, 48, 255));
        ov.d2d_ctx.DrawGeometry(
            &gpu.geoms.candy_cane,
            &ov.solid_brush,
            3.6,
            &gpu.cane_dash_stroke,
        );

        // Boîte cadeau
        ov.d2d_rt.SetTransform(&mat_scale_translate(u, cx, base_y));
        let bw = 17.5f32;
        let bh = 14.5f32;

        ov.solid_brush.SetColor(&rgba(205, 32, 48, 255));
        ov.d2d_ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: -bw * 0.5,
                    top: -bh,
                    right: bw * 0.5,
                    bottom: 0.0,
                },
                radiusX: 2.0,
                radiusY: 2.0,
            },
            &ov.solid_brush,
        );

        ov.solid_brush.SetColor(&rgba(238, 48, 64, 255));
        ov.d2d_ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: -bw * 0.5 - 1.2,
                    top: -bh - 2.8,
                    right: bw * 0.5 + 1.2,
                    bottom: -bh + 1.4,
                },
                radiusX: 1.3,
                radiusY: 1.3,
            },
            &ov.solid_brush,
        );

        ov.solid_brush.SetColor(&rgba(248, 212, 92, 255));
        ov.d2d_ctx.FillRectangle(
            &D2D_RECT_F {
                left: -1.8,
                top: -bh - 2.8,
                right: 1.8,
                bottom: 0.0,
            },
            &ov.solid_brush,
        );
        ov.d2d_ctx.FillRectangle(
            &D2D_RECT_F {
                left: -bw * 0.5,
                top: -bh * 0.56,
                right: bw * 0.5,
                bottom: -bh * 0.56 + 2.8,
            },
            &ov.solid_brush,
        );

        ov.solid_brush.SetColor(&rgba(255, 224, 112, 255));
        ov.d2d_ctx.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: -3.5,
                    y: -bh - 4.6,
                },
                radiusX: 3.3,
                radiusY: 2.1,
            },
            &ov.solid_brush,
            1.7,
            &gpu.round_stroke,
        );
        ov.d2d_ctx.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: 3.5,
                    y: -bh - 4.6,
                },
                radiusX: 3.3,
                radiusY: 2.1,
            },
            &ov.solid_brush,
            1.7,
            &gpu.round_stroke,
        );

        let spark = 0.5 + 0.5 * (now * 3.4 + phase + 1.1).sin();
        if spark > 0.35 {
            let a = (((spark - 0.35) / 0.65) * 245.0) as u8;
            ov.d2d_rt.SetTransform(&mat_rot_scale_translate(
                now * 0.8,
                3.2 * u,
                cx - 6.0 * u,
                base_y - (bh + 4.5) * u,
            ));
            ov.solid_brush.SetColor(&rgba(255, 250, 205, a));
            ov.d2d_ctx
                .FillGeometry(&gpu.geoms.star_4, &ov.solid_brush, None);
        }
    }
}

pub struct SnowParticle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    radius: f32,
    phase: f32,
    golden: bool,
}

pub struct ParticleField {
    particles: Vec<SnowParticle>,
    w: f32,
    h: f32,
}

impl ParticleField {
    pub fn new(w: f32, h: f32, seed: usize) -> Self {
        let count = 42usize;
        let mut particles = Vec::with_capacity(count);
        for i in 0..count {
            let h1 = hash_u32((i * 19 + seed * 7) as u32) as f32 / 255.0;
            let h2 = hash_u32((i * 43 + seed * 13 + 91) as u32) as f32 / 255.0;
            let h3 = hash_u32((i * 71 + seed * 3 + 17) as u32) as f32 / 255.0;
            particles.push(SnowParticle {
                x: h1 * w,
                y: h2 * h,
                vx: (h3 - 0.5) * 18.0,
                vy: 18.0 + h3 * 36.0,
                radius: 1.4 + h1 * 2.4,
                phase: h2 * TAU,
                golden: i % 5 == 0,
            });
        }
        Self { particles, w, h }
    }

    pub fn update_and_draw(&mut self, ov: &MonitorOverlay, dt: f32, now: f32, u: f32) {
        unsafe {
            ov.d2d_rt.SetTransform(&MAT_IDENTITY);
            for p in &mut self.particles {
                let drift = (now * 1.1 + p.phase).sin() * 14.0;
                p.x += (p.vx + drift) * dt;
                p.y += p.vy * dt;

                if p.y > self.h + 10.0 {
                    p.y = -8.0;
                    p.x = (p.x + self.w * 0.37) % self.w.max(1.0);
                }
                if p.x < -10.0 {
                    p.x += self.w + 20.0;
                } else if p.x > self.w + 10.0 {
                    p.x -= self.w + 20.0;
                }

                let twinkle = 0.55 + 0.45 * (now * 2.8 + p.phase).sin();
                let r = p.radius * u;
                if p.golden {
                    ov.solid_brush
                        .SetColor(&rgba(255, 224, 128, (130.0 * twinkle) as u8));
                } else {
                    ov.solid_brush
                        .SetColor(&rgba(236, 248, 255, (155.0 * twinkle) as u8));
                }
                ov.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: p.x, y: p.y },
                        radiusX: r,
                        radiusY: r,
                    },
                    &ov.solid_brush,
                );
            }
        }
    }
}

#[inline]
fn hash_u32(k: u32) -> u32 {
    (k.wrapping_mul(2654435761) >> 7) & 0xFF
}
