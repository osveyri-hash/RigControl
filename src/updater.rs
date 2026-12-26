//! Обновление из приложения: последний релиз на GitHub, скачивание, проверка SHA-256, замена файлов.
//!
//! Качает curl.exe из самой Windows. Архив не ложится на диск, пока не проверен: программа работает
//! с правами администратора, поэтому подмена файла по дороге недопустима.
//! Работающий exe в Windows нельзя перезаписать, но можно переименовать. Поэтому старые файлы уходят
//! в `.rigcontrol-update\old`, на их место встают новые, а папку удаляет уже новая версия.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::service_link::GUI_EXE;

const LATEST: &str = "https://api.github.com/repos/osveyri-hash/RigControl/releases/latest";
const DOWNLOADS: &str = "https://github.com/osveyri-hash/RigControl/releases/download/";
const ASSET: &str = "RigControl-win-x64.zip";
const WORK_DIR: &str = ".rigcontrol-update";
/// Больше этого ни архив, ни распакованная программа быть не могут.
const MAX_ZIP: u64 = 200 << 20;
const MAX_UNPACKED: usize = 600 << 20;

/// Аргументы, с которыми старая версия запускает программу после замены файлов.
pub const DONE_ARG: &str = "--updated";
pub const FAILED_ARG: &str = "--update-failed";

/// Папку обновления не трогают одновременно уборка при запуске и новая загрузка.
static WORK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: String,
    size: u64,
    sha256: String,
}

/// Проверенная и распакованная версия, которую осталось поставить.
#[derive(Clone, Debug)]
pub struct Staged {
    dir: PathBuf,
    files: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// Новее ничего нет.
    Latest,
    Found(Release),
    Loading {
        done: u64,
        total: u64,
    },
    Ready(Staged),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Updater(Arc<Mutex<State>>);

impl Updater {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().clone()
    }

    /// Проверить в фоне; `wake` — перерисовать окно.
    pub fn check(&self, wake: impl Fn() + Send + 'static) {
        self.run(State::Checking, wake, |_| {
            let json = curl(LATEST, 4 << 20, |_| {})?;
            let release = parse_release(&json)?;
            Ok(if is_newer(&release.version, env!("CARGO_PKG_VERSION")) {
                State::Found(release)
            } else {
                State::Latest
            })
        });
    }

    /// Скачать, проверить и распаковать рядом с программой.
    pub fn download(&self, release: Release, wake: impl Fn() + Send + 'static) {
        let start = State::Loading { done: 0, total: release.size };
        self.run(start, wake, move |up| {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let dir = exe.parent().ok_or("не найдена папка программы")?;
            let zip = curl(&release.url, release.size, |done| {
                *up.lock() = State::Loading { done, total: release.size };
            })?;
            if zip.len() as u64 != release.size || sha256(&zip) != release.sha256 {
                return Err("файл скачался с ошибкой, попробуйте ещё раз".into());
            }
            stage(&zip, dir).map(State::Ready)
        });
    }

    fn run(
        &self,
        start: State,
        wake: impl Fn() + Send + 'static,
        job: impl FnOnce(&Self) -> Result<State, String> + Send + 'static,
    ) {
        *self.lock() = start;
        let up = self.clone();
        std::thread::spawn(move || {
            let end = job(&up).unwrap_or_else(|e| {
                log(&e);
                State::Failed(e)
            });
            *up.lock() = end;
            wake();
        });
    }

    /// Забрать готовую версию, чтобы поставить её при выходе.
    pub fn take_ready(&self) -> Option<Staged> {
        let mut state = self.lock();
        if !matches!(*state, State::Ready(_)) {
            return None;
        }
        match std::mem::take(&mut *state) {
            State::Ready(staged) => Some(staged),
            _ => None,
        }
    }
}

fn log(text: &str) {
    let now = chrono::Local::now().format("%H:%M:%S");
    crate::logfile::append("errors.log", &format!("{now} Обновление: {text}\n"));
}

fn curl(url: &str, limit: u64, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    // Полный путь: рядом с программой не должен найтись чужой curl.exe.
    let exe = if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(root).join("System32").join("curl.exe")
    } else {
        "curl".into()
    };
    let mut cmd = Command::new(exe);
    // -q первым: чужой .curlrc не должен менять загрузку.
    cmd.args(["-q", "--fail", "--silent", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "15", "--speed-limit", "1000", "--speed-time", "30"])
        .args(["--user-agent", "RigControl", "--url", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("не запустился curl из Windows: {e}"))?;
    let mut data = Vec::new();
    let mut read = || -> Result<(), String> {
        let mut out = child.stdout.take().ok_or("нет ответа от curl")?;
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = out.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            data.extend_from_slice(&buf[..n]);
            if data.len() as u64 > limit {
                return Err("GitHub прислал больше, чем обещал".into());
            }
            progress(data.len() as u64);
        }
    };
    let result = read();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    match status.code() {
        Some(0) => Ok(data),
        Some(5 | 6 | 7 | 28 | 35 | 52 | 56) => Err("нет связи с GitHub, проверьте интернет".into()),
        Some(22) => Err("GitHub не отдал файл, попробуйте позже".into()),
        code => Err(format!("загрузка не удалась (curl {})", code.unwrap_or(-1))),
    }
}

fn parse_release(json: &[u8]) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| format!("непонятный ответ GitHub: {e}"))?;
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let version = text(&v["tag_name"]).trim_start_matches('v').to_string();
    if numbers(&version).is_none() {
        return Err("непонятный номер версии в релизе".into());
    }
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == ASSET))
        .ok_or("в релизе нет файла программы")?;
    let release = Release {
        notes: plain_notes(&text(&v["body"])),
        url: text(&asset["browser_download_url"]),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: text(&asset["digest"])
            .strip_prefix("sha256:")
            .unwrap_or_default()
            .to_lowercase(),
        version,
    };
    if !release.url.starts_with(DOWNLOADS)
        || release.sha256.len() != 64
        || release.size == 0
        || release.size > MAX_ZIP
    {
        return Err("релиз на GitHub оформлен не так, как ожидалось".into());
    }
    Ok(release)
}

/// Из описания релиза — только пункты «что нового», без разметки.
fn plain_notes(body: &str) -> String {
    body.lines()
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(|l| format!("• {}", l.replace("**", "").replace('`', "")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.split('.').map(|p| p.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

fn is_newer(new: &str, current: &str) -> bool {
    matches!((numbers(new), numbers(current)), (Some(a), Some(b)) if a > b)
}

/// Распаковать архив в `.rigcontrol-update\new`. Файлы программы пока не меняются.
fn stage(zip: &[u8], dir: &Path) -> Result<Staged, String> {
    let _work = WORK.lock().unwrap_or_else(|e| e.into_inner());
    let entries = unzip(zip)?;
    if !entries.iter().any(|(p, _)| p == Path::new(GUI_EXE)) {
        return Err(format!("в архиве нет {GUI_EXE}"));
    }
    let work = dir.join(WORK_DIR);
    if work.exists() {
        std::fs::remove_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    }
    let mut files = Vec::new();
    for (name, data) in entries {
        let path = work.join("new").join(&name);
        let parent = path.parent().unwrap_or(&work);
        std::fs::create_dir_all(parent)
            .and_then(|_| std::fs::write(&path, data))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        files.push(name);
    }
    // Окно меняем последним: если выключат питание посередине, запустится хотя бы прежнее.
    files.sort_by_key(|p| p == Path::new(GUI_EXE));
    Ok(Staged { dir: dir.into(), files })
}

/// Файлы архива без общей папки `RigControl/`.
fn unzip(zip: &[u8]) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    read_zip(zip).ok_or_else(|| "архив обновления повреждён".to_string())
}

fn read_zip(zip: &[u8]) -> Option<Vec<(PathBuf, Vec<u8>)>> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?) as usize);
    let u32_at = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?) as usize);
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = u32_at(end + 16)?;
    let mut left = MAX_UNPACKED;
    let mut out = Vec::new();
    for _ in 0..u16_at(end + 10)? {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let (method, packed, size) = (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?);
        let (name_len, local) = (u16_at(at + 28)?, u32_at(at + 42)?);
        let name = std::str::from_utf8(zip.get(at + 46..at + 46 + name_len)?).ok()?;
        at += 46 + name_len + u16_at(at + 30)? + u16_at(at + 32)?;
        if name.ends_with('/') {
            continue;
        }
        let path = safe_path(name.strip_prefix("RigControl/")?)?;
        left = left.checked_sub(size)?;
        let from = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let body = zip.get(from..from.checked_add(packed)?)?;
        let data = match method {
            0 => body.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(body, size.saturating_add(1)).ok()?,
            _ => return None,
        };
        if data.len() != size {
            return None;
        }
        out.push((path, data));
    }
    Some(out)
}

/// Имя из архива не должно вывести за пределы папки программы.
fn safe_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', ':', '\0']) {
        return None;
    }
    let path = PathBuf::from(name);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(path)
}

/// Антивирус или помощник датчиков может ещё держать файл: пробуем 5 секунд.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if tries == 20 => return Err(format!("{}: {e}", from.display())),
            Err(_) => tries += 1,
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

impl Staged {
    /// Заменить файлы программы. Не получилось — вернуть всё как было.
    fn install(&self) -> Result<(), String> {
        let work = self.dir.join(WORK_DIR);
        let mut undo: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut swap = || -> Result<(), String> {
            for name in &self.files {
                let (new, old, target) =
                    (work.join("new").join(name), work.join("old").join(name), self.dir.join(name));
                for p in [&old, &target] {
                    if let Some(parent) = p.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("{}: {e}", parent.display()))?;
                    }
                }
                if target.exists() {
                    rename(&target, &old)?;
                    undo.push((old, target.clone()));
                }
                rename(&new, &target)?;
                undo.push((target, new));
            }
            Ok(())
        };
        let result = swap();
        if result.is_err() {
            for (from, to) in undo.iter().rev() {
                if let Err(e) = rename(from, to) {
                    log(&format!("не вернулся прежний файл: {e}"));
                }
            }
        }
        result
    }

    /// Поставить и запустить программу снова. Звать последним, когда устройства уже отпущены.
    pub fn finish(self) {
        let arg = match self.install() {
            Ok(()) => DONE_ARG,
            Err(e) => {
                log(&e);
                FAILED_ARG
            }
        };
        if let Err(e) = Command::new(self.dir.join(GUI_EXE))
            .arg(arg)
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            log(&format!("программа не запустилась снова: {e}"));
        }
    }
}

/// Убрать за прошлым обновлением: прежний exe можно удалить, только когда он закрылся.
pub fn cleanup() {
    let Some(work) = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join(WORK_DIR)))
        .filter(|w| w.exists())
    else {
        return;
    };
    std::thread::spawn(move || {
        for _ in 0..10 {
            {
                let _work = WORK.lock().unwrap_or_else(|e| e.into_inner());
                // Пока ждали, могла начаться новая загрузка: её файлы не трогаем.
                if work.join("new").join(GUI_EXE).exists() || std::fs::remove_dir_all(&work).is_ok() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn sha256(data: &[u8]) -> String {
    // Константы FIPS 180-4: дробные части корней из первых простых чисел.
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut tail = data[data.len() / 64 * 64..].to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend((data.len() as u64 * 8).to_be_bytes());
    for block in data.chunks_exact(64).chain(tail.chunks_exact(64)) {
        let mut w = [0u32; 64];
        for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let [a, b, c, d, e, f, g, last] = v;
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = last
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc_free_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data, pack) in files {
            let body = if *pack { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
            let at = out.len() as u32;
            let mut head = Vec::new();
            for v in [20u16, 0x0800, if *pack { 8 } else { 0 }, 0, 0x21] {
                head.extend(v.to_le_bytes());
            }
            for v in [0, body.len() as u32, data.len() as u32] {
                head.extend(v.to_le_bytes());
            }
            head.extend((name.len() as u16).to_le_bytes());
            head.extend(0u16.to_le_bytes());
            out.extend(b"PK\x03\x04");
            out.extend(&head);
            out.extend(name.as_bytes());
            out.extend(body);
            central.extend(b"PK\x01\x02\x14\0");
            central.extend(&head);
            central.extend([0u8; 10]);
            central.extend(at.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let (size, at, n) = (central.len() as u32, out.len() as u32, files.len() as u16);
        out.extend(central);
        out.extend(b"PK\x05\x06\0\0\0\0");
        for v in [n, n] {
            out.extend(v.to_le_bytes());
        }
        out.extend(size.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rc-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("0.44.0", "0.43.0"));
        assert!(is_newer("0.100.0", "0.99.9"));
        assert!(!is_newer("0.43.0", "0.43.0"));
        assert!(!is_newer("0.42.0", "0.43.0"));
        assert!(!is_newer("0.44.0-beta", "0.43.0"));
    }

    #[test]
    fn sha256_matches_the_standard() {
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn release_answer_is_checked() {
        let make = |url: &str, digest: &str| {
            format!(
                r###"{{"tag_name":"v0.44.0","body":"## Что нового\n\n- **Раз**\n- `Два`","assets":[
                {{"name":"other.zip"}},
                {{"name":"{ASSET}","size":5,"digest":"{digest}","browser_download_url":"{url}"}}]}}"###
            )
        };
        let hash = format!("sha256:{}", "a".repeat(64));
        let url = format!("{DOWNLOADS}v0.44.0/{ASSET}");
        let r = parse_release(make(&url, &hash).as_bytes()).unwrap();
        assert_eq!((r.version.as_str(), r.notes.as_str(), r.size), ("0.44.0", "• Раз\n• Два", 5));
        assert!(parse_release(make("https://example.com/a.zip", &hash).as_bytes()).is_err());
        assert!(parse_release(make(&url, "").as_bytes()).is_err());
        assert!(parse_release(b"{}").is_err());
    }

    #[test]
    fn archive_cannot_escape_the_folder() {
        for bad in ["RigControl/../a", "RigControl//a", "RigControl/C:/a", "RigControl/a\\b", "other/a"] {
            assert!(read_zip(&crc_free_zip(&[(bad, b"x", false)])).is_none(), "{bad}");
        }
        assert!(read_zip(b"PK").is_none());
    }

    #[test]
    fn files_are_replaced_and_old_kept_aside() {
        let dir = folder("ok");
        std::fs::write(dir.join(GUI_EXE), "старая").unwrap();
        std::fs::write(dir.join("свой.txt"), "не трогать").unwrap();
        let gui = format!("RigControl/{GUI_EXE}");
        let zip = crc_free_zip(&[(&gui, b"new", true), ("RigControl/sensors/a.dll", b"dll", false)]);
        let staged = stage(&zip, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join(GUI_EXE)).unwrap(), "старая".as_bytes());
        assert_eq!(staged.files.last().unwrap(), Path::new(GUI_EXE));
        staged.install().unwrap();
        assert_eq!(std::fs::read(dir.join(GUI_EXE)).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("sensors/a.dll")).unwrap(), b"dll");
        assert_eq!(std::fs::read(dir.join("свой.txt")).unwrap(), "не трогать".as_bytes());
        assert!(dir.join(WORK_DIR).join("old").join(GUI_EXE).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_install_restores_everything() {
        let dir = folder("undo");
        std::fs::write(dir.join(GUI_EXE), "старая").unwrap();
        std::fs::write(dir.join("a.txt"), "прежний").unwrap();
        let gui = format!("RigControl/{GUI_EXE}");
        let zip = crc_free_zip(&[(&gui, b"new", true), ("RigControl/a.txt", b"new", true)]);
        let staged = stage(&zip, &dir).unwrap();
        // Файл пропал до установки (например, его забрал антивирус).
        std::fs::remove_file(dir.join(WORK_DIR).join("new").join(GUI_EXE)).unwrap();
        assert!(staged.install().is_err());
        assert_eq!(std::fs::read(dir.join(GUI_EXE)).unwrap(), "старая".as_bytes());
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), "прежний".as_bytes());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
