//! One USB session per visit to the microphone tab. No HID calls on the UI thread.
use crate::ui_kit as kit;
use eframe::egui::{self, Ui};
use pd200x_core::{
    changes,
    level::{Level, FLOOR_DB},
    model::*,
    presets,
    registers::Features,
    store, Change, Device, Error,
};
use std::sync::{
    mpsc::{self, Receiver, RecvTimeoutError, Sender},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

struct State {
    model: MicModel,
    live: LiveState,
    tone: Option<Tone>,
    light: Option<Lighting>,
    settings: Settings,
    warning: String,
}

struct Edit {
    changes: Vec<Change>,
    save: Option<Settings>,
}

enum Event {
    Ready(Box<State>),
    Live(LiveState, usize),
    Failed(String),
    Saved(Result<(), String>),
}

fn connect(device: &Device, settings: Settings) -> pd200x_core::Result<State> {
    let model = device.model();
    let features = Features::of(model);
    let live = device.read_live()?;
    let mut warning = String::new();
    if settings.restore_on_connect {
        let mut batch = Vec::new();
        if let Some(t) = settings
            .tone
            .as_ref()
            .filter(|t| features.eq && t.eq.len() == EQ_BANDS)
        {
            batch.extend(changes::tone_changes(t));
        }
        if let Some(l) = settings.lighting.as_ref().filter(|_| features.lighting) {
            batch.extend(changes::lighting_changes(l));
        }
        for change in &batch {
            changes::validate_on(change, model)?;
        }
        device.apply_all(&batch)?;
    }
    let tone = if features.eq {
        match device.read_tone() {
            Ok(mut t) => {
                t.source = presets::detect(&t.eq, &settings);
                Some(t)
            }
            Err(e) => {
                warning.push_str(&format!("Не удалось прочитать эквалайзер ({e}). "));
                None
            }
        }
    } else {
        None
    };
    let light = if features.lighting {
        match device.read_lighting(settings.lighting.is_some_and(|l| l.linkage)) {
            Ok(l) => Some(l),
            Err(e) => {
                warning.push_str(&format!("Не удалось прочитать подсветку ({e})."));
                None
            }
        }
    } else {
        None
    };
    Ok(State {
        model,
        live,
        tone,
        light,
        settings,
        warning,
    })
}

fn run(
    tx: &Sender<Event>,
    rx: Receiver<Edit>,
    meter: Arc<Mutex<Level>>,
) -> pd200x_core::Result<()> {
    let device = Device::open_system()?;
    let dir = store::system_config_dir().ok_or_else(|| Error::InvalidValue("APPDATA".into()))?;
    let state = connect(&device, store::load(&dir)?)?;
    if tx.send(Event::Ready(Box::new(state))).is_err() {
        return Ok(());
    }
    let mut last = Instant::now();
    let mut count = 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(edit) => {
                device.apply_all(&edit.changes)?;
                count += 1;
                if let Some(settings) = edit.save {
                    let result = store::save(&dir, &settings).map_err(|e| e.to_string());
                    let _ = tx.send(Event::Saved(result));
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !device.is_alive() {
            return Err(Error::Disconnected);
        }
        *meter.lock().unwrap() = device.level();
        if last.elapsed() >= Duration::from_secs(1) {
            if tx.send(Event::Live(device.read_live()?, count)).is_err() {
                break;
            }
            last = Instant::now();
        }
    }
    Ok(())
}

pub struct MicPanel {
    tx: Sender<Edit>,
    rx: Receiver<Event>,
    meter: Arc<Mutex<Level>>,
    state: Option<Box<State>>,
    sent: usize,
    status: String,
    retry: Option<Instant>,
    name: String,
    dirty: bool,
    save_error: String,
}

impl Default for MicPanel {
    fn default() -> Self {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let meter = Arc::new(Mutex::new(Level::SILENT));
        let shared = meter.clone();
        std::thread::spawn(move || {
            if let Err(e) = run(&events, commands, shared) {
                let text = match e {
                    Error::NotFound => "Микрофон не найден".into(),
                    Error::Disconnected => "Соединение прервано".into(),
                    Error::Timeout(_) => "Микрофон не отвечает".into(),
                    _ => format!("Ошибка подключения — {e}"),
                };
                let _ = events.send(Event::Failed(text));
            }
        });
        Self {
            tx,
            rx,
            meter,
            state: None,
            sent: 0,
            status: "Поиск микрофона по USB…".into(),
            retry: None,
            name: String::new(),
            dirty: false,
            save_error: String::new(),
        }
    }
}

fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    kit::card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        kit::h2(ui, title);
        ui.add_space(8.);
        body(ui);
    });
    ui.add_space(12.);
}

fn slider(ui: &mut Ui, label: &str, v: &mut u8, max: u8) -> bool {
    let response = ui.add(
        egui::Slider::new(v, 0..=max)
            .text(label)
            .suffix(if max == 100 { "%" } else { "" }),
    );
    response.drag_stopped() || (response.changed() && !response.dragged())
}

impl MicPanel {
    pub fn ui(&mut self, ui: &mut Ui) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Ready(s) => self.state = Some(s),
                Event::Live(live, count) if count == self.sent && !ui.ctx().is_using_pointer() => {
                    if let Some(s) = &mut self.state {
                        s.live = live
                    }
                }
                Event::Live(..) => {}
                Event::Failed(msg) => {
                    self.state = None;
                    self.status = msg;
                    self.retry = Some(Instant::now());
                }
                Event::Saved(result) => self.save_error = result.err().unwrap_or_default(),
            }
        }
        crate::liquid::next_frame(ui.ctx(), if self.state.is_some() { 55 } else { 300 });
        let mut refresh = false;
        if let Some(s) = self.state.as_mut() {
            let level = *self.meter.lock().unwrap();
            let mut edits = vec![];
            let mut save = false;
            card(ui, &format!("Maono {}   ·   USB", s.model.name()), |ui| {
                let live = &mut s.live;
                ui.horizontal(|ui| {
                    let (color, label) = if live.mute {
                        (kit::BAD, "Звук выключен")
                    } else if level.clipping {
                        (kit::BAD, "Перегрузка")
                    } else {
                        (kit::GOOD, "Подключён")
                    };
                    ui.colored_label(color, label);
                    ui.label(format!(
                        "{:.1} дБ   ·   Пик {:.1} дБ",
                        level.current_db, level.peak_db
                    ));
                    if ui
                        .button(if live.mute {
                            "Включить звук"
                        } else {
                            "Выключить звук"
                        })
                        .clicked()
                    {
                        live.mute = !live.mute;
                        edits.push(Change::Mute(live.mute));
                    }
                });
                let fraction = ((level.current_db - FLOOR_DB) / -FLOOR_DB).clamp(0., 1.);
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_height(8.)
                        .fill(if level.clipping { kit::BAD } else { kit::GOOD }),
                );
                ui.add_space(10.);
                ui.columns(2, |cols| {
                    if slider(&mut cols[0], "Усиление", &mut live.gain, 100) {
                        edits.push(Change::Gain(live.gain));
                    }
                    if slider(&mut cols[1], "Наушники", &mut live.headphone, 100) {
                        edits.push(Change::Headphone(live.headphone));
                    }
                    let f = Features::of(s.model);
                    if f.monitor
                        && kit::toggle(&mut cols[1], &mut live.monitor, "Слышать себя в наушниках")
                            .changed()
                    {
                        edits.push(Change::Monitor(live.monitor));
                    }
                    if f.noise_cancellation {
                        if kit::toggle(&mut cols[0], &mut live.noise_cancellation, "Шумоподавление")
                            .changed()
                        {
                            edits.push(Change::NoiseCancellation(live.noise_cancellation));
                        }
                        if live.noise_cancellation
                            && slider(&mut cols[0], "Сила", &mut live.nc_strength, 40)
                        {
                            edits.push(Change::NcStrength(live.nc_strength));
                        }
                    }
                });
                if !s.warning.is_empty() {
                    ui.colored_label(kit::BAD, &s.warning);
                }
                if !self.save_error.is_empty() {
                    ui.colored_label(
                        kit::BAD,
                        format!("Настройки не сохранены — {}", self.save_error),
                    );
                }
            });

            if let Some(t) = &mut s.tone {
                card(ui, "Эквалайзер и обработка", |ui| {
                    let (apply, changed) =
                        tone_editor(ui, t, &mut s.settings, &mut self.name, &mut self.dirty);
                    if apply {
                        edits.extend(changes::tone_changes(t));
                        s.settings.tone = Some(t.clone());
                    }
                    save |= apply || changed;
                });
            }
            if let Some(l) = &mut s.light {
                ui.collapsing("Кольцевая подсветка", |ui| {
                    let before = edits.len();
                    ui.horizontal_wrapped(|ui| {
                        if kit::toggle(ui, &mut l.enabled, "Включить").changed() {
                            edits.push(Change::RgbEnabled(l.enabled));
                        }
                        if !l.enabled {
                            return;
                        }
                        if slider(ui, "Яркость", &mut l.brightness, 100) {
                            edits.push(Change::RgbBrightness(l.brightness));
                        }
                        if kit::toggle(ui, &mut l.linkage, "Гасить при выключении звука")
                            .changed()
                        {
                            edits.push(Change::Linkage(l.linkage));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if !l.enabled {
                            return;
                        }
                        let colors = RgbColor::ALL.into_iter().zip([
                            "Белый",
                            "Красный",
                            "Оранжевый",
                            "Жёлтый",
                            "Зелёный",
                            "Бирюзовый",
                            "Синий",
                            "Фиолетовый",
                            "Радуга",
                        ]);
                        let current = colors
                            .clone()
                            .find(|(c, _)| *c == l.color)
                            .map_or("Цвет", |(_, label)| label);
                        egui::ComboBox::from_id_salt("mic_light")
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                for (color, label) in colors {
                                    if ui.selectable_value(&mut l.color, color, label).changed() {
                                        edits.push(Change::RgbColor(color));
                                    }
                                }
                            });
                    });
                    if edits.len() > before {
                        s.settings.lighting = Some(*l);
                        save = true;
                    }
                });
            }
            if (s.tone.is_some() || s.light.is_some())
                && kit::toggle(ui, &mut s.settings.restore_on_connect,
                        "Восстанавливать обработку и подсветку при подключении",
                    )
                    .changed()
            {
                if s.settings.restore_on_connect {
                    if !self.dirty && s.tone.is_some() {
                        s.settings.tone = s.tone.clone();
                    }
                    if s.light.is_some() {
                        s.settings.lighting = s.light;
                    }
                }
                save = true;
            }
            if !edits.is_empty() || save {
                self.sent += 1;
                let _ = self.tx.send(Edit {
                    changes: edits,
                    save: save.then(|| s.settings.clone()),
                });
            }
        } else {
            card(ui, &self.status, |ui| {
                kit::cap(ui, "Настройки появятся здесь сами, как только микрофон ответит.");
                ui.add_space(8.);
                kit::steps(
                    ui,
                    &[
                        "Подключите Maono по USB.",
                        "Закройте MAONO Link и PD200X: они занимают микрофон.",
                    ],
                );
                if let Some(since) = self.retry {
                    refresh = kit::primary(ui, "Найти микрофон").clicked()
                        || since.elapsed() >= Duration::from_secs(5);
                } else {
                    ui.spinner();
                }
            });
        }
        ui.add_space(12.);
        ui.hyperlink_to(
            "pd200x-control by Tristan Teufel",
            "https://github.com/firsttris/pd200x-control",
        );
        if refresh {
            *self = Self::default();
        }
    }
}
fn tone_editor(
    ui: &mut Ui,
    t: &mut Tone,
    s: &mut Settings,
    name: &mut String,
    dirty: &mut bool,
) -> (bool, bool) {
    let mut apply = false;
    let mut save = false;
    let labels = [
        "Без коррекции",
        "Срез низких",
        "Акцент на середине",
        "Голос",
        "Яркий",
        "Естественный",
        "Классический",
        "Глубокий",
    ];
    let mut choices = presets::ALL
        .iter()
        .zip(labels)
        .map(|(&(id, bands), label)| (id, label, bands.as_slice()))
        .collect::<Vec<_>>();
    choices.extend(
        s.profiles
            .iter()
            .filter(|p| p.eq.len() == EQ_BANDS)
            .map(|p| (p.id.as_str(), p.name.as_str(), p.eq.as_slice())),
    );
    ui.horizontal_wrapped(|ui| {
        let current = choices
            .iter()
            .find(|c| Some(c.0) == t.source.as_deref())
            .map_or("Вручную", |c| c.1);
        egui::ComboBox::from_id_salt("eq-profile")
            .width(185.)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (id, label, bands) in choices {
                    if ui
                        .selectable_label(t.source.as_deref() == Some(id), label)
                        .clicked()
                    {
                        t.source = Some(id.to_owned());
                        t.eq = bands.to_vec();
                        *dirty = true;
                    }
                }
            });
        if ui.button("Применить обработку").clicked() {
            apply = true;
        }
        if *dirty {
            ui.colored_label(kit::ACCENT, "Есть изменения");
        }
    });
    ui.add_space(6.);
    ui.collapsing("Настроить 7 полос", |ui| {
        egui::Grid::new("eq-bands")
            .striped(true)
            .spacing([14., 6.])
            .show(ui, |ui| {
                for title in ["Полоса", "Фильтр", "Частота, Гц", "Усиление, дБ", "Q"]
                {
                    kit::cap(ui, title);
                }
                ui.end_row();
                let types = [
                    "Пиковый",
                    "Срез высоких",
                    "Срез низких",
                    "Низкая полка",
                    "Высокая полка",
                ];
                for (i, b) in t.eq.iter_mut().enumerate() {
                    let old = *b;
                    kit::toggle(ui, &mut b.enabled, format!("{}", i + 1));
                    if i < HPF_INDEX {
                        egui::ComboBox::from_id_salt(("filter", i))
                            .width(145.)
                            .selected_text(types[b.filter.code() as usize])
                            .show_ui(ui, |ui| {
                                for (n, title) in types.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut b.filter,
                                        FilterType::from_code(n as u16),
                                        *title,
                                    );
                                }
                            });
                    } else {
                        ui.label(types[b.filter.code() as usize]);
                    }
                    ui.add(
                        egui::DragValue::new(&mut b.frequency)
                            .speed(5.)
                            .range(20..=22000)
                            .clamp_existing_to_range(false),
                    );
                    if i < HPF_INDEX {
                        ui.add(
                            egui::DragValue::new(&mut b.gain_db)
                                .speed(0.1)
                                .range(-12.0..=12.0)
                                .clamp_existing_to_range(false),
                        );
                        ui.add(
                            egui::DragValue::new(&mut b.q)
                                .speed(0.01)
                                .range(0.1..=10.)
                                .clamp_existing_to_range(false),
                        );
                    }
                    if old != *b {
                        t.source = None;
                        *dirty = true;
                    }
                    ui.end_row();
                }
            });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text("Название профиля")
                    .char_limit(48)
                    .desired_width(200.),
            );
            let label = name.trim();
            let taken = s
                .profiles
                .iter()
                .any(|p| p.name.to_lowercase() == label.to_lowercase());
            if ui
                .add_enabled(
                    !label.is_empty() && !taken,
                    egui::Button::new("Сохранить профиль EQ"),
                )
                .clicked()
            {
                let id = (1..)
                    .map(|i| format!("rig-{i}"))
                    .find(|id| !s.profiles.iter().any(|p| p.id == *id))
                    .unwrap();
                s.profiles.push(Profile {
                    id: id.clone(),
                    name: label.to_owned(),
                    eq: t.eq.clone(),
                });
                t.source = Some(id);
                name.clear();
                save = true;
            }
            if taken {
                kit::cap(ui, "Имя уже занято");
            }
        });
    });
    ui.add_space(6.);
    ui.collapsing("Компрессор и лимитер", |ui| {
        ui.columns(2, |cols| {
            for (ui, (d, label, min)) in cols.iter_mut().zip([
                (&mut t.compressor, "Компрессор", COMPRESSOR_MIN_DB),
                (&mut t.limiter, "Лимитер", LIMITER_MIN_DB),
            ]) {
                let old = *d;
                kit::toggle(ui, &mut d.enabled, label);
                ui.add_enabled(
                    d.enabled,
                    egui::Slider::new(&mut d.threshold_db, min..=0.)
                        .step_by(0.1)
                        .suffix(" дБ")
                        .text("Порог")
                        .clamping(egui::SliderClamping::Edits),
                );
                *dirty |= old != *d;
            }
        });
    });
    if apply {
        *dirty = false;
    }
    (apply, save)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pd200x_core::sim::Simulator;
    #[test]
    fn read_without_restore_keeps_existing_gain_and_mute() {
        let d = Device::new(Box::new(Simulator::with_defaults()));
        let settings = Settings {
            lighting: Some(Lighting::default()),
            ..Settings::default()
        };
        let s = connect(&d, settings).unwrap();
        assert_eq!(s.live.gain, 70);
        assert!(!s.live.mute);
        assert!(!s.light.unwrap().enabled);
        assert_eq!(s.tone.unwrap().eq.len(), 7);
    }

    #[test]
    fn restore_profile_and_lighting() {
        let d = Device::new(Box::new(Simulator::with_defaults()));
        let mut tone = Tone {
            eq: presets::NATURAL.to_vec(),
            ..Tone::default()
        };
        tone.compressor.enabled = true;
        tone.limiter.enabled = true;
        let settings = Settings {
            restore_on_connect: true,
            tone: Some(tone),
            lighting: Some(Lighting::default()),
            ..Settings::default()
        };
        let state = connect(&d, settings).unwrap();
        assert_eq!(state.light, Some(Lighting::default()));
        let tone = state.tone.unwrap();
        assert!(tone.compressor.enabled && tone.limiter.enabled);
        assert_eq!(tone.source.as_deref(), Some("natural"));
        d.apply_all(&[
            Change::Gain(42),
            Change::Mute(true),
            Change::Headphone(73),
            Change::NoiseCancellation(true),
            Change::NcStrength(30),
            Change::Monitor(true),
        ])
        .unwrap();
        let live = d.read_live().unwrap();
        assert!(live.monitor && live.noise_cancellation && live.mute);
        assert_eq!((live.gain, live.headphone, live.nc_strength), (42, 73, 30));
    }

    #[test]
    fn pd300x_skips_unsupported_controls() {
        let d = Device::with_model(
            Box::new(Simulator::pd300x_with_defaults()),
            MicModel::Pd300x,
        );
        let s = connect(
            &d,
            Settings {
                restore_on_connect: true,
                tone: Some(Tone::default()),
                lighting: Some(Lighting::default()),
                ..Settings::default()
            },
        )
        .unwrap();
        assert_eq!(s.live.gain, 45);
        assert!(s.tone.is_none() && s.light.is_none());
    }

    #[test]
    fn tab_fits_narrow_window_and_sends_nothing_until_edited() {
        let ctx = egui::Context::default();
        kit::install_fonts(&ctx);
        let d = Device::new(Box::new(Simulator::with_defaults()));
        let state = connect(&d, Settings::default()).unwrap();
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let mut panel = MicPanel {
            tx,
            rx,
            meter: Arc::new(Mutex::new(Level::SILENT)),
            state: None,
            sent: 0,
            status: String::new(),
            retry: None,
            name: String::new(),
            dirty: false,
            save_error: String::new(),
        };
        assert!(events.send(Event::Ready(Box::new(state))).is_ok());
        for width in [700., 860.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.),
                )),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let available = ui.available_width();
                        panel.ui(ui);
                        assert!(
                            ui.min_rect().width() <= available + 1.,
                            "width {} > {}",
                            ui.min_rect().width(),
                            available
                        );
                    });
                });
            });
            assert!(!out.shapes.is_empty());
            assert!(commands.try_recv().is_err());
        }
    }
}
