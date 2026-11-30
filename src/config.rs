use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

pub const WALL_THICKNESS: f32 = 8.0;
pub const SHADOW_DEPTH: f32 = 15.0;
pub const CORNER_RADIUS: f32 = 8.0; // Rayon exact Windows 11 (0.0 sous Windows 10)
pub const BULB_SPACING: f32 = 25.0;
pub const HALO_RADIUS: f32 = 14.5;

pub const MIN_DECORATED_W: f32 = 140.0;
pub const MIN_DECORATED_H: f32 = 80.0;

pub const BLINK_SPEED: f32 = 1.55;
pub const SPARKLE_SPEED: f32 = 2.6;
pub const CHASE_SPEED: f32 = 2.8;
pub const WAVE_SPEED: f32 = 2.4;
pub const MIXED_CYCLE_SEC: f32 = 9.0;

pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

pub const FRAME_GREEN_LIGHT: D2D1_COLOR_F = rgba(26, 108, 66, 252);
pub const FRAME_GREEN_DARK: D2D1_COLOR_F = rgba(8, 44, 28, 254);
pub const PINE_NEEDLE_A: D2D1_COLOR_F = rgba(34, 132, 78, 210);
pub const PINE_NEEDLE_B: D2D1_COLOR_F = rgba(16, 76, 44, 210);
pub const GOLD_BRIGHT: D2D1_COLOR_F = rgba(252, 224, 142, 242);
pub const GOLD_WARM: D2D1_COLOR_F = rgba(218, 174, 82, 232);
pub const SNOW_WHITE: D2D1_COLOR_F = rgba(250, 253, 255, 245);
pub const SNOW_SHADOW: D2D1_COLOR_F = rgba(135, 168, 206, 125);
pub const FROST_GLOW: D2D1_COLOR_F = rgba(205, 235, 255, 105);

pub const BULB_COLORS: [D2D1_COLOR_F; 5] = [
    rgba(255, 68, 82, 255),   // rouge rubis
    rgba(255, 208, 82, 255),  // or chaud
    rgba(72, 232, 136, 255),  // vert émeraude
    rgba(92, 176, 255, 255),  // bleu glacé
    rgba(255, 145, 76, 255),  // ambre doux
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightMode {
    Mixed,
    Sparkle,
    Wave,
    Blink,
    Chase,
    Steady,
}

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub light_mode: LightMode,
    pub show_snow: bool,
    pub show_particles: bool,
    pub show_decorations: bool,
    pub show_entities: bool,
    pub all_windows: bool,
    pub paused: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            light_mode: LightMode::Mixed,
            show_snow: true,
            show_particles: true,
            show_decorations: true,
            show_entities: true,
            all_windows: true,
            paused: false,
        }
    }
}
