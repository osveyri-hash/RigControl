//! One USB session per visit to the microphone tab. No HID calls on the UI thread.
//! Главное (громкость, шум) показывается сразу после первых ответов, эквалайзер и кольцо дочитываются
//! следом. При возврате на вкладку видно прошлое состояние, пока микрофон не ответит заново.
use crate::icons::Icon;
use crate::ui_kit as kit;
use eframe::egui::{self, Ui};
use pd200x_core::{
    calibrate, changes,
    level::{Level, FLOOR_DB},
    model::*,
    maono_preset, presets,
    registers::Features,
    scenes,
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
    /// Эквалайзер и кольцо ещё читаются.
    reading: bool,
}

struct Edit {
    changes: Vec<Change>,
    save: Option<Settings>,
    /// Послушать голос [`LISTEN`] и прислать уровни.
    listen: bool,
}

const LISTEN: Duration = Duration::from_secs(5);

enum Event {
    Ready(Box<State>),
    Sound(Box<Sound>),
    Live(LiveState, usize),
    Failed(String),
    Saved(Result<(), String>),
    Heard(Vec<f32>),
}

/// Эквалайзер и кольцо: их читать дольше всего.
struct Sound {
    tone: Option<Tone>,
    light: Option<Lighting>,
    warning: String,
}

/// Первые ответы микрофона: громкость, шум, наушники.
fn read_main(device: &Device, settings: Settings) -> pd200x_core::Result<State> {
    Ok(State {
        model: device.model(),
        live: device.read_live()?,
        tone: None,
        light: None,
        settings,
        warning: String::new(),
        reading: true,
    })
}

fn read_sound(device: &Device, settings: &Settings) -> pd200x_core::Result<Sound> {
    let model = device.model();
    let features = Features::of(model);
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
                t.source = presets::detect(&t.eq, settings);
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
    Ok(Sound { tone, light, warning })
}

/// Вкладку закрыли и тут же открыли: новый сеанс ждёт, пока прошлый отпустит микрофон.
static SESSION: Mutex<()> = Mutex::new(());

fn run(
    tx: &Sender<Event>,
    rx: Receiver<Edit>,
    meter: Arc<Mutex<Level>>,
) -> pd200x_core::Result<()> {
    let _session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    // Готовый список устройств из запаса: полный обход всех HID-устройств ПК занимает заметное время.
    let api = crate::hid::api(&[pd200x_core::protocol::VENDOR_ID])
        .map_err(|e| Error::Io(std::io::Error::other(e)))?;
    let device = Device::open_in(&api)?;
    drop(api);
    let dir = store::system_config_dir().ok_or_else(|| Error::InvalidValue("APPDATA".into()))?;
    let settings = store::load(&dir)?;
    let state = read_main(&device, settings.clone())?;
    if tx.send(Event::Ready(Box::new(state))).is_err() {
        return Ok(());
    }
    if tx.send(Event::Sound(Box::new(read_sound(&device, &settings)?))).is_err() {
        return Ok(());
    }
    let mut last = Instant::now();
    let mut count = 0;
    let mut heard: Option<(Instant, Vec<f32>)> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(edit) => {
                device.apply_all(&edit.changes)?;
                count += 1;
                if edit.listen {
                    heard = Some((Instant::now(), Vec::new()));
                }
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
        let level = device.level();
        *meter.lock().unwrap() = level;
        if let Some((_, values)) = &mut heard {
            values.push(level.current_db);
        }
        if heard.as_ref().is_some_and(|(at, _)| at.elapsed() >= LISTEN) {
            let values = heard.take().map(|h| h.1).unwrap_or_default();
            let _ = tx.send(Event::Heard(values));
        }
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
    scene_name: String,
    listening: Option<Instant>,
    found: Option<Result<calibrate::Proposal, String>>,
    /// Звук, кольцо или сцену уже меняли в этом сеансе: прочитанное раньше правки не важно.
    sound_touched: bool,
    /// Вкладка закрыта, микрофон отпущен.
    paused: bool,
}

impl Default for MicPanel {
    fn default() -> Self {
        let mut panel = Self::offline().0;
        panel.connect();
        panel
    }
}

impl MicPanel {
    /// Панель без микрофона и концы её каналов.
    fn offline() -> (Self, Receiver<Edit>, Sender<Event>) {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let panel = Self {
            tx,
            rx,
            meter: Arc::new(Mutex::new(Level::SILENT)),
            state: None,
            sent: 0,
            status: "Поиск микрофона по USB…".into(),
            retry: None,
            name: String::new(),
            dirty: false,
            save_error: String::new(),
            scene_name: String::new(),
            listening: None,
            found: None,
            sound_touched: false,
            paused: false,
        };
        (panel, commands, events)
    }

    /// Начать сеанс. Прошлое состояние остаётся на экране до ответа микрофона.
    fn connect(&mut self) {
        let state = self.state.take();
        let (panel, commands, events) = Self::offline();
        *self = Self { state, ..panel };
        let shared = self.meter.clone();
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
    }

    /// Уйти со вкладки: отпустить микрофон, но помнить, что на нём выставлено.
    pub fn pause(&mut self) {
        let mut state = self.state.take();
        // Непринятую правку эквалайзера не запоминаем: на микрофоне её нет.
        if self.dirty {
            state = None;
        }
        *self = Self { state, paused: true, ..Self::offline().0 };
    }

    fn on_event(&mut self, event: Event, dragging: bool) {
        match event {
            Event::Ready(mut new) => {
                if let Some(old) = self.state.take() {
                    if old.model == new.model {
                        (new.tone, new.light) = (old.tone, old.light);
                        // Правка уже в очереди, микрофон ответил до неё.
                        if self.sent > 0 || dragging {
                            new.live = old.live;
                            new.settings = old.settings;
                        }
                    }
                }
                self.state = Some(new);
            }
            Event::Sound(sound) => {
                if let Some(s) = &mut self.state {
                    s.reading = false;
                    s.warning = sound.warning;
                    let empty = s.tone.is_none() && s.light.is_none();
                    if empty || !(self.sound_touched || self.dirty || dragging) {
                        (s.tone, s.light) = (sound.tone, sound.light);
                    }
                }
            }
            Event::Live(live, count) if count == self.sent && !dragging => {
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
            Event::Heard(values) => {
                self.listening = None;
                let gain = self.state.as_ref().map_or(0, |s| s.live.gain);
                self.found = Some(calibrate::propose(&values, gain, 0.).map_err(|e| match e {
                    Error::NoVoice => "Голоса не слышно. Говорите обычным тоном прямо в микрофон.".into(),
                    e => e.to_string(),
                }));
            }
            Event::Saved(result) => self.save_error = result.err().unwrap_or_default(),
        }
    }
}

fn slider(ui: &mut Ui, label: &str, v: &mut u8, max: u8) -> bool {
    let r = kit::slider(ui, label, v, 0..=max, |v| if max == 100 { format!("{v} %") } else { v.to_string() });
    r.drag_stopped() || (r.changed() && !r.dragged())
}

/// Что сейчас выставлено на микрофоне, одной сценой.
fn scene_now(s: &State, name: &str) -> Scene {
    scenes::capture(name, &s.live, s.tone.clone(), s.light, None)
}

impl MicPanel {
    pub fn ui(&mut self, ui: &mut Ui) {
        if self.paused {
            self.connect();
        }
        let dragging = ui.ctx().is_using_pointer();
        while let Ok(event) = self.rx.try_recv() {
            self.on_event(event, dragging);
        }
        crate::liquid::next_frame(ui.ctx(), if self.retry.is_none() { 55 } else { 300 });
        let mut refresh = false;
        if let Some(s) = self.state.as_mut() {
            let level = *self.meter.lock().unwrap();
            let mut edits = vec![];
            let mut save = false;
            let mut listen = false;
            let features = Features::of(s.model);
            kit::block(ui, "Уровень голоса", |ui| {
                let live = &mut s.live;
                ui.horizontal(|ui| {
                    let (icon, text) = if live.mute {
                        (Icon::Muted, "Включить микрофон")
                    } else {
                        (Icon::Mic, "Выключить микрофон")
                    };
                    let hit = if live.mute {
                        kit::main_button(ui, icon, text, true)
                    } else {
                        kit::icon_button(ui, icon, text, true)
                    };
                    if hit.clicked() {
                        live.mute = !live.mute;
                        edits.push(Change::Mute(live.mute));
                    }
                    if kit::icon_button(ui, Icon::Target, "Подобрать уровень", self.listening.is_none() && !live.mute).clicked() {
                        self.listening = Some(Instant::now());
                        self.found = None;
                        listen = true;
                    }
                });
                ui.add_space(4.);
                level_bar(ui, level, live.mute);
                if let Some(at) = self.listening {
                    let left = LISTEN.saturating_sub(at.elapsed()).as_secs() + 1;
                    kit::cap(ui, format!("Говорите как обычно… {left}"));
                }
                match self.found.clone() {
                    Some(Ok(p)) => {
                        ui.horizontal_wrapped(|ui| {
                            let more = if p.boost_db > 0.5 { " и громкость микрофона в Windows повыше" } else { "" };
                            ui.label(format!("Лучше всего усиление {} %{more}.", p.gain));
                            if kit::main_button(ui, Icon::Target, "Поставить", true).clicked() {
                                live.gain = p.gain;
                                edits.push(Change::Gain(p.gain));
                                self.found = None;
                            }
                        });
                    }
                    Some(Err(e)) => {
                        ui.colored_label(kit::colors().bad, e);
                    }
                    None => {}
                }
                for text in [&s.warning, &self.save_error] {
                    if !text.is_empty() {
                        ui.colored_label(kit::colors().bad, text);
                    }
                }
            });
            let mut cols = kit::split(ui, &[1., 1.15]);
            kit::block(&mut cols[0], "Громкость", |ui| {
                let live = &mut s.live;
                if slider(ui, "Усиление", &mut live.gain, 100) {
                    edits.push(Change::Gain(live.gain));
                }
                if slider(ui, "Наушники", &mut live.headphone, 100) {
                    edits.push(Change::Headphone(live.headphone));
                }
                if features.monitor && kit::toggle(ui, &mut live.monitor, "Слышать себя в наушниках").changed() {
                    edits.push(Change::Monitor(live.monitor));
                }
                if features.noise_cancellation {
                    if kit::toggle(ui, &mut live.noise_cancellation, "Убирать шум").changed() {
                        edits.push(Change::NoiseCancellation(live.noise_cancellation));
                    }
                    if live.noise_cancellation && slider(ui, "Сила", &mut live.nc_strength, 40) {
                        edits.push(Change::NcStrength(live.nc_strength));
                    }
                }
            });
            if let Some(l) = &mut s.light {
                kit::block(&mut cols[0], "Кольцо", |ui| {
                    let before = edits.len();
                    if kit::toggle(ui, &mut l.enabled, "Светится").changed() {
                        edits.push(Change::RgbEnabled(l.enabled));
                    }
                    if l.enabled {
                        if ring_colors(ui, &mut l.color) {
                            edits.push(Change::RgbColor(l.color));
                        }
                        if slider(ui, "Яркость", &mut l.brightness, 100) {
                            edits.push(Change::RgbBrightness(l.brightness));
                        }
                        if kit::toggle(ui, &mut l.linkage, "Гаснет, когда микрофон выключен").changed() {
                            edits.push(Change::Linkage(l.linkage));
                        }
                    }
                    if edits.len() > before {
                        s.settings.lighting = Some(*l);
                        save = true;
                    }
                });
            }
            // Сцена меняет звук и кольцо сразу, поэтому ждём, пока они прочитаны.
            let waiting = s.reading && s.tone.is_none() && s.light.is_none();
            if waiting && (features.eq || features.lighting) {
                kit::block(&mut cols[1], "Звук", |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        kit::cap(ui, "Читаю эквалайзер и кольцо…");
                    });
                });
            }
            if !waiting {
                kit::block(&mut cols[0], "Сцены", |ui| {
                    kit::cap(ui, "Запоминает усиление, шум, звук и кольцо под одним именем.");
                    let now = scene_now(s, "");
                    let active = scenes::active(&s.settings.scenes, &now).map(|x| x.id.clone());
                    let at = s.settings.scenes.iter().position(|x| Some(&x.id) == active.as_ref());
                    let names: Vec<String> = s.settings.scenes.iter().map(|x| x.name.clone()).collect();
                    if !names.is_empty() {
                        if let Some(i) = kit::segments(ui, &names, at) {
                            let scene = s.settings.scenes[i].clone();
                            edits.extend(scenes::changes(&scene));
                            s.live.gain = scene.gain;
                            s.live.noise_cancellation = scene.noise_cancellation;
                            s.live.nc_strength = scene.nc_strength;
                            if scene.tone.is_some() && s.tone.is_some() {
                                s.tone = scene.tone;
                                s.settings.tone = s.tone.clone();
                                self.dirty = false;
                            }
                            if scene.lighting.is_some() && s.light.is_some() {
                                s.light = scene.lighting;
                                s.settings.lighting = s.light;
                            }
                            save = true;
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.scene_name)
                                .hint_text("Игра, стрим…")
                                .char_limit(32)
                                .desired_width((ui.available_width() - 190.).max(60.)),
                        );
                        let name = self.scene_name.trim().to_string();
                        if kit::icon_button(ui, Icon::Save, "Запомнить", !name.is_empty() && !self.dirty).clicked() {
                            let scene = scene_now(s, &name);
                            scenes::save(&mut s.settings.scenes, scene);
                            self.scene_name.clear();
                            save = true;
                        }
                        if kit::icon_button(ui, Icon::Trash, "", at.is_some())
                            .on_hover_text("Удалить включённую сцену")
                            .clicked()
                        {
                            s.settings.scenes.retain(|x| Some(&x.id) != active.as_ref());
                            save = true;
                        }
                    });
                });
            }
            if let Some(t) = &mut s.tone {
                kit::block(&mut cols[1], "Звук", |ui| {
                    let (apply, changed) =
                        tone_editor(ui, t, &mut s.settings, &mut self.name, &mut self.dirty, &mut self.save_error);
                    if apply {
                        edits.extend(changes::tone_changes(t));
                        s.settings.tone = Some(t.clone());
                    }
                    save |= apply || changed;
                });
            }
            if s.tone.is_some() || s.light.is_some() {
                kit::block(&mut cols[1], "При подключении", |ui| {
                    if kit::toggle(ui, &mut s.settings.restore_on_connect, "Возвращать мои звук и кольцо").changed() {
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
                });
            }
            kit::join(ui, cols);
            if !edits.is_empty() || save || listen {
                self.sent += 1;
                self.sound_touched |= edits.iter().any(|c| {
                    !matches!(
                        c,
                        Change::Mute(_)
                            | Change::Gain(_)
                            | Change::Headphone(_)
                            | Change::Monitor(_)
                            | Change::NoiseCancellation(_)
                            | Change::NcStrength(_)
                    )
                });
                let _ = self.tx.send(Edit {
                    changes: edits,
                    save: save.then(|| s.settings.clone()),
                    listen,
                });
            }
        } else {
            kit::block(ui, &self.status, |ui| {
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
                    refresh = kit::main_button(ui, Icon::Reload, "Найти микрофон", true).clicked()
                        || since.elapsed() >= Duration::from_secs(5);
                } else {
                    ui.spinner();
                }
            });
        }
        ui.hyperlink_to(
            "pd200x-control by Tristan Teufel",
            "https://github.com/firsttris/pd200x-control",
        );
        if refresh {
            *self = Self::default();
        }
    }
}
/// Полоса уровня: зона хорошей громкости речи, текущий уровень и пик.
fn level_bar(ui: &mut Ui, level: Level, mute: bool) {
    use egui::*;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
    let p = ui.painter();
    let bar = Rect::from_min_size(r.min, vec2(r.width(), 14.));
    let x = |db: f32| bar.left() + bar.width() * ((db - FLOOR_DB) / -FLOOR_DB).clamp(0., 1.);
    p.rect_filled(bar, 7., kit::colors().chip);
    let good = Rect::from_min_max(pos2(x(-12.), bar.top()), pos2(x(-6.), bar.bottom()));
    p.rect_filled(good, 0., kit::colors().accent.gamma_multiply(0.30));
    if !mute {
        let color = if level.clipping { kit::colors().bad } else { kit::colors().accent };
        let now = Rect::from_min_max(bar.min, pos2(x(level.current_db).max(bar.left() + 14.), bar.bottom()));
        p.rect_filled(now, 7., color);
        let peak = x(level.peak_db);
        p.line_segment([pos2(peak, bar.top()), pos2(peak, bar.bottom())], Stroke::new(2_f32, kit::colors().text));
    }
    let text = if mute {
        "Микрофон выключен".to_string()
    } else if level.clipping {
        "Слишком громко, убавьте усиление".to_string()
    } else {
        format!("{:.0} дБ, пик {:.0} дБ", level.current_db, level.peak_db)
    };
    let font = FontId::proportional(12.5);
    p.text(pos2(bar.left(), r.bottom()), Align2::LEFT_BOTTOM, text, font.clone(), kit::colors().muted);
    p.text(pos2(x(-9.), r.bottom()), Align2::CENTER_BOTTOM, "хорошо", font, kit::colors().accent);
}

/// Цвета кольца кружками. true — выбрали другой.
fn ring_colors(ui: &mut Ui, now: &mut RgbColor) -> bool {
    use egui::*;
    const COLORS: [(&str, Color32); 9] = [
        ("Белый", Color32::WHITE),
        ("Красный", Color32::from_rgb(255, 66, 66)),
        ("Оранжевый", Color32::from_rgb(255, 150, 50)),
        ("Жёлтый", Color32::from_rgb(255, 222, 70)),
        ("Зелёный", Color32::from_rgb(80, 220, 110)),
        ("Бирюзовый", Color32::from_rgb(70, 220, 230)),
        ("Синий", Color32::from_rgb(80, 120, 255)),
        ("Фиолетовый", Color32::from_rgb(180, 90, 255)),
        ("Радуга", Color32::TRANSPARENT),
    ];
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (color, (name, paint)) in RgbColor::ALL.into_iter().zip(COLORS) {
            let (r, hit) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
            let p = ui.painter();
            if color == RgbColor::ALL[8] {
                for i in 0..24 {
                    let a = std::f32::consts::TAU / 24.;
                    let hue = ecolor::Hsva::new(i as f32 / 24., 0.75, 1., 1.);
                    let at = |k: f32| r.center() + Vec2::angled(a * k) * 11.;
                    p.add(Shape::convex_polygon(vec![r.center(), at(i as f32), at(i as f32 + 1.1)], hue, Stroke::NONE));
                }
            } else {
                p.circle_filled(r.center(), 11., paint);
            }
            if *now == color {
                p.circle_stroke(r.center(), 14., Stroke::new(2_f32, kit::colors().text));
            }
            if hit.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name).clicked() && *now != color {
                *now = color;
                changed = true;
            }
        }
    });
    changed
}

fn tone_editor(
    ui: &mut Ui,
    t: &mut Tone,
    s: &mut Settings,
    name: &mut String,
    dirty: &mut bool,
    error: &mut String,
) -> (bool, bool) {
    let mut apply = false;
    let mut save = false;
    let labels = [
        "Без коррекции",
        "Срез низких",
        "Середина",
        "Голос",
        "Яркий",
        "Естественный",
        "Классический",
        "Глубокий",
    ];
    let mut choices: Vec<(String, String, Vec<EqBand>)> = presets::ALL
        .iter()
        .zip(labels)
        .map(|(&(id, bands), label)| (id.into(), label.into(), bands.to_vec()))
        .collect();
    let own = s.profiles.iter().filter(|p| p.eq.len() == EQ_BANDS);
    choices.extend(own.map(|p| (p.id.clone(), p.name.clone(), p.eq.clone())));
    let names: Vec<&str> = choices.iter().map(|c| c.1.as_str()).collect();
    let at = choices.iter().position(|c| Some(&c.0) == t.source.as_ref());
    if let Some(i) = kit::segments(ui, &names, at) {
        t.source = Some(choices[i].0.clone());
        t.eq = choices[i].2.clone();
        apply = true;
    }
    ui.add_space(4.);
    ui.horizontal_wrapped(|ui| {
        if *dirty && kit::main_button(ui, Icon::Wave, "Применить", true).clicked() {
            apply = true;
        }
        if kit::icon_button(ui, Icon::Folder, "Открыть из MAONO", true)
            .on_hover_text("Файлы эквалайзера MAONO Link: .cfg и .equ")
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new().add_filter("Эквалайзер MAONO", &["cfg", "equ"]).pick_file() {
                match import(&path) {
                    Ok((label, eq)) => {
                        error.clear();
                        let id = presets::unique_id(&label, |id| s.profiles.iter().any(|p| p.id == id));
                        t.eq = eq.clone();
                        t.source = Some(id.clone());
                        s.profiles.push(Profile { id, name: label, eq });
                        apply = true;
                    }
                    Err(e) => *error = e,
                }
            }
        }
        if kit::icon_button(ui, Icon::Save, "Сохранить в файл", true).clicked() {
            let label = at.map_or("RigControl", |i| names[i]);
            if let Some(path) = rfd::FileDialog::new().set_file_name(format!("{label}.cfg")).save_file() {
                if let Err(e) = std::fs::write(&path, maono_preset::to_cfg(label, &t.eq)) {
                    *error = format!("Не удалось сохранить файл: {e}");
                }
            }
        }
        if let Some(i) = at.filter(|i| *i >= presets::ALL.len()) {
            if kit::icon_button(ui, Icon::Trash, "", true).on_hover_text("Удалить этот профиль").clicked() {
                s.profiles.retain(|p| p.id != choices[i].0);
                t.source = None;
                save = true;
            }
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
                let id = presets::unique_id(label, |id| s.profiles.iter().any(|p| p.id == id));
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

/// Файл эквалайзера MAONO → имя и 7 полос.
fn import(path: &std::path::Path) -> Result<(String, Vec<EqBand>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Файл не открылся: {e}"))?;
    let preset = maono_preset::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| match e {
        Error::PresetTooManyBands(n) => format!("В файле {n} полос эквалайзера, а у микрофона их пять."),
        _ => "Это не файл эквалайзера MAONO Link.".into(),
    })?;
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = if preset.name.is_empty() { stem } else { preset.name };
    Ok((name.chars().take(32).collect(), preset.eq))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pd200x_core::sim::Simulator;

    fn connect(device: &Device, settings: Settings) -> pd200x_core::Result<State> {
        let mut state = read_main(device, settings)?;
        let sound = read_sound(device, &state.settings)?;
        (state.tone, state.light, state.warning) = (sound.tone, sound.light, sound.warning);
        state.reading = false;
        Ok(state)
    }

    #[test]
    fn main_controls_do_not_wait_for_the_equalizer() {
        let sim = Simulator::with_defaults();
        sim.set_delay(Duration::from_millis(10));
        let d = Device::new(Box::new(sim));
        let at = Instant::now();
        let state = read_main(&d, Settings::default()).unwrap();
        let main = at.elapsed();
        let sound = read_sound(&d, &state.settings).unwrap();
        let all = at.elapsed();
        println!("главное {main:?}, всё {all:?}");
        assert!(sound.tone.is_some() && state.tone.is_none());
        assert!(main * 3 < all, "{main:?} {all:?}");
    }

    #[test]
    fn return_shows_the_last_state_and_keeps_new_edits() {
        let d = Device::new(Box::new(Simulator::with_defaults()));
        let read = |gain| {
            let mut s = connect(&d, Settings::default()).unwrap();
            s.live.gain = gain;
            s
        };
        let (mut p, _commands, _events) = MicPanel::offline();
        p.on_event(Event::Ready(Box::new(read(70))), false);
        p.pause();
        assert!(p.paused && p.state.as_ref().unwrap().tone.is_some());
        // Без правок верим микрофону.
        let main = |gain| {
            let mut s = read_main(&d, Settings::default()).unwrap();
            s.live.gain = gain;
            Event::Ready(Box::new(s))
        };
        p.on_event(main(40), false);
        let s = p.state.as_ref().unwrap();
        assert!(s.live.gain == 40 && s.tone.is_some());
        // Громкость уже подвинули: ответ, прочитанный до правки, её не сбивает.
        p.state.as_mut().unwrap().live.gain = 55;
        p.sent = 1;
        p.on_event(main(40), false);
        assert_eq!(p.state.as_ref().unwrap().live.gain, 55);
        // Неприменённый эквалайзер не выдаём за настройку микрофона.
        p.dirty = true;
        p.pause();
        assert!(p.state.is_none());
    }

    #[test]
    fn sound_arrives_even_while_a_slider_is_dragged() {
        let d = Device::new(Box::new(Simulator::with_defaults()));
        let (mut p, _commands, _events) = MicPanel::offline();
        p.on_event(Event::Ready(Box::new(read_main(&d, Settings::default()).unwrap())), false);
        let sound = || Event::Sound(Box::new(read_sound(&d, &Settings::default()).unwrap()));
        p.on_event(sound(), true);
        let s = p.state.as_mut().unwrap();
        assert!(s.tone.is_some() && !s.reading);
        s.light.as_mut().unwrap().brightness = 33;
        p.sound_touched = true;
        p.on_event(sound(), false);
        assert_eq!(p.state.unwrap().light.unwrap().brightness, 33);
    }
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
    fn maono_file_round_trip() {
        let path = std::env::temp_dir().join("rigcontrol-test.cfg");
        std::fs::write(&path, maono_preset::to_cfg("Мой", presets::NATURAL.as_slice())).unwrap();
        let (name, eq) = import(&path).unwrap();
        assert_eq!((name.as_str(), eq.len()), ("Мой", EQ_BANDS));
        std::fs::write(&path, "что-то другое").unwrap();
        assert!(import(&path).is_err());
        let _ = std::fs::remove_file(path);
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
        let (mut panel, commands, events) = MicPanel::offline();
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
