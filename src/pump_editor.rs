//! Редактор раскладки экрана помпы (порт редактора сцены из MainWindow.Cooler.cs).
//! Предпросмотр рисуется тем же lcdscene::render, что и на помпе, поэтому что видно — то и будет.
//! Мышь: клик — выделить, тянуть — переместить, колесо над объектом — размер.
//! Клавиши: стрелки — сдвиг на 1 px (Shift — на 10), Delete — удалить,
//! Ctrl+Z — отменить, Ctrl+Y (Ctrl+Shift+Z) — вернуть, Ctrl+A — выделить всё.
//! Тянуть по пустому месту — выделение рамкой; выделенную группу можно двигать и удалять целиком.
//! Раскладка сохраняется в settings.json как CoolerLayout (формат C#).

use crate::cooler;
use crate::icons::Icon;
use crate::lcdscene::{self, Background, Fonts, LcdItem, LcdKind, KIND_ORDER};
use crate::settings::Settings;
use crate::ui_kit as kit;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions, Vec2};
use image::RgbImage;
use std::path::Path;

const FONTS: &[&str] = &[
    lcdscene::SEGOE,
    lcdscene::MONO,
    lcdscene::KAWAII,
    "Arial",
    "Verdana",
    "Georgia",
    "Impact",
];

pub struct PumpEditor {
    pub items: Vec<LcdItem>,
    sel: Option<usize>,
    drag_off: Option<(f64, f64)>,
    fonts: Fonts,
    tex: Option<TextureHandle>,
    sig: String,
    add_kind: usize,
    /// Фон (своя картинка или картинка темы): путь, размер, кадры с задержками, общая длина гифки.
    bg: Option<Backdrop>,
    started: std::time::Instant,
    base: (u32, u32),
    zoom: f32,
    /// Раскладки до изменений (отмена) и отменённые (вернуть).
    undo: Vec<Vec<LcdItem>>,
    redo: Vec<Vec<LcdItem>>,
    /// Когда раскладка менялась последний раз: серия правок подряд (перетаскивание, колесо) — один шаг отмены.
    last_change: Option<std::time::Instant>,
    /// Выделенные рамкой (если их больше одного).
    group: Vec<usize>,
    /// Рамка выделения: откуда и докуда тянули (в точках сцены).
    rubber: Option<((f64, f64), (f64, f64))>,
    /// Перетаскивание группы: точка старта и исходные места.
    group_drag: Option<((f64, f64), Vec<Point>)>,
}

/// Точка сцены (x, y).
type Point = (f64, f64);
/// Фон: путь, размер, кадры с задержками (мс), общая длина гифки (мс).
type Backdrop = (String, (u32, u32), Vec<(RgbImage, u64)>, u64);

fn theme_of(s: &Settings) -> lcdscene::LcdTheme {
    s.cooler_theme
        .as_deref()
        .and_then(lcdscene::find_theme)
        .unwrap_or_else(lcdscene::default_theme)
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// Перенести на `other` то, что поменяли у главного объекта (`old` → `new`), как ApplyProp в C#:
/// размер — во столько же раз (пропорции группы сохраняются), флажки — только тем, у кого они есть.
fn apply_props(old: &LcdItem, new: &LcdItem, other: &mut LcdItem) {
    if (new.scale - old.scale).abs() > f64::EPSILON {
        let factor = if old.scale > 0.0 {
            new.scale / old.scale
        } else {
            1.0
        };
        other.scale = ((other.scale * factor * 100.0).round_ties_even() / 100.0).clamp(0.3, 4.0);
    }
    if new.color != old.color {
        other.color = new.color.clone();
    }
    if new.font != old.font {
        other.font = new.font.clone();
    }
    if new.bold != old.bold {
        other.bold = new.bold;
    }
    if new.label != old.label && other.has_label() {
        other.label = new.label;
    }
    if new.seconds != old.seconds && other.kind == LcdKind::Time {
        other.seconds = new.seconds;
    }
}

impl PumpEditor {
    pub fn new(s: &Settings) -> Self {
        let base = crate::service::scene_size(s.cooler_size, s.cooler_rotation);
        let items = lcdscene::saved_layout(s.cooler_layout.as_ref())
            .unwrap_or_else(|| lcdscene::layout_for(&theme_of(s), base.0, base.1));
        Self {
            items,
            sel: None,
            drag_off: None,
            fonts: Fonts::default(),
            tex: None,
            sig: String::new(),
            add_kind: LcdKind::Text.index(),
            bg: None,
            started: std::time::Instant::now(),
            base,
            zoom: 1.5,
            undo: Vec::new(),
            redo: Vec::new(),
            last_change: None,
            group: Vec::new(),
            rubber: None,
            group_drag: None,
        }
    }

    /// «Как в теме»: раскладка темы вместо своей (фон не трогаем).
    pub fn reset_to_theme(&mut self, s: &mut Settings) {
        self.items = lcdscene::layout_for(&theme_of(s), self.base.0, self.base.1);
        self.sel = None;
        self.group.clear();
        s.cooler_layout = None;
    }

    /// ApplyTheme из C#: тема меняет раскладку и фон целиком (цвета, картинку, яркость).
    pub fn apply_theme(&mut self, s: &mut Settings, theme: &lcdscene::LcdTheme) {
        lcdscene::apply_theme_background(theme, s);
        self.reset_to_theme(s);
    }

    /// Фон на момент t: кадр гифки по времени или картинка. None — градиент.
    fn background(&mut self, s: &Settings) -> Option<(usize, &RgbImage)> {
        let path = s
            .cooler_background
            .clone()
            .filter(|p| !p.trim().is_empty())?;
        let fresh = matches!(&self.bg, Some((p, sz, _, _)) if *p == path && *sz == self.base);
        if !fresh {
            let frames: Vec<(RgbImage, u64)> =
                cooler::load_image(Path::new(&path), self.base.0, self.base.1, 0, true, 100)
                    .ok()?
                    .into_iter()
                    .map(|f| (f.image, u64::from(f.delay_ms.max(20))))
                    .collect();
            if frames.is_empty() {
                return None;
            }
            let total = frames.iter().map(|f| f.1).sum();
            self.bg = Some((path, self.base, frames, total));
        }
        let (_, _, frames, total) = self.bg.as_ref()?;
        let mut idx = 0;
        if frames.len() > 1 && *total > 0 {
            let mut t = self.started.elapsed().as_millis() as u64 % total;
            for (n, f) in frames.iter().enumerate() {
                if t < f.1 {
                    idx = n;
                    break;
                }
                t -= f.1;
            }
        }
        frames.get(idx).map(|f| (idx, &f.0))
    }

    /// Ушли со страницы помпы: отдать картинку предпросмотра, кадры фона и шрифты (раскладка и история остаются).
    pub fn release(&mut self) {
        self.tex = None;
        self.bg = None;
        self.fonts = Fonts::default();
        self.sig.clear();
    }

    /// Фон анимирован (гифка) — предпросмотру нужна частая перерисовка.
    pub fn animated(&self) -> bool {
        matches!(&self.bg, Some((_, _, f, _)) if f.len() > 1)
    }

    /// Нарисовать редактор. Возвращает true, если раскладка изменилась (её надо сохранить).
    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut Settings) -> bool {
        let before = format!("{:?}", self.items);
        let before_items = self.items.clone();
        let mut from_history = false;

        // Сцена — размер панели с поворотом (SceneSize в C#). Сменилась ориентация — объекты темы
        // расставляются заново под неё, вертикальная тема для портрета (OnCoolerOptionChanged);
        // фон остаётся. Просто другой размер — координаты не трогаем, как в C#.
        let base = crate::service::scene_size(s.cooler_size, s.cooler_rotation);
        if base != self.base {
            let portrait = |b: (u32, u32)| b.1 > b.0;
            if portrait(base) != portrait(self.base) {
                self.items = lcdscene::layout_for(&theme_of(s), base.0, base.1);
                self.sel = None;
                self.group.clear();
            }
            self.base = base;
        }
        let (w, h) = self.base;

        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("pump_add_kind")
                .selected_text(KIND_ORDER[self.add_kind].title())
                .show_ui(ui, |ui| {
                    for (i, k) in KIND_ORDER.iter().enumerate() {
                        ui.selectable_value(&mut self.add_kind, i, k.title());
                    }
                });
            if kit::icon_button(ui, Icon::Plus, "Добавить", true).clicked() {
                let mut it = LcdItem::create(KIND_ORDER[self.add_kind]);
                it.x = 16.0;
                it.y = (h as f64 / 2.0 - 12.0).max(0.0);
                self.items.push(it);
                self.sel = Some(self.items.len() - 1);
            }
            let some = self.sel.is_some();
            if kit::icon_button(ui, Icon::Copy, "", some).on_hover_text("Копия").clicked() {
                if let Some(i) = self.sel {
                    let mut it = self.items[i].clone();
                    it.x += 10.0;
                    it.y += 10.0;
                    self.items.push(it);
                    self.sel = Some(self.items.len() - 1);
                }
            }
            if kit::icon_button(ui, Icon::Trash, "", some).on_hover_text("Удалить (Delete)").clicked() {
                self.delete_selected();
            }
            if kit::icon_button(ui, Icon::Undo, "", !self.undo.is_empty()).on_hover_text("Отменить (Ctrl+Z)").clicked() {
                from_history |= self.step_back();
            }
            if kit::icon_button(ui, Icon::Redo, "", !self.redo.is_empty()).on_hover_text("Вернуть (Ctrl+Y)").clicked() {
                from_history |= self.step_forward();
            }
            if kit::icon_button(ui, Icon::Reload, "Как в теме", true)
                .on_hover_text("Сбросить свою раскладку на раскладку выбранной темы")
                .clicked()
            {
                self.reset_to_theme(s);
            }
            if !self.group.is_empty() {
                ui.label(format!("Выделено: {}", self.group.len()));
            }
        });

        // ── Предпросмотр ──
        let theme = theme_of(s);
        let snap = crate::telemetry::live().unwrap_or_else(lcdscene::sample_snapshot);
        let now = lcdscene::now();
        let top = s
            .cooler_bg_top
            .as_deref()
            .and_then(lcdscene::parse_color)
            .or_else(|| lcdscene::parse_color(theme.top))
            .unwrap_or((0x10, 0x12, 0x1A));
        let bottom = s
            .cooler_bg_bottom
            .as_deref()
            .and_then(lcdscene::parse_color)
            .or_else(|| lcdscene::parse_color(theme.bottom))
            .unwrap_or((5, 6, 10));
        let k = s.cooler_brightness.clamp(0, 100) as f64 / 100.0;
        let frame_no = self.background(s).map(|b| b.0);
        let values = lcdscene::signature(&self.items, &snap, &now);
        let sig = format!(
            "{before}|{values}|{:?}|{frame_no:?}|{top:?}{bottom:?}{k}|{}|{w}x{h}",
            s.cooler_background,
            now.format("%H%M%S")
        );
        if sig != self.sig || self.tex.is_none() {
            let bg = self.background(s).map(|b| b.1.clone());
            let background = match &bg {
                Some(img) => Background::Image(img),
                None => Background::Gradient(top, bottom),
            };
            let img = lcdscene::render(
                w,
                h,
                &self.items,
                &snap,
                &now,
                background,
                k,
                &mut self.fonts,
            );
            let color = egui::ColorImage::from_rgb([w as usize, h as usize], img.as_raw());
            match &mut self.tex {
                Some(t) => t.set(color, TextureOptions::LINEAR),
                None => {
                    self.tex = Some(ui.ctx().load_texture(
                        "pump_scene",
                        color,
                        TextureOptions::LINEAR,
                    ))
                }
            }
            self.sig = sig;
        }
        // Часы на предпросмотре идут, фон-гифка проигрывается.
        let repaint = if self.animated() { 40 } else { 500 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(repaint));

        // Сцена небольшая, по центру: целиком видна вместе с настройками под ней.
        let free = ui.available_width();
        self.zoom = (free / w as f32).min(300.0 / h as f32).clamp(0.4, 2.0);
        let z = self.zoom;
        ui.add_space(6.0);
        let (resp, painter) = ui
            .horizontal(|ui| {
                ui.add_space(((free - w as f32 * z) / 2.0).max(0.0));
                ui.allocate_painter(
                    Vec2::new(w as f32 * z, h as f32 * z),
                    Sense::click_and_drag(),
                )
            })
            .inner;
        let origin = resp.rect.min;
        if let Some(t) = &self.tex {
            painter.image(
                t.id(),
                resp.rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        painter.rect_stroke(resp.rect, 0.0, Stroke::new(1.0_f32, Color32::from_gray(90)));
        let to_scene = |p: Pos2| (((p.x - origin.x) / z) as f64, ((p.y - origin.y) / z) as f64);

        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_scene(p);
                let hit = lcdscene::hit(&self.items, x, y, &snap, &now, &mut self.fonts);
                match hit {
                    // Тянем один из выделенных рамкой — едет вся группа.
                    Some(i) if self.group.len() > 1 && self.group.contains(&i) => {
                        let start = self
                            .group
                            .iter()
                            .map(|&g| (self.items[g].x, self.items[g].y))
                            .collect();
                        self.group_drag = Some(((x, y), start));
                        self.sel = Some(i);
                        self.drag_off = None;
                    }
                    Some(i) => {
                        self.group.clear();
                        self.sel = Some(i);
                        self.drag_off = Some((x - self.items[i].x, y - self.items[i].y));
                    }
                    // По пустому месту — рамка.
                    None => {
                        self.group.clear();
                        self.sel = None;
                        self.drag_off = None;
                        self.rubber = Some(((x, y), (x, y)));
                    }
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_scene(p);
                if let Some(((sx, sy), start)) = &self.group_drag {
                    let (dx, dy) = ((x - sx).round(), (y - sy).round());
                    for (n, &g) in self.group.iter().enumerate() {
                        if let (Some(it), Some(&(ox, oy))) = (self.items.get_mut(g), start.get(n)) {
                            it.x = (ox + dx).clamp(-(w as f64), 2.0 * w as f64);
                            it.y = (oy + dy).clamp(-(h as f64), 2.0 * h as f64);
                        }
                    }
                } else if let (Some(i), Some((dx, dy))) = (self.sel, self.drag_off) {
                    let (_, _, bw, bh) =
                        lcdscene::bounds(&self.items[i], &snap, &now, &mut self.fonts);
                    let it = &mut self.items[i];
                    it.x = (x - dx).round().clamp(-bw + 8.0, w as f64 - 8.0);
                    it.y = (y - dy).round().clamp(-bh + 8.0, h as f64 - 8.0);
                } else if let Some((a, _)) = self.rubber {
                    self.rubber = Some((a, (x, y)));
                }
            }
        }
        if resp.drag_stopped() {
            self.drag_off = None;
            self.group_drag = None;
            if let Some(((x0, y0), (x1, y1))) = self.rubber.take() {
                let (l, r) = (x0.min(x1), x0.max(x1));
                let (t, b) = (y0.min(y1), y0.max(y1));
                let mut picked = Vec::new();
                for i in 0..self.items.len() {
                    let (bx, by, bw, bh) =
                        lcdscene::bounds(&self.items[i], &snap, &now, &mut self.fonts);
                    if bx < r && bx + bw > l && by < b && by + bh > t {
                        picked.push(i);
                    }
                }
                self.sel = picked.last().copied();
                self.group = if picked.len() > 1 { picked } else { Vec::new() };
            }
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_scene(p);
                self.sel = lcdscene::hit(&self.items, x, y, &snap, &now, &mut self.fonts);
                self.group.clear();
            }
        }
        // Колесо над сценой — размер выделенного.
        if resp.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0.0 {
                if let Some(i) = self.sel {
                    let it = &mut self.items[i];
                    it.scale =
                        (it.scale * if scroll > 0.0 { 1.08 } else { 1.0 / 1.08 }).clamp(0.3, 5.0);
                }
            }
        }
        // Клавиши, пока не печатаем в текстовом поле.
        if ui.ctx().memory(|m| m.focused().is_none()) {
            let (undo, redo, all) = ui.input(|inp| {
                let c = inp.modifiers.command;
                (
                    c && !inp.modifiers.shift && inp.key_pressed(egui::Key::Z),
                    c && (inp.key_pressed(egui::Key::Y)
                        || (inp.modifiers.shift && inp.key_pressed(egui::Key::Z))),
                    c && inp.key_pressed(egui::Key::A),
                )
            });
            if undo {
                from_history |= self.step_back();
            }
            if redo {
                from_history |= self.step_forward();
            }
            if all && !self.items.is_empty() {
                self.group = (0..self.items.len()).collect();
                self.sel = self.items.len().checked_sub(1);
                if self.group.len() < 2 {
                    self.group.clear();
                }
            }
        }
        if ui.ctx().memory(|m| m.focused().is_none()) {
            if let Some(i) = self.sel.filter(|i| *i < self.items.len()) {
                let (dx, dy, del) = ui.input(|inp| {
                    let step = if inp.modifiers.shift { 10.0 } else { 1.0 };
                    let mut d = (0.0, 0.0, false);
                    if inp.key_pressed(egui::Key::ArrowLeft) {
                        d.0 -= step;
                    }
                    if inp.key_pressed(egui::Key::ArrowRight) {
                        d.0 += step;
                    }
                    if inp.key_pressed(egui::Key::ArrowUp) {
                        d.1 -= step;
                    }
                    if inp.key_pressed(egui::Key::ArrowDown) {
                        d.1 += step;
                    }
                    d.2 = inp.key_pressed(egui::Key::Delete);
                    d
                });
                if self.group.len() > 1 {
                    for &g in &self.group {
                        if let Some(it) = self.items.get_mut(g) {
                            it.x += dx;
                            it.y += dy;
                        }
                    }
                } else {
                    self.items[i].x += dx;
                    self.items[i].y += dy;
                }
                if del {
                    self.delete_selected();
                }
            }
        }
        self.group.retain(|g| *g < self.items.len());
        for &g in &self.group {
            if Some(g) == self.sel {
                continue;
            }
            let (bx, by, bw, bh) = lcdscene::bounds(&self.items[g], &snap, &now, &mut self.fonts);
            let r = Rect::from_min_size(
                Pos2::new(origin.x + bx as f32 * z, origin.y + by as f32 * z),
                Vec2::new(bw as f32 * z, bh as f32 * z),
            )
            .expand(2.0);
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.0_f32, Color32::from_rgb(0xFF, 0x9E, 0xC4)),
            );
        }
        if let Some(((x0, y0), (x1, y1))) = self.rubber {
            let r = Rect::from_two_pos(
                Pos2::new(origin.x + x0 as f32 * z, origin.y + y0 as f32 * z),
                Pos2::new(origin.x + x1 as f32 * z, origin.y + y1 as f32 * z),
            );
            painter.rect_filled(
                r,
                0.0,
                Color32::from_rgba_unmultiplied(0xFF, 0x9E, 0xC4, 40),
            );
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(1.0_f32, Color32::from_rgb(0xFF, 0x9E, 0xC4)),
            );
        }
        if let Some(i) = self.sel.filter(|i| *i < self.items.len()) {
            let (bx, by, bw, bh) = lcdscene::bounds(&self.items[i], &snap, &now, &mut self.fonts);
            let r = Rect::from_min_size(
                Pos2::new(origin.x + bx as f32 * z, origin.y + by as f32 * z),
                Vec2::new(bw as f32 * z, bh as f32 * z),
            )
            .expand(2.0);
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.5_f32, Color32::from_rgb(0xFF, 0x9E, 0xC4)),
            );
        }
        ui.add_space(6.0);
        kit::cap(ui, "Тяните надпись мышью, колесо меняет размер, Delete удаляет. Цифры живые, как на помпе.");
        ui.add_space(6.0);

        // ── Свойства выделенного ──
        match self.sel.filter(|i| *i < self.items.len()) {
            None => {
                kit::cap(ui, "Щёлкните по надписи на экране, чтобы поменять цвет, шрифт и размер.");
            }
            Some(i) => self.props(ui, i, w, h),
        }

        let changed = format!("{:?}", self.items) != before;
        if changed && !from_history {
            // Правки подряд (каждый кадр перетаскивания, щелчки колеса) сливаем в один шаг.
            let series = self
                .last_change
                .map(|t| t.elapsed() < std::time::Duration::from_millis(500))
                .unwrap_or(false);
            if !series {
                self.undo.push(before_items);
                if self.undo.len() > 100 {
                    self.undo.remove(0);
                }
            }
            self.redo.clear();
            self.last_change = Some(std::time::Instant::now());
        }
        if changed {
            s.cooler_layout = Some(lcdscene::items_to_json(&self.items));
        }
        changed
    }

    fn delete_selected(&mut self) {
        let mut all: Vec<usize> = std::mem::take(&mut self.group);
        if let Some(i) = self.sel.take() {
            all.push(i);
        }
        all.sort_unstable();
        all.dedup();
        for i in all.into_iter().rev() {
            if i < self.items.len() {
                self.items.remove(i);
            }
        }
    }

    /// Отменить последний шаг. true — раскладка взята из истории.
    fn step_back(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.items, prev));
        self.after_history();
        true
    }

    /// Вернуть отменённый шаг.
    fn step_forward(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.items, next));
        self.after_history();
        true
    }

    fn after_history(&mut self) {
        self.last_change = None;
        self.drag_off = None;
        self.group_drag = None;
        self.rubber = None;
        self.group.retain(|g| *g < self.items.len());
        if self.group.len() < 2 {
            self.group.clear();
        }
        if self.sel.map(|i| i >= self.items.len()).unwrap_or(false) {
            self.sel = None;
        }
    }

    fn props(&mut self, ui: &mut egui::Ui, i: usize, w: u32, h: u32) {
        let others: Vec<usize> = if self.group.contains(&i) {
            self.group
                .iter()
                .copied()
                .filter(|&g| g != i && g < self.items.len())
                .collect()
        } else {
            Vec::new()
        };
        let old = self.items[i].clone();
        let it = &mut self.items[i];
        if others.is_empty() {
            ui.strong(it.kind.title());
        } else {
            ui.strong(format!(
                "{} и ещё {} · изменения — для всех выделенных",
                it.kind.title(),
                others.len()
            ));
        }
        egui::Grid::new("pump_props")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Положение");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut it.x)
                            .range(-200.0..=w as f64)
                            .prefix("X "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut it.y)
                            .range(-200.0..=h as f64)
                            .prefix("Y "),
                    );
                });
                ui.end_row();

                ui.label("Размер");
                ui.add(egui::Slider::new(&mut it.scale, 0.3..=5.0).fixed_decimals(2));
                ui.end_row();

                ui.label("Цвет");
                ui.horizontal(|ui| {
                    let mut auto = it.color.trim().is_empty();
                    let temp = matches!(it.kind, LcdKind::CpuTemp | LcdKind::GpuTemp);
                    if kit::toggle(ui, &mut auto,
                            if temp {
                                "Авто (по нагреву)"
                            } else {
                                "Авто"
                            },
                        )
                        .changed()
                    {
                        it.color = if auto {
                            String::new()
                        } else {
                            let c = LcdItem::create(it.kind).color;
                            if c.is_empty() {
                                "#FFFFFF".to_string()
                            } else {
                                c
                            }
                        };
                    }
                    if !auto {
                        let c = lcdscene::parse_color(&it.color).unwrap_or((255, 255, 255));
                        let mut rgb = [c.0, c.1, c.2];
                        if crate::color_wheel::wheel_button(ui, ui.next_auto_id(), &mut rgb) {
                            it.color = hex((rgb[0], rgb[1], rgb[2]));
                        }
                        let mut text = it.color.clone();
                        if ui
                            .add(egui::TextEdit::singleline(&mut text).desired_width(70.0))
                            .changed()
                            && lcdscene::parse_color(&text).is_some()
                        {
                            it.color = text.trim().to_uppercase();
                        }
                    }
                });
                ui.end_row();

                ui.label("Шрифт");
                egui::ComboBox::from_id_salt("pump_font")
                    .selected_text(it.font.clone())
                    .show_ui(ui, |ui| {
                        for f in FONTS {
                            ui.selectable_value(&mut it.font, f.to_string(), *f);
                        }
                    });
                ui.end_row();

                ui.label("");
                ui.horizontal(|ui| {
                    kit::toggle(ui, &mut it.bold, "Жирный");
                    if it.has_label() {
                        let caption = format!("Подпись «{}»", it.label_text());
                        kit::toggle(ui, &mut it.label, caption);
                    }
                    if it.kind == LcdKind::Time {
                        kit::toggle(ui, &mut it.seconds, "Секунды");
                    }
                });
                ui.end_row();

                if it.kind == LcdKind::Text {
                    ui.label("Текст");
                    ui.text_edit_singleline(&mut it.text);
                    ui.end_row();
                }
            });
        // ApplyProp из C#: свойство — всем выделенным; текст и положение у каждого свои.
        let new = self.items[i].clone();
        for g in others {
            apply_props(&old, &new, &mut self.items[g]);
        }
        ui.horizontal(|ui| {
            if ui.button("На передний план").clicked() && i + 1 < self.items.len() {
                let it = self.items.remove(i);
                self.items.push(it);
                self.sel = Some(self.items.len() - 1);
            }
            if ui.button("На задний план").clicked() && i > 0 {
                let it = self.items.remove(i);
                self.items.insert(0, it);
                self.sel = Some(0);
            }
            if ui.button("По центру").clicked() {
                let snap = crate::telemetry::live().unwrap_or_else(lcdscene::sample_snapshot);
                let now = lcdscene::now();
                let (_, _, bw, _) = lcdscene::bounds(
                    &self.items[self.sel.unwrap_or(i)],
                    &snap,
                    &now,
                    &mut self.fonts,
                );
                let j = self.sel.unwrap_or(i);
                self.items[j].x = ((w as f64 - bw) / 2.0).round();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_gets_changed_props_only() {
        let old = LcdItem::create(LcdKind::Time);
        let mut new = old.clone();
        new.scale = old.scale * 2.0;
        new.color = "#FF0000".into();
        new.seconds = !old.seconds;
        new.text = "свой".into();
        new.x = old.x + 50.0;
        let mut other = LcdItem::create(LcdKind::CpuTemp);
        other.scale = 1.0;
        let (x, text, seconds) = (other.x, other.text.clone(), other.seconds);
        apply_props(&old, &new, &mut other);
        assert_eq!(other.scale, 2.0);
        assert_eq!(other.color, "#FF0000");
        // У температуры нет «Секунд», текст и положение у каждого свои.
        assert_eq!(other.seconds, seconds);
        assert_eq!(other.text, text);
        assert_eq!(other.x, x);
    }
}
