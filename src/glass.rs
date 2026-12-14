//! Liquid Glass / Glassmorphism design system for RigControl.
//! Inspired by iOS 26 / macOS 15 liquid glass, adapted for egui.
//! Provides: frosted glass panels, animated highlights, depth layers, shimmer effects.

use eframe::egui::{
    Color32, Mesh, Painter, Pos2, Rect, Rounding, Shape, Stroke, Vec2,
};

use std::f32::consts::PI;

/// Glass intensity levels
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GlassLevel {
    /// Subtle frosted glass - for backgrounds
    Subtle,
    /// Standard glass panel - for cards
    Standard,
    /// Strong glass - for modals, overlays
    Strong,
    /// Intense glass - for highlighted elements
    Intense,
}

impl GlassLevel {
    pub fn bg_alpha(self) -> u8 {
        match self {
            GlassLevel::Subtle => 0x1A,   // ~10%
            GlassLevel::Standard => 0x33, // ~20%
            GlassLevel::Strong => 0x4D,   // ~30%
            GlassLevel::Intense => 0x66,  // ~40%
        }
    }

    pub fn border_alpha(self) -> u8 {
        match self {
            GlassLevel::Subtle => 0x33, // ~20%
            GlassLevel::Standard => 0x4D, // ~30%
            GlassLevel::Strong => 0x66,  // ~40%
            GlassLevel::Intense => 0x80, // ~50%
        }
    }

    pub fn highlight_alpha(self) -> u8 {
        match self {
            GlassLevel::Subtle => 0x14, // ~8%
            GlassLevel::Standard => 0x26, // ~15%
            GlassLevel::Strong => 0x3D,  // ~24%
            GlassLevel::Intense => 0x52, // ~32%
        }
    }

    pub fn blur_radius(self) -> f32 {
        match self {
            GlassLevel::Subtle => 8.0,
            GlassLevel::Standard => 16.0,
            GlassLevel::Strong => 24.0,
            GlassLevel::Intense => 32.0,
        }
    }
}

/// Glass panel configuration
#[derive(Debug, Clone, Copy)]
pub struct GlassConfig {
    pub level: GlassLevel,
    pub corner_radius: f32,
    pub animate: bool,
    pub shimmer: bool,
}

impl Default for GlassConfig {
    fn default() -> Self {
        Self {
            level: GlassLevel::Standard,
            corner_radius: 12.0,
            animate: true,
            shimmer: true,
        }
    }
}

impl GlassConfig {
    pub fn card() -> Self {
        Self {
            level: GlassLevel::Standard,
            corner_radius: 12.0,
            animate: true,
            shimmer: true,
        }
    }

    pub fn modal() -> Self {
        Self {
            level: GlassLevel::Strong,
            corner_radius: 16.0,
            animate: true,
            shimmer: true,
        }
    }

    pub fn subtle() -> Self {
        Self {
            level: GlassLevel::Subtle,
            corner_radius: 10.0,
            animate: false,
            shimmer: false,
        }
    }

    pub fn nav_selected() -> Self {
        Self {
            level: GlassLevel::Intense,
            corner_radius: 8.0,
            animate: true,
            shimmer: true,
        }
    }
}

/// Draw a liquid glass panel with animated highlights and optional shimmer
pub fn glass_panel(
    painter: &Painter,
    rect: Rect,
    config: GlassConfig,
    time: f64,
    hover_factor: f32,
) {
    let rounding = Rounding::same(config.corner_radius);
    let level = config.level;

    // Base glass background
    let bg_alpha = level.bg_alpha();
    let mut bg_color = Color32::from_rgba_premultiplied(0x1A, 0x1A, 0x1A, bg_alpha);

    // Add hover brightening
    if hover_factor > 0.0 {
        let hover_boost = (hover_factor * 40.0) as u8;
        bg_color = Color32::from_rgba_premultiplied(
            0x1A + hover_boost.min(0x20),
            0x1A + hover_boost.min(0x20),
            0x1A + hover_boost.min(0x20),
            (bg_alpha as u16 + (hover_factor * 30.0) as u16).min(0xFF) as u8,
        );
    }

    // Draw base rounded rect
    painter.rect_filled(rect, rounding, bg_color);

    // Border
    let border_alpha = level.border_alpha();
    let border_color = Color32::from_rgba_premultiplied(0xE0, 0xE0, 0xE0, border_alpha);
    painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, border_color));

    // Top highlight (simulates light catching the top edge of glass)
    if config.animate {
        let highlight_alpha = level.highlight_alpha();
        let highlight_rect = Rect::from_min_size(
            rect.min + Vec2::new(1.0, 1.0),
            Vec2::new(rect.width() - 2.0, 1.5),
        );
        let highlight_color = Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, highlight_alpha);
        painter.rect_filled(highlight_rect, Rounding::same(config.corner_radius - 1.0), highlight_color);
    }

    // Animated shimmer sweep
    if config.shimmer && config.animate {
        draw_shimmer(painter, rect, rounding, time, level);
    }

    // Inner glow (subtle depth)
    draw_inner_glow(painter, rect, rounding, level);
}

/// Draw animated shimmer sweep across the glass
fn draw_shimmer(painter: &Painter, rect: Rect, _rounding: Rounding, time: f64, level: GlassLevel) {
    let speed = 0.8_f32; // seconds per sweep
    let t = time as f32;
    let period = t * speed;
    let progress = (period % 2.0) - 1.0; // -1 to 1
    let sweep_x = rect.left() + (rect.width() + 100.0) * (progress + 1.0) / 2.0 - 50.0;

    // Only draw if shimmer is visible in the rect
    if sweep_x + 50.0 < rect.left() || sweep_x - 50.0 > rect.right() {
        return;
    }

    let shimmer_alpha = (level.highlight_alpha() as f32 * 0.6) as u8;
    let _shimmer_color = Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, shimmer_alpha);

    // Create a diagonal gradient mesh for the shimmer
    let points = 8;
    let mut mesh = Mesh::default();

    for i in 0..=points {
        let t = i as f32 / points as f32;
        let x = sweep_x + (t - 0.5) * 100.0;
        let y_top = rect.top();
        let y_bottom = rect.bottom();

        // Left edge of shimmer band
        let left = Pos2::new(x - 30.0, y_top);
        let right = Pos2::new(x + 30.0, y_top);
        let left_bot = Pos2::new(x - 30.0, y_bottom);
        let right_bot = Pos2::new(x + 30.0, y_bottom);

        let alpha_left = (shimmer_alpha as f32 * (1.0 - (t - 0.5).abs() * 2.0).max(0.0)) as u8;
        let alpha_right = (shimmer_alpha as f32 * (1.0 - (t - 0.5).abs() * 2.0).max(0.0)) as u8;

        mesh.colored_vertex(left, Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, alpha_left));
        mesh.colored_vertex(right, Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, alpha_right));
        mesh.colored_vertex(left_bot, Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, alpha_left));
        mesh.colored_vertex(right_bot, Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, alpha_right));
    }

    // Add triangles
    let _n = (points + 1) * 4;
    for i in 0..points {
        let base = i * 4;
        mesh.add_triangle(base, base + 1, base + 4);
        mesh.add_triangle(base + 1, base + 5, base + 4);
        mesh.add_triangle(base + 4, base + 5, base + 8);
        mesh.add_triangle(base + 5, base + 9, base + 8);
    }

    painter.add(Shape::mesh(mesh));
}

/// Draw subtle inner glow for depth perception
fn draw_inner_glow(painter: &Painter, rect: Rect, rounding: Rounding, level: GlassLevel) {
    let glow_alpha = (level.highlight_alpha() as f32 * 0.3) as u8;
    let glow_color = Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, glow_alpha);

    // Top-left inner corner highlight
    let r = rounding.nw;
    let corner_rect = Rect::from_min_size(
        rect.min + Vec2::new(2.0, 2.0),
        Vec2::new(r * 2.0, r * 2.0),
    );

    // Small gradient mesh for corner highlight
    let mut mesh = Mesh::default();
    let center = corner_rect.center();
    mesh.colored_vertex(center, glow_color);
    mesh.colored_vertex(corner_rect.left_top(), Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, 0));
    mesh.colored_vertex(Pos2::new(corner_rect.right(), corner_rect.top()), Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, 0));
    mesh.colored_vertex(Pos2::new(corner_rect.left(), corner_rect.bottom()), Color32::from_rgba_premultiplied(0xFF, 0xFF, 0xFF, 0));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// Glass button style
pub fn glass_button(painter: &Painter, rect: Rect, rounding: Rounding, time: f64, state: ButtonState) {
    let (level, hover) = match state {
        ButtonState::Normal => (GlassLevel::Standard, 0.0),
        ButtonState::Hovered => (GlassLevel::Standard, 1.0),
        ButtonState::Pressed => (GlassLevel::Strong, 0.5),
        ButtonState::Selected => (GlassLevel::Intense, 0.3),
    };

    let config = GlassConfig {
        level,
        corner_radius: rounding.nw,
        animate: true,
        shimmer: matches!(state, ButtonState::Hovered | ButtonState::Selected),
    };

    glass_panel(painter, rect, config, time, hover);

    // Selected indicator - thin accent line at bottom
    if matches!(state, ButtonState::Selected) {
        let accent = Color32::from_rgb(0x6E, 0xA8, 0xFF);
        painter.line_segment(
            [
                Pos2::new(rect.left() + 8.0, rect.bottom() - 2.0),
                Pos2::new(rect.right() - 8.0, rect.bottom() - 2.0),
            ],
            Stroke::new(2.0_f32, accent),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ButtonState {
    Normal,
    Hovered,
    Pressed,
    Selected,
}

/// Glass card with content area
pub fn glass_card(painter: &Painter, rect: Rect, time: f64, hover: f32) {
    glass_panel(painter, rect, GlassConfig::card(), time, hover);
}

/// Glass sidebar panel
pub fn glass_sidebar(painter: &Painter, rect: Rect, time: f64) {
    let config = GlassConfig {
        level: GlassLevel::Subtle,
        corner_radius: 0.0,
        animate: false,
        shimmer: false,
    };
    glass_panel(painter, rect, config, time, 0.0);
}

/// Glass modal/overlay
pub fn glass_modal(painter: &Painter, rect: Rect, time: f64) {
    let config = GlassConfig::modal();
    glass_panel(painter, rect, config, time, 0.0);

    // Stronger backdrop dim
    let dim = Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x90);
    painter.rect_filled(rect, Rounding::same(config.corner_radius), dim);
}

/// Animated liquid background for the whole window
pub fn liquid_background(painter: &Painter, rect: Rect, time: f64) {
    // Subtle animated gradient orbs in the background
    let orbs = [
        (0.2_f32, 0.15_f32, 0.8_f32, Color32::from_rgba_premultiplied(0x6E, 0xA8, 0xFF, 0x10)),
        (0.8_f32, 0.85_f32, 0.6_f32, Color32::from_rgba_premultiplied(0xFF, 0x8A, 0x96, 0x08)),
        (0.5_f32, 0.5_f32, 1.0_f32, Color32::from_rgba_premultiplied(0x7C, 0xD6, 0xA6, 0x0A)),
    ];

    let t = time as f32;
    for (x_frac, y_frac, speed, color) in orbs {
        let t_scaled = t * speed;
        let x = rect.left() + rect.width() * (x_frac + 0.1 * (t_scaled * 0.7).sin());
        let y = rect.top() + rect.height() * (y_frac + 0.1 * (t_scaled * 1.1).cos());
        let radius = (rect.width().min(rect.height()) * 0.35) * (0.8 + 0.2 * (t_scaled * 1.3).sin());

        let mut mesh = Mesh::default();
        let center = Pos2::new(x, y);
        mesh.colored_vertex(center, color);

        let segments = 16;
        for i in 0..=segments {
            let angle = 2.0 * PI * i as f32 / segments as f32;
            let pt = Pos2::new(x + radius * angle.cos(), y + radius * angle.sin());
            mesh.colored_vertex(pt, Color32::TRANSPARENT);
        }

        for i in 0..segments {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % (segments + 1));
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// Depth layer for stacking glass panels
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum DepthLayer {
    Background = 0,
    Sidebar = 1,
    Content = 2,
    Card = 3,
    Modal = 4,
    Overlay = 5,
    Toast = 6,
}

/// Get shadow for depth layer
pub fn depth_shadow(layer: DepthLayer) -> (f32, f32, f32, Color32) {
    match layer {
        DepthLayer::Background => (0.0, 0.0, 0.0, Color32::TRANSPARENT),
        DepthLayer::Sidebar => (0.0, 2.0, 8.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x40)),
        DepthLayer::Content => (0.0, 4.0, 16.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x50)),
        DepthLayer::Card => (0.0, 8.0, 24.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x60)),
        DepthLayer::Modal => (0.0, 16.0, 48.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x70)),
        DepthLayer::Overlay => (0.0, 24.0, 64.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x80)),
        DepthLayer::Toast => (0.0, 8.0, 32.0, Color32::from_rgba_premultiplied(0x00, 0x00, 0x00, 0x60)),
    }
}