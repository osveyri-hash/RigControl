//! Общие элементы окна: шрифты (Segoe UI, M PLUS Rounded), палитра, заголовки, карточки, кнопки, ползунки.
//!
//! Segoe UI берётся из папки шрифтов Windows. Нет файла — остаются шрифты egui, окно не ломается.
//! Значки — контуры из [`crate::icons`].

use crate::icons::Icon;
use eframe::egui::{
    self, epaint::Mesh, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    RichText, Rounding, Shape, Stroke, Vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// Цвета окна. Тем две: тёмная и белая, у обеих один акцент, розовый.
pub struct Palette {
    pub window: Color32,
    pub surface: Color32,
    pub card: Color32,
    pub surface2: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    /// Кнопки и варианты внутри карточек.
    pub chip: Color32,
    /// Мелкие заголовки над карточками.
    pub caption: Color32,
    pub line: Color32,
    pub line_hover: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Розовый: выбранное, «на связи», заряд, уровень звука.
    pub accent: Color32,
    /// Ошибки и предупреждения: заметно краснее акцента.
    pub bad: Color32,
    /// Текст на розовом.
    pub ink: Color32,
    /// Кружок переключателя.
    pub knob: Color32,
}

const DARK: Palette = Palette {
    window: Color32::from_rgb(6, 6, 7),
    surface: Color32::from_rgb(14, 14, 16),
    card: Color32::from_rgb(21, 21, 24),
    surface2: Color32::from_rgb(37, 34, 41),
    hover: Color32::from_rgb(56, 50, 60),
    pressed: Color32::from_rgb(92, 66, 78),
    chip: Color32::from_rgb(37, 34, 41),
    caption: Color32::from_rgb(150, 144, 154),
    line: Color32::from_rgb(66, 62, 70),
    line_hover: Color32::from_rgb(214, 150, 176),
    text: Color32::from_rgb(250, 248, 250),
    muted: Color32::from_rgb(178, 172, 182),
    accent: Color32::from_rgb(255, 158, 196),
    bad: Color32::from_rgb(255, 92, 110),
    ink: Color32::from_rgb(18, 16, 18),
    knob: Color32::from_rgb(250, 248, 250),
};

/// Розовый здесь темнее: светлый на белом не читается.
const LIGHT: Palette = Palette {
    window: Color32::from_rgb(238, 233, 239),
    surface: Color32::from_rgb(242, 237, 243),
    card: Color32::from_rgb(253, 251, 253),
    surface2: Color32::from_rgb(226, 219, 227),
    hover: Color32::from_rgb(246, 214, 227),
    pressed: Color32::from_rgb(240, 186, 208),
    chip: Color32::from_rgb(235, 229, 236),
    caption: Color32::from_rgb(104, 96, 108),
    line: Color32::from_rgb(203, 194, 205),
    line_hover: Color32::from_rgb(204, 104, 146),
    text: Color32::from_rgb(32, 28, 34),
    muted: Color32::from_rgb(92, 84, 96),
    accent: Color32::from_rgb(206, 54, 114),
    bad: Color32::from_rgb(184, 24, 24),
    ink: Color32::from_rgb(255, 255, 255),
    knob: Color32::from_rgb(255, 255, 255),
};

static WHITE_THEME: AtomicBool = AtomicBool::new(false);

/// Белая тема включена.
pub fn is_light() -> bool {
    WHITE_THEME.load(Ordering::Relaxed)
}
pub fn set_light(on: bool) {
    WHITE_THEME.store(on, Ordering::Relaxed);
}
/// Цвета выбранной темы.
pub fn colors() -> &'static Palette {
    if is_light() {
        &LIGHT
    } else {
        &DARK
    }
}

/// Полупрозрачная линия поверх карточки: на тёмном белая, на белом чёрная.
pub fn veil(alpha: u8) -> Color32 {
    if is_light() {
        Color32::from_black_alpha(alpha)
    } else {
        Color32::from_white_alpha(alpha)
    }
}

/// Файл шрифта на всё время работы программы. Из своей памяти egui делает ещё одну копию файла,
/// а статический читает на месте.
fn font_file(names: &[&str]) -> Option<&'static [u8]> {
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let data = names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())?;
    Some(Box::leak(data.into_boxed_slice()))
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
            .insert("segoe".into(), FontData::from_static(data));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe".into());
        }
    }
    let mut semibold = fallback;
    if let Some(data) = font_file(&["seguisb.ttf", "segoeuib.ttf"]) {
        fonts
            .font_data
            .insert("segoe-semibold".into(), FontData::from_static(data));
        semibold.insert(0, "segoe-semibold".into());
    } else if fonts.font_data.contains_key("segoe") {
        semibold.insert(0, "segoe".into());
    }
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), semibold);

    fonts.font_data.insert("rounded".into(),FontData::from_static(include_bytes!("../fonts/MPLUSRounded1c-Bold.ttf")));
    fonts.families.get_mut(&FontFamily::Name("semibold".into())).unwrap().insert(0,"rounded".into());
    ctx.set_fonts(fonts);
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Заголовок страницы (H1): 26, полужирный.
pub fn h1(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(26.0)).color(colors().text));
}

/// Заголовок раздела (H2): 17, полужирный.
pub fn h2(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(17.0)).color(colors().text));
}

/// Подпись (Cap): 12.5, приглушённая, с переносом.
pub fn cap(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text.into()).size(12.5).color(colors().muted)).wrap())
}

/// Подпись разделов меню (NavCaption): 10.5, заглавными, приглушённая.
pub fn nav_caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(11.0)).color(colors().accent));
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
    egui::Button::new(RichText::new(text).font(semibold(14.0)).color(colors().ink))
        .fill(colors().accent)
        .stroke(Stroke::NONE)
        .rounding(10.0)
        .min_size(Vec2::new(0.0, 34.0))
}

/// Подключить устройство: нумерованные шаги.
pub fn steps(ui: &mut egui::Ui, steps: &[&str]) {
    for (i, text) in steps.iter().enumerate() {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
            let p = ui.painter();
            p.circle_filled(r.center(), 12.0, colors().accent.gamma_multiply(0.20));
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                i + 1,
                semibold(12.5),
                colors().accent,
            );
            ui.add(egui::Label::new(RichText::new(*text).color(colors().text)).wrap());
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
        .layout(text.clone(), FontId::proportional(14.0), colors().text, wrap);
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
        lerp_color(colors().surface2, colors().accent, k),
        Stroke::new(1.0_f32, if response.hovered() { colors().accent } else { colors().line }),
    );
    p.circle_filled(track.left_center() + Vec2::new(11.0 + 16.0 * k, 0.0), 8.0, colors().knob);
    p.galley(
        Pos2::new(track.right() + gap, r.center().y - galley.size().y / 2.0),
        galley,
        colors().text,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Стеклянный фон рассчитывается по фактическому размеру карточки.
pub fn card() -> crate::liquid::Card {
    crate::liquid::Card(egui::Frame::none()
        .rounding(Rounding::same(16.0))
        .inner_margin(egui::Margin::symmetric(18.0, 16.0)))
}

/// Мелкий заголовок над карточкой, вразрядку.
pub fn caption(ui: &mut egui::Ui, text: &str) {
    let mut job = egui::text::LayoutJob::default();
    let format = egui::TextFormat {
        font_id: semibold(10.5),
        color: colors().caption,
        extra_letter_spacing: 1.3,
        ..Default::default()
    };
    job.append(&text.to_uppercase(), 6.0, format);
    ui.label(job);
}

/// Раздел страницы: заголовок и карточка во всю ширину.
pub fn block<T>(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui) -> T) -> T {
    if !title.is_empty() {
        caption(ui, title);
    }
    let out = card()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner;
    ui.add_space(12.0);
    out
}

/// Колонки с долями ширины. После заполнения — [`join`].
pub fn split(ui: &mut egui::Ui, parts: &[f32]) -> Vec<egui::Ui> {
    const GAP: f32 = 18.0;
    let area = ui.available_rect_before_wrap();
    let free = area.width() - GAP * (parts.len() - 1) as f32;
    let sum: f32 = parts.iter().sum();
    let mut x = area.left();
    parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let w = (free * part / sum).floor();
            let r = Rect::from_min_size(Pos2::new(x, area.top()), Vec2::new(w, area.height().max(10.0)));
            x += w + GAP;
            ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("column", i))
                    .max_rect(r)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            )
        })
        .collect()
}
pub fn join(ui: &mut egui::Ui, columns: Vec<egui::Ui>) {
    let all = columns.iter().fold(Rect::NOTHING, |r, c| r.union(c.min_rect()));
    ui.advance_cursor_after_rect(all);
}

/// Ряд кнопок-вариантов одной ширины; не помещаются — в несколько рядов. Возвращает нажатую.
pub fn segments<S: AsRef<str>>(ui: &mut egui::Ui, names: &[S], current: Option<usize>) -> Option<usize> {
    const GAP: f32 = 8.0;
    let free = ui.available_width();
    let font = FontId::proportional(13.5);
    let widest = names
        .iter()
        .map(|n| ui.painter().layout_no_wrap(n.as_ref().into(), font.clone(), colors().text).size().x)
        .fold(0.0, f32::max);
    let n = names.len().max(1);
    let mut columns = (((free + GAP) / (widest + 20.0 + GAP)) as usize).clamp(1, n);
    // Без одинокой кнопки в последнем ряду.
    while columns > 2 && columns < n && n % columns == 1 {
        columns -= 1;
    }
    let w = (free - GAP * (columns - 1) as f32) / columns as f32;
    let (h, rows) = (34.0, n.div_ceil(columns));
    let (area, _) = ui.allocate_exact_size(
        Vec2::new(free, rows as f32 * (h + GAP) - GAP),
        egui::Sense::hover(),
    );
    let mut picked = None;
    for (i, name) in names.iter().enumerate() {
        let at = Vec2::new((i % columns) as f32 * (w + GAP), (i / columns) as f32 * (h + GAP));
        let r = Rect::from_min_size(area.min + at, Vec2::new(w, h));
        let id = ui.id().with(("segment", area.min.x as i32, i, name.as_ref()));
        let hit = ui
            .interact(r, id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = current == Some(i);
        let enabled = ui.is_enabled();
        hit.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, on, name.as_ref())
        });
        let (fill, ink) = match (on, hit.hovered()) {
            (true, _) => (colors().accent, colors().ink),
            (false, true) => (colors().hover, colors().text),
            _ => (colors().chip, colors().text),
        };
        let p = ui.painter();
        p.rect_filled(r, 10.0, fill);
        p.text(r.center(), egui::Align2::CENTER_CENTER, name.as_ref(), font.clone(), ink);
        if hit.clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Строка «название — ползунок — значение».
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    shown: impl FnOnce(N) -> String,
) -> egui::Response {
    ui.horizontal(|ui| {
        let free = ui.available_width();
        let name = (free * 0.32).clamp(70.0, 150.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(name, 30.0), egui::Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, label, FontId::proportional(14.0), colors().text);
        ui.spacing_mut().slider_width = (free - name - 70.0 - 2.0 * ui.spacing().item_spacing.x).max(60.0);
        let out = ui.add(egui::Slider::new(value, range).show_value(false));
        let (r, _) = ui.allocate_exact_size(Vec2::new(64.0, 30.0), egui::Sense::hover());
        ui.painter().text(r.right_center(), egui::Align2::RIGHT_CENTER, shown(*value), FontId::proportional(13.0), colors().muted);
        out
    })
    .inner
}

/// Кнопка с иконкой; пустой текст — только иконка.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, text: &str, enabled: bool) -> egui::Response {
    button(ui, icon, text, enabled, false)
}
/// То же, но главная — розовая.
pub fn main_button(ui: &mut egui::Ui, icon: Icon, text: &str, enabled: bool) -> egui::Response {
    button(ui, icon, text, enabled, true)
}
fn button(ui: &mut egui::Ui, icon: Icon, text: &str, enabled: bool, main: bool) -> egui::Response {
    let font = if main { semibold(13.5) } else { FontId::proportional(13.5) };
    let enabled = enabled && ui.is_enabled();
    // Место берём прямо в строке, без вложенного Ui: иначе кнопка не переносится на новый ряд.
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let ink = fade(if main { colors().ink } else { colors().text });
    let galley = ui.painter().layout_no_wrap(text.into(), font, ink);
    let w = if text.is_empty() { 36.0 } else { 44.0 + galley.size().x };
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (r, hit) = ui.allocate_exact_size(Vec2::new(w, 34.0), sense);
    hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let fill = fade(match (main, enabled && hit.hovered()) {
        (true, false) => colors().accent,
        (true, true) => lerp_color(colors().accent, Color32::WHITE, 0.25),
        (false, true) => colors().hover,
        (false, false) => colors().chip,
    });
    let p = ui.painter();
    p.rect_filled(r, 10.0, fill);
    let x = if text.is_empty() { r.center().x } else { r.left() + 21.0 };
    crate::icons::draw(p, icon, Pos2::new(x, r.center().y), 17.0, ink);
    p.galley(Pos2::new(r.left() + 34.0, r.center().y - galley.size().y / 2.0), galley, ink);
    if enabled {
        hit.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        hit
    }
}

/// Точка состояния: розовая со свечением — на связи, пустое серое кольцо — нет.
pub fn status_dot(painter: &egui::Painter, center: egui::Pos2, radius: f32, ok: bool) {
    if !ok {
        painter.circle_stroke(center, radius, Stroke::new(1.5_f32, colors().muted));
        return;
    }
    painter.circle_filled(center, radius + 5., colors().accent.gamma_multiply(0.10));
    painter.circle_filled(center, radius + 3., colors().accent.gamma_multiply(0.18));
    painter.circle_filled(center, radius, colors().accent);
}

/// Вертикальная батарея плитки (12×20): рамка и заливка снизу по заряду.
pub fn battery_vertical(painter: &egui::Painter, rect: Rect, percent: u8, low: u8) {
    painter.rect_stroke(rect, Rounding::same(2.5), Stroke::new(1.5_f32, colors().text));
    let inner = rect.shrink(3.0);
    let h = (inner.height() * f32::from(percent.min(100)) / 100.0).max(1.5);
    let fill = Rect::from_min_max(egui::pos2(inner.left(), inner.bottom() - h), inner.max);
    painter.rect_filled(
        fill,
        Rounding::same(1.0),
        if percent <= low { colors().bad } else { colors().text },
    );
}

/// Горизонтальная батарея боковой панели (24×12 и «носик» 2×5), левый верхний угол — min.
pub fn battery_horizontal(painter: &egui::Painter, min: egui::Pos2, percent: u8, low: u8) {
    let body = Rect::from_min_size(min, Vec2::new(24.0, 12.0));
    painter.rect_stroke(body, Rounding::same(3.0), Stroke::new(1.5_f32, colors().muted));
    let nose = Rect::from_min_size(
        egui::pos2(body.right() + 0.5, body.center().y - 2.5),
        Vec2::new(2.0, 5.0),
    );
    painter.rect_filled(nose, Rounding::same(1.0), colors().muted);
    let inner = body.shrink(3.0);
    let w = (inner.width() * f32::from(percent.min(100)) / 100.0).max(1.5);
    let fill = Rect::from_min_size(inner.min, Vec2::new(w, inner.height()));
    painter.rect_filled(
        fill,
        Rounding::same(1.5),
        if percent <= low { colors().bad } else { colors().accent },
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
    fn text_is_readable_in_both_themes() {
        let light = |c: Color32| {
            let l = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
        };
        let contrast = |a: Color32, b: Color32| {
            let (a, b) = (light(a), light(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for p in [&DARK, &LIGHT] {
            for (ink, paper) in [
                (p.text, p.card),
                (p.text, p.chip),
                (p.text, p.hover),
                (p.muted, p.card),
                (p.muted, p.chip),
                (p.caption, p.window),
                (p.accent, p.card),
                (p.bad, p.card),
                (p.ink, p.accent),
            ] {
                assert!(contrast(ink, paper) >= 4.5, "{ink:?} на {paper:?}");
            }
        }
    }

    #[test]
    fn ellipsis() {
        assert_eq!(ellipsize("абв", 5), "абв");
        assert_eq!(ellipsize("абвгдеж", 4), "абв…");
    }
}
