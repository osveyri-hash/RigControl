//! RigControl — окно с вкладками (замена WPF MainWindow).
//! Сборка: cargo build --release --features gui  →  target\\release\\rigcontrol-gui.exe
//!
//! Окно и значок работают в одном процессе. При скрытии соединения с устройствами сохраняются.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::time::Duration;

use eframe::egui;
use rigcontrol_core::armoury::{self, State as AuraState};
use rigcontrol_core::battery::BatteryWatch;
use rigcontrol_core::cooler;
use rigcontrol_core::liquid::{self, Surface, Tilt};
#[path = "../chocola.rs"]
mod chocola;
use rigcontrol_core::device_art::{self, DeviceArt};
use rigcontrol_core::fan_curve;
use rigcontrol_core::fans::{FanControl, FanState};
use rigcontrol_core::kb_light::KbLight;
use rigcontrol_core::key_painter::KeyPainter;
use rigcontrol_core::keypaint;
use rigcontrol_core::lhm::Fan;
use rigcontrol_core::memory;
use rigcontrol_core::microphone::MicPanel;
use rigcontrol_core::mouse_panel::{MousePanel, MouseTile};
use rigcontrol_core::protocol::ScreenFrame;
use rigcontrol_core::pump_editor::PumpEditor;
use rigcontrol_core::screen;
use rigcontrol_core::screen_upload::{self, ScreenUpload, UploadState};
use rigcontrol_core::service::Service;
use rigcontrol_core::service_link;
use rigcontrol_core::settings::{self, Settings};
use rigcontrol_core::system_panel::SystemPanel;
use rigcontrol_core::ui_kit as kit;
use rigcontrol_core::{autostart, lcdscene, logfile, protocol, telemetry, wallpaper};

const ARGB_MODES: &[(i32, &str)] = &[
    (0, "Не управлять"),
    (1, "Выключить"),
    (2, "Постоянный цвет"),
    (3, "Дыхание"),
    (4, "Спектр"),
    (5, "Бегущая радуга"),
    (6, "Комета"),
    (7, "Цвет по температуре CPU"),
    (8, "Как клавиатура"),
];

#[derive(PartialEq, Clone, Copy)]
// App = «Настройки» (PageSettings), System = «О системе» (PageSystem), Fans = «Вентиляторы» (PageFans).
enum Tab {
    Devices,
    Keyboard,
    Mouse,
    Pump,
    Argb,
    Fans,
    Microphone, // pd200x-control integration
    System,
    App,
}

impl Tab {
    /// Заголовок страницы (H1 в MainWindow.xaml).
    fn title(self) -> &'static str {
        match self {
            Tab::Devices => "Устройства",
            Tab::Keyboard => "Клавиатура AJAZZ AK820 Pro",
            Tab::Mouse => "Мышь MCHOSE",
            Tab::Pump => "Экран помпы",
            Tab::Argb => "Подсветка СЖО",
            Tab::Fans => "Вентиляторы",
            Tab::Microphone => "Микрофон Maono",
            Tab::System => "О системе",
            Tab::App => "Настройки",
        }
    }
}

impl Tab {
    /// Что можно сделать на странице — одной строкой под заголовком.
    fn about(self) -> &'static str {
        match self {
            Tab::Devices => "",
            Tab::Keyboard => "Подсветка, картинка на экранчике и цвет каждой клавиши",
            Tab::Mouse => "Назначение кнопок, DPI, частота опроса и профили",
            Tab::Microphone => "Громкость, шумоподавление, эквалайзер и кольцо подсветки",
            Tab::Fans => "Скорость вентиляторов: готовый режим для всех или свой для каждого",
            Tab::Pump => "Что показывает экран помпы: тема, свой текст, картинка или гифка",
            Tab::Argb => "Цвет и эффект подсветки радиатора и вентиляторов",
            Tab::System => "Железо, температуры, частоты и напряжения",
            Tab::App => "Внешний вид, запуск вместе с Windows и файлы программы",
        }
    }
}

const PERIPHERALS: [Tab; 3] = [Tab::Keyboard, Tab::Mouse, Tab::Microphone];
const COOLING: [Tab; 3] = [Tab::Fans, Tab::Pump, Tab::Argb];

/// Состояние на плитке: точка и текст, или заряд и тип связи («80% · 2.4G», как в M HUB).
enum TileStatus {
    Text(String, bool),
    Link {
        battery: Option<u8>,
        charging: bool,
        link: Option<&'static str>,
    },
}

impl TileStatus {
    /// Подпись и «на связи ли».
    fn line(&self) -> (String, bool) {
        match self {
            TileStatus::Text(text, ok) => (text.clone(), *ok),
            TileStatus::Link {
                battery,
                charging,
                link,
            } => {
                let mut s = link.unwrap_or("На связи").replace("2.4G", "2,4 ГГц");
                if let Some(pct) = battery {
                    s += &format!(" · {pct}%");
                }
                if *charging {
                    s += " · Зарядка";
                }
                (s, true)
            }
        }
    }
}

struct Tile {
    key: &'static str,
    title: &'static str,
    tab: Tab,
    name: String,
    detail: String,
    status: TileStatus,
    online: bool,
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn rgb(s: &str) -> [u8; 3] {
    let (r, g, b) = lcdscene::parse_color(s).unwrap_or((255, 255, 255));
    [r, g, b]
}

/// Форматы, которые программа умеет открывать.
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp"];

/// Заголовок окна.
const WINDOW_TITLE: &str = "RigControl  ·  Chocola";

/// Показать окно (вторую копию запустили — она просит первую показаться).
fn restore(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    if ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Предпросмотр «Картинка или гифка»: ключ (путь|обрезка), кадры с задержками, всего кадров, начало.
type PumpPreview = (
    String,
    Vec<(egui::TextureHandle, u64)>,
    usize,
    std::time::Instant,
);

struct App {
    s: Settings,
    tab: Tab,
    svc: Option<Service>,
    msg: String,
    maono: chocola::Maono,
    entered: f64,
    mouse: MousePanel,
    autostart_on: bool,
    /// Задача автозапуска есть, но запускает другую программу (например, C#-версию): её команда.
    autostart_other: Option<String>,
    kb_color: [u8; 3],
    /// Клавиатура: поток подсветки (свои эффекты кадрами, «Выключить», слежение за кабелем).
    kb: KbLight,
    /// Вкладка страницы клавиатуры: 0 — «Экран и подсветка», 1 — «Раскраска».
    kb_tab: u8,
    /// «Радуга» включена сама (у «Разноцветного» и «Спектра» она всегда), как _rainbowAuto в C#.
    rainbow_auto: bool,
    /// «Подобрать»: какой эффект из списка показываем и с какого момента.
    demo: Option<(usize, std::time::Instant)>,
    /// Последнее событие клавиатуры, уже показанное всплывающим сообщением.
    kb_event_at: Option<std::time::Instant>,
    /// Поля #RRGGBB у цвета подсветки и у кисти.
    color_text: String,
    paint_text: String,
    argb_colors: [[u8; 3]; 3],
    editor: PumpEditor,
    /// Страница «О системе»: датчики в своём потоке, пики, средние под нагрузкой.
    sys: SystemPanel,
    scr_path: String,
    scr_frames: Vec<ScreenFrame>,
    scr_tex: Option<egui::TextureHandle>,
    scr_idx: usize,
    scr_t0: std::time::Instant,
    scr_upload: Option<ScreenUpload>,
    /// Итог заливки уже показан.
    scr_reported: bool,
    painter: KeyPainter,
    /// Замер скорости эффекта клавиатуры: когда начат и сколько кругов отмечено.
    cal_start: Option<std::time::Instant>,
    cal_circles: u32,
    applied: Option<Settings>,
    changed_at: Option<std::time::Instant>,
    seen: Option<Settings>,
    /// «Вентиляторы»: поток управления скоростью (MainWindow.Fans.cs).
    fans: FanControl,
    /// Заряд клавиатуры по радио (MainWindow.Battery.cs).
    battery: BatteryWatch,
    trim_at: Option<std::time::Instant>,
    was_minimized: bool,
    /// Картинки устройств для плиток и логотип в шапке меню.
    art: DeviceArt,
    logo: Option<egui::TextureHandle>,
    /// Всплывающее сообщение внизу справа (MouseToast/ProfileNote в C#).
    toast: String,
    toast_at: Option<std::time::Instant>,
    /// Картинка экрана клавиатуры загружается при первом входе на страницу клавиатуры.
    scr_loaded: bool,
    /// Вентиляторы: анимация плиток, выбранный канал, раскрыт ли список неподключённых.
    fan_anim: std::collections::HashMap<String, FanAnim>,
    fan_sel: Option<String>,
    /// Где плитка выбранного вентилятора (рядом с ней — окошко настроек) и когда окошко открылось.
    fan_sel_rect: Option<egui::Rect>,
    fan_pop_for: Option<String>,
    fan_pop_at: std::time::Instant,
    /// Подсветка: движки эффектов для большого предпросмотра и для карточек режимов.
    argb_hero: rigcontrol_core::argb::Renderer,
    /// Картинки СЖО и вентилятора с живыми светодиодами и крыльчаткой.
    led_art: rigcontrol_core::led_art::LedArt,
    armoury_state: Option<Result<AuraState, String>>,
    armoury_at: Option<std::time::Instant>,
    armoury_rx: Option<std::sync::mpsc::Receiver<Result<AuraState, String>>>,
    armoury_op: Option<std::sync::mpsc::Receiver<(bool, Result<(), String>)>>,
    /// Помпа: вывод остановлен кнопкой (или автовывод при запуске выключен).
    pump_off: bool,
    pump_diag: bool,
    /// Идёт «Сбросить USB экрана»: ответ потока.
    pump_reset: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// Миниатюры тем экрана помпы.
    theme_thumbs: std::collections::HashMap<&'static str, Option<egui::TextureHandle>>,
    /// Предпросмотр режима «Картинка или гифка»: ключ (путь|обрезка), кадры, всего кадров, начало.
    pump_preview: Option<PumpPreview>,
    mic: Option<MicPanel>,
    tray: Option<tray_icon::TrayIcon>,
    commands: std::sync::mpsc::Receiver<WindowAction>,
    hidden: bool,
    hide_sent: bool,
    quitting: bool,
    quit_ack: Option<std::sync::mpsc::Sender<()>>,
    tray_level: Option<u8>,
}

enum WindowAction {
    Show,
    Exit(Option<std::sync::mpsc::Sender<()>>),
}

#[derive(Clone, Copy)]
struct Window(isize);

impl Window {
    fn from_context(cc: &eframe::CreationContext<'_>) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(w)) => Self(w.hwnd.get()),
            _ => Self(0),
        }
    }

    // A hidden window can stop receiving redraws. Allow the final frame
    // without activating the window or showing it on the desktop.
    fn finish(self) {
        #[cfg(windows)]
        if self.0 != 0 {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                IsWindowVisible, PostMessageW, ShowWindowAsync, SW_SHOWNA, WM_CLOSE,
            };
            #[link(name = "dwmapi")]
            extern "system" {
                fn DwmSetWindowAttribute(
                    hwnd: isize,
                    attr: u32,
                    value: *const i32,
                    size: u32,
                ) -> i32;
            }
            // SAFETY: HWND from eframe, DWMWA_CLOAK takes a 4-byte BOOL.
            unsafe {
                if IsWindowVisible(self.0 as _) == 0 {
                    const DWMWA_CLOAK: u32 = 13;
                    DwmSetWindowAttribute(self.0, DWMWA_CLOAK, &1, 4);
                    ShowWindowAsync(self.0 as _, SW_SHOWNA);
                }
                PostMessageW(self.0 as _, WM_CLOSE, 0, 0);
            }
        }
    }

    fn theme(self) {
        #[cfg(windows)]
        if self.0 != 0 {
            #[link(name = "dwmapi")]
            extern "system" {
                fn DwmSetWindowAttribute(
                    hwnd: isize,
                    attr: u32,
                    value: *const i32,
                    size: u32,
                ) -> i32;
            }
            // SAFETY: HWND from eframe. All four DWM attributes use 32-bit values.
            for (key, value) in [(20, 1), (34, 0x4e484a), (35, 0x070606), (36, 0xfaf8fa)] {
                unsafe {
                    DwmSetWindowAttribute(self.0, key, &value, 4);
                }
            }
        }
    }

    fn show(self) {
        #[cfg(windows)]
        if self.0 != 0 {
            use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_SHOW};
            // SAFETY: HWND of our root window, valid for the lifetime of the app.
            unsafe {
                ShowWindowAsync(self.0 as _, SW_SHOW);
            }
        }
    }
}

fn make_tray(
    window: Window,
    ctx: &egui::Context,
    tx: std::sync::mpsc::Sender<WindowAction>,
) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};
    let menu = Menu::new();
    let open = MenuItem::new("Открыть RigControl", true, None);
    let quit = MenuItem::new("Выход", true, None);
    menu.append(&open).ok()?;
    menu.append(&quit).ok()?;
    let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
    let icon = Icon::from_rgba(wallpaper::avatar(32)?, 32, 32).ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("RigControl")
        .with_icon(icon)
        .build()
        .ok()?;
    let (sender, wake) = (tx.clone(), ctx.clone());
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == quit_id {
            let _ = sender.send(WindowAction::Exit(None));
            window.finish();
        } else if e.id == open_id {
            let _ = sender.send(WindowAction::Show);
            window.show();
        }
        wake.request_repaint();
    }));
    let wake = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if matches!(e, TrayIconEvent::DoubleClick { .. }) {
            let _ = tx.send(WindowAction::Show);
            window.show();
            wake.request_repaint();
        }
    }));
    Some(tray)
}

impl App {
    fn new(
        tray: Option<tray_icon::TrayIcon>,
        commands: std::sync::mpsc::Receiver<WindowAction>,
        background: bool,
    ) -> Self {
        logfile::cleanup_on_startup();
        let s = Settings::load();
        rigcontrol_core::light_mirror::set_rates(s.effect_rates.as_ref());
        // Клавиатуру ведёт свой поток (KbLight), служба — ARGB и помпу.
        let svc = Some(Service::start_with(&s, false, s.auto_output));
        let kb = KbLight::start(&s);
        let rainbow_auto = matches!(protocol::effect_mode(s.effect), 6 | 8) && s.rainbow;
        let editor = PumpEditor::new(&s);
        let painter = KeyPainter::new(&s);
        let pump_off = !s.auto_output;
        let mut app = Self {
            editor,
            painter,
            cal_start: None,
            cal_circles: 0,
            applied: None,
            changed_at: None,
            seen: None,
            fans: FanControl::start(&s),
            battery: BatteryWatch::start(None),

            trim_at: None,
            was_minimized: false,
            scr_path: s.last_image.clone().unwrap_or_default(),
            scr_frames: Vec::new(),
            scr_tex: None,
            scr_idx: 0,
            scr_t0: std::time::Instant::now(),
            scr_upload: None,
            scr_reported: true,
            kb_color: rgb(&s.color),
            kb,
            kb_tab: 0,
            rainbow_auto,
            demo: None,
            kb_event_at: None,
            color_text: String::new(),
            paint_text: String::new(),
            argb_colors: [rgb(&s.argb_color), rgb(&s.argb_color2), rgb(&s.argb_color3)],
            s,
            tab: if std::env::args().any(|a| a == "--keyboard") {
                Tab::Keyboard
            } else {
                Tab::Devices
            },
            sys: SystemPanel::new(),
            svc,
            msg: String::new(),
            maono: Default::default(),
            entered: -1.,
            mouse: MousePanel::new(),
            autostart_on: false,
            autostart_other: None,
            art: DeviceArt::default(),
            logo: None,
            toast: String::new(),
            toast_at: None,
            scr_loaded: false,
            fan_anim: Default::default(),
            fan_sel: None,
            fan_sel_rect: None,
            fan_pop_for: None,
            fan_pop_at: std::time::Instant::now(),
            argb_hero: rigcontrol_core::argb::Renderer::new(),
            led_art: Default::default(),
            armoury_state: None,
            armoury_at: None,
            armoury_rx: None,
            armoury_op: None,
            pump_off,
            pump_diag: false,
            pump_reset: None,
            theme_thumbs: Default::default(),
            pump_preview: None,
            mic: None,
            hidden: background && tray.is_some(),
            hide_sent: false,
            tray,
            commands,
            quitting: false,
            quit_ack: None,
            tray_level: None,
        };

        app.refresh_autostart();
        app
    }

    fn refresh_autostart(&mut self) {
        // Старая задача запускала окно с --tray: теперь при входе в Windows запускается фоновая служба.
        if autostart::status() == autostart::Status::Legacy {
            let _ = autostart::set(true, "");
        }
        match autostart::status() {
            autostart::Status::Off => (self.autostart_on, self.autostart_other) = (false, None),
            autostart::Status::This | autostart::Status::Legacy => {
                (self.autostart_on, self.autostart_other) = (true, None)
            }
            autostart::Status::Other(cmd) => {
                (self.autostart_on, self.autostart_other) = (false, Some(cmd))
            }
        }
    }

    /// Страницы загружают картинки сами, когда их открывают; уходя со страницы, отдаём её тяжёлые части
    /// (текстуры, кадры гифок, шрифты сцены) — при возврате они загрузятся снова.
    fn leave(&mut self, from: Tab, to: Tab) {
        if from == to {
            return;
        }
        let heavy = match from {
            Tab::Pump => {
                self.pump_preview = None;
                self.theme_thumbs.clear();
                self.editor.release();
                true
            }
            Tab::Keyboard => {
                self.painter.release();
                true
            }
            Tab::Devices => {
                self.art = DeviceArt::default();
                false
            }
            Tab::Microphone => {
                self.mic = None;
                false
            }
            _ => false,
        };
        // Картинки СЖО и вентилятора нужны только «Подсветке» и «Вентиляторам».
        let led = |t: Tab| matches!(t, Tab::Argb | Tab::Fans);
        if led(from) && !led(to) {
            self.led_art = Default::default();
        }
        if heavy || (led(from) && !led(to)) {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(800));
                memory::trim();
            });
        }
    }

    fn save(&mut self) {
        self.fans.configure(&self.s);
        if let Err(e) = self.s.save() {
            self.msg = format!("Не удалось сохранить: {e}");
        }
    }

    /// Цвета из пикеров → настройки (раньше это делали кнопки «Применить»).
    fn sync_colors(&mut self) {
        self.s.color = hex(self.kb_color);
        // Три цвета — палитра волны без радуги (ArgbColor2/3 в C#), не цвета разных разъёмов.
        self.s.argb_color = hex(self.argb_colors[0]);
        self.s.argb_color2 = hex(self.argb_colors[1]);
        self.s.argb_color3 = hex(self.argb_colors[2]);
    }

    /// Автоприменение: ждём, пока пользователь перестанет менять настройки (AUTO_DELAY),
    /// потом сохраняем. Клавиатуру выставляем напрямую (быстро), всё остальное —
    /// перезапуском фоновой службы (ARGB, помпа).
    fn auto_apply(&mut self, ctx: &egui::Context) {
        const AUTO_DELAY: Duration = Duration::from_millis(500);
        self.sync_colors();
        let Some(applied) = self.applied.clone() else {
            self.applied = Some(self.s.clone());
            self.seen = Some(self.s.clone());
            return;
        };
        if self.seen.as_ref() != Some(&self.s) {
            self.seen = Some(self.s.clone());
            self.changed_at = Some(std::time::Instant::now());
        }
        let Some(at) = self.changed_at else { return };
        if self.s == applied {
            self.changed_at = None;
            return;
        }
        if let Some(left) = AUTO_DELAY.checked_sub(at.elapsed()) {
            ctx.request_repaint_after(left + Duration::from_millis(10));
            return;
        }
        self.changed_at = None;

        let paint_mode = protocol::effect_mode(self.s.effect) == rigcontrol_core::effects::PAINT;
        let kb_changed = applied.effect != self.s.effect
            || applied.color != self.s.color
            || applied.rainbow != self.s.rainbow
            || applied.brightness != self.s.brightness
            || applied.speed != self.s.speed
            || applied.direction != self.s.direction
            || applied.sync_light != self.s.sync_light
            || applied.sync_style != self.s.sync_style
            || ((self.s.sync_light
                || protocol::effect_mode(self.s.effect) == rigcontrol_core::effects::GIF_FLOW)
                && (applied.last_image != self.s.last_image
                    || applied.crop != self.s.crop
                    || applied.max_frames != self.s.max_frames))
            || (paint_mode
                && (applied.key_paint != self.s.key_paint
                    || applied.paint_anim != self.s.paint_anim
                    || applied.paint_speed != self.s.paint_speed));
        // Поля клавиатуры и её экрана службу (ARGB, помпа) не касаются.
        let mut rest = applied.clone();
        rest.effect = self.s.effect;
        rest.color = self.s.color.clone();
        rest.rainbow = self.s.rainbow;
        rest.brightness = self.s.brightness;
        rest.speed = self.s.speed;
        rest.direction = self.s.direction;
        rest.key_paint = self.s.key_paint.clone();
        rest.paint_color = self.s.paint_color.clone();
        rest.paint_anim = self.s.paint_anim;
        rest.paint_speed = self.s.paint_speed;
        rest.paint_mirror = self.s.paint_mirror;
        rest.sync_light = self.s.sync_light;
        rest.sync_style = self.s.sync_style;
        rest.last_image = self.s.last_image.clone();
        // Кадрирование общее с помпой: в режиме «Картинка или гифка» ей нужен перезапуск.
        if self.s.cooler_mode != 1 {
            rest.crop = self.s.crop;
        }
        rest.max_frames = self.s.max_frames;
        // Вентиляторы ведёт свой поток (FanControl::configure) — помпу и ARGB из-за них не перезапускаем.
        rest.fan_mode_all = self.s.fan_mode_all;
        rest.fan_modes = self.s.fan_modes.clone();
        rest.fan_percent = self.s.fan_percent.clone();
        rest.fan_curves = self.s.fan_curves.clone();
        rest.motion = self.s.motion;
        rest.wallpaper = self.s.wallpaper.clone();
        // Это настройки окна: из-за них подсветка и экран помпы не должны моргать.
        rest.close_to_tray = self.s.close_to_tray;
        rest.auto_output = self.s.auto_output;
        rest.effect_rates = self.s.effect_rates.clone();
        rest.armoury_stopped = self.s.armoury_stopped;
        let svc_changed = rest != self.s;

        if let Err(e) = self.s.save() {
            self.msg = format!("Не удалось сохранить: {e}");
        }
        // Как в C#: применяется молча, сообщение — только если что-то не получилось.
        // Как ScheduleLightApply в C#: правка подсветки сама снимает «Выключено».
        if kb_changed {
            self.kb.apply_now(&self.s);
        }
        if svc_changed {
            self.restart(false);
        }
        self.applied = Some(self.s.clone());
    }

    fn restart(&mut self, keyboard: bool) {
        if let Some(s) = self.svc.take() {
            s.stop();
        }
        // Кнопка «Остановить» на странице помпы: служба без вывода на экран.
        self.svc = Some(Service::start_with(&self.s, keyboard, !self.pump_off));
    }

    fn svc_status(&self, part: &str) -> Option<String> {
        self.svc
            .as_ref()?
            .status()
            .into_iter()
            .find(|x| x.0 == part)
            .map(|x| x.1)
    }

    /// Плитки главной (UpdateDeviceTiles в MainWindow.Devices.cs).
    fn tiles(&self) -> Vec<Tile> {
        let mut tiles = Vec::new();

        // Мышь
        let m: MouseTile = self.mouse.tile();
        let status = if m.online {
            TileStatus::Link {
                battery: m.battery,
                charging: m.charging,
                link: Some(if m.wireless { "2.4G" } else { "USB" }),
            }
        } else if m.reading {
            TileStatus::Text("Поиск…".into(), false)
        } else {
            TileStatus::Text(
                if m.found {
                    "Выключена"
                } else {
                    "Не найдена"
                }
                .into(),
                false,
            )
        };
        let mut detail = String::new();
        if m.online {
            if let Some(p) = m.profile {
                detail = format!("Профиль {}", p + 1);
            }
            if let Some(d) = m.dpi {
                detail += &format!(" · {d} DPI");
            }
            if let Some(hz) = m.rate_hz {
                detail += &format!(" · {hz} Гц");
            }
        }
        tiles.push(Tile {
            key: device_art::MOUSE,
            title: "Мышь",
            tab: Tab::Mouse,
            name: if m.found {
                m.model.clone()
            } else {
                "Мышь".into()
            },
            detail,
            status,
            online: m.online,
        });

        // Клавиатура
        let ks = self.kb.state();
        let (status, online) = match &ks.link {
            Some(Ok(how)) => {
                let radio = how.starts_with("по радио");
                let battery = if radio {
                    self.battery.state().level
                } else {
                    None
                };
                (
                    TileStatus::Link {
                        battery,
                        charging: false,
                        link: Some(if radio { "2.4G" } else { "USB" }),
                    },
                    true,
                )
            }
            Some(Err(_)) => (TileStatus::Text("Не найдена".into(), false), false),
            None => (TileStatus::Text("Поиск…".into(), false), false),
        };
        let detail = if ks.off || self.s.effect == 0 {
            "Подсветка выключена".to_string()
        } else {
            format!(
                "Эффект: {}",
                protocol::effect_name(self.s.effect).to_lowercase()
            )
        };
        tiles.push(Tile {
            key: device_art::KEYBOARD,
            title: "Клавиатура",
            tab: Tab::Keyboard,
            name: "AK820 Pro".into(),
            detail,
            status,
            online,
        });

        // Экран помпы
        let pump = self.svc_status("Помпа").unwrap_or_default();
        let pm = pump
            .split(" · ")
            .find_map(|x| x.strip_prefix("PM "))
            .map(str::to_string);
        let (text, ok) = match &pm {
            Some(pm) => (format!("На связи · PM {pm}"), true),
            None if pump.starts_with("автовывод") => {
                ("Автовывод выключен".to_string(), false)
            }
            None => ("Не найдена".to_string(), false),
        };
        let detail = if !ok {
            "Экран остановлен".to_string()
        } else if self.s.cooler_mode == 1 {
            "Экран работает · картинка".to_string()
        } else {
            format!(
                "Экран работает · «{}»",
                self.s
                    .cooler_theme
                    .clone()
                    .unwrap_or_else(|| "Классика".into())
            )
        };
        tiles.push(Tile {
            key: device_art::PUMP,
            title: "Экран помпы",
            tab: Tab::Pump,
            name: "Thermalright".into(),
            detail,
            status: TileStatus::Text(text, ok),
            online: ok,
        });

        // Подсветка СЖО
        let argb = self.svc_status("ARGB").unwrap_or_default();
        let ok = argb.starts_with("ASUS AURA");
        let text = if ok {
            "На связи".to_string()
        } else if argb.starts_with("не управляется") {
            "Не управляется".to_string()
        } else {
            "Не найдена".to_string()
        };
        let mode = ARGB_MODES
            .iter()
            .find(|m| m.0 == self.s.argb_mode)
            .map(|m| m.1)
            .unwrap_or("?");
        tiles.push(Tile {
            key: device_art::ARGB,
            title: "Подсветка СЖО",
            tab: Tab::Argb,
            name: "ASUS AURA".into(),
            detail: format!("Режим: {}", mode.to_lowercase()),
            status: TileStatus::Text(text, ok),
            online: ok,
        });

        // Вентиляторы
        let st = self.fans.state();
        let n = st.fans.len();
        let (text, ok) = if n > 0 {
            let temp = st
                .cpu_temp
                .map(|t| format!(" · CPU {t:.0} °C"))
                .unwrap_or_default();
            (
                format!("{n} {}{temp}", kit::plural(n, "канал", "канала", "каналов")),
                true,
            )
        } else if st.active && !st.read && st.error.is_none() {
            ("Поиск…".to_string(), false)
        } else {
            ("Нет датчиков".to_string(), false)
        };
        tiles.push(Tile {
            key: device_art::FANS,
            title: "Вентиляторы",
            tab: Tab::Fans,
            name: st
                .board
                .clone()
                .map(|b| b.split(" · ").next().unwrap_or("").to_string())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "Плата".into()),
            detail: format!("Режим: {}", fan_mode_summary(&self.s).to_lowercase()),
            status: TileStatus::Text(text, ok),
            online: ok,
        });
        let online = self.maono.model.is_some();
        tiles.push(Tile {
            key: "microphone",
            title: "Микрофон",
            tab: Tab::Microphone,
            name: format!("Maono {}", self.maono.model.unwrap_or("")),
            detail: "Звук и подсветка".into(),
            status: TileStatus::Text(
                if online {
                    "На связи · USB"
                } else if self.maono.pending() {
                    "Поиск…"
                } else {
                    "Нет подключения"
                }
                .into(),
                online,
            ),
            online,
        });
        tiles
    }

    /// Главная: карточка «Мой ПК» и плитки устройств (PageDevices).
    fn ui_devices(&mut self, ui: &mut egui::Ui, opened: f32) -> Option<Tab> {
        self.maono.poll(ui.ctx());
        let tiles = self.tiles();
        let online = tiles.iter().filter(|t| t.online).count();
        let height = ui.available_height();
        let hero = (height * 0.36).clamp(190., 270.);
        my_pc(ui, hero, online, tiles.len());
        ui.add_space(14.);
        let gap = 14.;
        let h = ((height - hero - 14. - gap - 10.) / 2.).clamp(156., 260.);
        let w = (ui.available_width() - 2. * gap) / 3.;
        let mut go = None;
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        for (row, tabs) in [PERIPHERALS, COOLING].into_iter().enumerate() {
            ui.horizontal(|ui| {
                for (col, tab) in tabs.into_iter().enumerate() {
                    let Some(t) = tiles.iter().find(|t| t.tab == tab) else {
                        continue;
                    };
                    let tex = self.art.texture(ui.ctx(), t.key);
                    // Плитки разворачиваются по очереди.
                    let k = ((opened - 0.06 * (row + col) as f32) / 0.42).clamp(0., 1.);
                    if device_tile(ui, tex.as_ref(), t, egui::vec2(w, h), k).clicked() {
                        go = Some(tab);
                    }
                }
            });
        }
        go
    }

    /// Шапка вкладки в том же стиле, что плитки на главной: картинка, название, о чём страница, связь.
    fn page_header(&mut self, ui: &mut egui::Ui) {
        use egui::*;
        let tab = self.tab;
        if tab == Tab::Microphone {
            self.maono.poll(ui.ctx());
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12., 104.), Sense::hover());
        let p = ui.painter().clone();
        liquid::draw(&p, r, 24., Surface::Tile, 0.);
        let art = Rect::from_center_size(r.left_center() + vec2(78., 0.), vec2(112., 84.));
        let tile = self.tiles().into_iter().find(|t| t.tab == tab);
        let tex = tile.as_ref().and_then(|t| self.art.texture(ui.ctx(), t.key));
        if let Some(tex) = tex {
            let k = (art.width() / tex.size_vec2().x).min(art.height() / tex.size_vec2().y);
            let place = Rect::from_center_size(art.center(), tex.size_vec2() * k);
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            p.image(tex.id(), place.translate(vec2(3., 5.)), uv, Color32::from_black_alpha(90));
            p.image(tex.id(), place, uv, Color32::WHITE);
        } else {
            p.circle_filled(art.center(), 29., kit::ACCENT.gamma_multiply(0.18));
            p.circle_stroke(art.center(), 29., Stroke::new(1.2_f32, kit::ACCENT));
            shortcut(&p, art.center(), tab, kit::ACCENT);
        }
        let x = r.left() + 154.;
        p.text(
            pos2(x, r.top() + 39.),
            Align2::LEFT_CENTER,
            tab.title(),
            kit::semibold(24.),
            kit::TEXT,
        );
        p.text(
            pos2(x, r.top() + 69.),
            Align2::LEFT_CENTER,
            tab.about(),
            FontId::proportional(13.5),
            kit::MUTED,
        );
        // У остальных страниц связь и кнопки к ней — в первой карточке.
        if let Some(t) = tile.filter(|_| matches!(tab, Tab::Keyboard | Tab::Mouse | Tab::Microphone)) {
            let (text, ok) = t.status.line();
            let shown = p.text(
                r.right_center() - vec2(26., 0.),
                Align2::RIGHT_CENTER,
                text,
                FontId::proportional(13.5),
                if ok { kit::TEXT } else { kit::MUTED },
            );
            kit::status_dot(&p, shown.left_center() - vec2(14., 0.), 4., ok);
        }
    }

    fn ui_keyboard(&mut self, ui: &mut egui::Ui) {
        let ks = self.kb.state();
        ui.horizontal(|ui| {
            for (i, title) in ["Подсветка и экран", "Цвета клавиш"].iter().enumerate()
            {
                if pill(ui, title, self.kb_tab == i as u8).clicked() {
                    self.kb_tab = i as u8;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !ks.connected() && ui.button("Найти клавиатуру").clicked() {
                    self.kb.reconnect();
                }
            });
        });
        ui.add_space(12.);
        if self.kb_tab == 0 {
            ui.spacing_mut().item_spacing.x = 18.;
            ui.columns(2, |cols| {
                kit::card().show(&mut cols[0], |ui| {
                    ui.set_width(ui.available_width());
                    self.ui_light(ui, &ks);
                });
                kit::card().show(&mut cols[1], |ui| {
                    ui.set_width(ui.available_width());
                    self.ui_screen(ui, &ks);
                });
            });
        } else {
            self.ui_paint(ui, &ks);
        }
    }

    fn ui_light(&mut self, ui: &mut egui::Ui, ks: &rigcontrol_core::kb_light::KbState) {
        ui.horizontal(|ui| {
            kit::h2(ui, "Подсветка клавиш");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = !ks.off;
                if ks.connected() && kit::toggle(ui, &mut on, "Включена").changed() {
                    self.demo = None;
                    self.kb.set_on(on);
                }
            });
        });
        ui.add_space(10.);
        kit::cap(ui, "Эффект");
        let before = self.s.effect;
        let w = ui.available_width();
        egui::ComboBox::from_id_salt("kb_effect")
            .selected_text(protocol::effect_name(self.s.effect))
            .width(w)
            .height(420.0)
            .show_ui(ui, |ui| {
                for (i, (name, _)) in protocol::EFFECTS.iter().enumerate() {
                    if i == 20 {
                        ui.separator();
                        ui.label(
                            egui::RichText::new("Свои эффекты — только по кабелю")
                                .size(11.0)
                                .color(theme::MUTED),
                        );
                    }
                    ui.selectable_value(&mut self.s.effect, i as i32, *name);
                }
            });
        if self.s.effect != before {
            self.demo = None;
            self.on_effect_changed();
        }

        // Радуга недоступна: у «Разноцветного» и «Спектра» она всегда (в прошивке), при синхронизации цвет
        // берётся из гифки, свои эффекты рисуются выбранным цветом (UpdateRainbowUi в C#).
        ui.add_space(14.0);
        let mode = protocol::effect_mode(self.s.effect);
        let forced = matches!(mode, 6 | 8);
        let custom = rigcontrol_core::effects::is_custom(mode);
        let locked = forced || self.s.sync_light || custom;
        let manual =
            !forced && !self.s.sync_light && !rigcontrol_core::effects::is_rainbow_flow(mode);
        if manual {
            ui.horizontal_wrapped(|ui| {
                if !locked {
                    kit::toggle(ui, &mut self.s.rainbow, "Радуга");
                }
                if custom || !self.s.rainbow {
                    kit::cap(ui, "Цвет");

                    hex_row(ui, "kb_light_hex", &mut self.color_text, &mut self.kb_color);
                }
            });
        }
        kit::cap(ui, format!("Яркость   {} / 5", self.s.brightness));
        ui.spacing_mut().slider_width = ui.available_width();
        ui.add(egui::Slider::new(&mut self.s.brightness, 0..=5).show_value(false));
        ui.add_space(8.);
        kit::cap(ui, format!("Скорость   {} / 5", self.s.speed));
        ui.add(egui::Slider::new(&mut self.s.speed, 0..=5).show_value(false));
        ui.add_space(10.);
        if custom && !ks.wired() {
            kit::cap(ui, "Для этого эффекта подключите USB.");
        }
        if self.s.sync_light {
            kit::cap(ui, "Синхронизация с GIF включена");
        }

        ui.collapsing("Дополнительно", |ui| {
            // Синхронизация с GIF (SyncLightCheck / SyncStyleCombo).
            ui.add_space(10.0);
            kit::toggle(ui, &mut self.s.sync_light, "Синхронизация с GIF");
            let styles = [
                "Изображение на клавишах",
                "Волна от экрана",
                "Один цвет кадра",
            ];
            let w = ui.available_width();
            if self.s.sync_light {
                egui::ComboBox::from_id_salt("kb_sync_style")
                    .selected_text(styles[self.s.sync_style.clamp(0, 2) as usize])
                    .width(w)
                    .show_ui(ui, |ui| {
                        for (i, t) in styles.iter().enumerate() {
                            ui.selectable_value(&mut self.s.sync_style, i as i32, *t);
                        }
                    });
                kit::cap(ui, match self.s.sync_style.clamp(0, 2) {
                0 => "Цвет каждой клавиши берётся из кадра GIF. Нужен USB.",
                1 => "Волна цвета от экрана. Нужен USB.",
                _ => "Выбранный эффект перекрашивается в главный цвет кадра. Работает и по радио.",
            });
                if self.scr_frames.len() < 2 {
                    kit::cap(ui, "Выберите GIF в разделе «Экран».");
                }
            }

            ui.add_space(8.);
            kit::cap(ui, "Направление");
            let dirs = [
                "Вариант 1 (по умолчанию)",
                "Вариант 2",
                "Вариант 3",
                "Вариант 4",
            ];
            let w = ui.available_width();
            egui::ComboBox::from_id_salt("kb_dir")
                .selected_text(dirs[self.s.direction.clamp(0, 3) as usize])
                .width(w)
                .show_ui(ui, |ui| {
                    for (i, d) in dirs.iter().enumerate() {
                        ui.selectable_value(&mut self.s.direction, i as i32, *d);
                    }
                });

            ui.add_space(20.0);
            let ready = ks.connected();
            let demo_text = if self.demo.is_some() {
                "Остановить"
            } else {
                "Перебрать эффекты"
            };
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new(demo_text).min_size(egui::vec2(104.0, 38.0)),
                )
                .on_hover_text("Показать по очереди эффекты с плавной волной, по 4 секунды каждый")
                .clicked()
            {
                if self.demo.is_some() {
                    self.demo = None;
                    self.msg = "Проверка остановлена.".into();
                } else {
                    let now = std::time::Instant::now();
                    self.demo = Some((0, now.checked_sub(Duration::from_secs(10)).unwrap_or(now)));
                }
            }
            if ks.connected() && ui.small_button("Переподключить клавиатуру").clicked()
            {
                self.kb.reconnect();
            }
        });
        if let Some(n) = &ks.note {
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(egui::RichText::new(n.clone()).size(12.5).color(theme::BAD))
                    .wrap(),
            );
        }
    }

    /// Смена эффекта в списке: «Радуга» сама у «Разноцветного» и «Спектра» (OnEffectChanged в C#).
    fn on_effect_changed(&mut self) {
        if matches!(protocol::effect_mode(self.s.effect), 6 | 8) {
            self.s.rainbow = true;
            self.rainbow_auto = true;
        } else if self.rainbow_auto {
            self.s.rainbow = false;
            self.rainbow_auto = false;
        }
    }

    /// «Подобрать» (OnEffectDemo): эффекты с плавной волной по 4 секунды; звать каждый кадр.
    fn tick_demo(&mut self, ctx: &egui::Context) {
        const CANDIDATES: [i32; 8] = [9, 16, 10, 18, 12, 15, 17, 19];
        let Some((step, at)) = self.demo else { return };
        if at.elapsed() >= Duration::from_secs(4) {
            let next = if self.s.effect == CANDIDATES[step.min(7)]
                && at.elapsed() < Duration::from_secs(9)
            {
                step + 1
            } else {
                step
            };
            if next >= CANDIDATES.len() {
                self.demo = None;
                self.msg = "Проверка закончена. Выберите эффект, который понравился.".into();
                return;
            }
            self.s.effect = CANDIDATES[next];
            self.on_effect_changed();
            self.msg = format!(
                "Проверка: «{}» — 4 секунды. Нажмите «Остановить», чтобы оставить этот эффект.",
                protocol::effect_name(self.s.effect)
            );
            self.demo = Some((next, std::time::Instant::now()));
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    /// «Раскраска» (KbdPaintPanel): схема, «в реальном времени», кисть, наборы, анимация.
    fn ui_paint(&mut self, ui: &mut egui::Ui, ks: &rigcontrol_core::kb_light::KbState) {
        kit::card().inner_margin(egui::Margin::same(14.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mirror = self.s.paint_mirror && ks.connected();
            self.painter.canvas(ui, &mut self.s, mirror);
            ui.add_space(14.0);
            ui.horizontal_top(|ui| {
                kit::toggle(ui, &mut self.s.paint_mirror, "");
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("Подсветка в реальном времени").font(kit::semibold(13.0)).color(theme::TEXT));
                    kit::cap(ui, "На схеме — текущие цвета клавиатуры. Во время рисования показывается ваша раскраска.");
                    if self.s.paint_mirror {
                        if let Some(h) = KeyPainter::mirror_hint() {
                            kit::cap(ui, h);
                        }
                    }
                });
            });
        });
        ui.add_space(14.0);
        // 14 — отступ между карточками, ещё по 10 egui добавляет сам с двух сторон.
        let half = ((ui.available_width() - 34.0) / 2.0).max(300.0);
        let mut brush = self.painter.brush;
        let mut apply = false;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(half);
                kit::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    kit::h2(ui, "Кисть");
                    kit::cap(ui, "ЛКМ — красить · Shift — стереть · ПКМ — пипетка");
                    ui.add_space(10.0);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(150.0);
                            rigcontrol_core::color_wheel::color_wheel(
                                ui,
                                "kb_paint_wheel",
                                &mut brush,
                                150.0,
                            );
                        });
                        ui.add_space(16.0);
                        ui.vertical(|ui| {
                            swatches(ui, &mut brush);
                            ui.add_space(6.0);
                            hex_row(ui, "kb_paint_hex", &mut self.paint_text, &mut brush);
                        });
                    });
                });
            });
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.set_width(half);
                kit::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    kit::h2(ui, "Готовые раскраски");
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        for (i, (name, _)) in keypaint::PRESETS.iter().enumerate() {
                            if ui.button(*name).clicked() {
                                self.painter.preset(i, &mut self.s);
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Залить всё").clicked() {
                            self.painter.fill_all(&mut self.s);
                        }
                        if ui.button("Очистить").clicked() {
                            self.painter.clear(&mut self.s);
                        }
                        if ui
                            .add_enabled(self.painter.can_undo(), egui::Button::new("Отменить"))
                            .clicked()
                        {
                            self.painter.undo(&mut self.s);
                        }
                    });
                    ui.add_space(18.0);
                    kit::h2(ui, "Анимация");
                    ui.add_space(8.0);
                    let w = ui.available_width();
                    let anim = self
                        .s
                        .paint_anim
                        .clamp(0, keypaint::ANIMATIONS.len() as i32 - 1);
                    egui::ComboBox::from_id_salt("kb_paint_anim")
                        .selected_text(keypaint::ANIMATIONS[anim as usize])
                        .width(w)
                        .show_ui(ui, |ui| {
                            for (i, n) in keypaint::ANIMATIONS.iter().enumerate() {
                                ui.selectable_value(&mut self.s.paint_anim, i as i32, *n);
                            }
                        });
                    ui.add_space(10.0);
                    kit::cap(ui, format!("Скорость: {}", self.s.paint_speed));
                    let sw = ui.available_width();
                    ui.spacing_mut().slider_width = sw;
                    ui.add(egui::Slider::new(&mut self.s.paint_speed, 0..=5).show_value(false));
                    kit::cap(ui, "Анимация — только по кабелю.");
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        let b = kit::primary_button("Применить раскраску");
                        if ui
                            .add_enabled(ks.connected(), b)
                            .on_hover_text("Включить на клавиатуре «Свою раскраску»")
                            .clicked()
                        {
                            apply = true;
                        }
                        kit::cap(
                            ui,
                            format!(
                                "Закрашено {} из {}",
                                self.painter.count(),
                                keypaint::KEYS.len()
                            ),
                        );
                    });
                });
            });
        });
        if brush != self.painter.brush {
            self.painter.set_brush(brush, &mut self.s);
        }
        if apply {
            if let Some(i) = protocol::effect_index(rigcontrol_core::effects::PAINT) {
                if self.s.effect != i {
                    self.s.effect = i;
                    self.on_effect_changed();
                }
            }
            self.save();
            self.kb.apply_now(&self.s);
        }
    }

    fn scr_load(&mut self) {
        let path = self.scr_path.trim().trim_matches('"').to_string();
        if path.is_empty() {
            return;
        }
        let max = self.s.max_frames.max(0) as usize;
        match screen::load(std::path::Path::new(&path), self.s.crop, max) {
            Ok(f) => {
                self.scr_frames = f;
                self.scr_t0 = std::time::Instant::now();
                self.s.last_image = Some(path);
            }
            Err(e) => {
                self.scr_frames.clear();
                self.msg = format!("Экран: {e}");
            }
        }
        self.scr_tex = None;
    }

    /// «Экран» (левая колонка): предпросмотр 128×128, выбор файла, кадр, число кадров, заливка, часы.
    fn ui_screen(&mut self, ui: &mut egui::Ui, ks: &rigcontrol_core::kb_light::KbState) {
        // Картинка экрана — при первом входе на страницу, а не при запуске программы.
        if !self.scr_loaded {
            self.scr_loaded = true;
            if !self.scr_path.is_empty() {
                self.scr_load();
            }
        }
        kit::section(ui, "Экранчик клавиатуры", "Перетащите в окно картинку или гифку");
        let dropped = ui
            .ctx()
            .input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(p) = dropped {
            self.scr_path = p.display().to_string();
            self.scr_load();
        }

        // Предпросмотр экрана клавиатуры.
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 176.0),
            egui::Sense::hover(),
        );
        let frame = egui::Rect::from_center_size(rect.center(), egui::vec2(176.0, 176.0));
        ui.painter().rect(
            frame,
            10.0,
            egui::Color32::BLACK,
            egui::Stroke::new(3.0_f32, theme::LINE),
        );
        let img_rect = egui::Rect::from_center_size(frame.center(), egui::vec2(156.0, 156.0));
        if !self.scr_frames.is_empty() {
            let t = self.scr_t0.elapsed().as_millis() as u64;
            let idx = screen_upload::frame_at(&self.scr_frames, t).min(self.scr_frames.len() - 1);
            if self.scr_tex.is_none() || idx != self.scr_idx {
                let n = protocol::SCREEN_SIZE;
                let rgb = screen_upload::rgb565_to_rgb(&self.scr_frames[idx].rgb565);
                if rgb.len() == n * n * 3 {
                    let img = egui::ColorImage::from_rgb([n, n], &rgb);
                    match &mut self.scr_tex {
                        Some(tex) => tex.set(img, egui::TextureOptions::NEAREST),
                        None => {
                            self.scr_tex = Some(ui.ctx().load_texture(
                                "kb-screen",
                                img,
                                egui::TextureOptions::NEAREST,
                            ))
                        }
                    }
                }
                self.scr_idx = idx;
            }
            if let Some(tex) = &self.scr_tex {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter()
                    .image(tex.id(), img_rect, uv, egui::Color32::WHITE);
            }
            if self.scr_frames.len() > 1 {
                ui.ctx().request_repaint_after(Duration::from_millis(20));
            }
        } else {
            ui.painter().text(
                img_rect.center(),
                egui::Align2::CENTER_CENTER,
                "128 × 128",
                egui::FontId::proportional(13.0),
                theme::MUTED,
            );
        }
        ui.add_space(10.0);
        let busy = self.scr_upload.as_ref().is_some_and(|u| u.running());
        let w = ui.available_width();
        ui.add_space(12.0);
        if ui
            .add_enabled(
                !busy,
                egui::Button::new(if self.scr_frames.is_empty() {
                    "Выбрать изображение или GIF"
                } else {
                    "Заменить изображение"
                })
                .min_size(egui::vec2(w, 34.0)),
            )
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter(
                    "Картинки и гифки",
                    PICTURES,
                )
                .pick_file()
            {
                self.scr_path = p.display().to_string();
                self.scr_load();
            }
        }

        if !self.scr_frames.is_empty() {
            ui.collapsing("Кадрирование и анимация", |ui| {
                let mut reload = false;
                kit::cap(ui, "Кадр");
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("kb_fit")
                        .selected_text(if self.s.crop {
                            "Обрезать по краям"
                        } else {
                            "Вписать целиком"
                        })
                        .width(w)
                        .show_ui(ui, |ui| {
                            reload |= ui
                                .selectable_value(&mut self.s.crop, true, "Обрезать по краям")
                                .changed();
                            reload |= ui
                                .selectable_value(&mut self.s.crop, false, "Вписать целиком")
                                .changed();
                        });
                });
                ui.add_space(12.0);
                if self.scr_frames.len() > 1 || self.s.max_frames != 0 {
                    kit::cap(ui, "Кадров в GIF");
                    let counts = [
                        (0, "Все"),
                        (60, "не больше 60"),
                        (40, "не больше 40"),
                        (20, "не больше 20"),
                        (10, "не больше 10"),
                    ];
                    let cur = counts
                        .iter()
                        .find(|c| c.0 == self.s.max_frames)
                        .map(|c| c.1)
                        .unwrap_or("Все");
                    ui.add_enabled_ui(!busy, |ui| {
                        egui::ComboBox::from_id_salt("kb_frames")
                            .selected_text(cur)
                            .width(w)
                            .show_ui(ui, |ui| {
                                for (v, t) in counts {
                                    reload |=
                                        ui.selectable_value(&mut self.s.max_frames, v, t).changed();
                                }
                            });
                    });
                }
                if reload {
                    self.scr_load();
                }
            });
        }

        // Заливка и итог (UploadProgress).
        if let Some(u) = &self.scr_upload {
            match u.state() {
                UploadState::Running { done, total } => {
                    ui.add_space(14.0);
                    let f = if total == 0 {
                        0.0
                    } else {
                        done as f32 / total as f32
                    };
                    ui.add(
                        egui::ProgressBar::new(f)
                            .text(format!("{done}/{total} — не отключайте клавиатуру")),
                    );
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                UploadState::Done(m) if !self.scr_reported => {
                    self.scr_reported = true;
                    self.msg = m;
                }
                UploadState::Failed(e) if !self.scr_reported => {
                    self.scr_reported = true;
                    self.msg = format!("Экран: {e}");
                }
                _ => {}
            }
        }
        ui.add_space(14.0);
        let can_upload = !busy && ks.wired() && !self.scr_frames.is_empty();
        let upload = egui::Button::new(
            egui::RichText::new("Отправить на экран")
                .font(kit::semibold(14.0))
                .color(egui::Color32::BLACK),
        )
        .fill(theme::TEXT)
        .min_size(egui::vec2(w, 40.0));
        if can_upload && ui.add(upload).clicked() {
            self.scr_reported = false;
            // Как OnUpload в C#: поток подсветки стоит, пока идёт заливка (один канал USB на двоих).
            self.kb.pause_for_upload();
            self.scr_upload = Some(ScreenUpload::start(
                self.scr_frames.clone(),
                self.kb.upload_finished(),
            ));
        }
        if !ks.wired() {
            kit::cap(ui, "Для загрузки на экран подключите USB.");
        }
        if !busy && ks.connected() && ui.link("Синхронизировать часы").clicked()
        {
            self.kb.sync_time();
        }
    }

    /// «Подсветка СЖО» — PageArgb: живой предпросмотр цепочки вентиляторов (тот же движок эффектов, что
    /// шлёт кадры на AURA), карточки режимов с маленькими анимированными кольцами, настройки на стекле.
    /// «Подсветка СЖО» — PageArgb: настоящая картинка СЖО, на которой светодиоды горят тем же кадром,
    /// что уходит на AURA (тот же argb::Renderer), карточки режимов с вентилятором в этом режиме, настройки.
    fn ui_argb(&mut self, ui: &mut egui::Ui) {
        use rigcontrol_core::led_art::Art;
        use rigcontrol_core::service::{argb_config, argb_mode_from_settings};
        let time = ui.input(|i| i.time);
        // Оживляем картинку, только когда подсветкой управляет программа.
        liquid::next_frame(ui.ctx(), if self.s.argb_mode > 1 { 33 } else { 500 });
        self.sync_colors();
        let cpu_temp = rigcontrol_core::telemetry::live().and_then(|s| s.cpu_temp);
        let temp = cpu_temp.unwrap_or(f64::NAN);
        // Как видно глазу (Preview в C#): мощность светодиодов с поправкой на гамму.
        let bri = (rigcontrol_core::argb::led_brightness(self.s.argb_brightness) as f32 / 100.0)
            .powf(1.0 / 2.2);
        let leds = self
            .s
            .argb_leds
            .clamp(1, rigcontrol_core::argb::MAX_LEDS as i32) as usize;
        let fans = self.s.argb_fans.clamp(1, 6) as usize;
        let managed = argb_mode_from_settings(self.s.argb_mode);
        let mut frame = vec![0u8; leds * 3];
        if let Some(m) = managed {
            self.argb_hero
                .render(&argb_config(&self.s, m), time, temp, &mut frame);
        }

        // ── «Сейчас горит»: СЖО целиком ──
        kit::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let status = self.svc_status("ARGB").unwrap_or_default();
            let mode_name = ARGB_MODES
                .iter()
                .find(|m| m.0 == self.s.argb_mode)
                .map(|m| m.1)
                .unwrap_or("?");
            ui.horizontal(|ui| {
                kit::h2(ui, "Режим подсветки");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok =
                        managed.is_some() && !status.is_empty() && !status.starts_with("нет связи");
                    let line = if managed.is_none() {
                        "Не управляется: подсветкой занимается плата или Armoury Crate".to_string()
                    } else if status.is_empty() {
                        "Ищу контроллер AURA…".to_string()
                    } else {
                        if ok {
                            "ASUS AURA подключена".to_owned()
                        } else {
                            kit::ellipsize(&status, 44)
                        }
                    };
                    if !ok
                        && managed.is_some()
                        && ui
                            .button("Найти заново")
                            .on_hover_text("Переподключиться к контроллеру ASUS Aura")
                            .clicked()
                    {
                        self.restart(false);
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(line).size(12.5).color(theme::MUTED))
                        .on_hover_text(&status);
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
                    kit::status_dot(ui.painter(), dot.center(), 4.0, ok);
                });
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for &(v, name) in ARGB_MODES {
                    if pill(ui, name, self.s.argb_mode == v)
                        .on_hover_text(argb_hint(v))
                        .clicked()
                    {
                        self.s.argb_mode = v;
                    }
                }
            });
            ui.add_space(4.0);
            kit::cap(ui, format!("{mode_name}: {}", argb_hint(self.s.argb_mode)));
            ui.add_space(8.0);
            let w = ui.available_width();
            let (area, _) = ui.allocate_exact_size(
                egui::vec2(w, (w * 0.26).clamp(164.0, 236.0)),
                egui::Sense::hover(),
            );
            let lit = if managed.is_some() {
                Some(frame.as_slice())
            } else {
                None
            };
            self.led_art
                .paint(ui, area, Art::Cooler, lit, leds, fans, bri, None);
        });
        ui.add_space(10.);
        kit::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.collapsing("Служба ASUS и подключение", |ui| {
            if managed.is_some() && ui.button("Найти контроллер заново").clicked()
            {
                self.restart(false);
            }
            self.ui_armoury(ui);
            });
        });
        ui.add_space(12.);
        // ── Настройки режима ──
        let mode = self.s.argb_mode;
        if mode == 0 {
            return;
        }
        let board = self.s.argb_board_effect;
        let uses_color = matches!(mode, 2 | 3 | 5 | 6);
        let uses_speed = !board && matches!(mode, 3..=6);
        let hint = argb_mode_hint(mode);
        if !hint.is_empty() {
            kit::cap(ui, hint);
            ui.add_space(12.0);
        }
        let total = ui.available_width();
        let left_w = ((total - 18.0) / 2.0).max(300.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                kit::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    kit::h2(ui, "Настройки режима");
                    ui.add_space(10.0);
                    if mode == 5 {
                        kit::toggle(ui, &mut self.s.argb_rainbow, "Радуга")
                            .on_hover_text("Выключите — волна пойдёт тремя своими цветами, они плавно смешаются без тёмных провалов.");
                        ui.add_space(8.0);
                    }
                    let palette = mode == 5 && !self.s.argb_rainbow;
                    if uses_color && !(mode == 5 && self.s.argb_rainbow) {
                        kit::cap(ui, if palette { "Цвета волны" } else { "Цвет" });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let n = if palette { 3 } else { 1 };
                            for (k, color) in self.argb_colors.iter_mut().enumerate().take(n) {
                                rigcontrol_core::color_wheel::wheel_button(ui, ("argb", k), color);
                                ui.add_space(6.0);
                            }
                        });
                        ui.add_space(6.0);
                        swatches(ui, &mut self.argb_colors[0]);
                        if palette {
                            kit::cap(ui, "Палитра меняет первый цвет; второй и третий — кругом.");
                        }
                        ui.add_space(12.0);
                    }
                    if mode != 1 {
                        ui.spacing_mut().slider_width = ui.available_width();
                        let b = self.s.argb_brightness;
                        kit::cap(ui, if b == 0 { "Яркость: выключено".to_string() } else { format!("Яркость: {b} %") });
                        ui.add(egui::Slider::new(&mut self.s.argb_brightness, 0..=100).show_value(false));
                        ui.add_space(10.0);
                    }
                    if uses_speed {
                        kit::cap(ui, "Скорость");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for v in 1..=5 {
                                if pill(ui, &v.to_string(), self.s.argb_speed == v).clicked() {
                                    self.s.argb_speed = v;
                                }
                            }
                        });
                        ui.add_space(10.0);
                    }
                    match mode {
                        1 => kit::cap(ui, "Все светодиоды погашены."),
                        7 => {
                            let t = cpu_temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "нет датчика".into());
                            kit::cap(ui, format!("CPU сейчас: {t}."))
                        }
                        8 => kit::cap(ui, "Цвета и скорость берутся у эффекта клавиатуры."),
                        _ => ui.label(""),
                    };
                });
            });
            ui.add_space(18.0);
            ui.vertical(|ui| {
                // 18 — отступ между карточками, ещё по 10 egui добавляет сам с двух сторон.
                ui.set_width((total - left_w - 38.0).max(260.0));
                kit::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.collapsing("Настроить разъёмы ARGB", |ui|{
                    ui.add_space(10.0);
                    kit::cap(ui, "Способ");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if pill(ui, "Программа", !self.s.argb_board_effect).clicked() {
                            self.s.argb_board_effect = false;
                        }
                        if pill(ui, "Эффект платы", self.s.argb_board_effect).clicked() {
                            self.s.argb_board_effect = true;
                        }
                    });
                    kit::cap(ui, if self.s.argb_board_effect {
                        "Эффект крутит сам контроллер платы — работает и после выхода из программы, но только простые: цвет, дыхание, смена цветов, радуга. Скорость не настраивается."
                    } else {
                        "Каждый кадр рисует программа (до 80 в секунду): работают все эффекты, пока RigControl запущена."
                    });
                    ui.add_space(10.0);
                    kit::cap(ui, "Вентиляторов в цепочке");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for v in 1..=6 {
                            if pill(ui, &v.to_string(), self.s.argb_fans == v).clicked() {
                                self.s.argb_fans = v;
                            }
                        }
                    });
                    ui.add_space(10.0);
                    kit::cap(ui, format!("Светодиодов на разъёме: {}", self.s.argb_leds));
                    ui.add(egui::Slider::new(&mut self.s.argb_leds, 1..=rigcontrol_core::argb::MAX_LEDS as i32).show_value(false));
                    ui.add_space(10.0);
                    kit::cap(ui, "Разъём ARGB на плате");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // Сколько разъёмов у платы — по ответу контроллера (пока не нашли — три, как у AURA).
                        let headers = self.svc_status("ARGB·разъёмы").and_then(|x| x.parse::<i32>().ok()).unwrap_or(3).clamp(1, 8);
                        for v in 0..=headers {
                            let t = if v == 0 { "Все".to_string() } else { format!("ARGB {v}") };
                            if pill(ui, &t, self.s.argb_target == v).clicked() {
                                self.s.argb_target = v;
                            }
                        }
                    });
                });
            });
        });
        });
        if mode == 8 {
            ui.add_space(16.0);
            kit::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.collapsing("Точная настройка скорости", |ui| {
                    self.ui_effect_rate(ui)
                });
            });
        }
    }

    // Обрабатываем ответ и после перехода на другую вкладку.
    fn poll_armoury(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.armoury_op {
            match rx.try_recv() {
                Ok((start, result)) => {
                    self.armoury_op = None;
                    self.armoury_at = None;
                    match result {
                        Ok(()) => {
                            self.s.armoury_stopped = !start;
                            self.armoury_state = Some(Ok(if start {
                                AuraState::Running
                            } else {
                                AuraState::Stopped
                            }));
                            self.msg = if start {
                                "Подсветка ASUS запущена."
                            } else {
                                "Служба подсветки ASUS остановлена."
                            }
                            .into();
                            self.save();
                            if !start {
                                self.restart(false);
                            }
                        }
                        Err(e) => self.msg = format!("LightingService — {e}"),
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.armoury_op = None;
                    self.msg = "Нет ответа от службы подсветки ASUS".into();
                }
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if let Some(rx) = &self.armoury_rx {
            match rx.try_recv() {
                Ok(v) => {
                    self.armoury_state = Some(v);
                    self.armoury_rx = None;
                }
                Err(TryRecvError::Disconnected) => self.armoury_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.tab == Tab::Argb
            && self.armoury_rx.is_none()
            && self
                .armoury_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.armoury_at = Some(std::time::Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(armoury::state());
            });
            self.armoury_rx = Some(rx);
        }
    }

    fn ui_armoury(&mut self, ui: &mut egui::Ui) {
        use rigcontrol_core::service::argb_mode_from_settings;
        let managed = argb_mode_from_settings(self.s.argb_mode).is_some();
        let busy = self.armoury_op.is_some();
        kit::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            kit::h2(ui, "ASUS Aura Sync");
            ui.add_enabled_ui(!busy, |ui| {
                kit::toggle(ui, &mut self.s.auto_stop_aura, "Автоматически останавливать LightingService");
            });
            kit::cap(ui, "Когда RigControl управляет подсветкой AURA, он останавливает службу подсветки ASUS. Тип запуска Windows сохраняется.");
            let state = match &self.armoury_state {
                Some(Ok(state)) => *state,
                Some(Err(e)) => { ui.colored_label(kit::BAD, e); return; }
                None => { ui.spinner(); return; }
            };
            let auto = managed && self.s.auto_stop_aura;
            let changing = self.applied.as_ref().is_none_or(|s|
                s.auto_stop_aura != self.s.auto_stop_aura || s.argb_mode != self.s.argb_mode);
            ui.horizontal_wrapped(|ui| {
                let line = match state {
                    AuraState::Missing => "Служба не установлена",
                    AuraState::Pending => "Служба меняет состояние…",
                    AuraState::Stopped => "Служба остановлена",
                    AuraState::Running => "Служба работает",
                };
                ui.label(line);
                if busy || changing { ui.spinner(); return; }
                if !auto && matches!(state, AuraState::Running | AuraState::Stopped) {
                    let start = state == AuraState::Stopped;
                    if ui.button(if start { "Запустить службу" } else { "Остановить службу" }).clicked() {
                        self.armoury_rx = None;
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || { let _ = tx.send((start, armoury::change(start))); });
                        self.armoury_op = Some(rx);
                    }
                }
            });
            if auto {
                if let Some(text) = self.svc_status("LightingService").filter(|s| !s.is_empty()) {
                    ui.colored_label(if text.starts_with("Не удалось") { kit::BAD } else { kit::GOOD }, text);
                }
            } else if !managed {
                kit::cap(ui, "Режим «Не управлять» оставляет службу ASUS без изменений.");
            }
        });
        ui.add_space(16.0);
    }

    /// Подгонка скорости: вентиляторы повторяют эффект прошивки клавиатуры и должны идти в такт.
    /// Как в C# (MainWindow.Argb.cs): ручной множитель или замер «старт → круг → … → готово».
    fn ui_effect_rate(&mut self, ui: &mut egui::Ui) {
        use rigcontrol_core::light_mirror as lm;
        ui.label(egui::RichText::new("Скорость эффекта клавиатуры на вентиляторах").strong());
        let Some((mode, speed)) = lm::active_effect() else {
            ui.label("На клавиатуре сейчас не встроенный эффект (или программа его ещё не выставляла) — подгонять нечего.");
            self.cal_start = None;
            return;
        };
        ui.label(format!("Эффект прошивки №{mode}, скорость {speed}"));
        let mut rate = lm::rate_of(mode, speed);
        let old = rate;
        ui.horizontal(|ui| {
            ui.label("Множитель");
            ui.add(
                egui::DragValue::new(&mut rate)
                    .speed(0.005)
                    .range(0.1..=10.0)
                    .fixed_decimals(3),
            );
            if ui.button("Сбросить").clicked() {
                rate = if mode == 16 { 0.92 } else { 1.0 };
            }
        });
        if (rate - old).abs() > 1e-6 {
            lm::set_rate(mode, speed, rate);
            self.save_rates();
        }
        if !lm::can_calibrate(mode) {
            ui.label("Этот эффект не повторяется сам — замерять нечего.");
            return;
        }
        ui.label("Замер: нажмите «Старт», когда на клавиатуре начинается круг («Спектр» — когда она синяя), «Круг» — на каждом повторе, потом «Готово».");
        ui.horizontal(|ui| match self.cal_start {
            None => {
                if ui.button("Старт").clicked() {
                    self.cal_start = Some(std::time::Instant::now());
                    self.cal_circles = 0;
                    if mode == 8 {
                        lm::restart_effect_clock();
                    }
                }
            }
            Some(t0) => {
                let secs = t0.elapsed().as_secs_f64();
                ui.label(format!("{secs:.1} с, кругов: {}", self.cal_circles));
                if ui.button("Круг").clicked() {
                    self.cal_circles += 1;
                }
                if ui.button("Готово").clicked() {
                    self.cal_start = None;
                    self.msg = match lm::calibrate(secs, self.cal_circles) {
                        Some(r) => {
                            self.save_rates();
                            format!("Множитель скорости: {r:.3}")
                        }
                        None => {
                            "Замер не засчитан: нужен хотя бы один круг длиннее полсекунды".into()
                        }
                    };
                }
                if ui.button("Отмена").clicked() {
                    self.cal_start = None;
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
        });
        if ui.button("Сбросить все подгонки").clicked() {
            lm::set_rates(None);
            self.save_rates();
        }
    }

    /// Подгонки скорости — в settings.json (EffectRates), как в C#.
    fn save_rates(&mut self) {
        let rates = rigcontrol_core::light_mirror::rates();
        self.s.effect_rates = if rates.is_empty() { None } else { Some(rates) };
        if let Err(e) = self.s.save() {
            self.msg = format!("Не удалось сохранить настройки: {e}");
        }
    }

    /// «Экран помпы» — PagePump из MainWindow.xaml: статус и кнопки, режим, редактор сцены,
    /// темы с картинками, фон, вывод на экран (частота, поворот, размер), диагностика, сброс USB.
    fn ui_pump(&mut self, ui: &mut egui::Ui) {
        let time = ui.input(|i| i.time);
        // Сброс USB закончился — подключаемся заново.
        let done = self.pump_reset.as_ref().map(|rx| rx.try_recv());
        if let Some(done) = done {
            let done = match done {
                Ok(r) => Ok(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Ok(Err("поток сброса остановился".to_string()))
                }
                Err(e) => Err(e),
            };
            if let Ok(r) = done {
                self.pump_reset = None;
                self.pump_off = false;
                self.restart(false);
                self.msg = match r {
                    Ok(()) => "USB экрана сброшен, подключаюсь заново.".into(),
                    Err(e) => format!("Не удалось сбросить USB экрана: {e}"),
                };
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        }
        let status = self.svc_status("Помпа").unwrap_or_default();
        let diag = self.svc_status("Помпа·диагностика").unwrap_or_default();
        let resetting = self.pump_reset.is_some();
        let (title, detail, ok) = if resetting {
            (
                "Сбрасываю USB экрана…".to_string(),
                "Windows переподключает помпу, это около 5 секунд.".to_string(),
                false,
            )
        } else if self.pump_off {
            (
                "Экран остановлен".to_string(),
                "Нажмите «Запустить», чтобы выводить сцену на помпу.".to_string(),
                false,
            )
        } else if status.starts_with("нет связи") {
            ("Помпа не найдена".to_string(), status.clone(), false)
        } else if status.is_empty() {
            ("Ищу помпу…".to_string(), String::new(), false)
        } else {
            ("Экран работает".to_string(), status.clone(), true)
        };

        // ── Шапка: состояние и кнопки ──
        kit::card().inner_margin(egui::Margin::symmetric(18.0, 14.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                if resetting {
                    let a = (time * 3.0).sin() as f32 * 0.5 + 0.5;
                    ui.painter().circle_filled(dot.center(), 5.0, kit::lerp_color(theme::MUTED, theme::TEXT, a));
                } else {
                    kit::status_dot(ui.painter(), dot.center(), 5.0, ok);
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(title).font(kit::semibold(15.0)).color(theme::TEXT));
                    if !detail.is_empty() {
                        ui.label(egui::RichText::new(kit::ellipsize(&detail, ((ui.available_width() - 260.0) / 6.8).max(20.0) as usize)).size(12.0).color(theme::MUTED));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!resetting, |ui| {
                        ui.menu_button("Подключение",|ui|{
                        if ui.button("Сбросить USB экрана")
                            .on_hover_text("Удалить устройство экрана и пересканировать USB, чтобы Windows подняла его заново (как в C#-версии). Помогает, когда помпа зависла на логотипе.")
                            .clicked()
                        {
                            if let Some(s) = self.svc.take() {
                                s.stop();
                            }
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let _ = tx.send(rigcontrol_core::service::reset_pump_usb());
                            });
                            self.pump_reset = Some(rx);
                        }
                        if ui.button("Найти помпу заново").clicked() {
                            self.pump_off = false;
                            self.restart(false);
                        }
                        });
                        let label = if self.pump_off { "Запустить" } else { "Остановить" };
                        if ui.add(egui::Button::new(egui::RichText::new(label).font(kit::semibold(13.0)))).clicked() {
                            self.pump_off = !self.pump_off;
                            self.restart(false);
                        }
                    });
                });
            });
        });
        ui.add_space(14.0);

        // ── Режим ──
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if pill(ui, "Редактор экрана", self.s.cooler_mode != 1).clicked() {
                self.s.cooler_mode = 0;
            }
            if pill(ui, "Картинка или гифка", self.s.cooler_mode == 1).clicked() {
                self.s.cooler_mode = 1;
            }
        });
        ui.add_space(14.0);

        let total = ui.available_width();
        let side = 330.0_f32.min(total * 0.42);
        let gap = 16.0;
        let main = (total - side - gap).max(320.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(main);
                kit::card()
                    .inner_margin(egui::Margin::same(18.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if self.s.cooler_mode == 1 {
                            self.ui_pump_image(ui);
                        } else {
                            kit::h2(ui, "Редактор экрана");
                            ui.add_space(6.0);
                            self.editor.show(ui, &mut self.s);
                        }
                    });
            });
            ui.vertical(|ui| {
                ui.set_width(side);
                if self.s.cooler_mode != 1 {
                    kit::card()
                        .inner_margin(egui::Margin::same(16.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            kit::h2(ui, "Темы");
                            ui.add_space(6.0);
                            self.ui_pump_themes(ui);
                        });
                    ui.add_space(12.0);
                    kit::card()
                        .inner_margin(egui::Margin::same(16.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            kit::h2(ui, "Фон");
                            ui.add_space(6.0);
                            self.ui_pump_background(ui);
                        });
                    ui.add_space(12.0);
                }
                kit::card()
                    .inner_margin(egui::Margin::same(16.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.collapsing("Частота и поворот экрана", |ui| {
                            self.ui_pump_output(ui, &diag)
                        });
                    });
            });
        });
    }

    /// Режим «Картинка или гифка»: выбор файла и предпросмотр (кадры идут как на помпе).
    fn ui_pump_image(&mut self, ui: &mut egui::Ui) {
        kit::h2(ui, "Картинка или гифка");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Выбрать картинку или гифку…").clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(
                        "Картинки и гифки",
                        PICTURES,
                    )
                    .pick_file()
                {
                    self.s.cooler_image = Some(p.display().to_string());
                }
            }
            ui.label(muted_text(file_name(
                self.s.cooler_image.as_deref().unwrap_or(""),
            )));
        });
        kit::toggle(ui, &mut self.s.crop,
            "Обрезать под экран (иначе — вписать с полями)",
        );
        ui.add_space(8.0);
        let path = self.s.cooler_image.clone().unwrap_or_default();
        if path.trim().is_empty() {
            ui.label(muted_text(
                "Выберите картинку или гифку — она будет показываться на помпе вместо сцены.",
            ));
            return;
        }
        let key = format!("{path}|{}", self.s.crop);
        if self
            .pump_preview
            .as_ref()
            .map(|p| p.0 != key)
            .unwrap_or(true)
        {
            let frames =
                cooler::load_image(std::path::Path::new(&path), 320, 240, 0, self.s.crop, 60)
                    .unwrap_or_default();
            let ctx = ui.ctx().clone();
            let tex: Vec<(egui::TextureHandle, u64)> = frames
                .iter()
                .take(120)
                .enumerate()
                .map(|(n, f)| {
                    let c = egui::ColorImage::from_rgb(
                        [f.image.width() as usize, f.image.height() as usize],
                        f.image.as_raw(),
                    );
                    (
                        ctx.load_texture(format!("pump_img_{n}"), c, egui::TextureOptions::LINEAR),
                        u64::from(f.delay_ms.max(20)),
                    )
                })
                .collect();
            self.pump_preview = Some((key, tex, frames.len(), std::time::Instant::now()));
        }
        let Some((_, tex, count, t0)) = &self.pump_preview else {
            return;
        };
        if tex.is_empty() {
            ui.label(egui::RichText::new("Не удалось открыть файл.").color(theme::BAD));
            return;
        }
        let total: u64 = tex.iter().map(|t| t.1).sum();
        let mut idx = 0;
        if tex.len() > 1 {
            let mut t = t0.elapsed().as_millis() as u64 % total.max(1);
            for (n, f) in tex.iter().enumerate() {
                if t < f.1 {
                    idx = n;
                    break;
                }
                t -= f.1;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let w = ui.available_width().min(640.0);
        let size = egui::vec2(w, w * 0.75);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        egui::Image::from_texture(egui::load::SizedTexture::from_handle(&tex[idx].0))
            .rounding(10.0)
            .paint_at(ui, rect);
        ui.add_space(6.0);
        ui.label(muted_text(if *count > 1 {
            format!("Гифка: {count} кадр.")
        } else {
            "Картинка".to_string()
        }));
    }

    /// Плитки тем с картинкой темы (как ThemeList в C#). Щелчок — раскладка и фон темы целиком.
    fn ui_pump_themes(&mut self, ui: &mut egui::Ui) {
        let themes = lcdscene::all_themes();
        let current = self
            .s
            .cooler_theme
            .clone()
            .unwrap_or_else(|| lcdscene::default_theme().name.to_string());
        let gap = 8.0;
        let w = ((ui.available_width() - gap) / 2.0).floor();
        let mut picked = None;
        egui::Grid::new("pump_themes")
            .spacing([gap, gap])
            .show(ui, |ui| {
                for (n, t) in themes.iter().enumerate() {
                    let thumb = self.theme_thumb(ui.ctx(), t.image);
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(w, 54.0), egui::Sense::click());
                    let hover =
                        ui.ctx()
                            .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.15);
                    let p = ui.painter();
                    let top = lcdscene::parse_color(t.top).unwrap_or((20, 20, 26));
                    let bottom = lcdscene::parse_color(t.bottom).unwrap_or((5, 5, 8));
                    let light_top = 0.299 * f64::from(top.0)
                        + 0.587 * f64::from(top.1)
                        + 0.114 * f64::from(top.2)
                        > 150.0;
                    let rect = rect.shrink(1.0 - hover);
                    match &thumb {
                        Some(tex) => {
                            egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                                .rounding(8.0)
                                .paint_at(ui, rect);
                            kit::gradient_rounded(
                                p,
                                rect,
                                8.0,
                                egui::Color32::TRANSPARENT,
                                egui::Color32::from_black_alpha(150),
                            );
                        }
                        None => kit::gradient_rounded(
                            p,
                            rect,
                            8.0,
                            egui::Color32::from_rgb(top.0, top.1, top.2),
                            egui::Color32::from_rgb(bottom.0, bottom.1, bottom.2),
                        ),
                    }
                    let text_color = if thumb.is_none() && light_top {
                        egui::Color32::from_rgb(0x2B, 0x2B, 0x2B)
                    } else {
                        egui::Color32::WHITE
                    };
                    p.text(
                        rect.left_bottom() + egui::vec2(10.0, -8.0),
                        egui::Align2::LEFT_BOTTOM,
                        t.name,
                        kit::semibold(13.0),
                        text_color,
                    );
                    let sel = t.name.eq_ignore_ascii_case(&current);
                    let stroke = if sel {
                        egui::Stroke::new(2.0_f32, theme::TEXT)
                    } else {
                        egui::Stroke::new(
                            1.0_f32,
                            kit::lerp_color(theme::LINE, egui::Color32::from_gray(0x60), hover),
                        )
                    };
                    p.rect_stroke(rect, 8.0, stroke);
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        picked = Some(n);
                    }
                    if n % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        if let Some(n) = picked {
            self.editor.apply_theme(&mut self.s, &themes[n]);
        }
        ui.add_space(4.0);
        kit::cap(
            ui,
            "Тема меняет раскладку и фон целиком; потом всё можно поправить руками.",
        );
    }

    /// Миниатюра картинки темы (176×54) — один раз на тему.
    fn theme_thumb(
        &mut self,
        ctx: &egui::Context,
        image_name: Option<&'static str>,
    ) -> Option<egui::TextureHandle> {
        let name = image_name?;
        if let Some(t) = self.theme_thumbs.get(name) {
            return t.clone();
        }
        let tex = rigcontrol_core::pump_art::bytes(name)
            .and_then(|b| image::load_from_memory(b).ok())
            .map(|img| {
                let img = img
                    .resize_to_fill(176, 54, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let c = egui::ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    img.as_raw(),
                );
                ctx.load_texture(format!("theme_{name}"), c, egui::TextureOptions::LINEAR)
            });
        self.theme_thumbs.insert(name, tex.clone());
        tex
    }

    /// «Фон»: имя фона, цвета градиента (верх/низ), своя картинка, яркость.
    fn ui_pump_background(&mut self, ui: &mut egui::Ui) {
        let bg = self
            .s
            .cooler_background
            .clone()
            .filter(|p| !p.trim().is_empty());
        let name = match &bg {
            Some(p) if rigcontrol_core::pump_art::is_resource(p) => {
                format!("Тема «{}»", self.s.cooler_theme.clone().unwrap_or_default())
            }
            Some(p) => file_name(p),
            None => "Стандартный тёмный фон".to_string(),
        };
        ui.label(egui::RichText::new(name).color(theme::TEXT));
        ui.add_space(6.0);
        let theme_now = self
            .s
            .cooler_theme
            .as_deref()
            .and_then(lcdscene::find_theme)
            .unwrap_or_else(lcdscene::default_theme);
        ui.horizontal(|ui| {
            for (n, label) in [(0, "Верх"), (1, "Низ")] {
                let field = if n == 0 {
                    &mut self.s.cooler_bg_top
                } else {
                    &mut self.s.cooler_bg_bottom
                };
                let fallback = if n == 0 {
                    theme_now.top
                } else {
                    theme_now.bottom
                };
                let c = field
                    .as_deref()
                    .and_then(lcdscene::parse_color)
                    .or_else(|| lcdscene::parse_color(fallback))
                    .unwrap_or((16, 18, 26));
                let mut rgb3 = [c.0, c.1, c.2];
                ui.label(muted_text(label));
                if rigcontrol_core::color_wheel::wheel_button(ui, ("pump_bg", n), &mut rgb3) {
                    *field = Some(hex(rgb3));
                }
                ui.add_space(10.0);
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Выбрать картинку…").clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(
                        "Картинки и гифки",
                        PICTURES,
                    )
                    .pick_file()
                {
                    self.s.cooler_background = Some(p.display().to_string());
                }
            }
            if ui
                .add_enabled(bg.is_some(), egui::Button::new("Сброс"))
                .on_hover_text("Убрать картинку — останется градиент")
                .clicked()
            {
                self.s.cooler_background = None;
            }
        });
        ui.add_space(8.0);
        ui.label(muted_text(format!(
            "Яркость фона: {}%",
            self.s.cooler_brightness
        )));
        ui.add(egui::Slider::new(&mut self.s.cooler_brightness, 0..=100).show_value(false));
    }

    /// «Вывод на экран»: частота, поворот, размер экрана, диагностика.
    fn ui_pump_output(&mut self, ui: &mut egui::Ui, diag: &str) {
        self.s.cooler_fps = self.s.cooler_fps.clamp(1, 10);
        ui.label(muted_text(format!(
            "Частота: до {} кадр/с",
            self.s.cooler_fps
        )));
        ui.add(egui::Slider::new(&mut self.s.cooler_fps, 1..=10).show_value(false));
        ui.add_space(8.0);
        ui.label(muted_text("Поворот"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for r in [0, 90, 180, 270] {
                if pill(ui, &format!("{r}°"), self.s.cooler_rotation == r).clicked() {
                    self.s.cooler_rotation = r;
                }
            }
        });
        ui.add_space(8.0);
        ui.label(muted_text("Размер экрана"));
        const SIZES: [&str; 5] = [
            "Авто (по ответу помпы)",
            "320 × 320",
            "320 × 240",
            "240 × 320",
            "640 × 480",
        ];
        let mut size = self.s.cooler_size.clamp(0, 4) as usize;
        egui::ComboBox::from_id_salt("pump_size")
            .width(ui.available_width() - 8.0)
            .selected_text(SIZES[size])
            .show_ui(ui, |ui| {
                for (n, t) in SIZES.iter().enumerate() {
                    ui.selectable_value(&mut size, n, *t);
                }
            });
        self.s.cooler_size = size as i32;
        ui.add_space(10.0);
        kit::toggle(ui, &mut self.pump_diag, "Показать диагностику");
        if self.pump_diag {
            ui.add_space(4.0);
            let text = if diag.is_empty() {
                "Помпа не подключена.".to_string()
            } else {
                diag.to_string()
            };
            egui::Frame::none()
                .fill(theme::SURFACE)
                .rounding(6.0)
                .inner_margin(egui::Margin::same(8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .monospace()
                                .size(11.0)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                });
        }
    }

    fn ui_mouse(&mut self, ui: &mut egui::Ui) {
        if let Some(m) = self.mouse.ui(ui) {
            self.msg = m;
        }
    }

    /// «Настройки» — порт PageSettings из MainWindow.xaml.
    fn ui_app(&mut self, ui: &mut egui::Ui) {
        let gap = 16.0;
        ui.spacing_mut().item_spacing.x = gap;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            left_card(ui, |ui| {
                kit::section(ui, "Внешний вид", "Фон и анимация окна");
                self.app_look(ui);
            });
            ui.add_space(8.0);
            left_card(ui, |ui| {
                kit::section(ui, "Файлы", "Здесь лежат настройки и журналы — пригодятся, если что-то сломалось");
                if ui
                    .button("Открыть папку")
                    .on_hover_text(settings::file_path().display().to_string())
                    .clicked()
                {
                    let _ = std::process::Command::new("explorer")
                        .arg(settings::app_dir())
                        .spawn();
                }
            });
            let ui = &mut cols[1];
            left_card(ui, |ui| {
                kit::section(ui, "Запуск и работа в фоне", "Что делает программа без открытого окна");
                self.app_start(ui);
            });
            ui.add_space(8.0);
            left_card(ui, |ui| {
                kit::section(ui, concat!("RigControl ", env!("CARGO_PKG_VERSION")), &memory::label());
                kit::cap(ui, "Клавиатура, мышь, микрофон, помпа, вентиляторы и подсветка в одном окне, без родных программ.");
            });
        });
    }

    fn app_look(&mut self, ui: &mut egui::Ui) {
        if switch_row(ui,&mut self.s.motion,"3D-анимации и жидкое стекло","Наклон карточек за мышью, объёмные сердечки, блики и движение фона. В трее всё это останавливается.") {
            self.save();
        }
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Выбрать фон…").clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Картинки", PICTURES)
                    .pick_file()
                {
                    self.s.wallpaper = Some(p.display().to_string());
                }
            }
            if self.s.wallpaper.is_some() && ui.button("Вернуть Шоколу").clicked() {
                self.s.wallpaper = None;
            }
            if let Some(p) = &self.s.wallpaper {
                ui.label(muted_text(file_name(p)));
            }
        });
        kit::cap(ui, "Фон станет чёрно-белым, розовый цвет останется.");
    }

    fn app_start(&mut self, ui: &mut egui::Ui) {
        let mut a = self.autostart_on;
        if switch_row(
            ui,
            &mut a,
            "Запускать вместе с Windows",
            "Подсветка, помпа и вентиляторы заработают сразу после входа. Окно не откроется, будет только значок в трее.",
        ) {
            match autostart::set(a, "") {
                Ok(m) => self.msg = m,
                Err(e) => self.msg = e,
            }
            self.refresh_autostart();
        }
        if let Some(cmd) = &self.autostart_other {
            ui.label(egui::RichText::new(format!(
                "Сейчас вместе с Windows запускается другая программа: {cmd}. Включите переключатель, чтобы вместо неё запускалась эта."
            )).color(theme::BAD));
        }
        ui.add_space(12.0);
        if switch_row(
            ui,
            &mut self.s.close_to_tray,
            "Работать в фоне после закрытия окна",
            "Крестик прячет окно в трей. Двойной щелчок по значку вернёт его, «Выход» в меню значка закроет программу совсем.",
        ) {
            self.save();
        }
        if self.tray.is_none() {
            ui.label(muted_text("Значок недоступен. Крестик завершит программу."));
        }
        ui.add_space(12.0);
        // auto_output читается при запуске окна: Service::start_with(.., pump = auto_output).
        if switch_row(
            ui,
            &mut self.s.auto_output,
            "Включать экран помпы при запуске",
            "Выбранная тема появится на помпе сама.",
        ) {
            // Как OnSettingAutoOutput в C#: включили автовывод — сразу запускаем вывод.
            if self.s.auto_output {
                self.pump_off = false;
            }
            self.save();
        }
    }

    /// «Вентиляторы» — PageFans (MainWindow.Fans.cs + FanCurveEditor.cs) в виде «жидкого стекла»:
    /// работающие каналы — плитки с крутящимся вентилятором (скорость по оборотам, свечение по нагрузке),
    /// неподключённые — отдельно, компактно. Щелчок по плитке — настройки канала.
    fn ui_fans(&mut self, ui: &mut egui::Ui) {
        let st = self.fans.state();
        let dt = ui.input(|i| i.stable_dt.min(0.1));
        let mut save = false;
        // Щелчок по плитке в этом кадре — окошко настроек не закрываем как «щелчок мимо».
        let mut clicked_tile = false;

        let spinning = |f: &Fan| f.rpm.map(|r| r > 50.0).unwrap_or(false);
        let active: Vec<Fan> = st.fans.iter().filter(|f| spinning(f)).cloned().collect();
        let idle: Vec<Fan> = st.fans.iter().filter(|f| !spinning(f)).cloned().collect();
        liquid::next_frame(ui.ctx(), if active.is_empty() { 500 } else { 33 });

        // ── Плата и температура CPU ──
        kit::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    kit::nav_caption(ui, "Материнская плата");
                    let board = st.board.clone().unwrap_or_else(|| "Плата не определена".to_string());
                    ui.label(egui::RichText::new(kit::ellipsize(&board, 70)).font(kit::semibold(17.0)).color(theme::TEXT));
                    let (line, bad) = if let Some(e) = &st.error {
                        (format!("Датчики платы недоступны: {}", kit::ellipsize(e, 80)), true)
                    } else if !st.read {
                        ("Ищу датчики платы…".to_string(), false)
                    } else if !st.admin {
                        ("Нет прав администратора: перезапустите RigControl от имени администратора.".to_string(), true)
                    } else if st.leftover_from_crash {
                        (rigcontrol_core::lhm::LEFTOVER_NOTE.to_string(), true)
                    } else if st.fans.is_empty() {
                        ("Каналов не найдено: нет драйвера PawnIO (pawnio.eu) или чип платы не поддерживается.".to_string(), true)
                    } else {
                        (format!(
                            "{} {} · {} не подключено",
                            active.len(),
                            kit::plural(active.len(), "работает", "работают", "работают"),
                            idle.len()
                        ), false)
                    };
                    ui.label(egui::RichText::new(line).size(12.5).color(if bad { theme::BAD } else { theme::MUTED }));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let temp = st.cpu_temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "—".into());
                    // Без своей ширины столбец занимал весь остаток строки и прижимался к названию платы.
                    ui.allocate_ui(egui::vec2(84., 44.), |ui| ui.vertical(|ui| {
                        kit::cap(ui, "CPU");
                        ui.label(egui::RichText::new(temp).font(kit::semibold(24.0)).color(theme::TEXT));
                    }));
                });
            });
        });
        ui.add_space(16.0);

        // ── Режим для всех ──
        kit::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            kit::section(
                ui,
                "Режим для всех вентиляторов",
                "Чтобы настроить один вентилятор отдельно, щёлкните по его плитке ниже",
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for (i, n) in fan_curve::FAN_MODE_NAMES.iter().enumerate() {
                    let i = i as i32;
                    if pill(ui, n, self.s.fan_mode_all == i).clicked() && self.s.fan_mode_all != i {
                        self.s.fan_mode_all = i;
                        save = true;
                    }
                }
            });
            ui.add_space(6.0);
            let all = self.s.fan_mode_all;
            if (1..=3).contains(&all) {
                kit::cap(ui, format!("Кривая режима: {}", preset_text(all)));
            }
            kit::cap(ui, "Минимум 20 %, а при 90 °C на CPU — всегда 100 %. Для помпы лучше «Авто» или «Максимум». После выхода управляет BIOS.");
        });
        ui.add_space(20.0);

        // ── Работают ──
        if !active.is_empty() {
            kit::h2(ui, &format!("Работают · {}", active.len()));
            ui.add_space(10.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(16.0, 16.0);
                ui.horizontal_wrapped(|ui| {
                    for fan in &active {
                        let mode = self.fan_mode_label(&fan.id);
                        let sel = self.fan_sel.as_deref() == Some(fan.id.as_str());
                        let (clicked, rect) = self.fan_tile(ui, fan, &mode, sel, dt);
                        if sel {
                            self.fan_sel_rect = Some(rect);
                        }
                        if clicked {
                            clicked_tile = true;
                            self.fan_sel = if sel { None } else { Some(fan.id.clone()) };
                            self.fan_sel_rect = Some(rect);
                        }
                    }
                });
            });
            ui.add_space(22.0);
        } else if st.read && st.error.is_none() && !st.fans.is_empty() {
            kit::cap(ui, "Сейчас ни один вентилятор не крутится.");
            ui.add_space(16.0);
        }
        // Забыть анимацию остановившихся: при новом старте вентилятор снова раскрутится с нуля.
        self.fan_anim
            .retain(|id, _| active.iter().any(|f| &f.id == id));

        // ── Не подключены ──
        if !idle.is_empty() {
            kit::h2(ui, &format!("Не подключены · {}", idle.len()));
            ui.add_space(4.0);
            kit::cap(
                ui,
                "Обороты 0: на разъёме ничего нет или вентилятор стоит. Щелчок — настройки канала.",
            );
            ui.add_space(10.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                ui.horizontal_wrapped(|ui| {
                    for fan in &idle {
                        let sel = self.fan_sel.as_deref() == Some(fan.id.as_str());
                        let (clicked, rect) = self.fan_idle_tile(ui, fan, sel);
                        if sel {
                            self.fan_sel_rect = Some(rect);
                        }
                        if clicked {
                            clicked_tile = true;
                            self.fan_sel = if sel { None } else { Some(fan.id.clone()) };
                            self.fan_sel_rect = Some(rect);
                        }
                    }
                });
            });
        }

        // ── Окошко настроек рядом с плиткой ──
        if self.fan_pop_for != self.fan_sel {
            self.fan_pop_for = self.fan_sel.clone();
            self.fan_pop_at = std::time::Instant::now();
        }
        let selected = self
            .fan_sel
            .clone()
            .and_then(|id| st.fans.iter().find(|f| f.id == id).cloned());
        if let (Some(fan), Some(anchor)) = (selected, self.fan_sel_rect) {
            let ctx = ui.ctx().clone();
            let screen = ctx.screen_rect();
            let (w, gap) = (420.0, 12.0);
            let x = if anchor.right() + gap + w <= screen.right() - 8.0 {
                anchor.right() + gap
            } else if anchor.left() - gap - w >= screen.left() + 8.0 {
                anchor.left() - gap - w
            } else {
                (anchor.center().x - w / 2.0).clamp(
                    screen.left() + 8.0,
                    (screen.right() - 8.0 - w).max(screen.left() + 8.0),
                )
            };
            let t = (self.fan_pop_at.elapsed().as_secs_f32() / 0.15).min(1.0);
            let k = 1.0 - (1.0 - t).powi(3);
            if t < 1.0 {
                ctx.request_repaint();
            }
            let area = egui::Area::new(egui::Id::new("fan_popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(x, anchor.top() + (1.0 - k) * 6.0))
                .constrain(true)
                .show(&ctx, |ui| {
                    ui.set_opacity(k);
                    popup_frame().show(ui, |ui| {
                        ui.set_width(w - 40.0);
                        self.fan_settings(ui, &fan, &st, &mut save);
                    });
                });
            let popup = area.response.rect;
            let (clicked, pos, esc) = ctx.input(|i| {
                (
                    i.pointer.any_click(),
                    i.pointer.interact_pos(),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            let outside = pos.map(|p| !popup.contains(p)).unwrap_or(false);
            if esc || (clicked && !clicked_tile && outside) {
                self.fan_sel = None;
            }
        }
        if save {
            self.save();
        }
    }

    /// Подпись режима на плитке: свой режим канала или общий.
    fn fan_mode_label(&self, id: &str) -> String {
        let own = self.s.fan_modes.as_ref().and_then(|m| m.get(id)).copied();
        let m = own.unwrap_or(self.s.fan_mode_all);
        let name = fan_curve::FAN_MODE_NAMES
            .get(m.max(0) as usize)
            .copied()
            .unwrap_or("?");
        if own.is_some() {
            name.to_string()
        } else {
            format!("{name} · как у всех")
        }
    }

    /// Плитка работающего вентилятора (в стиле плиток главной, 250×300): картинка вентилятора,
    /// крыльчатка которой крутится со скоростью по оборотам (с инерцией), имя, обороты, режим.
    fn fan_tile(
        &mut self,
        ui: &mut egui::Ui,
        fan: &Fan,
        mode: &str,
        selected: bool,
        dt: f32,
    ) -> (bool, egui::Rect) {
        use std::f32::consts::TAU;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(250.0, 300.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hover = ui.ctx().animate_bool(resp.id, resp.hovered());
        let seed = fan
            .id
            .bytes()
            .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
        let anim = self
            .fan_anim
            .entry(fan.id.clone())
            .or_insert_with(|| FanAnim {
                angle: (seed % 628) as f32 / 100.0,
                omega: 0.0,
            });
        let rpm = fan.rpm.unwrap_or(0.0) as f32;
        // ~2250 об/мин → ~1,6 оборота в секунду на экране; раскрутка и остановка плавные.
        let target = rpm * 0.0045;
        anim.omega += (target - anim.omega) * (1.0 - (-dt * 1.6).exp());
        anim.angle = (anim.angle + anim.omega * dt) % TAU;
        let angle = anim.angle;

        let r = rect;
        let p = ui.painter();
        let tilt = Tilt::toward_cursor(ui.ctx(), rect, hover, 0.15);
        let lit = if selected { 1. } else { hover };
        liquid::draw_tilted(p, r, 22., Surface::Tile, lit, &tilt);
        let c = egui::Rect::from_min_max(
            egui::pos2(r.left() + 20.0, r.top() + 16.0),
            egui::pos2(r.right() - 20.0, r.bottom() - 18.0),
        );
        p.text(
            c.left_top(),
            egui::Align2::LEFT_TOP,
            kit::ellipsize(&fan.name, 26).to_uppercase(),
            kit::semibold(10.5),
            theme::MUTED,
        );
        let pct = fan.percent.map(|x| format!("{x:.0} %")).unwrap_or_default();
        p.text(
            c.right_top(),
            egui::Align2::RIGHT_TOP,
            pct,
            kit::semibold(10.5),
            theme::MUTED,
        );

        let status_mid = c.bottom() - 10.0;
        let detail_top = c.bottom() - 52.;
        let name_top = detail_top - 3.0 - 26.0;
        let art = egui::Rect::from_min_max(
            egui::pos2(c.left(), c.top() + 20.0),
            egui::pos2(c.right(), name_top - 10.0),
        );
        self.led_art
            .fan_plain(ui, art, Some(angle), egui::Color32::WHITE);

        let p = ui.painter();
        let rpm_shown = ui
            .ctx()
            .animate_value_with_time(resp.id.with("rpm"), rpm, 0.6);
        let num = p.text(
            egui::pos2(c.left(), name_top),
            egui::Align2::LEFT_TOP,
            format!("{rpm_shown:.0}"),
            kit::semibold(19.0),
            theme::TEXT,
        );
        p.text(
            egui::pos2(num.right() + 6.0, num.bottom() - 3.0),
            egui::Align2::LEFT_BOTTOM,
            "об/мин",
            egui::FontId::proportional(12.5),
            theme::MUTED,
        );
        p.text(
            egui::pos2(c.left(), detail_top),
            egui::Align2::LEFT_TOP,
            kit::ellipsize(mode, 34),
            egui::FontId::proportional(12.5),
            theme::MUTED,
        );
        let (who, good) = if fan.controlled {
            ("Управляет программа", true)
        } else {
            ("Управляет плата", false)
        };
        p.circle_filled(
            egui::pos2(c.left() + 10., status_mid),
            4.5,
            if good { kit::GOOD } else { theme::MUTED },
        );
        p.text(
            egui::pos2(c.left() + 22.0, status_mid),
            egui::Align2::LEFT_CENTER,
            who,
            egui::FontId::proportional(14.0),
            theme::TEXT,
        );
        (resp.clicked(), rect)
    }

    /// Плитка неподключённого канала (180×196): вентилятор приглушён и не крутится.
    fn fan_idle_tile(
        &mut self,
        ui: &mut egui::Ui,
        fan: &Fan,
        selected: bool,
    ) -> (bool, egui::Rect) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(180.0, 196.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hover = ui.ctx().animate_bool(resp.id, resp.hovered());
        let p = ui.painter();
        let tilt = Tilt::toward_cursor(ui.ctx(), rect, hover, 0.15);
        let lit = if selected { 1. } else { hover };
        liquid::draw_tilted(p, rect, 22., Surface::Tile, lit, &tilt);
        let c = rect.shrink2(egui::vec2(16.0, 14.0));
        let art = egui::Rect::from_min_max(c.left_top(), egui::pos2(c.right(), c.bottom() - 44.0));
        let tint = egui::Color32::from_gray(if hover > 0.5 { 120 } else { 80 });
        self.led_art.fan_plain(ui, art, Some(0.35), tint);
        let p = ui.painter();
        p.text(
            egui::pos2(c.left(), c.bottom() - 38.0),
            egui::Align2::LEFT_TOP,
            kit::ellipsize(&fan.name, 18),
            kit::semibold(14.0),
            theme::TEXT,
        );
        let sub = if fan.controlled {
            "Стоит · управляет программа"
        } else {
            "Не подключён"
        };
        p.text(
            egui::pos2(c.left(), c.bottom() - 16.0),
            egui::Align2::LEFT_TOP,
            sub,
            egui::FontId::proportional(12.0),
            theme::MUTED,
        );
        (resp.clicked(), rect)
    }

    /// Настройки выбранного канала: режим, своя скорость или кривая.
    fn fan_settings(&mut self, ui: &mut egui::Ui, fan: &Fan, st: &FanState, save: &mut bool) {
        use fan_curve::{FAN_MIN_PERCENT, FAN_MODE_CURVE, FAN_MODE_FIXED};
        let modes = fan_curve::FAN_MODE_NAMES;
        let id = fan.id.clone();
        let all = self.s.fan_mode_all;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(&fan.name)
                    .font(kit::semibold(17.0))
                    .color(theme::TEXT),
            );
            let rpm = match fan.rpm {
                Some(r) if r > 50.0 => format!("{r:.0} об/мин"),
                _ => "не крутится".to_string(),
            };
            ui.label(muted_text(rpm));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Закрыть")
                    .on_hover_text("Esc или щелчок мимо окошка")
                    .clicked()
                {
                    self.fan_sel = None;
                }
            });
        });
        ui.add_space(8.0);
        let own = self.s.fan_modes.as_ref().and_then(|m| m.get(&id)).copied();
        let mut sel = own.unwrap_or(-1);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            let as_all = format!(
                "Как для всех ({})",
                modes.get(all.max(0) as usize).copied().unwrap_or("?")
            );
            if pill(ui, &as_all, sel < 0).clicked() {
                sel = -1;
            }
            for (i, n) in modes.iter().enumerate() {
                if pill(ui, n, sel == i as i32).clicked() {
                    sel = i as i32;
                }
            }
        });
        if sel != own.unwrap_or(-1) {
            let m = self.s.fan_modes.get_or_insert_with(Default::default);
            if sel < 0 {
                m.remove(&id);
            } else {
                m.insert(id.clone(), sel);
            }
            if m.is_empty() {
                self.s.fan_modes = None;
            }
            *save = true;
        }
        ui.add_space(10.0);
        let effective = if sel < 0 { all } else { sel };
        if effective == FAN_MODE_FIXED {
            let mut pct = self
                .s
                .fan_percent
                .as_ref()
                .and_then(|m| m.get(&id))
                .copied()
                .unwrap_or(60);
            ui.label(muted_text(format!("Скорость: {pct} %")));
            let r = ui.add(egui::Slider::new(&mut pct, FAN_MIN_PERCENT..=100).show_value(false));
            if r.changed() {
                self.s
                    .fan_percent
                    .get_or_insert_with(Default::default)
                    .insert(id.clone(), pct);
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                *save = true;
            }
        } else if effective == FAN_MODE_CURVE {
            let mut pts = fan_curve::from_flat(self.s.fan_curves.as_ref().and_then(|m| m.get(&id)));
            let before = pts.clone();
            let released = fan_curve::editor(
                ui,
                &format!("fan_curve_{id}"),
                &mut pts,
                st.cpu_temp,
                FAN_MIN_PERCENT as f64,
            );
            if pts != before {
                self.s
                    .fan_curves
                    .get_or_insert_with(Default::default)
                    .insert(id.clone(), fan_curve::to_flat(&pts));
            }
            if released {
                *save = true;
            }
            kit::cap(ui, "Тяните точки мышью: по горизонтали — температура CPU, по вертикали — скорость. Ниже 20 % вентилятор не опустится.");
            ui.horizontal(|ui| {
                if ui.button("Сбросить кривую").clicked() {
                    self.s.fan_curves.get_or_insert_with(Default::default)
                        .insert(id.clone(), fan_curve::to_flat(&fan_curve::DEFAULT_CURVE));
                    *save = true;
                }
                if ui.button("Скопировать в другие")
                    .on_hover_text("Такая же кривая будет у остальных вентиляторов (включится, когда выберете у них «Своя кривая»).")
                    .clicked()
                {
                    let flat = fan_curve::to_flat(&pts);
                    let curves = self.s.fan_curves.get_or_insert_with(Default::default);
                    for other in &st.fans {
                        if other.id != id {
                            curves.insert(other.id.clone(), flat.clone());
                        }
                    }
                    *save = true;
                }
            });
        } else if (1..=3).contains(&effective) {
            kit::cap(ui, format!("Кривая: {}", preset_text(effective)));
        } else if effective == 0 {
            kit::cap(ui, "Скоростью управляет плата (BIOS).");
        } else {
            kit::cap(ui, "Всегда 100 %.");
        }
    }
}

/// Анимация плитки вентилятора: угол и скорость вращения (рад/с).
struct FanAnim {
    angle: f32,
    omega: f32,
}

/// Кривая готового режима текстом: «35 °C → 30 %, …».
fn preset_text(m: i32) -> String {
    fan_curve::PRESETS
        .get(m.max(0) as usize)
        .map(|pts| {
            pts.iter()
                .map(|(t, p)| format!("{t:.0} °C → {p:.0} %"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

/// Кнопка-переключатель как вкладки страницы клавиатуры: выбранная — розовая, остальные — тёмные.
fn pill(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let (fg, fill, line) = if selected {
        (kit::INK, theme::ACCENT, theme::ACCENT)
    } else {
        (theme::TEXT, theme::SURFACE2, theme::LINE)
    };
    let b = egui::Button::new(
        egui::RichText::new(text)
            .font(kit::semibold(13.0))
            .color(fg),
    )
    .fill(fill)
    .stroke(egui::Stroke::new(1.0_f32, line))
    .rounding(17.0)
    .min_size(egui::vec2(0.0, 34.0));
    ui.add(b).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Подсказка под выбранным режимом (ArgbModeHint в C#).
fn argb_mode_hint(v: i32) -> &'static str {
    match v {
        7 => "Голубой — холодно (до 40 °C), зелёный — 60 °C, жёлтый — 75 °C, красный — от 90 °C.",
        8 => "Каждый вентилятор повторяет свою часть клавиатуры (слева направо): эффекты, волна от центра и раскраска переходят на вентиляторы.",
        5 => "Обычная плавная волна. Включите «Радуга» для спектра или выключите её и задайте до трёх цветов — они плавно смешаются без тёмных провалов.",
        _ => "",
    }
}

/// Короткое описание режима подсветки для карточки.
fn argb_hint(v: i32) -> &'static str {
    match v {
        0 => "управляет плата",
        1 => "всё погасить",
        2 => "один цвет",
        3 => "плавно гаснет и загорается",
        4 => "вся лента меняет цвет",
        5 => "радуга бежит по кругу",
        6 => "огонёк с хвостом",
        7 => "голубой → красный по нагреву",
        8 => "продолжение клавиатуры",
        _ => "",
    }
}

/// Всплывающее окошко: тёмное матовое стекло с тенью (поверх содержимого текст должен читаться).
fn popup_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(egui::Color32::from_rgba_unmultiplied(17, 17, 19, 244))
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_white_alpha(40),
        ))
        .rounding(18.0)
        .inner_margin(egui::Margin::same(20.0))
        .shadow(egui::epaint::Shadow {
            offset: egui::vec2(0.0, 10.0),
            blur: 30.0,
            spread: 0.0,
            color: egui::Color32::from_black_alpha(170),
        })
}

/// PaintPalette из MainWindow.KeyPaint.cs: те же 14 цветов у подсветки и у кисти.
const PALETTE: [[u8; 3]; 14] = [
    [0xFF, 0x00, 0x00],
    [0xFF, 0x00, 0x50],
    [0xFF, 0x2D, 0x9A],
    [0xFF, 0x00, 0xFF],
    [0xC0, 0x00, 0xFF],
    [0x80, 0x00, 0xFF],
    [0x00, 0x00, 0xFF],
    [0x00, 0xB4, 0xFF],
    [0x00, 0xFF, 0xD0],
    [0x00, 0xFF, 0x40],
    [0xB4, 0xFF, 0x00],
    [0xFF, 0xC8, 0x00],
    [0xFF, 0x64, 0x00],
    [0xFF, 0xFF, 0xFF],
];

/// Палитра (26×26, скругление 6): щелчок — этот цвет; выбранный — с белой рамкой.
fn swatches(ui: &mut egui::Ui, color: &mut [u8; 3]) -> bool {
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        ui.horizontal_wrapped(|ui| {
            for c in PALETTE {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                let sel = *color == c;
                let stroke = if sel {
                    egui::Stroke::new(2.0_f32, theme::TEXT)
                } else {
                    egui::Stroke::new(2.0_f32, theme::LINE)
                };
                ui.painter()
                    .rect(rect, 6.0, egui::Color32::from_rgb(c[0], c[1], c[2]), stroke);
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(hex(c))
                    .clicked()
                {
                    *color = c;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Образец 38×34 и поле #RRGGBB: ввод меняет цвет, а цвет с круга — текст (если поле не в фокусе).
fn hex_row(ui: &mut egui::Ui, id: &str, text: &mut String, color: &mut [u8; 3]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= rigcontrol_core::color_wheel::wheel_button(ui, id, color);
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id_salt(id)
                .desired_width(110.0)
                .char_limit(7),
        );
        if r.changed() {
            let t = text.trim().trim_start_matches('#');
            if t.len() == 3 || t.len() == 6 {
                // Не цвет («#ZZZ») — не трогаем: раньше такой ввод включал белый.
                if let Some(c) = lcdscene::parse_color(text.trim()) {
                    let c = [c.0, c.1, c.2];
                    if c != *color {
                        *color = c;
                        changed = true;
                    }
                }
            }
        }
        let shown = lcdscene::parse_color(text.trim()).map(|c| [c.0, c.1, c.2]);
        if !r.has_focus() && shown != Some(*color) {
            *text = hex(*color);
        }
    });
    changed
}

fn muted_text(t: impl Into<String>) -> egui::RichText {
    egui::RichText::new(t).color(theme::MUTED)
}

/// Строка настройки как в PageSettings: заголовок, подсказка и переключатель справа.
fn switch_row(ui: &mut egui::Ui, value: &mut bool, title: &str, hint: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 76.).max(130.);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(
                egui::RichText::new(title)
                    .font(kit::semibold(14.))
                    .color(theme::TEXT),
            );
            kit::cap(ui, hint);
        });
        let (r, mut response) = ui.allocate_exact_size(egui::vec2(54., 28.), egui::Sense::click());
        if response.clicked() {
            *value = !*value;
            response.mark_changed();
            changed = true;
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, title)
        });
        let k = if liquid::motion(ui.ctx()) {
            ui.ctx().animate_bool(response.id, *value)
        } else {
            u8::from(*value) as f32
        };
        let paint = ui.painter();
        let col = kit::lerp_color(theme::SURFACE2, theme::ACCENT, k);
        paint.rect(
            r,
            14.,
            col,
            egui::Stroke::new(1_f32, egui::Color32::from_white_alpha(90)),
        );
        let center = r.left_center() + egui::vec2(14. + 26. * k, 0.);
        paint.circle_filled(
            center + egui::vec2(0., 2.),
            11.,
            egui::Color32::from_black_alpha(55),
        );
        paint.circle_filled(center, 10.8, theme::TEXT);
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
    });
    changed
}

impl App {
    /// Батарея, память и меню трея — раз за кадр, дёшево.
    fn tick_extras(&mut self, ctx: &egui::Context) {
        let (min, focused) = ctx.input(|i| {
            (
                i.viewport().minimized.unwrap_or(false),
                i.viewport().focused.unwrap_or(true),
            )
        });
        let now = std::time::Instant::now();
        // Свернули: через 3 с отдаём память (в потоке: свёрнутое окно может не перерисовываться).
        if min && !self.was_minimized {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(3));
                memory::trim();
            });
            self.trim_at = Some(now + Duration::from_secs(300));
        }
        self.was_minimized = min;
        // Не в фокусе: через минуту, дальше раз в 5 минут.
        if focused && !min {
            self.trim_at = None;
        } else if let Some(at) = self.trim_at {
            if now >= at {
                memory::trim();
                self.trim_at = Some(now + Duration::from_secs(300));
            }
        } else {
            self.trim_at = Some(now + Duration::from_secs(60));
        }

        if let Some(p) = self.battery.take_warning() {
            self.msg = format!("Клавиатура садится: заряд {p} % — пора подключить кабель.");
        }

        // «Подобрать» и сообщения потока клавиатуры («Часы выставлены…», ошибки).
        self.tick_demo(ctx);
        if let Some((at, text)) = self.kb.state().event {
            if self.kb_event_at != Some(at) {
                self.kb_event_at = Some(at);
                self.msg = text;
            }
        }
    }

    fn topbar(&mut self, ui: &mut egui::Ui) -> Option<Tab> {
        use egui::*;
        let mut go = None;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.), Sense::hover());
        let brand = Rect::from_min_size(r.left_center() - vec2(0., 22.), vec2(173., 44.));
        if ui
            .interact(brand, Id::new("brand"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            go = Some(Tab::Devices);
        }
        if self.logo.is_none() {
            self.logo = wallpaper::avatar(128).map(|rgba| {
                ui.ctx().load_texture(
                    "chocola",
                    ColorImage::from_rgba_unmultiplied([128, 128], &rgba),
                    wallpaper::SMOOTH,
                )
            });
        }
        let p = ui.painter();
        if let Some(tex) = &self.logo {
            p.image(
                tex.id(),
                Rect::from_center_size(r.left_center() + vec2(22., 0.), Vec2::splat(44.)),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        p.text(
            r.left_center() + vec2(55., 0.),
            Align2::LEFT_CENTER,
            "RigControl",
            kit::semibold(19.),
            kit::TEXT,
        );
        const TABS: [Tab; 9] = [
            Tab::Devices,
            Tab::Keyboard,
            Tab::Mouse,
            Tab::Microphone,
            Tab::Fans,
            Tab::Pump,
            Tab::Argb,
            Tab::System,
            Tab::App,
        ];
        const STEP: f32 = 54.;
        let dock = Rect::from_center_size(r.center(), vec2(STEP * 9. + 14., 54.));
        liquid::draw(p, dock, 27., Surface::Dock, 0.);
        let place = |i: f32| pos2(dock.left() + 7. + STEP * (i + 0.5), r.center().y);

        // Капля под выбранным значком перетекает на новое место: передний край бежит быстрее заднего.
        let now = TABS.iter().position(|t| *t == self.tab).unwrap_or(0) as f32;
        let (head, tail) = if liquid::motion(ui.ctx()) {
            let ctx = ui.ctx();
            (
                ctx.animate_value_with_time(Id::new("drop-head"), now, 0.16),
                ctx.animate_value_with_time(Id::new("drop-tail"), now, 0.34),
            )
        } else {
            (now, now)
        };
        let stretch = (head - tail).abs().min(1.);
        let drop = Rect::from_min_max(place(head.min(tail)), place(head.max(tail)))
            .expand2(vec2(23., 21. - 4. * stretch));
        liquid::draw(p, drop, 21., Surface::Selection, 0.3);

        for (i, t) in TABS.into_iter().enumerate() {
            let c = place(i as f32);
            let hit = ui
                .interact(
                    Rect::from_center_size(c, vec2(STEP, 46.)),
                    Id::new(("shortcut", i)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let selected = self.tab == t;
            let k = if liquid::motion(ui.ctx()) {
                ui.ctx().animate_bool(hit.id, hit.hovered())
            } else {
                u8::from(hit.hovered()) as f32
            };
            shortcut(
                p,
                c - vec2(0., 2. * k),
                t,
                if drop.contains(c) {
                    kit::INK
                } else {
                    kit::lerp_color(kit::MUTED, kit::ACCENT, k)
                },
            );
            if hit.clicked() && !selected {
                go = Some(t);
            }
            hit.on_hover_text(t.title());
        }
        p.text(
            r.right_center(),
            Align2::RIGHT_CENTER,
            chrono::Local::now().format("%H:%M").to_string(),
            kit::semibold(19.),
            kit::TEXT,
        );
        go
    }

    fn ui_toast(&mut self, ctx: &egui::Context) {
        if !self.msg.is_empty() {
            self.toast = std::mem::take(&mut self.msg);
            self.toast_at = Some(std::time::Instant::now());
        }
        let Some(at) = self.toast_at else { return };
        let shown = Duration::from_secs(5);
        if at.elapsed() >= shown || self.toast.is_empty() {
            self.toast_at = None;
            return;
        }
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -24.0))
            .show(ctx, |ui| {
                kit::card()
                    .fill(theme::SURFACE2)
                    .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(self.toast.clone()).color(theme::TEXT),
                            )
                            .wrap(),
                        );
                    });
            });
        ctx.request_repaint_after(shown.saturating_sub(at.elapsed()));
    }
}

/// «Авто (BIOS)», «Своя кривая» или «свои режимы», если у каналов разные (FanSummary в C#).
fn fan_mode_summary(s: &Settings) -> String {
    let mut values: Vec<i32> = match &s.fan_modes {
        Some(m) if !m.is_empty() => m.values().copied().collect(),
        _ => vec![s.fan_mode_all],
    };
    values.sort_unstable();
    values.dedup();
    if values.len() == 1 {
        let i = values[0].clamp(0, fan_curve::FAN_MODE_NAMES.len() as i32 - 1) as usize;
        fan_curve::FAN_MODE_NAMES[i].to_string()
    } else {
        "свои режимы".to_string()
    }
}

// Uniform 22-point line icons. Pure vector paths stay sharp at fractional Windows scaling.
fn shortcut(p: &egui::Painter, c: egui::Pos2, tab: Tab, color: egui::Color32) {
    use egui::*;
    let pen = Stroke::new(1.65_f32, color);
    let at = |x, y| c + vec2(x, y);
    let line = |x, y, a, b| {
        p.line_segment([at(x, y), at(a, b)], pen);
    };
    let frame = |x, y, w, h, r| {
        p.rect_stroke(Rect::from_center_size(at(x, y), vec2(w, h)), r, pen);
    };
    let dot = |x, y, r| {
        p.circle_filled(at(x, y), r, color);
    };
    match tab {
        Tab::Devices => {
            for x in [-5., 5.] {
                for y in [-5., 5.] {
                    frame(x, y, 7., 7., 2.);
                }
            }
        }
        Tab::Keyboard => {
            frame(0., 0., 21., 14., 3.);
            for x in [-6., -2., 2., 6.] {
                dot(x, -3., 0.9);
                dot(x, 0., 0.9);
            }
            line(-4., 3.5, 4., 3.5);
        }
        Tab::Mouse => {
            frame(0., 0., 13., 20., 6.5);
            line(0., -5., 0., -1.5);
        }
        Tab::Microphone => {
            frame(0., -3., 8., 14., 4.);
            let mut path = vec![at(-7.5, -1.)];
            for i in 0..=20 {
                let a = i as f32 * std::f32::consts::PI / 20.;
                path.push(at(-7.5 * a.cos(), 7.5 * a.sin()));
            }
            path.push(at(7.5, -1.));
            p.add(Shape::line(path, pen));
            line(0., 7.5, 0., 10.);
        }
        Tab::Pump => {
            let mut pts = vec![at(0., -10.)];
            for i in 0..=24 {
                let a = i as f32 * std::f32::consts::PI / 24.;
                pts.push(at(7. * a.cos(), 2. + 7. * a.sin()));
            }
            p.add(Shape::closed_line(pts, pen));
            line(-3.5, 2., -2., 4.);
        }
        Tab::Fans => {
            dot(0., 0., 1.8);
            for i in 0..4 {
                let rot = emath::Rot2::from_angle(i as f32 * std::f32::consts::FRAC_PI_2);
                let pts = [
                    vec2(0., -2.),
                    vec2(-1., -5.),
                    vec2(0., -8.),
                    vec2(3., -9.),
                    vec2(6., -8.),
                    vec2(6.5, -6.),
                    vec2(5., -4.),
                    vec2(2., -3.),
                ];
                p.add(Shape::line(
                    pts.map(|v| c + rot * v).to_vec(),
                    Stroke::new(1.45_f32, color),
                ));
            }
        }
        Tab::Argb | Tab::App => {
            let gear = tab == Tab::App;
            p.circle_stroke(c, if gear { 3. } else { 4.5 }, pen);
            if gear {
                p.circle_stroke(c, 7.5, pen);
            }
            for i in 0..8 {
                let a = Vec2::angled(std::f32::consts::FRAC_PI_4 * i as f32);
                p.line_segment(
                    [c + a * 7.5, c + a * 10.],
                    Stroke::new(if gear { 2.7_f32 } else { 1.6 }, color),
                );
            }
        }
        Tab::System => {
            p.circle_stroke(c, 9., pen);
            dot(0., -4., 1.2);
            line(0., -0.8, 0., 4.5);
        }
    }
}

/// Карточка в колонке: `ui.columns` растягивает кнопки и строки по ширине, здесь это не нужно.
fn left_card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    kit::card().show(ui, |ui| {
        let width = ui.available_width();
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(width);
            body(ui);
        });
    });
}

/// Карточка «Мой ПК»: датчики слева, картинка в 3D-рамке справа.
fn my_pc(ui: &mut egui::Ui, h: f32, online: usize, total: usize) {
    use egui::*;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = ui.painter().clone();
    liquid::draw(&p, r, 26., Surface::Tile, 0.);
    let t = liquid::phase(ui.ctx());

    if let Some(photo) = liquid::photo(ui.ctx()) {
        let size = photo.size_vec2();
        let ph = h - 34.;
        let pw = (ph * (size.x / size.y).max(1.3)).min(r.width() * 0.36);
        let plate = Rect::from_min_size(pos2(r.right() - pw - 26., r.top() + 17.), vec2(pw, ph));
        // Окно картинки той же формы, что рамка: лишнее обрезается, лицо не сплющивается.
        let (fx, fy) = (pw / size.x, ph / size.y);
        let k = fx.max(fy);
        let (u, v) = (fx / k, fy / k);
        let uv = Rect::from_min_size(pos2((1. - u) * 0.3, (1. - v) * 0.4), vec2(u, v));
        let mut tilt = Tilt::toward_cursor(ui.ctx(), plate, 1., 0.22);
        if !resp.hovered() || !plate.contains(resp.hover_pos().unwrap_or_default()) {
            tilt.pitch = (t * 0.6).sin() * 0.05;
            tilt.yaw = -0.16 + (t * 0.45).sin() * 0.09;
        }
        liquid::photo_plate(&p, photo.id(), plate, uv, 20., &tilt, 0.);
        for (x, y, size, z, pink) in [
            (0.02, 0.86, 21., 70., true),
            (0.10, 0.12, 11., 44., false),
            (0.95, 0.10, 13., 56., true),
        ] {
            let at = tilt.project(plate.min + vec2(x, y) * plate.size(), z);
            let bob = vec2(0., (t * 1.1 + x * 9.).sin() * 4.);
            liquid::heart(&p, at + bob, size, t * 0.8 + y * 5., pink);
        }
    }

    let snap = telemetry::live().unwrap_or_default();
    let x = r.left() + 30.;
    p.text(
        pos2(x, r.top() + 24.),
        Align2::LEFT_TOP,
        "Мой ПК",
        kit::semibold(24.),
        kit::TEXT,
    );
    // Названия приходят от датчиков, поэтому после апгрейда поменяются сами.
    let mut parts: Vec<String> = [snap.cpu_name, snap.gpu_name].into_iter().flatten().collect();
    if snap.ram_total_gb > 0. {
        parts.push(format!("{:.0} ГБ памяти", snap.ram_total_gb));
    }
    parts.push(format!("Подключено {online} из {total}"));
    p.text(
        pos2(x, r.top() + 58.),
        Align2::LEFT_TOP,
        kit::ellipsize(&parts.join("  ·  "), (r.width() * 0.085) as usize),
        FontId::proportional(13.),
        kit::MUTED,
    );
    let degrees = |v: Option<f64>| v.map_or("—".into(), |v| format!("{v:.0}°"));
    let share = |v: Option<f64>, max: f64| v.map(|v| (v / max) as f32);
    let gauges = [
        (share(snap.cpu_temp, 95.), degrees(snap.cpu_temp), "CPU"),
        (share(snap.gpu_temp, 105.), degrees(snap.gpu_temp), "GPU"),
        (
            Some(snap.cpu_load as f32 / 100.),
            format!("{:.0}%", snap.cpu_load),
            "Нагрузка",
        ),
        (
            Some(snap.ram_load as f32 / 100.),
            format!("{:.0}%", snap.ram_load),
            "Память",
        ),
    ];
    let radius = ((h - 118.) / 2.).clamp(34., 52.);
    for (i, (value, text, name)) in gauges.into_iter().enumerate() {
        let c = pos2(
            x + radius + 2. + i as f32 * (2. * radius + 30.),
            r.bottom() - radius - 16.,
        );
        let value = value.map(|v| {
            ui.ctx()
                .animate_value_with_time(Id::new(("gauge", i)), v, 0.6)
        });
        liquid::gauge(&p, c, radius, value, &text, name);
    }
}

/// Плитка устройства: стеклянная пластина наклоняется за курсором, картинка парит над ней.
/// `opened` 0..1 — разворот при входе на главную.
fn device_tile(
    ui: &mut egui::Ui,
    tex: Option<&egui::TextureHandle>,
    t: &Tile,
    size: egui::Vec2,
    opened: f32,
) -> egui::Response {
    use egui::*;
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let animated = liquid::motion(ui.ctx());
    let a = if animated {
        ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.22)
    } else {
        u8::from(resp.hovered()) as f32
    };
    let ease = 1. - (1. - opened).powi(3);
    let mut tilt = Tilt::toward_cursor(ui.ctx(), r, if animated { a } else { 0. }, 0.20);
    tilt.yaw -= (1. - ease) * 1.2;
    tilt.scale = 0.86 + 0.14 * ease + if animated { 0.012 * a } else { 0. };
    let mut p = ui.painter().clone();
    p.multiply_opacity(ease);
    liquid::draw_tilted(&p, r, 24., Surface::Tile, a, &tilt);

    // Картинка справа, на высоте над стеклом; без мыши слегка покачивается.
    let art = Rect::from_min_max(
        pos2(r.left() + r.width() * 0.50, r.top() + 14.),
        pos2(r.right() - 14., r.bottom() - 14.),
    );
    let sway = liquid::phase(ui.ctx()) * 0.9 + r.left() * 0.01 + r.top() * 0.02;
    let z = 34. + 34. * a;
    let bob = if animated { sway.sin() * 2.5 } else { 0. };
    if let Some(tex) = tex {
        let k = (art.width() / tex.size_vec2().x).min(art.height() / tex.size_vec2().y);
        let scale = if matches!(t.tab, Tab::Fans | Tab::Pump | Tab::Mouse) {
            0.84
        } else {
            0.98
        };
        let place = Rect::from_center_size(
            art.center() + vec2(0., bob),
            tex.size_vec2() * k * scale,
        );
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        // Тень на стекле расходится с картинкой, когда та поднимается.
        let shadow = place.translate(vec2(5. + 5. * a, 8. + 8. * a));
        let dark = Color32::from_black_alpha(90);
        liquid::image(&p, tex.id(), shadow, uv, dark, &tilt, 2.);
        liquid::image(&p, tex.id(), place, uv, Color32::WHITE, &tilt, z);
    } else {
        shortcut(&p, tilt.project(art.center(), z), t.tab, kit::ACCENT);
    }

    let left = r.left() + 22.;
    let max = ((art.left() - left) / 6.9) as usize;
    let label = |y: f32, text: String, font: FontId, color: Color32| {
        let at = tilt.project(pos2(left, r.top() + y), 16.);
        p.text(at, Align2::LEFT_CENTER, text, font, color);
    };
    label(30., t.title.into(), kit::semibold(12.5), kit::ACCENT);
    // Длинное имя платы — мельче, чтобы модель читалась целиком.
    let long = t.name.chars().count() > max * 6 / 10;
    label(
        56.,
        kit::ellipsize(&t.name, max.max(8)),
        kit::semibold(if long { 13.5 } else { 19. }),
        kit::TEXT,
    );
    // Подробность длиннее половины плитки — в две строки.
    let detail = p.layout(
        t.detail.clone(),
        FontId::proportional(12.5),
        kit::MUTED,
        art.left() - left,
    );
    p.galley(
        tilt.project(pos2(left, r.top() + 76.), 16.),
        detail,
        kit::MUTED,
    );
    let (text, ok) = t.status.line();
    let row = tilt.project(pos2(left + 5., r.bottom() - 26.), 16.);
    kit::status_dot(&p, row, 4., ok);
    p.text(
        row + vec2(15., 0.),
        Align2::LEFT_CENTER,
        kit::ellipsize(&text, max.saturating_sub(1)),
        FontId::proportional(13.),
        if ok { kit::TEXT } else { kit::MUTED },
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

impl Drop for App {
    fn drop(&mut self) {
        self.sync_colors();
        let _ = self.s.save();
        if let Some(s) = self.svc.take() {
            s.stop();
        }
        self.kb.shutdown();
        self.fans.shutdown();
        rigcontrol_core::lhm::shutdown();
        if let Some(ack) = self.quit_ack.take() {
            let _ = ack.send(());
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        use egui::ViewportCommand as V;
        while let Ok(action) = self.commands.try_recv() {
            match action {
                WindowAction::Show if !self.quitting => {
                    self.hidden = false;
                    self.hide_sent = false;
                    restore(ctx);
                }
                WindowAction::Show => {}
                WindowAction::Exit(ack) => {
                    self.quit_ack = ack;
                    self.quitting = true;
                }
            }
        }
        let close = ctx.input(|i| i.viewport().close_requested());
        if self.quitting || (close && (!self.s.close_to_tray || self.tray.is_none())) {
            self.quitting = true;
            self.tray = None;
            // eframe принимает Close на следующем кадре. Если скрыть окно
            // раньше, Windows может не прислать этот кадр.
            if close {
                ctx.send_viewport_cmd(V::Visible(false));
            } else {
                ctx.send_viewport_cmd(V::Close);
                ctx.request_repaint();
            }
            return;
        }
        if close {
            ctx.send_viewport_cmd(V::CancelClose);
            self.hidden = true;
            self.sync_colors();
            self.save();
            self.mic = None;
            self.sys.set_visible(false);
            self.fans.set_page_visible(false);
        }
        let level = self.battery.state().level;
        if self.tray_level != level {
            self.tray_level = level;
            if let Some(icon) = &self.tray {
                let text = level.map_or_else(
                    || "RigControl".to_owned(),
                    |v| format!("RigControl · клавиатура {v} %"),
                );
                let _ = icon.set_tooltip(Some(text));
            }
        }
        self.poll_armoury();
        self.auto_apply(ctx);
        if self.hidden {
            // Sending a viewport command itself schedules another frame.
            if !self.hide_sent {
                ctx.send_viewport_cmd(V::Visible(false));
                self.hide_sent = true;
            }
            return;
        }
        self.tick_extras(ctx);
        if self.was_minimized {
            self.sys.set_visible(false);
            self.fans.set_page_visible(false);
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        if let Some(e) = liquid::begin(ctx, self.s.motion, self.s.wallpaper.as_deref()) {
            self.msg = format!("Фон не открылся, показан стандартный. {e}");
        }
        let now = ctx.input(|i| i.time);
        if self.entered < 0. {
            self.entered = now;
        }
        let progress = if self.s.motion {
            ((now - self.entered) as f32 / 0.29).clamp(0., 1.)
        } else {
            1.
        };
        let ease = 1. - (1. - progress).powi(3);
        // Плитки главной разворачиваются дольше, чем появляется страница.
        let opened = if self.s.motion {
            (now - self.entered) as f32
        } else {
            f32::MAX
        };
        if progress < 1. || opened < 1. {
            ctx.request_repaint();
        }

        let mut go = None;
        egui::TopBottomPanel::top("shortcuts")
            .exact_height(84.)
            .show_separator_line(false)
            .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(34., 11.)))
            .show(ctx, |ui| go = self.topbar(ui));
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.sys.set_visible(self.tab == Tab::System && !minimized);
        // Датчики платы нужны и для плитки «Вентиляторы» на главной.
        self.fans
            .set_page_visible(matches!(self.tab, Tab::Fans | Tab::Devices) && !minimized);
        // Мышь на главной и в боковой панели: найти и следить за зарядом, как DispatcherTimer в C#.
        if !minimized {
            self.mouse.keep_fresh(ctx);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().inner_margin(egui::Margin {
                left: 36.0,
                right: 36.0,
                top: 12.0 + 12. * (1. - ease),
                bottom: 12.0,
            }))
            .show(ctx, |ui| {
                ui.set_opacity(0.22 + ease * 0.78);
                if self.tab != Tab::Devices {
                    self.page_header(ui);
                }
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt(("page", self.tab.title()))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.tab != Tab::Devices {
                            // Место под полосу прокрутки, чтобы она не ложилась на карточки.
                            ui.set_max_width(ui.available_width() - 12.0);
                        }
                        ui.add_space(8.0);
                        match self.tab {
                            Tab::Devices => {
                                if let Some(t) = self.ui_devices(ui, opened) {
                                    go = Some(t);
                                }
                            }
                            Tab::Mouse => self.ui_mouse(ui),
                            Tab::Pump => self.ui_pump(ui),
                            Tab::Fans => self.ui_fans(ui),
                            Tab::Argb => self.ui_argb(ui),
                            Tab::Microphone => {
                                self.mic.get_or_insert_with(MicPanel::default).ui(ui)
                            }
                            Tab::System => {
                                if let Some(m) = self.sys.ui(ui) {
                                    self.msg = m;
                                }
                            }
                            Tab::App => self.ui_app(ui),
                            Tab::Keyboard => self.ui_keyboard(ui),
                        }
                    });
            });

        if let Some(t) = go {
            // Мышь читается заново при входе во вкладку «Мышь».
            if t == Tab::Mouse {
                self.mouse.refresh_async(ctx);
            }
            self.leave(self.tab, t);
            self.tab = t;
            self.entered = now;
            ctx.request_repaint();
        }
        if rigcontrol_core::lhm::take_leftover_warning() {
            self.msg = rigcontrol_core::lhm::LEFTOVER_NOTE.to_string();
        }
        self.ui_toast(ctx);

        // Статус службы обновляется раз в секунду.
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// Стиль стандартных элементов egui. Цвета — в [`rigcontrol_core::ui_kit`].
mod theme {
    use eframe::egui::{self, Color32, Rounding, Stroke};

    pub use rigcontrol_core::ui_kit::{
        ACCENT, BAD, CARD, HOVER, INK, LINE, MUTED, PRESSED, SURFACE, SURFACE2, TEXT, WINDOW,
    };

    pub fn apply(ctx: &egui::Context) {
        let mut v = egui::Visuals::dark();
        v.panel_fill = WINDOW;
        v.window_fill = CARD;
        v.extreme_bg_color = SURFACE;
        v.faint_bg_color = Color32::from_black_alpha(70);
        v.code_bg_color = SURFACE2;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.window_rounding = Rounding::same(18.0);
        v.menu_rounding = Rounding::same(16.0);
        v.error_fg_color = BAD;
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.5_f32, INK);
        v.slider_trailing_fill = true;

        let r = Rounding::same(14.0);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.noninteractive.rounding = r;
        w.inactive.bg_fill = SURFACE2;
        w.inactive.weak_bg_fill = SURFACE2;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.inactive.rounding = r;
        w.hovered.bg_fill = HOVER;
        w.hovered.weak_bg_fill = HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        w.hovered.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
        w.hovered.rounding = r;
        w.active.bg_fill = PRESSED;
        w.active.weak_bg_fill = PRESSED;
        w.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
        w.active.rounding = r;
        w.open.bg_fill = SURFACE2;
        w.open.weak_bg_fill = SURFACE2;
        w.open.rounding = r;
        ctx.set_visuals(v);

        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(14.0, 6.0);
            s.spacing.interact_size.y = 28.0;
            s.spacing.slider_width = 146.0;
            for (ts, size) in [
                (egui::TextStyle::Body, 14.0),
                (egui::TextStyle::Button, 14.0),
                (egui::TextStyle::Heading, 20.0),
                (egui::TextStyle::Small, 11.0),
            ] {
                if let Some(f) = s.text_styles.get_mut(&ts) {
                    f.size = size;
                }
            }
        });
    }
}

/// Имя файла без папки (для подписи рядом с кнопкой «Выбрать…»).
fn file_name(path: &str) -> String {
    if path.trim().is_empty() {
        return "файл не выбран".into();
    }
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn main() -> Result<(), eframe::Error> {
    use rigcontrol_core::single_instance::{self, Instance};
    let background = std::env::args().any(|a| a == "--tray");
    if background && service_link::running() {
        return Ok(());
    }
    // Вторая копия не открывается: просим уже запущенную показать окно и выходим.
    let lock = match single_instance::acquire() {
        Instance::First(l) => l,
        Instance::AlreadyRunning => return Ok(()),
    };
    let show = single_instance::listen(lock);
    // Старые сборки могли оставить отдельный процесс, управляющий устройствами.
    if service_link::running() && !service_link::quit() {
        return Ok(());
    }
    let listener = service_link::bind();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        // Меню 236 px + содержимое: меньше этого окно становится тесным, поэтому ниже не даём.
        .with_inner_size([1180.0, 800.0])
        .with_min_inner_size([1020.0, 680.0]);
    // Значок окна и панели задач — тот же логотип, что app.ico в C#-версии.
    if let Some(rgba) = wallpaper::avatar(64) {
        viewport = viewport.with_icon(egui::IconData {
            rgba,
            width: 64,
            height: 64,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "RigControl",
        options,
        Box::new(move |cc| {
            kit::install_fonts(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            let (tx, rx) = std::sync::mpsc::channel();
            let window = Window::from_context(cc);
            window.theme();
            let tray = make_tray(window, &cc.egui_ctx, tx.clone());
            let (sender, wake) = (tx.clone(), cc.egui_ctx.clone());
            show.set(move || {
                let _ = sender.send(WindowAction::Show);
                window.show();
                wake.request_repaint();
            });
            if let Some(listener) = listener {
                let (requests, incoming) = std::sync::mpsc::channel();
                service_link::serve(listener, requests);
                let wake = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    for request in incoming {
                        if let service_link::Request::Quit(ack) = request {
                            let _ = tx.send(WindowAction::Exit(ack));
                            window.finish();
                            wake.request_repaint();
                            break;
                        }
                    }
                });
            }
            Ok(Box::new(App::new(tray, rx, background)))
        }),
    )
}
