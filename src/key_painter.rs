//! Схема AK820 Pro для «Своей раскраски» (MainWindow.KeyPaint.cs): колпачки как на клавиатуре
//! (рисунок с фото — assets/keyart.png = Assets/KeyArt.png, у Esc и F-ряда — цвет колпачка с подписью),
//! раскраска — светящимся ободком вокруг колпачка, как свет из-под кейкапа.
//! ЛКМ — красить (можно вести), Shift+ЛКМ — стереть, ПКМ — пипетка.
//! С «Подсветкой в реальном времени» схема показывает то, что горит сейчас; во время рисования — раскраску.
//! Раскраска хранится в settings.json (KeyPaint/PaintColor) как в C#-версии.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, vec2, Align2, Color32, ColorImage, FontId, Pos2, Rect, Sense, Stroke, TextureHandle,
    TextureOptions,
};

use crate::keypaint::{self, KeyCap, HEIGHT, KEYS, ORIGIN_X, ORIGIN_Y, WIDTH};
use crate::protocol::parse_color;
use crate::settings::Settings;
use crate::ui_kit as kit;

/// Сколько после правки схема показывает раскраску, а не то, что горит (3 с после отпускания, как в C#).
const EDIT_HOLD: Duration = Duration::from_millis(3000);

pub struct KeyPainter {
    pub paint: BTreeMap<String, String>,
    pub brush: [u8; 3],
    last: Option<u8>,
    stroke_saved: bool,
    erasing: bool,
    history: Vec<BTreeMap<String, String>>,
    edit_at: Option<Instant>,
    art: Option<TextureHandle>,
    art_failed: bool,
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn rgb(s: &str) -> [u8; 3] {
    let (r, g, b) = parse_color(Some(s), (0, 0, 0));
    [r, g, b]
}

fn load_art(ctx: &egui::Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(include_bytes!("../assets/keyart.png"))
        .ok()?
        .to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let ci = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("keyart", ci, TextureOptions::LINEAR))
}

impl KeyPainter {
    pub fn new(s: &Settings) -> Self {
        Self {
            paint: s.key_paint.clone().unwrap_or_default(),
            brush: s
                .paint_color
                .as_deref()
                .map(rgb)
                .unwrap_or([0xFF, 0x7E, 0xB6]),
            last: None,
            stroke_saved: false,
            erasing: false,
            history: Vec::new(),
            edit_at: None,
            art: None,
            art_failed: false,
        }
    }

    /// Ушли со страницы клавиатуры: отдать картинку клавиш (загрузится снова при возврате).
    pub fn release(&mut self) {
        self.art = None;
        self.art_failed = false;
    }

    pub fn count(&self) -> usize {
        self.paint.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    fn snapshot(&mut self) {
        self.history.push(self.paint.clone());
        if self.history.len() > 50 {
            self.history.remove(0);
        }
    }

    fn store(&mut self, s: &mut Settings) {
        s.key_paint = if self.paint.is_empty() {
            None
        } else {
            Some(self.paint.clone())
        };
        self.edit_at = Some(Instant::now());
    }

    pub fn set_brush(&mut self, c: [u8; 3], s: &mut Settings) {
        self.brush = c;
        s.paint_color = Some(hex(c));
    }

    pub fn fill_all(&mut self, s: &mut Settings) {
        self.snapshot();
        let h = hex(self.brush);
        for k in KEYS {
            self.paint.insert(k.code.to_string(), h.clone());
        }
        self.store(s);
    }

    pub fn clear(&mut self, s: &mut Settings) {
        self.snapshot();
        self.paint.clear();
        self.store(s);
    }

    pub fn preset(&mut self, i: usize, s: &mut Settings) {
        let Some((_, color_of)) = keypaint::PRESETS.get(i) else {
            return;
        };
        self.snapshot();
        for k in KEYS {
            self.paint.insert(k.code.to_string(), color_of(k));
        }
        self.store(s);
    }

    pub fn undo(&mut self, s: &mut Settings) {
        if let Some(p) = self.history.pop() {
            self.paint = p;
            self.store(s);
        }
    }

    /// Схема. mirror — «Подсветка в реальном времени». Возвращает true, если раскраска изменилась.
    pub fn canvas(&mut self, ui: &mut egui::Ui, s: &mut Settings, mirror: bool) -> bool {
        if self.art.is_none() && !self.art_failed {
            self.art = load_art(ui.ctx());
            self.art_failed = self.art.is_none();
        }
        let scale = (ui.available_width() / WIDTH as f32).min(400.0 / HEIGHT as f32);
        let free = ui.available_width() - WIDTH as f32 * scale;
        let size = vec2(WIDTH as f32 * scale, HEIGHT as f32 * scale);
        let (resp, painter) = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(free / 2.0);
                ui.allocate_painter(size, Sense::click_and_drag())
            })
            .inner;
        let resp = resp.on_hover_cursor(egui::CursorIcon::Crosshair);
        let o = resp.rect.min;
        // Корпус: скруглённый, со светлой верхней гранью и углублением под клавиши.
        let round = 13.0 * scale;
        for (grow, a) in [(7.0, 26), (3.0, 46)] {
            painter.rect_filled(
                resp.rect.expand(grow * scale).translate(vec2(0.0, 5.0 * scale)),
                round + grow * scale,
                Color32::from_black_alpha(a),
            );
        }
        kit::gradient_rounded(&painter, resp.rect, round, Color32::from_rgb(0x4A, 0x49, 0x50), Color32::from_rgb(0x1B, 0x1A, 0x1E));
        kit::gradient_rounded(&painter, resp.rect.shrink(1.5 * scale), round, Color32::from_rgb(0x2A, 0x29, 0x2E), Color32::from_rgb(0x16, 0x15, 0x18));
        painter.rect_filled(resp.rect.shrink(9.0 * scale), 9.0 * scale, Color32::from_rgb(0x0C, 0x0B, 0x0D));

        // На схеме AJAZZ между клавишами большие просветы: растягиваем колпачки, как они стоят вживую.
        let key_rect = |k: &KeyCap| {
            Rect::from_min_size(
                Pos2::new(
                    o.x + (k.x - ORIGIN_X) as f32 * scale,
                    o.y + (k.y - ORIGIN_Y) as f32 * scale,
                ),
                vec2(k.w as f32 * scale, k.h as f32 * scale),
            )
            .expand(4.1 * scale)
        };
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
        let hovered = pointer.and_then(|p| {
            KEYS.iter()
                .find(|k| key_rect(k).contains(p))
                .copied()
        });

        // Рисование: ЛКМ — красить, Shift — стереть.
        let mut changed = false;
        let (pressed, down, shift) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers.shift,
            )
        });
        if pressed && resp.hovered() {
            self.stroke_saved = false;
            self.last = None;
            self.erasing = shift;
        }
        let drawing = down && resp.is_pointer_button_down_on();
        if drawing {
            // Как OnPaintUp в C#: отсчёт паузы — от отпускания кнопки, даже если мазок ничего не поменял.
            self.edit_at = Some(Instant::now());
            if let Some(k) = hovered {
                if self.last != Some(k.code) {
                    self.last = Some(k.code);
                    let code = k.code.to_string();
                    let want = if self.erasing {
                        None
                    } else {
                        Some(hex(self.brush))
                    };
                    if self.paint.get(&code) != want.as_ref() {
                        if !self.stroke_saved {
                            self.snapshot();
                            self.stroke_saved = true;
                        }
                        match want {
                            Some(h) => {
                                self.paint.insert(code, h);
                            }
                            None => {
                                self.paint.remove(&code);
                            }
                        }
                        changed = true;
                    }
                }
            }
        } else {
            self.last = None;
        }
        if changed {
            self.store(s);
        }

        // Что светится: то, что горит сейчас, или раскраска (пока рисуют и ещё чуть-чуть после,
        // и когда горящего кадра нет или клавиатура не подключена — как MirrorTick в C#).
        let editing = drawing || self.edit_at.is_some_and(|t| t.elapsed() < EDIT_HOLD);
        let shown = if mirror && !editing {
            crate::light_mirror::display()
        } else {
            None
        };
        let mirror_shown = shown.is_some();

        // ПКМ — пипетка: если на схеме подсветка — цвет, который горит (в полную силу), иначе раскраска.
        if resp.secondary_clicked() {
            if let Some(k) = hovered {
                let live = shown
                    .as_ref()
                    .and_then(|(bank, _)| crate::light_mirror::bank_color(bank, k.code))
                    .filter(|&(r, g, b)| r.max(g).max(b) >= 6)
                    .map(|(r, g, b)| {
                        let f = 255.0 / f64::from(r.max(g).max(b));
                        [r, g, b].map(|v| (f64::from(v) * f).min(255.0) as u8)
                    });
                if let Some(c) =
                    live.or_else(|| self.paint.get(&k.code.to_string()).map(|h| rgb(h)))
                {
                    self.set_brush(c, s);
                }
            }
        }
        if mirror {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }

        let glow_of = |k: &KeyCap| {
            let c = if mirror_shown {
                shown
                    .as_ref()
                    .and_then(|(bank, _)| crate::light_mirror::bank_color(bank, k.code))
                    .map(|(r, g, b)| [r, g, b])
            } else {
                self.paint.get(&k.code.to_string()).map(|h| rgb(h))
            };
            c.filter(|c| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]) > 24)
                .map(|c| Color32::from_rgb(c[0], c[1], c[2]))
        };
        // Сначала весь свет: он лежит под колпачками и смешивается в просветах.
        for k in KEYS {
            if let Some(c) = glow_of(k) {
                let r = key_rect(k);
                for (grow, a) in [(4.5, 0.12), (2.5, 0.25), (0.8, 0.75)] {
                    painter.rect_filled(r.expand(grow * scale), (5.0 + grow) * scale, c.gamma_multiply(a));
                }
            }
        }
        for k in KEYS {
            let over = hovered.is_some_and(|h| h.code == k.code);
            let pressed = over && drawing;
            let skirt = key_rect(k).shrink(1.1 * scale);
            let base = match keypaint::cap_color(k.code) {
                "#1C1C1C" => [0x2B, 0x2A, 0x2E],
                c => rgb(c),
            };
            let shade = |f: f32| Color32::from_rgb((f32::from(base[0]) * f) as u8, (f32::from(base[1]) * f) as u8, (f32::from(base[2]) * f) as u8);
            // Юбка колпачка темнее снизу, верх приподнят: так видно высоту.
            kit::gradient_rounded(&painter, skirt, 4.5 * scale, shade(0.74), shade(0.36));
            if let Some(c) = glow_of(k) {
                let low = Rect::from_min_max(Pos2::new(skirt.left(), skirt.bottom() - 6.0 * scale), skirt.max);
                painter.rect_filled(low, 4.5 * scale, c.gamma_multiply(0.38));
            }
            let sink = if pressed { 1.6 } else { 0.0 };
            let top = Rect::from_min_max(
                skirt.min + vec2(2.9, 1.3 + sink) * scale,
                skirt.max - vec2(2.9, 5.6 - sink) * scale,
            );
            let r = 3.6 * scale;
            painter.rect_filled(top.translate(vec2(0.0, 0.9 * scale)), r, Color32::from_black_alpha(70));
            match (&self.art, keypaint::has_art(k.code)) {
                (Some(tex), true) => {
                    let uv = Rect::from_min_size(
                        Pos2::new(
                            ((k.x - ORIGIN_X - 0.5) / WIDTH) as f32,
                            ((k.y - ORIGIN_Y - 4.0) / HEIGHT) as f32,
                        ),
                        vec2(((k.w + 1.0) / WIDTH) as f32, ((k.h + 1.0) / HEIGHT) as f32),
                    );
                    egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                        .uv(uv)
                        .rounding(r)
                        .paint_at(ui, top);
                }
                _ => {
                    kit::gradient_rounded(&painter, top, r, shade(1.0), shade(0.93));
                    if k.code != 102 && !k.label.is_empty() {
                        let light = 0.299 * f32::from(base[0]) + 0.587 * f32::from(base[1]) + 0.114 * f32::from(base[2]) > 150.0;
                        let ink = if light { Color32::from_rgb(0x22, 0x22, 0x22) } else { Color32::WHITE };
                        painter.text(top.center(), Align2::CENTER_CENTER, k.label, FontId::proportional(9.0 * scale), ink);
                    }
                }
            }
            // Вогнутая верхушка: свет сверху, тень к нижнему краю.
            kit::gradient_rounded(&painter, top, r, Color32::from_white_alpha(20), Color32::from_black_alpha(34));
            painter.rect_stroke(top, r, Stroke::new((0.7 * scale).max(0.8), Color32::from_white_alpha(46)));
            if over {
                painter.rect_stroke(skirt.expand(1.0), 5.0 * scale, Stroke::new(1.5_f32, Color32::WHITE));
            }
        }
        if let Some(k) = hovered {
            let name = if k.label.is_empty() {
                "Пробел"
            } else {
                k.label
            };
            let cur = self
                .paint
                .get(&k.code.to_string())
                .cloned()
                .unwrap_or_else(|| "не закрашена".into());
            resp.clone()
                .on_hover_text_at_pointer(format!("{name} — {cur}"));
        }
        changed
    }

    /// Подсказка под схемой в режиме «в реальном времени» (PaintMirrorHint).
    pub fn mirror_hint() -> Option<&'static str> {
        match crate::light_mirror::display() {
            None => Some("Программа ещё ничего не отправляла на клавиатуру — схема покажет подсветку после первого эффекта."),
            Some((_, true)) => Some("Эффект прошивки рисует сама клавиатура — на схеме похожая картинка, не точная копия."),
            Some((_, false)) => None,
        }
    }
}
