use std::collections::{HashMap, HashSet};

use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT};

use crate::config::{rgba, WALL_THICKNESS};
use crate::gpu_overlay::{
    mat_rot_scale_translate, mat_rot_scale_xy_translate, MonitorOverlay, SharedGpu, MAT_IDENTITY,
};
use crate::win32_windows::{MonitorInfo, WindowEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Santa = 1,
    Reindeer = 2,
    Elf = 3,
    Yeti = 4,
    Smurf = 5,
    Jack = 6,
    Nami = 7,
}

impl EntityKind {
    pub const ALL: [EntityKind; 7] = [
        EntityKind::Santa,
        EntityKind::Reindeer,
        EntityKind::Elf,
        EntityKind::Yeti,
        EntityKind::Smurf,
        EntityKind::Jack,
        EntityKind::Nami,
    ];

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(EntityKind::Santa),
            2 => Some(EntityKind::Reindeer),
            3 => Some(EntityKind::Elf),
            4 => Some(EntityKind::Yeti),
            5 => Some(EntityKind::Smurf),
            6 => Some(EntityKind::Jack),
            7 => Some(EntityKind::Nami),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityEdge {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntityPhase {
    Enter,
    Patrol,
    Emote,
    Exit,
}

#[derive(Debug, Clone, Copy)]
struct MiniSpark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    max_life: f32,
    size: f32,
    color: D2D1_COLOR_F,
    is_star: bool,
}

pub struct ActiveEntity {
    pub hwnd: usize,
    pub kind: EntityKind,
    pub edge: EntityEdge,
    /// Position horizontale en pixels non-scalés (relatifs au bord gauche de la fenêtre)
    x_local: f32,
    facing: f32, // +1.0 droite, -1.0 gauche
    walk_phase: f32,
    jump_y: f32,  // hauteur au-dessus du bord (<= 0.0, négatif = vers le haut)
    jump_vy: f32,
    airborne: bool,
    squash_x: f32,
    squash_y: f32,
    phase: EntityPhase,
    phase_timer: f32,
    life_left: f32,
    next_jump: f32,
    did_emote: bool,
    emote_jumped: bool,
    sparks: Vec<MiniSpark>,
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 16) as u32
    }

    fn f01(&mut self) -> f32 {
        (self.next_u32() & 0xFFFF) as f32 / 65535.0
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f01()
    }
}

fn is_window_eligible(idx: usize, entries: &[WindowEntry]) -> bool {
    let e = &entries[idx];
    if !e.decorate {
        return false;
    }
    let scale = e.scale.max(0.5);
    let uw = (e.right - e.left) as f32 / scale;
    let uh = (e.bottom - e.top) as f32 / scale;
    if uw < 220.0 || uh < 130.0 {
        return false;
    }
    // Ne spawn pas sur une fenêtre 100 % cachée derrière une autre fenêtre au premier plan
    for front in &entries[..idx] {
        if front.left <= e.left
            && front.top <= e.top
            && front.right >= e.right
            && front.bottom >= e.bottom
        {
            return false;
        }
    }
    true
}

pub struct EntityManager {
    entities: Vec<ActiveEntity>,
    /// Délai individuel par fenêtre avant la prochaine apparition (roulement automatique sur toutes les fenêtres)
    window_cooldowns: HashMap<usize, f32>,
    /// Dernier personnage passé sur chaque fenêtre pour garantir un roulement varié
    last_kind_per_window: HashMap<usize, EntityKind>,
    bag: Vec<EntityKind>,
    rng: Rng,
}

impl EntityManager {
    pub fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xCAFE_BABE_1234_5678);
        let mut mgr = Self {
            entities: Vec::new(),
            window_cooldowns: HashMap::new(),
            last_kind_per_window: HashMap::new(),
            bag: Vec::new(),
            rng: Rng::new(seed),
        };
        mgr.refill_bag();
        mgr
    }

    fn refill_bag(&mut self) {
        self.bag = EntityKind::ALL.to_vec();
        for i in (1..self.bag.len()).rev() {
            let j = (self.rng.next_u32() as usize) % (i + 1);
            self.bag.swap(i, j);
        }
    }

    /// Pioche un personnage varié en évitant de répéter le précédent sur cette fenêtre
    /// et en diversifiant par rapport aux personnages déjà affichés ailleurs.
    fn pick_next_kind(&mut self, hwnd: usize) -> EntityKind {
        let avoid_last = self.last_kind_per_window.get(&hwnd).copied();
        if self.bag.is_empty() {
            self.refill_bag();
        }

        // 1er choix : un perso du sac ni identique au dernier de cette fenêtre, ni déjà présent ailleurs
        if let Some(pos) = self.bag.iter().rposition(|&k| {
            Some(k) != avoid_last && !self.entities.iter().any(|e| e.kind == k)
        }) {
            return self.bag.remove(pos);
        }

        // 2e choix : un perso du sac différent du dernier de cette fenêtre
        if let Some(pos) = self.bag.iter().rposition(|&k| Some(k) != avoid_last) {
            return self.bag.remove(pos);
        }

        // Sinon on remplit un nouveau sac et on évite avoid_last
        self.refill_bag();
        if let Some(pos) = self.bag.iter().rposition(|&k| Some(k) != avoid_last) {
            return self.bag.remove(pos);
        }
        self.bag.pop().unwrap_or(EntityKind::Santa)
    }

    pub fn clear(&mut self) {
        self.entities.clear();
        self.window_cooldowns.clear();
    }

    /// Invocation manuelle depuis le menu de la barre des tâches (sur la fenêtre active)
    pub fn spawn_now(
        &mut self,
        forced_kind: Option<EntityKind>,
        entries: &[WindowEntry],
        fg_hwnd: usize,
        monitors: &HashMap<String, MonitorInfo>,
    ) {
        let target = entries
            .iter()
            .enumerate()
            .find(|(idx, e)| e.hwnd == fg_hwnd && is_window_eligible(*idx, entries))
            .or_else(|| {
                entries
                    .iter()
                    .enumerate()
                    .find(|(idx, _)| is_window_eligible(*idx, entries))
            })
            .map(|(_, e)| e);

        let Some(win) = target else {
            return;
        };

        // Autorise jusqu'à 2 entités sur la même fenêtre en invocation manuelle
        let on_win: Vec<usize> = self
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| e.hwnd == win.hwnd)
            .map(|(i, _)| i)
            .collect();
        if on_win.len() >= 2 {
            self.entities.remove(on_win[0]);
        }

        let kind = forced_kind.unwrap_or_else(|| self.pick_next_kind(win.hwnd));
        self.spawn_on_window(kind, win, monitors);
    }

    fn spawn_on_window(
        &mut self,
        kind: EntityKind,
        target: &WindowEntry,
        monitors: &HashMap<String, MonitorInfo>,
    ) {
        let u = target.scale.max(0.5);
        let uw = (target.right - target.left) as f32 / u;

        // Vérifie s'il y a assez de place au-dessus de la fenêtre sur son moniteur
        let mut has_top_room = !target.maximized;
        if has_top_room {
            for m in monitors.values() {
                if target.left < m.x + m.w
                    && target.right > m.x
                    && target.top >= m.y
                    && target.top < m.y + m.h
                {
                    if (target.top - m.y) < (52.0 * u) as i32 {
                        has_top_room = false;
                    }
                    break;
                }
            }
        }

        let edge = if has_top_room && self.rng.f01() < 0.60 {
            EntityEdge::Top
        } else {
            EntityEdge::Bottom
        };

        let min_x = 58.0;
        let max_x = match edge {
            EntityEdge::Top => (uw - 175.0).max(min_x + 20.0),
            EntityEdge::Bottom => (uw - 75.0).max(min_x + 20.0),
        };
        let start_x = self.rng.range(min_x, max_x);
        let facing = if start_x > (min_x + max_x) * 0.5 {
            -1.0
        } else {
            1.0
        };

        let mut ent = ActiveEntity {
            hwnd: target.hwnd,
            kind,
            edge,
            x_local: start_x,
            facing,
            walk_phase: 0.0,
            jump_y: -18.0,
            jump_vy: -135.0,
            airborne: true,
            squash_x: 0.76,
            squash_y: 1.26,
            phase: EntityPhase::Enter,
            phase_timer: 0.0,
            life_left: self.rng.range(9.0, 15.0),
            next_jump: self.rng.range(1.1, 2.3),
            did_emote: false,
            emote_jumped: false,
            sparks: Vec::with_capacity(12),
        };
        ent.spawn_burst(&mut self.rng, 5);
        self.last_kind_per_window.insert(target.hwnd, kind);
        self.window_cooldowns.remove(&target.hwnd);
        self.entities.push(ent);
    }

    pub fn update(
        &mut self,
        dt: f32,
        entries: &[WindowEntry],
        sways: &HashMap<usize, f32>,
        _fg_hwnd: usize,
        monitors: &HashMap<String, MonitorInfo>,
    ) {
        let dt = dt.clamp(0.001, 0.05);

        // Liste toutes les fenêtres décorées réellement visibles (anciennes et nouvelles)
        let mut eligible_hwnds: HashSet<usize> = HashSet::with_capacity(entries.len());
        for (idx, e) in entries.iter().enumerate() {
            if is_window_eligible(idx, entries) {
                eligible_hwnds.insert(e.hwnd);
            }
        }

        // Nettoie les caches des fenêtres fermées ou masquées
        let all_decorated: HashSet<usize> = entries
            .iter()
            .filter(|e| e.decorate)
            .map(|e| e.hwnd)
            .collect();
        self.window_cooldowns.retain(|h, _| eligible_hwnds.contains(h));
        self.last_kind_per_window.retain(|h, _| all_decorated.contains(h));

        // 1) Fait avancer toutes les entités actives (et gère leur départ propre)
        let mut i = 0;
        while i < self.entities.len() {
            let hwnd = self.entities[i].hwnd;
            if !eligible_hwnds.contains(&hwnd) {
                self.entities.swap_remove(i);
                continue;
            }
            let Some(win) = entries.iter().find(|e| e.hwnd == hwnd && e.decorate) else {
                self.entities.swap_remove(i);
                continue;
            };

            let u = win.scale.max(0.5);
            let uw = (win.right - win.left) as f32 / u;
            let min_x = 56.0;
            let max_x = match self.entities[i].edge {
                EntityEdge::Top => (uw - 170.0).max(min_x + 10.0),
                EntityEdge::Bottom => (uw - 70.0).max(min_x + 10.0),
            };
            let window_sway = sways.get(&hwnd).copied().unwrap_or(0.0);

            let keep = self.entities[i].step(dt, min_x, max_x, window_sway, &mut self.rng);
            if keep {
                i += 1;
            } else {
                self.entities.swap_remove(i);
                // Courte pause (2 à 4.5 s) avant qu'un AUTRE personnage ne vienne sur cette fenêtre
                let next_delay = self.rng.range(2.0, 4.5);
                self.window_cooldowns.insert(hwnd, next_delay);
            }
        }

        // 2) Roulement automatique sur TOUTES les fenêtres visibles (jusqu'à 12 simultanées, < 0.2 ms GPU)
        const MAX_AUTO_ENTITIES: usize = 12;
        for (idx, win) in entries.iter().enumerate() {
            if !is_window_eligible(idx, entries) {
                continue;
            }
            let hwnd = win.hwnd;
            if self.entities.iter().any(|e| e.hwnd == hwnd) {
                continue;
            }

            let cd = self.window_cooldowns.entry(hwnd).or_insert_with(|| {
                // Première apparition rapide et légèrement décalée d'une fenêtre à l'autre
                self.rng.range(0.35, 2.2)
            });
            *cd -= dt;

            if *cd <= 0.0 && self.entities.len() < MAX_AUTO_ENTITIES {
                let kind = self.pick_next_kind(hwnd);
                self.spawn_on_window(kind, win, monitors);
            }
        }
    }

    pub fn draw_for_window(
        &self,
        gpu: &SharedGpu,
        ov: &MonitorOverlay,
        hwnd: usize,
        wx: f32,
        wy: f32,
        _w: f32,
        h: f32,
        u: f32,
        now: f32,
    ) {
        for ent in &self.entities {
            if ent.hwnd == hwnd {
                ent.draw(gpu, ov, wx, wy, h, u, now);
            }
        }
    }
}

impl ActiveEntity {
    fn walk_speed(&self) -> f32 {
        match self.kind {
            EntityKind::Elf => 66.0,
            EntityKind::Reindeer => 62.0,
            EntityKind::Smurf => 54.0,
            EntityKind::Nami => 56.0,
            EntityKind::Jack => 50.0,
            EntityKind::Santa => 44.0,
            EntityKind::Yeti => 38.0,
        }
    }

    fn jump_impulse(&self) -> f32 {
        match self.kind {
            EntityKind::Elf => -225.0,
            EntityKind::Jack => -240.0,
            EntityKind::Reindeer => -215.0,
            EntityKind::Smurf => -210.0,
            EntityKind::Nami => -215.0,
            EntityKind::Santa => -185.0,
            EntityKind::Yeti => -175.0,
        }
    }

    fn trigger_jump(&mut self, rng: &mut Rng, impulse_mult: f32) {
        self.airborne = true;
        self.jump_vy = self.jump_impulse() * impulse_mult;
        self.squash_x = 0.80;
        self.squash_y = 1.26;
        self.spawn_burst(rng, 4);
    }

    fn spawn_burst(&mut self, rng: &mut Rng, count: usize) {
        let (col_a, col_b, is_star) = match self.kind {
            EntityKind::Santa => (rgba(255, 224, 96, 255), rgba(255, 250, 210, 255), true),
            EntityKind::Reindeer => (rgba(255, 92, 92, 255), rgba(255, 220, 110, 255), true),
            EntityKind::Elf => (rgba(95, 240, 145, 255), rgba(255, 224, 96, 255), true),
            EntityKind::Yeti => (rgba(235, 248, 255, 235), rgba(180, 224, 255, 220), false),
            EntityKind::Smurf => (rgba(110, 200, 255, 255), rgba(255, 255, 255, 240), true),
            EntityKind::Jack => (rgba(196, 132, 255, 255), rgba(255, 204, 86, 255), true),
            EntityKind::Nami => (rgba(95, 215, 255, 255), rgba(255, 234, 92, 255), true),
        };
        for k in 0..count {
            if self.sparks.len() >= 18 {
                self.sparks.remove(0);
            }
            let ang = rng.range(-2.8, -0.35);
            let spd = rng.range(24.0, 62.0);
            let max_life = rng.range(0.38, 0.72);
            self.sparks.push(MiniSpark {
                x: rng.range(-8.0, 8.0),
                y: self.jump_y - rng.range(6.0, 24.0),
                vx: ang.cos() * spd,
                vy: ang.sin() * spd,
                life: max_life,
                max_life,
                size: rng.range(2.2, 4.0),
                color: if k % 2 == 0 { col_a } else { col_b },
                is_star,
            });
        }
    }

    fn step(&mut self, dt: f32, min_x: f32, max_x: f32, window_sway: f32, rng: &mut Rng) -> bool {
        self.phase_timer += dt;

        for sp in &mut self.sparks {
            sp.x += sp.vx * dt;
            sp.y += sp.vy * dt;
            sp.vy += 85.0 * dt;
            sp.life -= dt;
        }
        self.sparks.retain(|s| s.life > 0.0);

        let damp = 1.0 - (-dt * 12.0).exp();
        self.squash_x += (1.0 - self.squash_x) * damp;
        self.squash_y += (1.0 - self.squash_y) * damp;

        // Physique de saut parabolique avec état `airborne` explicite (aucune zone morte possible)
        if self.airborne {
            self.jump_y += self.jump_vy * dt;
            self.jump_vy += 680.0 * dt;
            if self.jump_y >= 0.0 {
                self.jump_y = 0.0;
                self.jump_vy = 0.0;
                self.airborne = false;
                if self.kind == EntityKind::Yeti {
                    self.squash_x = 1.32;
                    self.squash_y = 0.72;
                    self.spawn_burst(rng, 5);
                } else {
                    self.squash_x = 1.20;
                    self.squash_y = 0.82;
                }
            }
        }

        // Réaction surprise si tu secoues vite la fenêtre
        if self.phase == EntityPhase::Patrol && !self.airborne && window_sway.abs() > 0.24 {
            self.trigger_jump(rng, 0.88);
            self.next_jump = rng.range(1.2, 2.4);
        }

        match self.phase {
            EntityPhase::Enter => {
                if (self.phase_timer >= 0.35 && !self.airborne) || self.phase_timer >= 1.1 {
                    self.phase = EntityPhase::Patrol;
                    self.phase_timer = 0.0;
                }
            }
            EntityPhase::Patrol => {
                self.life_left -= dt;
                let spd = self.walk_speed();
                self.x_local += self.facing * spd * dt;
                self.walk_phase += dt * (spd * 0.22);

                if self.x_local <= min_x {
                    self.x_local = min_x;
                    self.facing = 1.0;
                } else if self.x_local >= max_x {
                    self.x_local = max_x;
                    self.facing = -1.0;
                }

                // Priorité 1 : fin de visite -> départ garanti
                if (self.life_left <= 0.0 && !self.airborne) || self.life_left <= -1.5 {
                    self.phase = EntityPhase::Exit;
                    self.phase_timer = 0.0;
                    self.trigger_jump(rng, 0.82);
                }
                // Priorité 2 : pause emote vers la moitié de la visite
                else if !self.did_emote && self.life_left < 5.5 && !self.airborne {
                    self.did_emote = true;
                    self.emote_jumped = false;
                    self.phase = EntityPhase::Emote;
                    self.phase_timer = 0.0;
                    self.trigger_jump(rng, 0.78);
                }
                // Priorité 3 : sauts réguliers
                else {
                    self.next_jump -= dt;
                    if self.next_jump <= 0.0 && !self.airborne {
                        let mult = rng.range(0.85, 1.12);
                        self.trigger_jump(rng, mult);
                        self.next_jump = rng.range(1.4, 2.8);
                    }
                }
            }
            EntityPhase::Emote => {
                self.walk_phase += dt * 7.5;
                if !self.emote_jumped && self.phase_timer >= 0.65 && !self.airborne {
                    self.emote_jumped = true;
                    self.trigger_jump(rng, 0.85);
                }
                if (self.phase_timer >= 1.55 && !self.airborne) || self.phase_timer >= 2.4 {
                    self.phase = EntityPhase::Patrol;
                    self.phase_timer = 0.0;
                    if rng.f01() < 0.5 {
                        self.facing = -self.facing;
                    }
                }
            }
            EntityPhase::Exit => {
                if self.phase_timer >= 0.45 {
                    return false;
                }
            }
        }

        true
    }

    fn draw(
        &self,
        gpu: &SharedGpu,
        ov: &MonitorOverlay,
        wx: f32,
        wy: f32,
        h: f32,
        u: f32,
        now: f32,
    ) {
        let appear_scale = match self.phase {
            EntityPhase::Enter => {
                let t = (self.phase_timer / 0.35).clamp(0.0, 1.0);
                1.0 - (1.0 - t) * (1.0 - t)
            }
            EntityPhase::Exit => (1.0 - self.phase_timer / 0.45).clamp(0.0, 1.0),
            _ => 1.0,
        };
        if appear_scale <= 0.02 {
            return;
        }

        let ground_y = match self.edge {
            EntityEdge::Top => wy + 1.0 * u,
            EntityEdge::Bottom => wy + h - WALL_THICKNESS * u * 0.65,
        };
        let foot_x = wx + self.x_local * u;
        let bob = if self.airborne {
            0.0
        } else {
            (self.walk_phase * 2.0).sin().abs() * -1.8
        };
        let body_y = ground_y + (self.jump_y + bob) * u;

        let tilt = if self.airborne {
            if self.kind == EntityKind::Elf || self.kind == EntityKind::Jack {
                self.facing * (self.jump_vy * 0.0012).clamp(-0.32, 0.32)
            } else {
                self.facing * (self.jump_vy * 0.0007).clamp(-0.18, 0.18)
            }
        } else if self.phase == EntityPhase::Emote {
            (now * 10.0).sin() * 0.09
        } else {
            (self.walk_phase).sin() * 0.06
        };

        unsafe {
            let shadow_k = (1.0 + self.jump_y / 70.0).clamp(0.35, 1.0) * appear_scale;
            ov.d2d_rt.SetTransform(&MAT_IDENTITY);
            ov.solid_brush
                .SetColor(&rgba(0, 0, 0, (95.0 * shadow_k) as u8));
            ov.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: foot_x,
                        y: ground_y - 0.5 * u,
                    },
                    radiusX: 11.5 * u * shadow_k,
                    radiusY: 2.6 * u * shadow_k,
                },
                &ov.solid_brush,
            );

            for sp in &self.sparks {
                let alpha = (sp.life / sp.max_life).clamp(0.0, 1.0);
                let col = D2D1_COLOR_F {
                    r: sp.color.r,
                    g: sp.color.g,
                    b: sp.color.b,
                    a: sp.color.a * alpha,
                };
                let sx = foot_x + sp.x * u;
                let sy = ground_y + sp.y * u;
                if sp.is_star {
                    ov.d2d_rt.SetTransform(&mat_rot_scale_translate(
                        now * 3.0 + sp.x,
                        sp.size * u * alpha,
                        sx,
                        sy,
                    ));
                    ov.solid_brush.SetColor(&col);
                    ov.d2d_ctx
                        .FillGeometry(&gpu.geoms.star_4, &ov.solid_brush, None);
                } else {
                    ov.d2d_rt.SetTransform(&MAT_IDENTITY);
                    ov.solid_brush.SetColor(&col);
                    ov.d2d_ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: sx, y: sy },
                            radiusX: sp.size * u * alpha,
                            radiusY: sp.size * u * alpha,
                        },
                        &ov.solid_brush,
                    );
                }
            }

            let sx = self.facing * self.squash_x * appear_scale * u;
            let sy = self.squash_y * appear_scale * u;
            ov.d2d_rt
                .SetTransform(&mat_rot_scale_xy_translate(tilt, sx, sy, foot_x, body_y));

            let stride = if self.airborne {
                0.85
            } else {
                self.walk_phase.sin()
            };
            let waving = self.phase == EntityPhase::Emote || self.airborne;

            match self.kind {
                EntityKind::Santa => draw_santa(gpu, ov, stride, waving, now),
                EntityKind::Reindeer => draw_reindeer(gpu, ov, stride, self.airborne, now),
                EntityKind::Elf => draw_elf(gpu, ov, stride, waving, now),
                EntityKind::Yeti => draw_yeti(gpu, ov, stride, waving),
                EntityKind::Smurf => draw_smurf(gpu, ov, stride, waving),
                EntityKind::Jack => draw_jack(gpu, ov, stride, waving, now),
                EntityKind::Nami => draw_nami(gpu, ov, stride, waving, now),
            }

            ov.d2d_rt.SetTransform(&MAT_IDENTITY);
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
//  1) PÈRE NOËL
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_santa(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    stride: f32,
    waving: bool,
    now: f32,
) {
    // Bottes noires
    ov.solid_brush.SetColor(&rgba(34, 30, 32, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.5 - stride * 2.4,
                top: -5.0,
                right: -0.5 - stride * 2.4,
                bottom: 0.0,
            },
            radiusX: 2.0,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 0.5 + stride * 2.4,
                top: -5.0,
                right: 6.8 + stride * 2.4,
                bottom: 0.0,
            },
            radiusX: 2.0,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );

    // Hotte marron dans le dos
    ov.solid_brush.SetColor(&rgba(138, 86, 46, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -8.5, y: -14.5 },
            radiusX: 5.5,
            radiusY: 6.5,
        },
        &ov.solid_brush,
    );

    // Manteau rouge rondouillard
    ov.solid_brush.SetColor(&rgba(218, 32, 46, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.0, y: -12.5 },
            radiusX: 9.2,
            radiusY: 9.0,
        },
        &ov.solid_brush,
    );

    // Bordure fourrure blanche en bas du manteau
    ov.solid_brush.SetColor(&rgba(250, 252, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -9.2,
                top: -6.8,
                right: 9.2,
                bottom: -3.8,
            },
            radiusX: 1.5,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );

    // Ceinture noire + boucle dorée
    ov.solid_brush.SetColor(&rgba(28, 26, 30, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -8.8,
            top: -12.8,
            right: 8.8,
            bottom: -10.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(250, 208, 72, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -1.8,
                top: -13.2,
                right: 3.0,
                bottom: -9.8,
            },
            radiusX: 0.8,
            radiusY: 0.8,
        },
        &ov.solid_brush,
    );

    // Bras avant (salue quand il saute/emote)
    let arm_y = if waving { -22.0 + (now * 14.0).sin() * 2.0 } else { -11.5 };
    ov.solid_brush.SetColor(&rgba(218, 32, 46, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.5, y: -15.5 },
        D2D_POINT_2F { x: 10.5, y: arm_y },
        &ov.solid_brush,
        3.8,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(255, 212, 182, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 10.8, y: arm_y },
            radiusX: 2.1,
            radiusY: 2.1,
        },
        &ov.solid_brush,
    );

    // Tête
    ov.solid_brush.SetColor(&rgba(255, 214, 184, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.5, y: -24.0 },
            radiusX: 6.5,
            radiusY: 6.2,
        },
        &ov.solid_brush,
    );

    // Barbe blanche touffue
    ov.solid_brush.SetColor(&rgba(252, 253, 255, 255));
    for (bx, by, rx, ry) in [
        (1.0, -19.2, 6.2, 4.4),
        (-2.5, -20.8, 3.6, 3.2),
        (4.5, -20.8, 3.6, 3.2),
        (1.0, -16.8, 4.2, 2.8),
    ] {
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: bx, y: by },
                radiusX: rx,
                radiusY: ry,
            },
            &ov.solid_brush,
        );
    }

    // Joues roses + yeux + nez
    ov.solid_brush.SetColor(&rgba(255, 138, 148, 185));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.2, y: -23.0 },
            radiusX: 1.5,
            radiusY: 1.0,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(30, 28, 34, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.8, y: -25.0 },
            radiusX: 1.0,
            radiusY: 1.2,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.8, y: -25.0 },
            radiusX: 1.0,
            radiusY: 1.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(235, 92, 92, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 2.0, y: -23.5 },
            radiusX: 1.3,
            radiusY: 1.1,
        },
        &ov.solid_brush,
    );

    // Bonnet rouge + pompon
    ov.solid_brush.SetColor(&rgba(218, 32, 46, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.5, y: -30.5 },
            radiusX: 6.4,
            radiusY: 4.8,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -3.0, y: -34.2 },
        D2D_POINT_2F { x: -9.5, y: -30.5 + (now * 5.0).sin() * 1.2 },
        &ov.solid_brush,
        4.6,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(252, 253, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.8,
                top: -30.2,
                right: 7.4,
                bottom: -27.2,
            },
            radiusX: 1.5,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -10.5,
                y: -29.8 + (now * 5.0).sin() * 1.2,
            },
            radiusX: 2.6,
            radiusY: 2.6,
        },
        &ov.solid_brush,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  2) RENNE (RUDOLPH AU NEZ LUMINEUX)
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_reindeer(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    stride: f32,
    airborne: bool,
    now: f32,
) {
    // 4 pattes + sabots noirs qui trottent
    let legs = [
        (-7.5, -stride * 3.0),
        (-3.5, stride * 3.0),
        (3.5, -stride * 3.0),
        (7.2, stride * 3.0),
    ];
    for (lx, dx) in legs {
        ov.solid_brush.SetColor(&rgba(148, 92, 52, 255));
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: lx, y: -10.0 },
            D2D_POINT_2F { x: lx + dx, y: -1.8 },
            &ov.solid_brush,
            2.7,
            &gpu.round_stroke,
        );
        ov.solid_brush.SetColor(&rgba(42, 30, 24, 255));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: lx + dx,
                    y: -1.2,
                },
                radiusX: 1.9,
                radiusY: 1.3,
            },
            &ov.solid_brush,
        );
    }

    // Petite queue blanche
    ov.solid_brush.SetColor(&rgba(246, 238, 224, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -11.5, y: -14.2 },
            radiusX: 2.6,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );

    // Corps marron chaud + ventre crème
    ov.solid_brush.SetColor(&rgba(162, 102, 56, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.5, y: -13.2 },
            radiusX: 10.2,
            radiusY: 6.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(222, 184, 142, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.5, y: -11.2 },
            radiusX: 6.5,
            radiusY: 3.4,
        },
        &ov.solid_brush,
    );

    // Cou + écharpe rouge/verte de Noël
    ov.solid_brush.SetColor(&rgba(162, 102, 56, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 6.5, y: -15.0 },
        D2D_POINT_2F { x: 8.5, y: -22.5 },
        &ov.solid_brush,
        6.0,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(222, 36, 48, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 3.5,
                top: -19.5,
                right: 11.8,
                bottom: -15.8,
            },
            radiusX: 1.8,
            radiusY: 1.8,
        },
        &ov.solid_brush,
    );
    // Pan de l'écharpe qui flotte derrière
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.5, y: -17.5 },
        D2D_POINT_2F {
            x: -1.5,
            y: -15.2 + (now * 7.0).sin() * 1.4,
        },
        &ov.solid_brush,
        3.0,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(48, 186, 96, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: 6.8,
            top: -19.5,
            right: 8.8,
            bottom: -15.8,
        },
        &ov.solid_brush,
    );

    // Bois de renne ramifiés
    ov.solid_brush.SetColor(&rgba(92, 56, 32, 255));
    for &(ax, dir) in &[(6.0f32, -1.0f32), (9.5, 1.0)] {
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: ax, y: -27.5 },
            D2D_POINT_2F {
                x: ax + dir * 4.5,
                y: -36.5,
            },
            &ov.solid_brush,
            2.0,
            &gpu.round_stroke,
        );
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F {
                x: ax + dir * 2.2,
                y: -32.2,
            },
            D2D_POINT_2F {
                x: ax + dir * 6.2,
                y: -33.8,
            },
            &ov.solid_brush,
            1.6,
            &gpu.round_stroke,
        );
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F {
                x: ax + dir * 3.0,
                y: -33.5,
            },
            D2D_POINT_2F {
                x: ax + dir * 1.0,
                y: -36.8,
            },
            &ov.solid_brush,
            1.5,
            &gpu.round_stroke,
        );
    }

    // Oreilles + tête + museau
    ov.solid_brush.SetColor(&rgba(148, 92, 52, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.0, y: -26.5 },
            radiusX: 3.2,
            radiusY: 1.7,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(168, 108, 60, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 9.2, y: -24.5 },
            radiusX: 5.8,
            radiusY: 5.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(218, 178, 138, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 13.8, y: -23.0 },
            radiusX: 3.4,
            radiusY: 2.7,
        },
        &ov.solid_brush,
    );

    // Œil expressif
    ov.solid_brush.SetColor(&rgba(24, 20, 22, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 10.6, y: -25.8 },
            radiusX: 1.3,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 255, 255, 240));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 11.0, y: -26.3 },
            radiusX: 0.45,
            radiusY: 0.45,
        },
        &ov.solid_brush,
    );

    // Nez rouge lumineux de Rudolph (halo GPU pré-alloué !)
    let nose_pt = D2D_POINT_2F { x: 16.5, y: -23.5 };
    let pulse = if airborne {
        1.0
    } else {
        0.55 + 0.45 * (now * 5.0).sin()
    };
    let glow = &ov.brushes.bulb_glows[0];
    glow.SetCenter(nose_pt);
    glow.SetRadiusX(7.5 + 2.5 * pulse);
    glow.SetRadiusY(7.5 + 2.5 * pulse);
    glow.SetOpacity(0.85 * pulse);
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: nose_pt,
            radiusX: 7.5 + 2.5 * pulse,
            radiusY: 7.5 + 2.5 * pulse,
        },
        glow,
    );
    ov.solid_brush.SetColor(&rgba(255, 42, 54, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: nose_pt,
            radiusX: 2.2,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 235, 235, 230));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 16.0, y: -24.1 },
            radiusX: 0.7,
            radiusY: 0.6,
        },
        &ov.solid_brush,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  3) LUTIN DE NOËL
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_elf(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    stride: f32,
    waving: bool,
    now: f32,
) {
    // Collants rayés rouge/blanc + chaussures pointues vertes
    for (base_x, dx) in [(-3.0f32, -stride * 2.8), (3.0, stride * 2.8)] {
        ov.solid_brush.SetColor(&rgba(248, 248, 252, 255));
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: base_x, y: -9.0 },
            D2D_POINT_2F { x: base_x + dx, y: -2.0 },
            &ov.solid_brush,
            2.8,
            &gpu.round_stroke,
        );
        ov.solid_brush.SetColor(&rgba(225, 38, 50, 255));
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: base_x, y: -9.0 },
            D2D_POINT_2F { x: base_x + dx, y: -2.0 },
            &ov.solid_brush,
            2.8,
            &gpu.cane_dash_stroke,
        );
        // Chaussure pointue recourbée
        ov.solid_brush.SetColor(&rgba(24, 148, 72, 255));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: base_x + dx + 1.5,
                    y: -1.4,
                },
                radiusX: 3.4,
                radiusY: 1.5,
            },
            &ov.solid_brush,
        );
        ov.solid_brush.SetColor(&rgba(255, 214, 72, 255));
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: base_x + dx + 4.8,
                    y: -2.2,
                },
                radiusX: 1.0,
                radiusY: 1.0,
            },
            &ov.solid_brush,
        );
    }

    // Tunique vert émeraude + col rouge + ceinture dorée
    ov.solid_brush.SetColor(&rgba(28, 162, 78, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.5,
                top: -18.5,
                right: 6.5,
                bottom: -7.5,
            },
            radiusX: 3.2,
            radiusY: 3.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(226, 38, 52, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.8,
                top: -19.2,
                right: 6.8,
                bottom: -16.2,
            },
            radiusX: 1.5,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(34, 30, 34, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -6.5,
            top: -12.2,
            right: 6.5,
            bottom: -10.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 214, 72, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -1.4,
            top: -12.5,
            right: 2.2,
            bottom: -9.9,
        },
        &ov.solid_brush,
    );

    // Bras énergique
    let arm_y = if waving { -23.5 + (now * 16.0).sin() * 2.2 } else { -12.5 };
    ov.solid_brush.SetColor(&rgba(28, 162, 78, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.5, y: -16.5 },
        D2D_POINT_2F { x: 9.8, y: arm_y },
        &ov.solid_brush,
        3.0,
        &gpu.round_stroke,
    );

    // Oreilles pointues + tête
    ov.solid_brush.SetColor(&rgba(255, 214, 182, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -5.5, y: -23.8 },
        D2D_POINT_2F { x: -10.0, y: -25.8 },
        &ov.solid_brush,
        2.6,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 5.5, y: -23.8 },
        D2D_POINT_2F { x: 9.6, y: -25.8 },
        &ov.solid_brush,
        2.6,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.0, y: -24.2 },
            radiusX: 6.2,
            radiusY: 5.8,
        },
        &ov.solid_brush,
    );

    // Yeux malicieux + sourire
    ov.solid_brush.SetColor(&rgba(28, 26, 32, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -1.5, y: -24.8 },
            radiusX: 1.0,
            radiusY: 1.3,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.2, y: -24.8 },
            radiusX: 1.0,
            radiusY: 1.3,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 130, 140, 180));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.5, y: -22.8 },
            radiusX: 1.4,
            radiusY: 0.9,
        },
        &ov.solid_brush,
    );

    // Bonnet pointu vert pré-compilé + grelot doré (translation locale via transform temporaire non nécessaire : on dessine à y=-28.5 via coordonnées ou on utilise la géométrie pré-compilée)
    // On dessine le bonnet avec FillEllipse/DrawLine ou on réutilise la géom `elf_hat` en décalant :
    // Ici on garde la matrice courante propre en dessinant un bonnet pointu net + bordure rouge + grelot doré :
    ov.solid_brush.SetColor(&rgba(24, 152, 72, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.5, y: -30.5 },
            radiusX: 6.4,
            radiusY: 4.2,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 0.0, y: -33.2 },
        D2D_POINT_2F { x: -4.2, y: -39.5 },
        &ov.solid_brush,
        4.6,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -4.2, y: -39.5 },
        D2D_POINT_2F {
            x: -9.5,
            y: -36.5 + (now * 7.0).sin() * 1.3,
        },
        &ov.solid_brush,
        3.0,
        &gpu.round_stroke,
    );
    // Bandeau rouge du bonnet
    ov.solid_brush.SetColor(&rgba(226, 38, 52, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.8,
                top: -30.2,
                right: 6.8,
                bottom: -27.4,
            },
            radiusX: 1.4,
            radiusY: 1.4,
        },
        &ov.solid_brush,
    );
    // Grelot doré qui brille
    ov.solid_brush.SetColor(&rgba(255, 220, 75, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -10.5,
                y: -35.8 + (now * 7.0).sin() * 1.3,
            },
            radiusX: 2.1,
            radiusY: 2.1,
        },
        &ov.solid_brush,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  4) YÉTI (ABOMINABLE HOMME DES NEIGES CHIBI)
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_yeti(gpu: &SharedGpu, ov: &MonitorOverlay, stride: f32, waving: bool) {
    // Grosses pattes bleu-glace
    ov.solid_brush.SetColor(&rgba(130, 178, 218, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -5.5 - stride * 2.5,
                y: -2.4,
            },
            radiusX: 4.4,
            radiusY: 2.5,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: 5.5 + stride * 2.5,
                y: -2.4,
            },
            radiusX: 4.4,
            radiusY: 2.5,
        },
        &ov.solid_brush,
    );

    // Corps massif tout en nuages de fourrure blanche/bleutée
    ov.solid_brush.SetColor(&rgba(222, 238, 252, 255));
    for (fx, fy, rx, ry) in [
        (0.0, -14.5, 12.2, 11.5),
        (-7.5, -10.5, 6.2, 6.0),
        (7.5, -10.5, 6.2, 6.0),
        (0.0, -25.5, 10.0, 8.8),
        (-5.5, -28.0, 5.2, 5.0),
        (5.5, -28.0, 5.2, 5.0),
    ] {
        ov.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: fx, y: fy },
                radiusX: rx,
                radiusY: ry,
            },
            &ov.solid_brush,
        );
    }

    // Touche blanche pure au centre
    ov.solid_brush.SetColor(&rgba(248, 252, 255, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.5, y: -14.5 },
            radiusX: 8.8,
            radiusY: 8.2,
        },
        &ov.solid_brush,
    );

    // Gros bras poilus (lève les bras en sautant / emote)
    let arm_y = if waving { -27.0 } else { -11.0 };
    ov.solid_brush.SetColor(&rgba(232, 244, 255, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 8.5, y: -18.5 },
        D2D_POINT_2F { x: 14.5, y: arm_y },
        &ov.solid_brush,
        5.5,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(130, 178, 218, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 15.0, y: arm_y },
            radiusX: 2.8,
            radiusY: 2.6,
        },
        &ov.solid_brush,
    );

    // Petites cornes courbes gris-glace
    ov.solid_brush.SetColor(&rgba(155, 182, 208, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -6.5, y: -32.0 },
        D2D_POINT_2F { x: -10.5, y: -37.2 },
        &ov.solid_brush,
        3.2,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 6.5, y: -32.0 },
        D2D_POINT_2F { x: 10.5, y: -37.2 },
        &ov.solid_brush,
        3.2,
        &gpu.round_stroke,
    );

    // Visage bleu glacé + yeux + grand sourire avec petite dent mignonne
    ov.solid_brush.SetColor(&rgba(138, 188, 228, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.8,
                top: -29.8,
                right: 7.4,
                bottom: -21.0,
            },
            radiusX: 4.0,
            radiusY: 4.0,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(24, 34, 48, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -1.2, y: -26.5 },
            radiusX: 1.3,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.2, y: -26.5 },
            radiusX: 1.3,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );
    // Sourire + croc mignon
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -2.0, y: -23.0 },
        D2D_POINT_2F { x: 4.8, y: -23.0 },
        &ov.solid_brush,
        1.7,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(255, 255, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 2.2,
                top: -23.2,
                right: 4.0,
                bottom: -21.0,
            },
            radiusX: 0.6,
            radiusY: 0.6,
        },
        &ov.solid_brush,
    );

    // Petite écharpe rouge bien douillette
    ov.solid_brush.SetColor(&rgba(222, 38, 52, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -9.5,
                top: -20.8,
                right: 9.8,
                bottom: -17.5,
            },
            radiusX: 1.6,
            radiusY: 1.6,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 3.5,
                top: -18.5,
                right: 6.8,
                bottom: -11.5,
            },
            radiusX: 1.3,
            radiusY: 1.3,
        },
        &ov.solid_brush,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  5) SCHTROUMPF
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_smurf(gpu: &SharedGpu, ov: &MonitorOverlay, stride: f32, waving: bool) {
    // Grosses chaussures blanches + pantalon blanc iconique
    ov.solid_brush.SetColor(&rgba(248, 250, 255, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -3.2 - stride * 2.5,
                y: -2.2,
            },
            radiusX: 4.2,
            radiusY: 2.2,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: 3.8 + stride * 2.5,
                y: -2.2,
            },
            radiusX: 4.2,
            radiusY: 2.2,
        },
        &ov.solid_brush,
    );
    // Petite queue ronde bleue derrière
    ov.solid_brush.SetColor(&rgba(42, 152, 245, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -7.2, y: -7.0 },
            radiusX: 2.2,
            radiusY: 2.2,
        },
        &ov.solid_brush,
    );

    // Pantalon blanc
    ov.solid_brush.SetColor(&rgba(248, 250, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.4,
                top: -11.2,
                right: 6.4,
                bottom: -3.2,
            },
            radiusX: 3.0,
            radiusY: 3.0,
        },
        &ov.solid_brush,
    );

    // Torse bleu Schtroumpf
    ov.solid_brush.SetColor(&rgba(42, 156, 248, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.8,
                top: -17.5,
                right: 5.8,
                bottom: -10.0,
            },
            radiusX: 2.8,
            radiusY: 2.8,
        },
        &ov.solid_brush,
    );

    // Bras bleu
    let arm_y = if waving { -22.5 } else { -12.0 };
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.5, y: -15.5 },
        D2D_POINT_2F { x: 9.8, y: arm_y },
        &ov.solid_brush,
        3.0,
        &gpu.round_stroke,
    );

    // Petite écharpe rouge de Noël (touche festive)
    ov.solid_brush.SetColor(&rgba(225, 42, 54, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.0,
                top: -18.5,
                right: 6.0,
                bottom: -16.0,
            },
            radiusX: 1.2,
            radiusY: 1.2,
        },
        &ov.solid_brush,
    );

    // Tête bleue + nez rond bleu + grands yeux blancs
    ov.solid_brush.SetColor(&rgba(42, 156, 248, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.2, y: -23.5 },
            radiusX: 6.4,
            radiusY: 6.0,
        },
        &ov.solid_brush,
    );
    // Yeux blancs
    ov.solid_brush.SetColor(&rgba(255, 255, 255, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.4, y: -24.5 },
            radiusX: 1.8,
            radiusY: 2.3,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.6, y: -24.5 },
            radiusX: 1.8,
            radiusY: 2.3,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(20, 22, 28, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 1.0, y: -24.5 },
            radiusX: 0.85,
            radiusY: 1.1,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.2, y: -24.5 },
            radiusX: 0.85,
            radiusY: 1.1,
        },
        &ov.solid_brush,
    );
    // Gros nez rond bleu iconique
    ov.solid_brush.SetColor(&rgba(32, 140, 234, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 5.5, y: -22.2 },
            radiusX: 2.5,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );

    // Bonnet phrygien blanc retombant (bulbeux et super reconnaissable)
    ov.solid_brush.SetColor(&rgba(248, 251, 255, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -1.5, y: -31.0 },
            radiusX: 7.4,
            radiusY: 5.8,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.8, y: -33.8 },
            radiusX: 5.8,
            radiusY: 4.5,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.8,
                top: -29.8,
                right: 6.5,
                bottom: -27.2,
            },
            radiusX: 1.4,
            radiusY: 1.4,
        },
        &ov.solid_brush,
    );
    // Légère ligne d'ombre sur le pli du bonnet
    ov.solid_brush.SetColor(&rgba(192, 210, 232, 175));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -2.0, y: -30.0 },
        D2D_POINT_2F { x: 4.2, y: -30.5 },
        &ov.solid_brush,
        1.1,
        &gpu.round_stroke,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  6) JACK SKELLINGTON ("THIS IS HALLOWEEN" / SANDY CLAWS)
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_jack(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    stride: f32,
    waving: bool,
    now: f32,
) {
    // Longues jambes fines noires
    ov.solid_brush.SetColor(&rgba(24, 24, 30, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -2.0, y: -11.5 },
        D2D_POINT_2F {
            x: -3.5 - stride * 3.8,
            y: -1.0,
        },
        &ov.solid_brush,
        2.3,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 2.0, y: -11.5 },
        D2D_POINT_2F {
            x: 3.5 + stride * 3.8,
            y: -1.0,
        },
        &ov.solid_brush,
        2.3,
        &gpu.round_stroke,
    );

    // Costume noir élégant à fines rayures blanches (pinstripe)
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.2,
                top: -22.5,
                right: 5.2,
                bottom: -10.5,
            },
            radiusX: 2.2,
            radiusY: 2.2,
        },
        &ov.solid_brush,
    );
    // Rayures blanches fines
    ov.solid_brush.SetColor(&rgba(235, 238, 245, 195));
    for rx in [-3.0f32, 0.0, 3.0] {
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: rx, y: -21.8 },
            D2D_POINT_2F { x: rx, y: -11.2 },
            &ov.solid_brush,
            0.7,
            &gpu.round_stroke,
        );
    }

    // Longs bras squelettiques (salue théâtralement)
    let arm_y = if waving { -28.0 + (now * 12.0).sin() * 2.5 } else { -13.5 };
    ov.solid_brush.SetColor(&rgba(24, 24, 30, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.5, y: -20.5 },
        D2D_POINT_2F { x: 11.2, y: arm_y },
        &ov.solid_brush,
        2.2,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(246, 246, 250, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 11.5, y: arm_y },
            radiusX: 1.5,
            radiusY: 1.5,
        },
        &ov.solid_brush,
    );

    // Nœud papillon chauve-souris iconique (ailes pointues noires + 2 yeux blancs)
    ov.solid_brush.SetColor(&rgba(18, 18, 24, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -8.0, y: -23.6 },
        D2D_POINT_2F { x: 8.0, y: -21.2 },
        &ov.solid_brush,
        2.6,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -8.0, y: -21.2 },
        D2D_POINT_2F { x: 8.0, y: -23.6 },
        &ov.solid_brush,
        2.6,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.0, y: -22.4 },
            radiusX: 2.4,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(248, 248, 252, 230));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.8, y: -22.7 },
            radiusX: 0.5,
            radiusY: 0.5,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.8, y: -22.7 },
            radiusX: 0.5,
            radiusY: 0.5,
        },
        &ov.solid_brush,
    );

    // Crâne blanc rond iconique
    ov.solid_brush.SetColor(&rgba(248, 249, 252, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.2, y: -29.8 },
            radiusX: 6.8,
            radiusY: 6.4,
        },
        &ov.solid_brush,
    );

    // Grands yeux creux noirs + 2 narines
    ov.solid_brush.SetColor(&rgba(16, 16, 22, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -2.0, y: -30.8 },
            radiusX: 1.9,
            radiusY: 2.4,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.0, y: -30.8 },
            radiusX: 1.9,
            radiusY: 2.4,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.0, y: -28.6 },
            radiusX: 0.45,
            radiusY: 0.7,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 1.1, y: -28.6 },
            radiusX: 0.45,
            radiusY: 0.7,
        },
        &ov.solid_brush,
    );

    // Large sourire cousu de Jack
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -4.4, y: -26.8 },
        D2D_POINT_2F { x: 5.2, y: -26.8 },
        &ov.solid_brush,
        1.25,
        &gpu.round_stroke,
    );
    for sx in [-3.4f32, -1.5, 0.5, 2.5, 4.2] {
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: sx, y: -27.8 },
            D2D_POINT_2F { x: sx, y: -25.8 },
            &ov.solid_brush,
            0.9,
            &gpu.round_stroke,
        );
    }

    // Petit bonnet Sandy Claws perché sur son crâne
    ov.solid_brush.SetColor(&rgba(218, 32, 46, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -2.0, y: -36.5 },
        D2D_POINT_2F {
            x: -8.2,
            y: -34.5 + (now * 5.0).sin() * 1.1,
        },
        &ov.solid_brush,
        4.2,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.2, y: -36.0 },
            radiusX: 5.2,
            radiusY: 2.8,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(250, 252, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.8,
                top: -36.2,
                right: 6.2,
                bottom: -33.8,
            },
            radiusX: 1.2,
            radiusY: 1.2,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -9.2,
                y: -34.0 + (now * 5.0).sin() * 1.1,
            },
            radiusX: 2.0,
            radiusY: 2.0,
        },
        &ov.solid_brush,
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  7) NAMI (ONE PIECE — VERSION HIVER + CLIMA-TACT)
// ═══════════════════════════════════════════════════════════════════════
unsafe fn draw_nami(
    gpu: &SharedGpu,
    ov: &MonitorOverlay,
    stride: f32,
    waving: bool,
    now: f32,
) {
    // Longs cheveux roux tombant dans le dos (dessinés derrière le corps)
    ov.solid_brush.SetColor(&rgba(242, 126, 36, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -4.8, y: -19.5 },
            radiusX: 5.0,
            radiusY: 7.5,
        },
        &ov.solid_brush,
    );

    // Jambes + bottes marron d'hiver
    for (bx, dx) in [(-2.4f32, -stride * 2.8), (2.4, stride * 2.8)] {
        ov.solid_brush.SetColor(&rgba(255, 216, 188, 255));
        ov.d2d_ctx.DrawLine(
            D2D_POINT_2F { x: bx, y: -9.0 },
            D2D_POINT_2F { x: bx + dx, y: -3.2 },
            &ov.solid_brush,
            2.4,
            &gpu.round_stroke,
        );
        ov.solid_brush.SetColor(&rgba(128, 66, 38, 255));
        ov.d2d_ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx + dx - 1.8,
                    top: -4.2,
                    right: bx + dx + 2.8,
                    bottom: 0.0,
                },
                radiusX: 1.4,
                radiusY: 1.4,
            },
            &ov.solid_brush,
        );
    }

    // Jupe bleue + ceinture dorée
    ov.solid_brush.SetColor(&rgba(48, 118, 212, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.8,
                top: -12.5,
                right: 5.8,
                bottom: -7.5,
            },
            radiusX: 2.2,
            radiusY: 2.2,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(248, 206, 78, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -5.5,
            top: -12.8,
            right: 5.5,
            bottom: -11.4,
        },
        &ov.solid_brush,
    );

    // Haut blanc rayé bleu (style Nami) + petite écharpe rouge de Noël
    ov.solid_brush.SetColor(&rgba(248, 250, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.2,
                top: -19.2,
                right: 5.2,
                bottom: -12.2,
            },
            radiusX: 2.4,
            radiusY: 2.4,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(62, 148, 238, 255));
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -5.0,
            top: -17.2,
            right: 5.0,
            bottom: -15.8,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillRectangle(
        &D2D_RECT_F {
            left: -5.0,
            top: -14.6,
            right: 5.0,
            bottom: -13.4,
        },
        &ov.solid_brush,
    );
    // Petite écharpe rouge de Noël
    ov.solid_brush.SetColor(&rgba(222, 38, 52, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -5.6,
                top: -20.2,
                right: 5.6,
                bottom: -18.0,
            },
            radiusX: 1.1,
            radiusY: 1.1,
        },
        &ov.solid_brush,
    );

    // Clima-Tact bleu (bâton météo de Nami) avec sphères lumineuses !
    let staff_lift = if waving { -6.0 } else { 0.0 };
    let st_x0 = 6.5;
    let st_y0 = -6.0 + staff_lift;
    let st_x1 = 12.8;
    let st_y1 = -30.5 + staff_lift;

    ov.solid_brush.SetColor(&rgba(48, 178, 248, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: st_x0, y: st_y0 },
        D2D_POINT_2F { x: st_x1, y: st_y1 },
        &ov.solid_brush,
        2.3,
        &gpu.round_stroke,
    );
    // Anneaux blancs sur le Clima-Tact
    ov.solid_brush.SetColor(&rgba(245, 250, 255, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: (st_x0 + st_x1) * 0.5,
                y: (st_y0 + st_y1) * 0.5,
            },
            radiusX: 1.8,
            radiusY: 1.8,
        },
        &ov.solid_brush,
    );
    // Halo électrique / météo au bout du Clima-Tact
    let tip = D2D_POINT_2F { x: st_x1, y: st_y1 };
    let zap = if waving {
        0.95
    } else {
        0.45 + 0.45 * (now * 6.0).sin()
    };
    let glow = &ov.brushes.bulb_glows[3];
    glow.SetCenter(tip);
    glow.SetRadiusX(6.5 + 2.5 * zap);
    glow.SetRadiusY(6.5 + 2.5 * zap);
    glow.SetOpacity(0.85 * zap);
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: tip,
            radiusX: 6.5 + 2.5 * zap,
            radiusY: 6.5 + 2.5 * zap,
        },
        glow,
    );
    ov.solid_brush.SetColor(&rgba(255, 236, 98, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: tip,
            radiusX: 2.1,
            radiusY: 2.1,
        },
        &ov.solid_brush,
    );

    // Bras tenant le Clima-Tact
    ov.solid_brush.SetColor(&rgba(255, 216, 188, 255));
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 4.0, y: -17.0 },
        D2D_POINT_2F {
            x: 9.2,
            y: -17.5 + staff_lift,
        },
        &ov.solid_brush,
        2.5,
        &gpu.round_stroke,
    );

    // Visage
    ov.solid_brush.SetColor(&rgba(255, 218, 190, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 0.4, y: -25.2 },
            radiusX: 6.0,
            radiusY: 5.8,
        },
        &ov.solid_brush,
    );

    // Yeux expressifs marron-orangé + joues
    ov.solid_brush.SetColor(&rgba(110, 56, 26, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -1.0, y: -25.2 },
            radiusX: 1.2,
            radiusY: 1.6,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.4, y: -25.2 },
            radiusX: 1.2,
            radiusY: 1.6,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 255, 255, 240));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.6, y: -25.8 },
            radiusX: 0.45,
            radiusY: 0.45,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 3.8, y: -25.8 },
            radiusX: 0.45,
            radiusY: 0.45,
        },
        &ov.solid_brush,
    );
    ov.solid_brush.SetColor(&rgba(255, 138, 148, 165));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 4.6, y: -23.4 },
            radiusX: 1.2,
            radiusY: 0.8,
        },
        &ov.solid_brush,
    );

    // Cheveux roux flamboyants + mèche sur le côté
    ov.solid_brush.SetColor(&rgba(248, 132, 34, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -0.5, y: -29.8 },
            radiusX: 6.8,
            radiusY: 3.8,
        },
        &ov.solid_brush,
    );
    // Mèche frontale caractéristique
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: 2.0, y: -30.5 },
        D2D_POINT_2F { x: 6.6, y: -24.5 },
        &ov.solid_brush,
        2.8,
        &gpu.round_stroke,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -4.5, y: -29.0 },
        D2D_POINT_2F { x: -6.8, y: -21.5 },
        &ov.solid_brush,
        3.4,
        &gpu.round_stroke,
    );

    // Petit bonnet de Noël mignon incliné sur les cheveux roux
    ov.solid_brush.SetColor(&rgba(222, 36, 50, 255));
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: -1.8, y: -34.2 },
            radiusX: 4.8,
            radiusY: 3.2,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.DrawLine(
        D2D_POINT_2F { x: -3.2, y: -36.5 },
        D2D_POINT_2F {
            x: -8.5,
            y: -33.8 + (now * 5.2).sin() * 1.0,
        },
        &ov.solid_brush,
        3.4,
        &gpu.round_stroke,
    );
    ov.solid_brush.SetColor(&rgba(252, 253, 255, 255));
    ov.d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: -6.5,
                top: -33.5,
                right: 3.5,
                bottom: -31.2,
            },
            radiusX: 1.1,
            radiusY: 1.1,
        },
        &ov.solid_brush,
    );
    ov.d2d_ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: -9.2,
                y: -33.2 + (now * 5.2).sin() * 1.0,
            },
            radiusX: 1.9,
            radiusY: 1.9,
        },
        &ov.solid_brush,
    );
}
