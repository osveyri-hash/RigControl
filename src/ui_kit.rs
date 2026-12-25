//! Общие элементы окна, как в Styles.xaml / Palette.xaml C#-версии: шрифты (Segoe UI, Segoe UI Semibold,
//! значки Segoe MDL2 Assets), палитра, заголовки, подписи, карточки, точка состояния и значок батареи.
//!
//! Шрифты берутся из C:\Windows\Fonts. Нет файла — остаются шрифты egui, а значки MDL2 заменяются эмодзи
//! ([`icon`]), так что окно не ломается и на чужой системе.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, epaint::Mesh, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    RichText, Rounding, Shape, Stroke, Vec2,
};

// Чёрно-белая палитра с одним цветом — розовым.
pub const WINDOW: Color32 = Color32::from_rgb(6, 6, 7);
pub const SURFACE: Color32 = Color32::from_rgb(14, 14, 16);
pub const CARD: Color32 = Color32::from_rgb(21, 21, 24);
pub const SURFACE2: Color32 = Color32::from_rgb(43, 42, 46);
pub const HOVER: Color32 = Color32::from_rgb(66, 60, 66);
pub const PRESSED: Color32 = Color32::from_rgb(92, 66, 78);
pub const LINE: Color32 = Color32::from_rgb(98, 95, 102);
pub const LINE_HOVER: Color32 = Color32::from_rgb(214, 150, 176);
pub const TEXT: Color32 = Color32::from_rgb(250, 248, 250);
pub const MUTED: Color32 = Color32::from_rgb(200, 197, 203);
pub const ACCENT: Color32 = Color32::from_rgb(255, 158, 196);
/// «На связи», заряд, уровень звука.
pub const GOOD: Color32 = ACCENT;
/// Ошибки и предупреждения: заметно краснее акцента.
pub const BAD: Color32 = Color32::from_rgb(255, 92, 110);
/// Текст на розовом и белом.
pub const INK: Color32 = Color32::from_rgb(18, 16, 18);

/// Глифы Segoe MDL2 Assets, которые использует C#-версия.
pub mod glyph {
    pub const DEVICES: char = '\u{E80F}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const MOUSE: char = '\u{E962}';
    pub const PUMP: char = '\u{E7F4}';
    pub const LIGHT: char = '\u{E706}';
    pub const FANS: char = '\u{E9CA}';
    pub const SYSTEM: char = '\u{E770}';
    pub const SETTINGS: char = '\u{E713}';
    pub const CHEVRON: char = '\u{E76C}';
    pub const CHARGING: char = '\u{E945}';
    pub const USB: char = '\u{E88E}';
    pub const WIRELESS: char = '\u{E701}';
    pub const ADD: char = '\u{E710}';
}

static ICONS: AtomicBool = AtomicBool::new(false);

/// Значки MDL2 загружены (есть segmdl2.ttf или SegoeIcons.ttf).
pub fn icons_available() -> bool {
    ICONS.load(Ordering::Relaxed)
}

fn font_file(names: &[&str]) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

/// Шрифты как в C#: Segoe UI (KawaiiFont = «Segoe UI Variable Text, Segoe UI»), Segoe UI Semibold
/// для заголовков и Segoe MDL2 Assets для значков. Шрифты egui остаются запасными (эмодзи, редкие символы).
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(data) = font_file(&["segoeui.ttf"]) {
        fonts
            .font_data
            .insert("segoe".into(), FontData::from_owned(data));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe".into());
        }
    }
    let mut semibold = fallback.clone();
    if let Some(data) = font_file(&["seguisb.ttf", "segoeuib.ttf"]) {
        fonts
            .font_data
            .insert("segoe-semibold".into(), FontData::from_owned(data));
        semibold.insert(0, "segoe-semibold".into());
    } else if fonts.font_data.contains_key("segoe") {
        semibold.insert(0, "segoe".into());
    }
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), semibold);

    fonts.font_data.insert("rounded".into(),FontData::from_static(include_bytes!("../fonts/MPLUSRounded1c-Bold.ttf")));
    fonts.families.get_mut(&FontFamily::Name("semibold".into())).unwrap().insert(0,"rounded".into());
    let mut icons = fallback;
    if let Some(data) = font_file(&["segmdl2.ttf", "SegoeIcons.ttf"]) {
        fonts
            .font_data
            .insert("mdl2".into(), FontData::from_owned(data));
        icons.insert(0, "mdl2".into());
        ICONS.store(true, Ordering::Relaxed);
    }
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), icons);
    ctx.set_fonts(fonts);
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Значок MDL2 или, если шрифта нет, похожий эмодзи.
pub fn icon(g: char) -> String {
    if icons_available() {
        return g.to_string();
    }
    match g {
        glyph::DEVICES => "🖥",
        glyph::KEYBOARD => "⌨",
        glyph::MOUSE => "🖱",
        glyph::PUMP => "💧",
        glyph::LIGHT => "💡",
        glyph::FANS => "🌀",
        glyph::SYSTEM => "📊",
        glyph::SETTINGS => "⚙",
        glyph::CHEVRON => "›",
        glyph::CHARGING => "⚡",
        glyph::USB => "🔌",
        glyph::WIRELESS => "📶",
        glyph::ADD => "+",
        _ => "●",
    }
    .to_string()
}

/// Текст значком: MDL2 — своим шрифтом, эмодзи — обычным.
pub fn icon_text(g: char, size: f32, color: Color32) -> RichText {
    let t = RichText::new(icon(g)).color(color);
    if icons_available() {
        t.font(icon_font(size))
    } else {
        t.size(size)
    }
}

/// Заголовок страницы (H1): 26, полужирный.
pub fn h1(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(26.0)).color(TEXT));
}

/// Заголовок раздела (H2): 17, полужирный.
pub fn h2(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(17.0)).color(TEXT));
}

/// Подпись (Cap): 12.5, приглушённая, с переносом.
pub fn cap(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text.into()).size(12.5).color(MUTED)).wrap())
}

/// Подпись разделов меню (NavCaption): 10.5, заглавными, приглушённая.
pub fn nav_caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(11.0)).color(ACCENT));
}

/// Раздел карточки: заголовок и одна строка о том, что здесь настраивается.
pub fn section(ui: &mut egui::Ui, title: &str, hint: &str) {
    h2(ui, title);
    if !hint.is_empty() {
        cap(ui, hint);
    }
    ui.add_space(8.0);
}

/// Главная кнопка карточки — розовая, чтобы было видно, с чего начать.
pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(primary_button(text))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).font(semibold(14.0)).color(INK))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .min_size(Vec2::new(0.0, 36.0))
}

/// Подключить устройство: нумерованные шаги.
pub fn steps(ui: &mut egui::Ui, steps: &[&str]) {
    for (i, text) in steps.iter().enumerate() {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
            let p = ui.painter();
            p.circle_filled(r.center(), 12.0, ACCENT.gamma_multiply(0.20));
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                i + 1,
                semibold(12.5),
                ACCENT,
            );
            ui.add(egui::Label::new(RichText::new(*text).color(TEXT)).wrap());
        });
    }
    ui.add_space(8.0);
}

/// Переключатель с подписью справа (вместо маленькой галочки).
pub fn toggle(ui: &mut egui::Ui, value: &mut bool, text: impl Into<String>) -> egui::Response {
    let text: String = text.into();
    let gap = if text.is_empty() { 0.0 } else { 10.0 };
    let wrap = (ui.available_width() - 38.0 - gap).max(60.0);
    let galley = ui
        .painter()
        .layout(text.clone(), FontId::proportional(14.0), TEXT, wrap);
    let size = Vec2::new(38.0 + gap + galley.size().x, galley.size().y.max(28.0));
    let (r, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let on = *value;
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, on, &text)
    });
    let k = if crate::liquid::motion(ui.ctx()) {
        ui.ctx().animate_bool(response.id, on)
    } else {
        u8::from(on) as f32
    };
    let p = ui.painter();
    let track = Rect::from_min_size(
        Pos2::new(r.left(), r.center().y - 11.0),
        Vec2::new(38.0, 22.0),
    );
    p.rect(
        track,
        11.0,
        lerp_color(SURFACE2, ACCENT, k),
        Stroke::new(1.0_f32, if response.hovered() { ACCENT } else { LINE }),
    );
    p.circle_filled(track.left_center() + Vec2::new(11.0 + 16.0 * k, 0.0), 8.0, TEXT);
    p.galley(
        Pos2::new(track.right() + gap, r.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Стеклянный фон рассчитывается по фактическому размеру карточки.
pub fn card() -> crate::liquid::Card {
    crate::liquid::Card(egui::Frame::none()
        .rounding(Rounding::same(22.0))
        .inner_margin(egui::Margin::symmetric(20.0, 16.0)))
}

/// Точка состояния: розовая со свечением — на связи, пустое серое кольцо — нет.
pub fn status_dot(painter: &egui::Painter, center: egui::Pos2, radius: f32, ok: bool) {
    if !ok {
        painter.circle_stroke(center, radius, Stroke::new(1.5_f32, MUTED));
        return;
    }
    painter.circle_filled(center, radius + 5., GOOD.gamma_multiply(0.10));
    painter.circle_filled(center, radius + 3., GOOD.gamma_multiply(0.18));
    painter.circle_filled(center, radius, GOOD);
}

/// Вертикальная батарея плитки (12×20): рамка и заливка снизу по заряду.
pub fn battery_vertical(painter: &egui::Painter, rect: Rect, percent: u8, low: u8) {
    painter.rect_stroke(rect, Rounding::same(2.5), Stroke::new(1.5_f32, TEXT));
    let inner = rect.shrink(3.0);
    let h = (inner.height() * f32::from(percent.min(100)) / 100.0).max(1.5);
    let fill = Rect::from_min_max(egui::pos2(inner.left(), inner.bottom() - h), inner.max);
    painter.rect_filled(
        fill,
        Rounding::same(1.0),
        if percent <= low { BAD } else { TEXT },
    );
}

/// Горизонтальная батарея боковой панели (24×12 и «носик» 2×5), левый верхний угол — min.
pub fn battery_horizontal(painter: &egui::Painter, min: egui::Pos2, percent: u8, low: u8) {
    let body = Rect::from_min_size(min, Vec2::new(24.0, 12.0));
    painter.rect_stroke(body, Rounding::same(3.0), Stroke::new(1.5_f32, MUTED));
    let nose = Rect::from_min_size(
        egui::pos2(body.right() + 0.5, body.center().y - 2.5),
        Vec2::new(2.0, 5.0),
    );
    painter.rect_filled(nose, Rounding::same(1.0), MUTED);
    let inner = body.shrink(3.0);
    let w = (inner.width() * f32::from(percent.min(100)) / 100.0).max(1.5);
    let fill = Rect::from_min_size(inner.min, Vec2::new(w, inner.height()));
    painter.rect_filled(
        fill,
        Rounding::same(1.5),
        if percent <= low { BAD } else { GOOD },
    );
}

// ── Скруглённые градиенты (плитки тем помпы) ────────────────────────────────

/// Точки контура скруглённого прямоугольника (по часовой, от верхнего левого скругления).
pub fn rounded_points(rect: Rect, radius: f32, per_corner: usize) -> Vec<Pos2> {
    let r = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let corners = [
        (
            Pos2::new(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
        ),
        (
            Pos2::new(rect.right() - r, rect.top() + r),
            1.5 * std::f32::consts::PI,
        ),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (
            Pos2::new(rect.left() + r, rect.bottom() - r),
            0.5 * std::f32::consts::PI,
        ),
    ];
    let mut pts = Vec::with_capacity(4 * (per_corner + 1));
    for (c, start) in corners {
        for i in 0..=per_corner {
            let a = start + std::f32::consts::FRAC_PI_2 * i as f32 / per_corner as f32;
            pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
    pts
}

/// Скруглённый прямоугольник с вертикальным градиентом (цвет сверху → снизу).
pub fn gradient_rounded(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    top: Color32,
    bottom: Color32,
) {
    let pts = rounded_points(rect, radius, 8);
    let at = |y: f32| {
        let t = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        lerp_color(top, bottom, t)
    };
    let mut mesh = Mesh::default();
    let c = rect.center();
    mesh.colored_vertex(c, at(c.y));
    for p in &pts {
        mesh.colored_vertex(*p, at(p.y));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(Shape::mesh(mesh));
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        l(a.r(), b.r()),
        l(a.g(), b.g()),
        l(a.b(), b.b()),
        l(a.a(), b.a()),
    )
}

/// Склонение: 1 канал, 2 канала, 5 каналов.
pub fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    if (11..=14).contains(&(n % 100)) {
        return many;
    }
    match n % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// Строка, обрезанная до max символов с «…».
pub fn ellipsize(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_ru() {
        assert_eq!(plural(1, "канал", "канала", "каналов"), "канал");
        assert_eq!(plural(3, "канал", "канала", "каналов"), "канала");
        assert_eq!(plural(7, "канал", "канала", "каналов"), "каналов");
        assert_eq!(plural(11, "канал", "канала", "каналов"), "каналов");
        assert_eq!(plural(22, "канал", "канала", "каналов"), "канала");
    }

    #[test]
    fn ellipsis() {
        assert_eq!(ellipsize("абв", 5), "абв");
        assert_eq!(ellipsize("абвгдеж", 4), "абв…");
    }
}
