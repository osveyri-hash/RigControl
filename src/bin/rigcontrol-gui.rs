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
use rigcontrol_core::icons::{self, Icon};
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
use rigcontrol_core::updater::{self, Updater};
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

/// Предпросмотр «Картинка или гифка»: в видеопамяти только кадр, который сейчас на экране.
struct PumpPreview {
    /// Путь, обрезка и размер экрана.
    key: String,
    frames: Vec<cooler::LcdFrame>,
    /// Номер показанного кадра и его текстура.
    shown: Option<(usize, egui::TextureHandle)>,
    started: std::time::Instant,
}

struct App {
    s: Settings,
    window: Window,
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
    /// Предпросмотр режима «Картинка или гифка».
    pump_preview: Option<PumpPreview>,
    mic: Option<MicPanel>,
    tray: Option<tray_icon::TrayIcon>,
    commands: std::sync::mpsc::Receiver<WindowAction>,
    hidden: bool,
    hide_sent: bool,
    quitting: bool,
    quit_ack: Option<std::sync::mpsc::Sender<()>>,
    tray_level: Option<u8>,
    updater: Updater,
    /// Скачанная версия: ставится при выходе, когда устройства отпущены.
    staged: Option<updater::Staged>,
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
            // Тёмный ли заголовок, затем рамка, заголовок и текст (цвета BGR).
            let colors = if kit::is_light() {
                [(20, 0), (34, 0xcdc2cb), (35, 0xefe9ee), (36, 0x221c20)]
            } else {
                [(20, 1), (34, 0x4e484a), (35, 0x070606), (36, 0xfaf8fa)]
            };
            for (key, value) in colors {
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
        window: Window,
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
            window,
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
            updater: Updater::default(),
            staged: None,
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
                self.scr_release();
                true
            }
            Tab::Devices => {
                self.art = DeviceArt::default();
                false
            }
            Tab::Microphone => {
                if let Some(mic) = &mut self.mic {
                    mic.pause();
                }
                false
            }
            Tab::Mouse => {
                self.mouse.release();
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

    /// Окно закрыли в трей: отдать все картинки. При открытии они загрузятся снова.
    fn release_window(&mut self, ctx: &egui::Context) {
        self.pump_preview = None;
        self.theme_thumbs.clear();
        self.editor.release();
        self.painter.release();
        self.mouse.release();
        self.art = DeviceArt::default();
        self.led_art = Default::default();
        self.logo = None;
        self.scr_release();
        self.entered = -1.;
        liquid::release(ctx);
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            memory::trim();
        });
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
        rest.light_theme = self.s.light_theme;
        rest.wallpaper = self.s.wallpaper.clone();
        // Это настройки окна: из-за них подсветка и экран помпы не должны моргать.
        rest.close_to_tray = self.s.close_to_tray;
        rest.auto_output = self.s.auto_output;
        rest.effect_rates = self.s.effect_rates.clone();
        rest.armoury_stopped = self.s.armoury_stopped;
        let light = rigcontrol_core::service::light_changed(&rest, &self.s);
        let pump = rigcontrol_core::service::pump_changed(&rest, &self.s);

        if let Err(e) = self.s.save() {
            self.msg = format!("Не удалось сохранить: {e}");
        }
        // Как в C#: применяется молча, сообщение — только если что-то не получилось.
        // Как ScheduleLightApply в C#: правка подсветки сама снимает «Выключено».
        if kb_changed {
            self.kb.apply_now(&self.s);
        }
        // Каждая часть сама по себе: новая картинка на помпе не начинает подсветку заново.
        if light {
            self.restart_light();
        }
        if pump {
            self.restart_pump();
        }
        self.applied = Some(self.s.clone());
    }

    fn restart_light(&mut self) {
        if let Some(svc) = &mut self.svc {
            svc.restart_light(&self.s);
        }
    }

    /// Кнопка «Остановить» на странице помпы: служба без вывода на экран.
    fn restart_pump(&mut self) {
        if let Some(svc) = &mut self.svc {
            svc.restart_pump(&self.s, !self.pump_off);
        }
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
                    .unwrap_or_else(|| lcdscene::default_theme().name.into())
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

    /// Заголовок вкладки: иконка, название, о чём страница и связь с устройством.
    fn page_header(&mut self, ui: &mut egui::Ui) {
        use egui::*;
        let tab = self.tab;
        if tab == Tab::Microphone {
            self.maono.poll(ui.ctx());
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12., 58.), Sense::hover());
        let p = ui.painter();
        let badge = Rect::from_center_size(r.left_center() + vec2(23., 0.), Vec2::splat(44.));
        p.rect_filled(badge, 13., kit::colors().accent.gamma_multiply(0.16));
        shortcut(p, badge.center(), tab, kit::colors().accent);
        let x = badge.right() + 14.;
        p.text(pos2(x, r.top() + 19.), Align2::LEFT_CENTER, tab.title(), kit::semibold(21.), kit::colors().text);
        p.text(
            pos2(x, r.top() + 43.),
            Align2::LEFT_CENTER,
            tab.about(),
            FontId::proportional(13.),
            kit::colors().muted,
        );
        if let Some(t) = self.tiles().into_iter().find(|t| t.tab == tab) {
            let (text, ok) = t.status.line();
            let color = if ok { kit::colors().text } else { kit::colors().muted };
            let at = r.right_center() - vec2(4., 0.);
            let shown = p.text(at, Align2::RIGHT_CENTER, text, FontId::proportional(13.5), color);
            kit::status_dot(p, shown.left_center() - vec2(14., 0.), 4., ok);
        }
    }

    fn ui_keyboard(&mut self, ui: &mut egui::Ui) {
        self.scr_ensure();
        let ks = self.kb.state();
        if !ks.connected() {
            kit::block(ui, "", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Клавиатура не найдена. Подключите кабель или донгл.");
                    if kit::icon_button(ui, Icon::Reload, "Найти", true).clicked() {
                        self.kb.reconnect();
                    }
                });
            });
        }
        let tabs = ["Подсветка", "Цвета клавиш", "Экранчик"];
        if let Some(i) = kit::segments(ui, &tabs, Some(self.kb_tab as usize)) {
            self.kb_tab = i as u8;
        }
        ui.add_space(10.);
        match self.kb_tab {
            0 => self.ui_light(ui, &ks),
            1 => self.ui_paint(ui, &ks),
            _ => {
                let mut cols = kit::split(ui, &[1., 1.15]);
                kit::block(&mut cols[0], "Как будет на экранчике", |ui| self.ui_screen(ui));
                kit::block(&mut cols[1], "Картинка или гифка", |ui| self.ui_screen_controls(ui, &ks));
                kit::join(ui, cols);
            }
        }
    }

    fn ui_light(&mut self, ui_parent: &mut egui::Ui, ks: &rigcontrol_core::kb_light::KbState) {
        let before = self.s.effect;
        let mut cols = kit::split(ui_parent, &[1.25, 1.]);
        {
            let ui = &mut cols[0];
            let names: Vec<&str> = protocol::EFFECTS.iter().map(|e| e.0).collect();
            let at = self.s.effect as usize;
            kit::block(ui, "Эффект", |ui| {
                if let Some(i) = kit::segments(ui, &names[..20], (at < 20).then_some(at)) {
                    self.s.effect = i as i32;
                }
            });
            kit::block(ui, "Свои эффекты, только по кабелю", |ui| {
                if let Some(i) = kit::segments(ui, &names[20..], at.checked_sub(20)) {
                    self.s.effect = i as i32 + 20;
                }
            });
        }
        if self.s.effect != before {
            self.demo = None;
            self.on_effect_changed();
        }
        // Радуга недоступна: у «Разноцветного» и «Спектра» она всегда (в прошивке), при синхронизации цвет
        // берётся из гифки, свои эффекты рисуются выбранным цветом (UpdateRainbowUi в C#).
        let mode = protocol::effect_mode(self.s.effect);
        let forced = matches!(mode, 6 | 8);
        let custom = rigcontrol_core::effects::is_custom(mode);
        let manual =
            !forced && !self.s.sync_light && !rigcontrol_core::effects::is_rainbow_flow(mode);
        let ui = &mut cols[1];
        kit::block(ui, "Свет", |ui| {
            let mut on = !ks.off;
            if ks.connected() && switch_row(ui, &mut on, "Подсветка включена", "") {
                self.demo = None;
                self.kb.set_on(on);
            }
            kit::slider(ui, "Яркость", &mut self.s.brightness, 0..=5, |v| format!("{v} из 5"));
            kit::slider(ui, "Скорость", &mut self.s.speed, 0..=5, |v| format!("{v} из 5"));
            if custom && !ks.wired() {
                kit::cap(ui, "Для этого эффекта подключите кабель.");
            }
            if let Some(n) = &ks.note {
                ui.add(egui::Label::new(egui::RichText::new(n).size(12.5).color(kit::colors().bad)).wrap());
            }
        });
        kit::block(ui, "Цвет", |ui| {
            if manual && !custom {
                switch_row(ui, &mut self.s.rainbow, "Радуга", "");
            }
            if manual && (custom || !self.s.rainbow) {
                hex_row(ui, "kb_light_hex", &mut self.color_text, &mut self.kb_color);
                swatches(ui, &mut self.kb_color);
            } else if !manual {
                kit::cap(ui, if self.s.sync_light { "Цвета берутся из гифки." } else { "Этот эффект всегда радужный." });
            }
        });
        kit::block(ui, "Направление", |ui| {
            let names = ["Вариант 1", "Вариант 2", "Вариант 3", "Вариант 4"];
            if let Some(i) = kit::segments(ui, &names, Some(self.s.direction.clamp(0, 3) as usize)) {
                self.s.direction = i as i32;
            }
        });
        kit::block(ui, "Вместе с гифкой", |ui| {
            switch_row(ui, &mut self.s.sync_light, "Повторять гифку с экранчика", "");
            if self.s.sync_light {
                let names = ["Картинка", "Волна от экрана", "Один цвет"];
                if let Some(i) = kit::segments(ui, &names, Some(self.s.sync_style.clamp(0, 2) as usize)) {
                    self.s.sync_style = i as i32;
                }
                if self.s.sync_style != 2 && !ks.wired() {
                    kit::cap(ui, "Нужен кабель. По радио работает только «Один цвет».");
                }
                if self.scr_frames.len() < 2 {
                    kit::cap(ui, "Выберите гифку на вкладке «Экранчик».");
                }
            }
        });
        ui.horizontal(|ui| {
            let (icon, text) = match self.demo {
                Some(_) => (Icon::Stop, "Остановить"),
                None => (Icon::Play, "Показать эффекты"),
            };
            if kit::icon_button(ui, icon, text, ks.connected())
                .on_hover_text("По очереди, по 4 секунды каждый")
                .clicked()
            {
                if self.demo.is_some() {
                    self.demo = None;
                } else {
                    let now = std::time::Instant::now();
                    self.demo = Some((0, now.checked_sub(Duration::from_secs(10)).unwrap_or(now)));
                }
            }
            if ks.connected() && kit::icon_button(ui, Icon::Reload, "Переподключить", true).clicked() {
                self.kb.reconnect();
            }
        });
        kit::join(ui_parent, cols);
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
        kit::block(ui, "", |ui| {
            let mirror = self.s.paint_mirror && ks.connected();
            self.painter.canvas(ui, &mut self.s, mirror);
            ui.add_space(16.0);
            let hint = KeyPainter::mirror_hint().filter(|_| self.s.paint_mirror);
            switch_row(
                ui,
                &mut self.s.paint_mirror,
                "Показывать, что горит сейчас",
                hint.unwrap_or("Пока рисуете, на схеме ваша раскраска."),
            );
        });
        let mut brush = self.painter.brush;
        let mut apply = false;
        let mut cols = kit::split(ui, &[1., 1.]);
        kit::block(&mut cols[0], "Кисть", |ui| {
            ui.horizontal_top(|ui| {
                rigcontrol_core::color_wheel::color_wheel(ui, "kb_paint_wheel", &mut brush, 150.0);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    swatches(ui, &mut brush);
                    hex_row(ui, "kb_paint_hex", &mut self.paint_text, &mut brush);
                });
            });
            ui.add_space(6.0);
            kit::cap(ui, "Левая кнопка красит, с Shift стирает, правая берёт цвет с клавиши.");
            ui.horizontal(|ui| {
                if kit::icon_button(ui, Icon::Palette, "Залить всё", true).clicked() {
                    self.painter.fill_all(&mut self.s);
                }
                if kit::icon_button(ui, Icon::Trash, "Очистить", true).clicked() {
                    self.painter.clear(&mut self.s);
                }
                if kit::icon_button(ui, Icon::Undo, "", self.painter.can_undo())
                    .on_hover_text("Отменить")
                    .clicked()
                {
                    self.painter.undo(&mut self.s);
                }
            });
        });
        let side = &mut cols[1];
        kit::block(side, "Готовые раскраски", |ui| {
            let names: Vec<&str> = keypaint::PRESETS.iter().map(|p| p.0).collect();
            if let Some(i) = kit::segments(ui, &names, None) {
                self.painter.preset(i, &mut self.s);
            }
        });
        kit::block(side, "Анимация, только по кабелю", |ui| {
            let now = self.s.paint_anim.clamp(0, keypaint::ANIMATIONS.len() as i32 - 1) as usize;
            if let Some(i) = kit::segments(ui, keypaint::ANIMATIONS, Some(now)) {
                self.s.paint_anim = i as i32;
            }
            kit::slider(ui, "Скорость", &mut self.s.paint_speed, 0..=5, |v| format!("{v} из 5"));
        });
        apply |= kit::main_button(side, Icon::Keyboard, "Включить раскраску", ks.connected()).clicked();
        kit::join(ui, cols);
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

    /// Картинка экрана — при входе на страницу, а не при запуске программы.
    fn scr_ensure(&mut self) {
        if !self.scr_loaded {
            self.scr_loaded = true;
            if !self.scr_path.is_empty() {
                self.scr_load();
            }
        }
    }

    /// Отдать кадры экранчика. Файл, который не открылся, повторно не читаем: ошибку уже показали.
    fn scr_release(&mut self) {
        self.scr_tex = None;
        if !self.scr_frames.is_empty() {
            self.scr_frames = Vec::new();
            self.scr_loaded = false;
        }
    }

    /// «Экран» (левая колонка): предпросмотр 128×128, выбор файла, кадр, число кадров, заливка, часы.
    fn ui_screen(&mut self, ui: &mut egui::Ui) {
        let dropped = ui
            .ctx()
            .input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(p) = dropped {
            self.scr_path = p.display().to_string();
            self.scr_load();
        }

        // Предпросмотр экрана клавиатуры.
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 250.0),
            egui::Sense::hover(),
        );
        let frame = egui::Rect::from_center_size(rect.center(), egui::vec2(250.0, 250.0));
        ui.painter().rect(
            frame,
            10.0,
            egui::Color32::BLACK,
            egui::Stroke::new(3.0_f32, kit::colors().line),
        );
        let img_rect = egui::Rect::from_center_size(frame.center(), egui::vec2(226.0, 226.0));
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
                kit::colors().muted,
            );
        }
    }

    fn ui_screen_controls(&mut self, ui: &mut egui::Ui, ks: &rigcontrol_core::kb_light::KbState) {
        let busy = self.scr_upload.as_ref().is_some_and(|u| u.running());
        kit::cap(ui, "Можно просто перетащить файл в окно.");
        if kit::icon_button(ui, Icon::Image, "Выбрать файл", !busy).clicked() {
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

        if !self.scr_path.is_empty() {
            kit::cap(ui, file_name(&self.scr_path));
        }
        if !self.scr_frames.is_empty() {
            let mut reload = false;
            ui.add_space(6.0);
            ui.add_enabled_ui(!busy, |ui| {
                if let Some(i) = kit::segments(ui, &["Заполнить экран", "Вписать целиком"], Some(usize::from(!self.s.crop))) {
                    reload |= self.s.crop != (i == 0);
                    self.s.crop = i == 0;
                }
                if self.scr_frames.len() > 1 || self.s.max_frames != 0 {
                    ui.add_space(6.0);
                    kit::cap(ui, "Кадров в гифке, не больше");
                    let counts = [0, 60, 40, 20, 10];
                    let at = counts.iter().position(|c| *c == self.s.max_frames);
                    if let Some(i) = kit::segments(ui, &["Все", "60", "40", "20", "10"], at) {
                        reload |= self.s.max_frames != counts[i];
                        self.s.max_frames = counts[i];
                    }
                }
            });
            if reload {
                self.scr_load();
            }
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
        if kit::main_button(ui, Icon::Upload, "Отправить на экранчик", can_upload).clicked() {
            self.scr_reported = false;
            // Как OnUpload в C#: поток подсветки стоит, пока идёт заливка (один канал USB на двоих).
            self.kb.pause_for_upload();
            self.scr_upload = Some(ScreenUpload::start(
                self.scr_frames.clone(),
                self.kb.upload_finished(),
            ));
        }
        if !ks.wired() {
            kit::cap(ui, "Картинка заливается только по кабелю.");
        }
        if kit::icon_button(ui, Icon::Clock, "Сверить часы", !busy && ks.connected()).clicked() {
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

        let status = self.svc_status("ARGB").unwrap_or_default();
        kit::block(ui, "", |ui| {
            let w = ui.available_width();
            let size = egui::vec2(w, (w * 0.22).clamp(150.0, 210.0));
            let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let lit = managed.is_some().then_some(frame.as_slice());
            self.led_art.paint(ui, area, Art::Cooler, lit, leds, fans, bri, None);
        });
        if managed.is_some() && status.starts_with("нет связи") {
            kit::block(ui, "", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Контроллер ASUS Aura не отвечает.").on_hover_text(&status);
                    if kit::icon_button(ui, Icon::Reload, "Найти", true).clicked() {
                        self.restart_light();
                    }
                });
            });
        }
        let mode = self.s.argb_mode;
        let board = self.s.argb_board_effect;
        let palette = mode == 5 && !self.s.argb_rainbow;
        let mut cols = kit::split(ui, &[1.15, 1.]);
        {
            let ui = &mut cols[0];
            kit::block(ui, "Режим", |ui| {
                let names: Vec<&str> = ARGB_MODES.iter().map(|m| m.1).collect();
                let at = ARGB_MODES.iter().position(|m| m.0 == mode);
                if let Some(i) = kit::segments(ui, &names, at) {
                    self.s.argb_mode = ARGB_MODES[i].0;
                }
                let long = argb_mode_hint(mode);
                kit::cap(ui, if long.is_empty() { argb_hint(mode) } else { long });
            });
            if mode > 1 {
                kit::block(ui, "Свет", |ui| {
                    kit::slider(ui, "Яркость", &mut self.s.argb_brightness, 0..=100, |v| format!("{v} %"));
                    if !board && matches!(mode, 3..=6) {
                        kit::slider(ui, "Скорость", &mut self.s.argb_speed, 1..=5, |v| format!("{v} из 5"));
                    }
                    if mode == 5 {
                        switch_row(ui, &mut self.s.argb_rainbow, "Радуга", "");
                    }
                    if mode == 7 {
                        let t = cpu_temp.map_or("нет датчика".into(), |t| format!("{t:.0} °C"));
                        kit::cap(ui, format!("Процессор сейчас: {t}"));
                    }
                    if mode == 8 {
                        switch_row(
                            ui,
                            &mut self.s.argb_reverse,
                            "Развернуть направление",
                            "Если свет на вентиляторах бежит навстречу клавиатуре.",
                        );
                    }
                });
            }
            if matches!(mode, 2 | 3 | 6) || palette {
                kit::block(ui, "Цвет", |ui| {
                    ui.horizontal(|ui| {
                        let n = if palette { 3 } else { 1 };
                        for (k, color) in self.argb_colors.iter_mut().enumerate().take(n) {
                            rigcontrol_core::color_wheel::wheel_button(ui, ("argb", k), color);
                        }
                    });
                    swatches(ui, &mut self.argb_colors[0]);
                });
            }
            if mode == 8 {
                kit::block(ui, "Подогнать скорость под клавиатуру", |ui| self.ui_effect_rate(ui));
            }
        }
        {
            let ui = &mut cols[1];
            if mode != 0 {
                kit::block(ui, "Вентиляторы", |ui| {
                    kit::cap(ui, "Сколько в цепочке");
                    let at = (self.s.argb_fans - 1).max(0) as usize;
                    if let Some(i) = kit::segments(ui, &["1", "2", "3", "4", "5", "6"], Some(at)) {
                        self.s.argb_fans = i as i32 + 1;
                    }
                    let max = rigcontrol_core::argb::MAX_LEDS as i32;
                    kit::slider(ui, "Светодиодов", &mut self.s.argb_leds, 1..=max, |v| v.to_string());
                    kit::cap(ui, "Разъём на плате");
                    // Сколько разъёмов у платы — по ответу контроллера (пока не нашли — три, как у AURA).
                    let headers = self
                        .svc_status("ARGB·разъёмы")
                        .and_then(|x| x.parse::<usize>().ok())
                        .unwrap_or(3)
                        .clamp(1, 8);
                    let mut names = vec!["Все".to_string()];
                    names.extend((1..=headers).map(|v| format!("ARGB {v}")));
                    if let Some(i) = kit::segments(ui, &names, Some(self.s.argb_target.max(0) as usize)) {
                        self.s.argb_target = i as i32;
                    }
                });
                kit::block(ui, "Кто рисует свет", |ui| {
                    if let Some(i) = kit::segments(ui, &["RigControl", "Сама плата"], Some(usize::from(board))) {
                        self.s.argb_board_effect = i == 1;
                    }
                    kit::cap(ui, if board {
                        "Свет горит и без программы, но эффекты только простые: цвет, дыхание, радуга."
                    } else {
                        "Работают все эффекты, пока программа запущена."
                    });
                });
            }
            self.ui_armoury(ui);
        }
        kit::join(ui, cols);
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
                                self.restart_light();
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
        kit::block(ui, "Служба подсветки ASUS", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                switch_row(
                    ui,
                    &mut self.s.auto_stop_aura,
                    "Останавливать самой",
                    "Иначе служба ASUS перебивает подсветку. Её автозапуск в Windows не меняется.",
                );
            });
            let state = match &self.armoury_state {
                Some(Ok(state)) => *state,
                Some(Err(e)) => { ui.colored_label(kit::colors().bad, e); return; }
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
                if let Some(text) = self.svc_status("LightingService").filter(|s| s.starts_with("Не удалось")) {
                    ui.colored_label(kit::colors().bad, text);
                }
            }
        });
    }

    /// Подгонка скорости: вентиляторы повторяют эффект прошивки клавиатуры и должны идти в такт.
    /// Как в C# (MainWindow.Argb.cs): ручной множитель или замер «старт → круг → … → готово».
    fn ui_effect_rate(&mut self, ui: &mut egui::Ui) {
        use rigcontrol_core::light_mirror as lm;
        let Some((mode, speed)) = lm::active_effect() else {
            kit::cap(ui, "Нужно, только когда на клавиатуре горит встроенный эффект. Сейчас подгонять нечего.");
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
        kit::cap(ui, "Замер: нажмите «Старт», когда на клавиатуре начинается круг («Спектр» — когда она синяя), «Круг» — на каждом повторе, потом «Готово».");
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
                self.restart_pump();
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
                    ui.painter().circle_filled(dot.center(), 5.0, kit::lerp_color(kit::colors().muted, kit::colors().text, a));
                } else {
                    kit::status_dot(ui.painter(), dot.center(), 5.0, ok);
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(title).font(kit::semibold(15.0)).color(kit::colors().text));
                    if !detail.is_empty() {
                        ui.label(egui::RichText::new(kit::ellipsize(&detail, ((ui.available_width() - 260.0) / 6.8).max(20.0) as usize)).size(12.0).color(kit::colors().muted));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!resetting, |ui| {
                        ui.menu_button("Подключение",|ui|{
                        if ui.button("Сбросить USB экрана")
                            .on_hover_text("Удалить устройство экрана и пересканировать USB, чтобы Windows подняла его заново (как в C#-версии). Помогает, когда помпа зависла на логотипе.")
                            .clicked()
                        {
                            if let Some(s) = &mut self.svc {
                                s.stop_pump();
                            }
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let _ = tx.send(rigcontrol_core::service::reset_pump_usb());
                            });
                            self.pump_reset = Some(rx);
                        }
                        if ui.button("Найти помпу заново").clicked() {
                            self.pump_off = false;
                            self.restart_pump();
                        }
                        });
                        let label = if self.pump_off { "Запустить" } else { "Остановить" };
                        if ui.add(egui::Button::new(egui::RichText::new(label).font(kit::semibold(13.0)))).clicked() {
                            self.pump_off = !self.pump_off;
                            self.restart_pump();
                        }
                    });
                });
            });
        });
        ui.add_space(14.0);

        let picture = self.s.cooler_mode == 1;
        if let Some(i) = kit::segments(ui, &["Часы и датчики", "Картинка или гифка"], Some(usize::from(picture))) {
            self.s.cooler_mode = i as i32;
        }
        ui.add_space(10.0);
        let mut cols = kit::split(ui, &[1.6, 1.]);
        if picture {
            kit::block(&mut cols[0], "Что показывать", |ui| self.ui_pump_image(ui));
        } else {
            kit::block(&mut cols[0], "Экран", |ui| {
                self.editor.show(ui, &mut self.s);
            });
            kit::block(&mut cols[1], "Темы", |ui| self.ui_pump_themes(ui));
            kit::block(&mut cols[1], "Фон", |ui| self.ui_pump_background(ui));
        }
        kit::block(&mut cols[1], "Вывод", |ui| self.ui_pump_output(ui, &diag));
        kit::join(ui, cols);
    }

    /// Режим «Картинка или гифка»: выбор файла и предпросмотр (кадры идут как на помпе).
    fn ui_pump_image(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if kit::icon_button(ui, Icon::Image, "Выбрать файл", true).clicked() {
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
        if let Some(i) = kit::segments(ui, &["Заполнить экран", "Вписать целиком"], Some(usize::from(!self.s.crop))) {
            self.s.crop = i == 0;
        }
        ui.add_space(8.0);
        let path = self.s.cooler_image.clone().unwrap_or_default();
        if path.trim().is_empty() {
            ui.label(muted_text(
                "Выберите картинку или гифку — она будет показываться на помпе вместо сцены.",
            ));
            return;
        }
        let (pw, ph) = rigcontrol_core::service::scene_size(self.s.cooler_size, self.s.cooler_rotation);
        let key = format!("{path}|{}|{pw}x{ph}", self.s.crop);
        if self.pump_preview.as_ref().is_none_or(|p| p.key != key) {
            let frames =
                cooler::load_image(std::path::Path::new(&path), pw, ph, 0, self.s.crop, 60)
                    .unwrap_or_default();
            self.pump_preview = Some(PumpPreview {
                key,
                frames,
                shown: None,
                started: std::time::Instant::now(),
            });
        }
        let Some(PumpPreview {
            frames,
            shown,
            started,
            ..
        }) = &mut self.pump_preview
        else {
            return;
        };
        if frames.is_empty() {
            ui.label(egui::RichText::new("Не удалось открыть файл.").color(kit::colors().bad));
            return;
        }
        let delay = |f: &cooler::LcdFrame| u64::from(f.delay_ms.max(20));
        let mut idx = 0;
        if frames.len() > 1 {
            let total: u64 = frames.iter().map(delay).sum();
            let mut t = started.elapsed().as_millis() as u64 % total.max(1);
            for (n, f) in frames.iter().enumerate() {
                if t < delay(f) {
                    idx = n;
                    break;
                }
                t -= delay(f);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        if shown.as_ref().is_none_or(|(n, _)| *n != idx) {
            let img = frames[idx].image();
            let img = egui::ColorImage::from_rgb(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            );
            match shown {
                Some((n, tex)) => {
                    tex.set(img, egui::TextureOptions::LINEAR);
                    *n = idx;
                }
                None => {
                    let tex = ui.ctx().load_texture("pump_img", img, egui::TextureOptions::LINEAR);
                    *shown = Some((idx, tex));
                }
            }
        }
        let Some((_, tex)) = shown else {
            return;
        };
        let (pw, ph) = rigcontrol_core::service::scene_size(self.s.cooler_size, self.s.cooler_rotation);
        let k = (ui.available_width() / pw as f32).min(300.0 / ph as f32);
        let line = egui::vec2(ui.available_width(), ph as f32 * k);
        let (line, _) = ui.allocate_exact_size(line, egui::Sense::hover());
        let rect = egui::Rect::from_center_size(line.center(), egui::vec2(pw as f32 * k, ph as f32 * k));
        egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
            .rounding(10.0)
            .paint_at(ui, rect);
        ui.add_space(6.0);
        ui.label(muted_text(if frames.len() > 1 {
            format!("Гифка: {} кадр.", frames.len())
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
                        ui.allocate_exact_size(egui::vec2(w, (w * 0.62).round()), egui::Sense::click());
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
                        egui::Stroke::new(2.0_f32, kit::colors().accent)
                    } else {
                        egui::Stroke::new(
                            1.0_f32,
                            kit::lerp_color(kit::colors().line, egui::Color32::from_gray(0x60), hover),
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
            "Тема меняет фон и надписи. Потом всё можно поправить.",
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
                    .resize_to_fill(320, 198, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let c = egui::ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    img.as_raw(),
                );
                ctx.load_texture(format!("theme_{name}"), c, wallpaper::SMOOTH)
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
        ui.label(egui::RichText::new(name).color(kit::colors().text));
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
            if kit::icon_button(ui, Icon::Image, "Своя картинка", true).clicked() {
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
            if kit::icon_button(ui, Icon::Trash, "", bg.is_some())
                .on_hover_text("Убрать картинку, останется плавный переход цветов")
                .clicked()
            {
                self.s.cooler_background = None;
            }
        });
        ui.add_space(8.0);
        kit::slider(ui, "Яркость", &mut self.s.cooler_brightness, 0..=100, |v| format!("{v} %"));
    }

    /// «Вывод на экран»: частота, поворот, размер экрана, диагностика.
    fn ui_pump_output(&mut self, ui: &mut egui::Ui, diag: &str) {
        self.s.cooler_fps = self.s.cooler_fps.clamp(1, 10);
        kit::slider(ui, "Частота", &mut self.s.cooler_fps, 1..=10, |v| format!("{v} кадр/с"));
        ui.label(muted_text("Поворот"));
        let turns = [0, 90, 180, 270];
        let at = turns.iter().position(|r| *r == self.s.cooler_rotation);
        if let Some(i) = kit::segments(ui, &["0°", "90°", "180°", "270°"], at) {
            self.s.cooler_rotation = turns[i];
        }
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
        switch_row(ui, &mut self.pump_diag, "Показать диагностику", "");
        if self.pump_diag {
            ui.add_space(4.0);
            let text = if diag.is_empty() {
                "Помпа не подключена.".to_string()
            } else {
                diag.to_string()
            };
            egui::Frame::none()
                .fill(kit::colors().surface)
                .rounding(6.0)
                .inner_margin(egui::Margin::same(8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .monospace()
                                .size(11.0)
                                .color(kit::colors().muted),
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

    /// «Настройки»: вид окна, работа в фоне и логи.
    fn ui_app(&mut self, ui: &mut egui::Ui) {
        let mut cols = kit::split(ui, &[1., 1.]);
        kit::block(&mut cols[0], "Внешний вид", |ui| self.app_look(ui));
        kit::block(&mut cols[0], "Если что-то сломалось", |ui| {
            kit::cap(ui, "Соберёт в один zip настройки, ошибки и последние 10 минут вентиляторов и подсветки. Этот файл можно просто скинуть.");
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                if kit::main_button(ui, Icon::Bug, "Собрать логи", true).clicked() {
                    self.collect_logs();
                }
                if kit::icon_button(ui, Icon::Folder, "Папка настроек", true).clicked() {
                    let _ = std::process::Command::new("explorer").arg(settings::app_dir()).spawn();
                }
            });
        });
        kit::block(&mut cols[1], "Запуск и фон", |ui| self.app_start(ui));
        kit::block(&mut cols[1], "О программе", |ui| {
            kit::h2(ui, concat!("RigControl ", env!("CARGO_PKG_VERSION")));
            kit::cap(ui, memory::label());
            ui.add_space(8.);
            self.app_update(ui);
        });
        kit::join(ui, cols);
    }

    /// «Проверить обновления»: новая версия скачивается и ставится сама.
    fn app_update(&mut self, ui: &mut egui::Ui) {
        use updater::State;
        let ctx = ui.ctx().clone();
        let wake = move || ctx.request_repaint();
        let state = self.updater.state();
        match &state {
            State::Found(release) => {
                kit::h2(ui, &format!("Вышла версия {}", release.version));
                if !release.notes.is_empty() {
                    kit::cap(ui, release.notes.clone());
                }
                ui.add_space(4.);
                if kit::main_button(ui, Icon::Reload, "Обновить", true).clicked() {
                    self.updater.download(release.clone(), wake);
                }
                kit::cap(ui, "Программа скачает новую версию и сама перезапустится. Настройки останутся.");
            }
            State::Loading { done, total } => {
                let part = *done as f32 / (*total).max(1) as f32;
                ui.add(egui::ProgressBar::new(part).text(format!("Скачиваю: {:.0} %", part * 100.)));
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            State::Ready(_) => {
                kit::cap(ui, "Скачано. Сейчас программа перезапустится.");
            }
            State::Idle | State::Checking | State::Latest | State::Failed(_) => {
                let busy = matches!(state, State::Checking);
                let text = if busy { "Проверяю…" } else { "Проверить обновления" };
                if kit::icon_button(ui, Icon::Reload, text, !busy).clicked() {
                    self.updater.check(wake);
                }
                match &state {
                    State::Latest => {
                        kit::cap(ui, "У вас последняя версия.");
                    }
                    State::Failed(e) => {
                        kit::cap(ui, format!("Не получилось: {e}."));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Обновление скачано — выходим, чтобы заменить файлы. Заливку картинки на клавиатуру не прерываем,
    /// а скрытое окно не трогаем: выход дождётся, пока его откроют.
    fn poll_update(&mut self) {
        let uploading = self
            .scr_upload
            .as_ref()
            .is_some_and(|u| matches!(u.state(), UploadState::Running { .. }));
        if self.hidden || self.quitting || uploading {
            return;
        }
        if let Some(staged) = self.updater.take_ready() {
            self.staged = Some(staged);
            self.quitting = true;
        }
    }

    /// Архив — в «Загрузки», сразу выделенным в проводнике.
    fn collect_logs(&mut self) {
        let mut status = self.svc.as_ref().map(|s| s.status()).unwrap_or_default();
        let link = match self.kb.state().link {
            Some(Ok(how)) => how,
            Some(Err(e)) => format!("не найдена: {e}"),
            None => "ещё ищу".into(),
        };
        status.push(("Клавиатура".into(), link));
        status.push(("Мышь".into(), self.mouse.info.clone()));
        status.push(("Вентиляторы".into(), self.fans.state().summary()));
        status.push(("Микрофон".into(), self.maono.model.unwrap_or("не найден").into()));
        let dir = std::env::var_os("USERPROFILE")
            .map(|h| std::path::PathBuf::from(h).join("Downloads"))
            .filter(|d| d.is_dir())
            .unwrap_or_else(settings::app_dir);
        self.msg = match rigcontrol_core::diag::collect(&dir, &status) {
            Ok(path) => {
                let _ = std::process::Command::new("explorer").arg("/select,").arg(&path).spawn();
                format!("Готово: {}", path.display())
            }
            Err(e) => format!("Не получилось собрать логи: {e}"),
        };
    }

    fn app_look(&mut self, ui: &mut egui::Ui) {
        let now = usize::from(self.s.light_theme);
        if let Some(i) = kit::segments(ui, &["Тёмная тема", "Белая тема"], Some(now)) {
            self.s.light_theme = i == 1;
            self.save();
        }
        ui.add_space(10.);
        if switch_row(ui,&mut self.s.motion,"3D-анимации и жидкое стекло","Наклон карточек за мышью, объёмные сердечки, блики и движение фона. В трее всё это останавливается.") {
            self.save();
        }
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            if kit::icon_button(ui, Icon::Image, "Выбрать фон", true).clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Картинки", PICTURES)
                    .pick_file()
                {
                    self.s.wallpaper = Some(p.display().to_string());
                }
            }
            if self.s.wallpaper.is_some() && kit::icon_button(ui, Icon::Undo, "Вернуть Шоколу", true).clicked() {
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
            )).color(kit::colors().bad));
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
                    ui.label(egui::RichText::new(kit::ellipsize(&board, 70)).font(kit::semibold(17.0)).color(kit::colors().text));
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
                    ui.label(egui::RichText::new(line).size(12.5).color(if bad { kit::colors().bad } else { kit::colors().muted }));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let temp = st.cpu_temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "—".into());
                    // Без своей ширины столбец занимал весь остаток строки и прижимался к названию платы.
                    ui.allocate_ui(egui::vec2(84., 44.), |ui| ui.vertical(|ui| {
                        kit::cap(ui, "CPU");
                        ui.label(egui::RichText::new(temp).font(kit::semibold(24.0)).color(kit::colors().text));
                    }));
                });
            });
        });
        ui.add_space(16.0);

        kit::block(ui, "Режим для всех", |ui| {
            let at = self.s.fan_mode_all.max(0) as usize;
            if let Some(i) = kit::segments(ui, &fan_curve::FAN_MODE_NAMES, Some(at)) {
                save |= i != at;
                self.s.fan_mode_all = i as i32;
            }
            kit::cap(ui, "Не ниже 20 %, а от 90 °C на процессоре всегда 100 %. Скорость меняется плавно, без рывков.");
        });
        // Забыть анимацию остановившихся: при новом старте вентилятор снова раскрутится с нуля.
        self.fan_anim.retain(|id, _| active.iter().any(|f| &f.id == id));
        if !st.fans.is_empty() {
            if !self.fan_sel.as_ref().is_some_and(|id| st.fans.iter().any(|f| &f.id == id)) {
                self.fan_sel = active.first().or(st.fans.first()).map(|f| f.id.clone());
            }
            let mut cols = kit::split(ui, &[1., 1.25]);
            for (title, list) in [("Работают", &active), ("Стоят или не подключены", &idle)] {
                if list.is_empty() {
                    continue;
                }
                kit::block(&mut cols[0], title, |ui| {
                    for fan in list {
                        let mode = self.fan_mode_label(&fan.id);
                        let sel = self.fan_sel.as_deref() == Some(fan.id.as_str());
                        if self.fan_row(ui, fan, &mode, sel, dt) {
                            self.fan_sel = Some(fan.id.clone());
                        }
                    }
                });
            }
            let chosen = st.fans.iter().find(|f| Some(&f.id) == self.fan_sel.as_ref()).cloned();
            if let Some(fan) = chosen {
                kit::block(&mut cols[1], &fan.name, |ui| self.fan_settings(ui, &fan, &st, &mut save));
            }
            kit::join(ui, cols);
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

    /// Строка вентилятора: крыльчатка крутится по оборотам, рядом имя, режим и скорость. true — выбрали.
    fn fan_row(&mut self, ui: &mut egui::Ui, fan: &Fan, mode: &str, selected: bool, dt: f32) -> bool {
        use egui::*;
        let (r, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 66.), Sense::click());
        let rpm = fan.rpm.unwrap_or(0.) as f32;
        let anim = self.fan_anim.entry(fan.id.clone()).or_insert(FanAnim { angle: 0.3, omega: 0. });
        // ~2250 об/мин → ~1,6 оборота в секунду на экране; раскрутка и остановка плавные.
        anim.omega += (rpm * 0.0045 - anim.omega) * (1. - (-dt * 1.6).exp());
        anim.angle = (anim.angle + anim.omega * dt) % std::f32::consts::TAU;
        let angle = anim.angle;
        let fill = if selected || hit.hovered() { kit::colors().hover } else { kit::colors().chip };
        ui.painter().rect_filled(r, 12., fill);
        if selected {
            ui.painter().rect_stroke(r, 12., Stroke::new(1.5_f32, kit::colors().accent));
        }
        let art = Rect::from_center_size(r.left_center() + vec2(36., 0.), Vec2::splat(52.));
        let tint = Color32::from_gray(if rpm > 50. { 255 } else { 110 });
        self.led_art.fan_plain(ui, art, Some(angle), tint);
        let shown = ui.ctx().animate_value_with_time(hit.id.with("rpm"), rpm, 0.6);
        let p = ui.painter();
        let x = r.left() + 74.;
        let room = ((r.width() - 74. - 110.) / 7.2).max(6.) as usize;
        p.text(pos2(x, r.top() + 23.), Align2::LEFT_CENTER, kit::ellipsize(&fan.name, room), kit::semibold(14.), kit::colors().text);
        p.text(pos2(x, r.top() + 44.), Align2::LEFT_CENTER, kit::ellipsize(mode, room), FontId::proportional(12.5), kit::colors().muted);
        let right = r.right() - 14.;
        let (speed, load) = if rpm > 50. {
            (format!("{shown:.0} об/мин"), fan.percent.map_or(String::new(), |v| format!("{v:.0} %")))
        } else {
            ("0 об/мин".into(), String::new())
        };
        p.text(pos2(right, r.top() + 23.), Align2::RIGHT_CENTER, speed, kit::semibold(13.5), kit::colors().text);
        p.text(pos2(right, r.top() + 44.), Align2::RIGHT_CENTER, load, FontId::proportional(12.5), kit::colors().muted);
        hit.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }

    /// Настройки выбранного канала: режим, своя скорость или кривая.
    fn fan_settings(&mut self, ui: &mut egui::Ui, fan: &Fan, st: &FanState, save: &mut bool) {
        use fan_curve::{FAN_MIN_PERCENT, FAN_MODE_CURVE, FAN_MODE_FIXED};
        let modes = fan_curve::FAN_MODE_NAMES;
        let id = fan.id.clone();
        let all = self.s.fan_mode_all;
        let own = self.s.fan_modes.as_ref().and_then(|m| m.get(&id)).copied();
        let mut sel = own.unwrap_or(-1);
        let mut names = vec!["Как у всех"];
        names.extend(modes);
        if let Some(i) = kit::segments(ui, &names, Some((sel + 1).max(0) as usize)) {
            sel = i as i32 - 1;
        }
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
            let r = kit::slider(ui, "Скорость", &mut pct, FAN_MIN_PERCENT..=100, |v| format!("{v} %"));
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
                    egui::Stroke::new(2.0_f32, kit::colors().text)
                } else {
                    egui::Stroke::new(2.0_f32, kit::colors().line)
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
    egui::RichText::new(t).color(kit::colors().muted)
}

/// Строка настройки как в PageSettings: заголовок, подсказка и переключатель справа.
fn switch_row(ui: &mut egui::Ui, value: &mut bool, title: &str, hint: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 60.).max(90.);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(
                egui::RichText::new(title).size(14.).color(kit::colors().text),
            );
            if !hint.is_empty() {
                kit::cap(ui, hint);
            }
        });
        let (r, mut response) = ui.allocate_exact_size(egui::vec2(42., 24.), egui::Sense::click());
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
        let col = kit::lerp_color(kit::colors().surface2, kit::colors().accent, k);
        paint.rect(
            r,
            12.,
            col,
            egui::Stroke::new(1_f32, kit::veil(40)),
        );
        let center = r.left_center() + egui::vec2(12. + 18. * k, 0.);
        paint.circle_filled(
            center + egui::vec2(0., 2.),
            9.,
            egui::Color32::from_black_alpha(55),
        );
        paint.circle_filled(center, 8.8, kit::colors().knob);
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
            kit::colors().text,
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
                    kit::colors().ink
                } else {
                    kit::lerp_color(kit::colors().muted, kit::colors().accent, k)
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
            kit::colors().text,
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
                    .fill(kit::colors().surface2)
                    .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(self.toast.clone()).color(kit::colors().text),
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

fn shortcut(p: &egui::Painter, c: egui::Pos2, tab: Tab, color: egui::Color32) {
    let icon = match tab {
        Tab::Devices => Icon::Home,
        Tab::Keyboard => Icon::Keyboard,
        Tab::Mouse => Icon::Mouse,
        Tab::Microphone => Icon::Mic,
        Tab::Fans => Icon::Fan,
        Tab::Pump => Icon::Pump,
        Tab::Argb => Icon::Light,
        Tab::System => Icon::System,
        Tab::App => Icon::Settings,
    };
    icons::draw(p, icon, c, 22., color);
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
        kit::colors().text,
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
        kit::colors().muted,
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
        let dark = Color32::from_black_alpha(if kit::is_light() { 45 } else { 90 });
        liquid::image(&p, tex.id(), shadow, uv, dark, &tilt, 2.);
        liquid::image(&p, tex.id(), place, uv, Color32::WHITE, &tilt, z);
    } else {
        shortcut(&p, tilt.project(art.center(), z), t.tab, kit::colors().accent);
    }

    let left = r.left() + 22.;
    let max = ((art.left() - left) / 6.9) as usize;
    let label = |y: f32, text: String, font: FontId, color: Color32| {
        let at = tilt.project(pos2(left, r.top() + y), 16.);
        p.text(at, Align2::LEFT_CENTER, text, font, color);
    };
    label(30., t.title.into(), kit::semibold(12.5), kit::colors().accent);
    // Длинное имя платы — мельче, чтобы модель читалась целиком.
    let long = t.name.chars().count() > max * 6 / 10;
    label(
        56.,
        kit::ellipsize(&t.name, max.max(8)),
        kit::semibold(if long { 13.5 } else { 19. }),
        kit::colors().text,
    );
    // Подробность длиннее половины плитки — в две строки.
    let detail = p.layout(
        t.detail.clone(),
        FontId::proportional(12.5),
        kit::colors().muted,
        art.left() - left,
    );
    p.galley(
        tilt.project(pos2(left, r.top() + 76.), 16.),
        detail,
        kit::colors().muted,
    );
    let (text, ok) = t.status.line();
    let row = tilt.project(pos2(left + 5., r.bottom() - 26.), 16.);
    kit::status_dot(&p, row, 4., ok);
    p.text(
        row + vec2(15., 0.),
        Align2::LEFT_CENTER,
        kit::ellipsize(&text, max.saturating_sub(1)),
        FontId::proportional(13.),
        if ok { kit::colors().text } else { kit::colors().muted },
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
        if let Some(staged) = self.staged.take() {
            staged.finish();
        }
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
        self.poll_update();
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
            if let Some(mic) = &mut self.mic {
                mic.pause();
            }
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
                self.release_window(ctx);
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
        if kit::is_light() != self.s.light_theme {
            kit::set_light(self.s.light_theme);
            theme::apply(ctx);
            self.window.theme();
        }
        if let Some(e) = liquid::begin(ctx, self.s.motion, self.s.wallpaper.as_deref()) {
            self.msg = format!("Фон не открылся, показан стандартный. {e}");
        }
        let now = ctx.input(|i| i.time);
        if self.entered < 0. {
            self.entered = now;
            // Окно только что открылось: то, что было нужно лишь для запуска, отдаём системе.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(10));
                memory::trim();
            });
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
    use eframe::egui::{self, Rounding, Stroke};
    use rigcontrol_core::ui_kit as kit;

    /// Звать при запуске и после смены темы.
    pub fn apply(ctx: &egui::Context) {
        // Тему выбирают в программе, поэтому за темой Windows egui не следит.
        let (base, mut v) = if kit::is_light() {
            (egui::Theme::Light, egui::Visuals::light())
        } else {
            (egui::Theme::Dark, egui::Visuals::dark())
        };
        ctx.set_theme(base);
        v.panel_fill = kit::colors().window;
        v.window_fill = kit::colors().card;
        v.extreme_bg_color = kit::colors().surface;
        v.faint_bg_color = egui::Color32::from_black_alpha(if kit::is_light() { 14 } else { 70 });
        v.code_bg_color = kit::colors().surface2;
        v.window_stroke = Stroke::new(1.0_f32, kit::colors().line);
        v.window_rounding = Rounding::same(18.0);
        v.menu_rounding = Rounding::same(16.0);
        v.error_fg_color = kit::colors().bad;
        v.hyperlink_color = kit::colors().accent;
        v.selection.bg_fill = kit::colors().accent;
        v.selection.stroke = Stroke::new(1.5_f32, kit::colors().ink);
        v.slider_trailing_fill = true;

        let r = Rounding::same(10.0);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = kit::colors().card;
        w.noninteractive.weak_bg_fill = kit::colors().card;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, kit::colors().line);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, kit::colors().text);
        w.noninteractive.rounding = r;
        w.inactive.bg_fill = kit::colors().surface2;
        w.inactive.weak_bg_fill = kit::colors().surface2;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0_f32, kit::colors().text);
        w.inactive.rounding = r;
        w.hovered.bg_fill = kit::colors().hover;
        w.hovered.weak_bg_fill = kit::colors().hover;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, kit::colors().accent);
        w.hovered.fg_stroke = Stroke::new(1.5_f32, kit::colors().text);
        w.hovered.rounding = r;
        w.active.bg_fill = kit::colors().pressed;
        w.active.weak_bg_fill = kit::colors().pressed;
        w.active.bg_stroke = Stroke::new(1.0_f32, kit::colors().accent);
        w.active.fg_stroke = Stroke::new(1.5_f32, kit::colors().text);
        w.active.rounding = r;
        w.open.bg_fill = kit::colors().surface2;
        w.open.weak_bg_fill = kit::colors().surface2;
        w.open.rounding = r;
        ctx.set_visuals(v);

        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(13.0, 7.0);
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
    // Прежняя версия запускает новую перед самым выходом: ждём, пока она освободит устройства.
    let updated = std::env::args().any(|a| a == updater::DONE_ARG);
    let update_failed = std::env::args().any(|a| a == updater::FAILED_ARG);
    if updated || update_failed {
        single_instance::wait_free(Duration::from_secs(20));
    }
    updater::cleanup();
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
            kit::set_light(Settings::load().light_theme);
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
            let mut app = App::new(tray, rx, background, window);
            if updated {
                app.msg = concat!("Готово, теперь это версия ", env!("CARGO_PKG_VERSION"), ".").into();
            } else if update_failed {
                app.msg = "Обновить не получилось, осталась прежняя версия. Причина есть в «Собрать логи».".into();
            }
            Ok(Box::new(app))
        }),
    )
}
