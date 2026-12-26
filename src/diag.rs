//! «Собрать логи»: один zip со всем, что нужно для разбора поломки. Пока программа работает,
//! последние минуты вентиляторов и подсветки держатся в памяти, на диск ничего лишнего не пишется.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Десять минут при записи раз в секунду.
const KEEP: usize = 600;

static FANS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static EVENTS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn push(q: &Mutex<VecDeque<String>>, text: String) {
    let mut q = q.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= KEEP {
        q.pop_front();
    }
    q.push_back(format!("{} {text}", chrono::Local::now().format("%H:%M:%S%.3f")));
}

/// Замер вентиляторов: раз в секунду, только в память.
pub fn fans(text: String) {
    push(&FANS, text);
}

/// Событие: задержка подсветки, потеря связи, вмешательство платы.
pub fn event(text: String) {
    push(&EVENTS, text);
}

/// Следит за шагом кадров: долгие паузы и есть рывки подсветки.
pub struct FrameWatch {
    name: &'static str,
    last: Option<Instant>,
    limit: Duration,
    quiet: Option<Instant>,
    skipped: u32,
}

impl FrameWatch {
    pub fn new(name: &'static str, limit: Duration) -> Self {
        Self { name, last: None, limit, quiet: None, skipped: 0 }
    }

    /// Звать на каждом кадре; `send` — сколько заняла отправка.
    pub fn tick(&mut self, send: Duration) {
        let now = Instant::now();
        let gap = self.last.replace(now).map(|t| now - t);
        let Some(gap) = gap.filter(|g| *g > self.limit) else { return };
        if self.quiet.is_some_and(|t| now < t) {
            self.skipped += 1;
            return;
        }
        event(format!(
            "{}: пауза {} мс (отправка {} мс){}",
            self.name,
            gap.as_millis(),
            send.as_millis(),
            if self.skipped > 0 { format!(", до этого пропущено записей: {}", self.skipped) } else { String::new() }
        ));
        self.skipped = 0;
        self.quiet = Some(now + Duration::from_secs(1));
    }
}

fn dump(q: &Mutex<VecDeque<String>>) -> String {
    let q = q.lock().unwrap_or_else(|e| e.into_inner());
    if q.is_empty() {
        return "пусто\n".into();
    }
    q.iter().map(|l| format!("{l}\n")).collect()
}

/// Имя пользователя Windows в путях логам не нужно.
fn hide_home(text: &str) -> String {
    let Some(home) = std::env::var_os("USERPROFILE").map(|h| h.to_string_lossy().into_owned()) else {
        return text.to_string();
    };
    if home.len() < 4 {
        return text.to_string();
    }
    text.replace(&home.replace('\\', "\\\\"), "%USERPROFILE%").replace(&home, "%USERPROFILE%")
}

/// Собрать архив в папку `dir`. `status` — что сейчас говорят устройства.
pub fn collect(dir: &Path, status: &[(String, String)]) -> Result<PathBuf, String> {
    let now = chrono::Local::now();
    let mut report = format!(
        "RigControl {}\n{}\n\n== Устройства\n",
        env!("CARGO_PKG_VERSION"),
        now.format("%d.%m.%Y %H:%M:%S")
    );
    for (part, text) in status {
        report += &format!("{part}: {}\n", text.replace('\n', "\n    "));
    }
    let mut files = vec![
        ("report.txt".to_string(), hide_home(&report)),
        ("fans-live.txt".to_string(), dump(&FANS)),
        ("events.txt".to_string(), dump(&EVENTS)),
    ];
    if let Ok(entries) = std::fs::read_dir(crate::settings::app_dir()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if [".log", ".json", ".flag"].iter().any(|x| name.ends_with(x)) {
                if let Ok(bytes) = std::fs::read(e.path()) {
                    files.push((name, hide_home(&String::from_utf8_lossy(&bytes))));
                }
            }
        }
    }
    let path = dir.join(format!("RigControl-logs-{}.zip", now.format("%Y-%m-%d_%H-%M-%S")));
    let mut out = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    out.write_all(&zip(&files)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, b| {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
        c
    })
}

/// Простой zip без сжатия: логи маленькие, лишняя библиотека ни к чему.
fn zip(files: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, text) in files {
        let (data, at) = (text.as_bytes(), out.len() as u32);
        let mut head = Vec::new();
        // Версия 2.0, имена в UTF-8, без сжатия, дата 01.01.1980.
        for v in [20u16, 0x0800, 0, 0, 0x21] {
            head.extend(v.to_le_bytes());
        }
        for v in [crc32(data), data.len() as u32, data.len() as u32] {
            head.extend(v.to_le_bytes());
        }
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(data);
        central.extend(b"PK\x01\x02");
        central.extend(20u16.to_le_bytes());
        central.extend(&head);
        central.extend([0u8; 10]);
        central.extend(at.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let (size, at, n) = (central.len() as u32, out.len() as u32, files.len() as u16);
    out.extend(central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn archive_is_written() {
        event("проверка".into());
        let path = collect(&std::env::temp_dir(), &[("Помпа".into(), "на связи".into())]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        assert!(String::from_utf8_lossy(&bytes).contains("report.txt"));
        if std::env::var_os("KEEP_ZIP").is_none() {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn frame_watch_reports_only_long_gaps() {
        let mut w = FrameWatch::new("тест-кадры", Duration::from_millis(20));
        w.tick(Duration::ZERO);
        w.tick(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(40));
        w.tick(Duration::ZERO);
        let found = dump(&EVENTS).lines().filter(|l| l.contains("тест-кадры")).count();
        assert_eq!(found, 1);
    }
}
