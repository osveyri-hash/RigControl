//! Порт Autostart.cs: автозапуск задачей планировщика «при входе в систему» с наивысшими правами
//! (без запроса UAC и без ограничения «остановить через 3 дня»). Только Windows.

#[allow(dead_code)]
const TASK_NAME: &str = "RigControl";

pub const UNSAFE_LOCATION_NOTE: &str = "Внимание: rigcontrol.exe или его папку могут менять программы без прав администратора. \
Для автозапуска безопаснее скопировать программу в C:\\Program Files\\RigControl и запускать оттуда.";

/// IsProtectedLocation из C#: exe и его папку могут менять только администраторы, система и
/// TrustedInstaller (как в Program Files)? Проверяются права (DACL), а не путь: папка в Program Files
/// с правами на запись для всех не защищена, а своя папка с закрытыми правами — защищена.
/// Не смогли проверить — считаем, что место не защищено.
#[cfg(windows)]
pub fn is_protected_location(exe: &std::path::Path) -> bool {
    let Some(folder) = exe.parent() else {
        return false;
    };
    if !exe.is_file() {
        return false;
    }
    matches!(acl::lets_others_write(exe), Some(false))
        && matches!(acl::lets_others_write(folder), Some(false))
}

#[cfg(not(windows))]
pub fn is_protected_location(_exe: &std::path::Path) -> bool {
    false
}

/// Права, с которыми можно подменить файл (ReplaceRights в C#): запись и дозапись данных, удаление
/// вложенного и самого объекта, смена разрешений и владельца; плюс GENERIC_ALL и GENERIC_WRITE.
const REPLACE_RIGHTS: u32 = 0x0002 | 0x0004 | 0x0040 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
#[cfg_attr(not(windows), allow(dead_code))]
const TRUSTED_INSTALLER_SID: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// Одна запись «разрешить» из DACL. LetsOthersWrite в C#: true, если она даёт права подмены
/// кому-то, кроме системы, администраторов и TrustedInstaller.
#[cfg_attr(not(windows), allow(dead_code))]
fn ace_lets_others_write(allow: bool, inherit_only: bool, mask: u32, trusted: bool) -> bool {
    allow && !inherit_only && mask & (REPLACE_RIGHTS | GENERIC_ALL | GENERIC_WRITE) != 0 && !trusted
}

#[cfg(windows)]
mod acl {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const INHERIT_ONLY_ACE: u8 = 0x08;
    const WIN_LOCAL_SYSTEM_SID: i32 = 22;
    const WIN_BUILTIN_ADMINISTRATORS_SID: i32 = 26;

    #[repr(C)]
    struct Acl {
        revision: u8,
        sbz1: u8,
        size: u16,
        count: u16,
        sbz2: u16,
    }

    #[repr(C)]
    struct AccessAllowedAce {
        kind: u8,
        flags: u8,
        size: u16,
        mask: u32,
        sid_start: u32,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn GetNamedSecurityInfoW(
            name: *const u16,
            object_type: u32,
            info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut Acl,
            sacl: *mut *mut Acl,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn GetAce(acl: *const Acl, index: u32, ace: *mut *mut c_void) -> i32;
        fn IsWellKnownSid(sid: *const c_void, kind: i32) -> i32;
        fn ConvertSidToStringSidW(sid: *const c_void, out: *mut *mut u16) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    fn sid_string(sid: *const c_void) -> Option<String> {
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: sid указывает внутрь записи ACL, которая жива, пока не освобождён дескриптор;
        // строку выделяет ConvertSidToStringSidW, освобождаем её LocalFree.
        unsafe {
            if ConvertSidToStringSidW(sid, &mut p) == 0 || p.is_null() {
                return None;
            }
            let mut len = 0;
            while *p.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            LocalFree(p.cast());
            Some(s)
        }
    }

    /// Some(true) — кто-то, кроме системы и администраторов, может подменить объект;
    /// None — права прочитать не удалось.
    pub fn lets_others_write(path: &std::path::Path) -> Option<bool> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut dacl: *mut Acl = std::ptr::null_mut();
        let mut sd: *mut c_void = std::ptr::null_mut();
        // SAFETY: строка с нулём на конце; Windows выделяет дескриптор, dacl указывает внутрь него;
        // дескриптор освобождается LocalFree после разбора.
        unsafe {
            let rc = GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            );
            if rc != 0 {
                return None;
            }
            // Пустой (NULL) DACL — доступ у всех.
            let mut result = dacl.is_null();
            if !result {
                for i in 0..u32::from((*dacl).count) {
                    let mut ace: *mut c_void = std::ptr::null_mut();
                    if GetAce(dacl, i, &mut ace) == 0 || ace.is_null() {
                        continue;
                    }
                    let a = &*(ace as *const AccessAllowedAce);
                    if a.kind != ACCESS_ALLOWED_ACE_TYPE {
                        continue;
                    }
                    let sid = std::ptr::addr_of!(a.sid_start).cast::<c_void>();
                    let trusted = IsWellKnownSid(sid, WIN_LOCAL_SYSTEM_SID) != 0
                        || IsWellKnownSid(sid, WIN_BUILTIN_ADMINISTRATORS_SID) != 0
                        || sid_string(sid).as_deref() == Some(super::TRUSTED_INSTALLER_SID);
                    if super::ace_lets_others_write(
                        true,
                        a.flags & INHERIT_ONLY_ACE != 0,
                        a.mask,
                        trusted,
                    ) {
                        result = true;
                        break;
                    }
                }
            }
            LocalFree(sd);
            Some(result)
        }
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// XML задачи: вход в систему, HighestAvailable, без лимита времени, работа от батареи.
pub fn task_xml(exe: &str, args: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>RigControl (Rust)</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><Delay>PT10S</Delay></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{}"</Command><Arguments>{}</Arguments></Exec></Actions>
</Task>
"#,
        xml_escape(exe),
        xml_escape(args)
    )
}

#[cfg(windows)]
fn schtasks(args: &[&str]) -> i32 {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.code().unwrap_or(-1))
        .unwrap_or(-1)
}

/// Что запускать при входе в Windows: фоновую службу rigcontrol-service.exe рядом с программой,
/// а если её нет — саму программу.
pub fn target_exe() -> std::io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let service = exe.with_file_name(crate::service_link::SERVICE_EXE);
    Ok(if service.exists() { service } else { exe })
}

/// Задача «RigControl» общая с C#-версией (то же имя): включённый автозапуск мог остаться от неё.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    /// Задача запускает фоновую службу этой программы.
    This,
    /// Задача запускает само окно (так было до фоновой службы) — её надо пересоздать.
    Legacy,
    /// Задача есть, но запускает другую программу (например, RigControl на C#) — её команда.
    Other(String),
}

/// Команда из XML задачи (`<Command>`), без кавычек и с раскрытыми &amp; и т. п.
pub fn task_command(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    let raw = xml[start..end].trim().trim_matches('"');
    Some(
        raw.replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

/// Вывод schtasks /XML: UTF-16 LE (с BOM или без) или однобайтный.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode(bytes: &[u8]) -> String {
    let utf16 =
        bytes.starts_with(&[0xFF, 0xFE]) || (bytes.len() > 8 && bytes[1] == 0 && bytes[3] == 0);
    if utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>().0.iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{FEFF}')
            .to_string()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(windows)]
pub fn status() -> Status {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .creation_flags(0x0800_0000)
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(out) = out else { return Status::Off };
    if !out.status.success() {
        return Status::Off;
    }
    let Some(cmd) = task_command(&decode(&out.stdout)) else {
        return Status::Other("?".into());
    };
    let lower = |p: std::io::Result<std::path::PathBuf>| {
        p.map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let (target, this) = (lower(target_exe()), lower(std::env::current_exe()));
    let cmd_l = cmd.to_lowercase();
    if !target.is_empty() && cmd_l == target {
        Status::This
    } else if !this.is_empty() && cmd_l == this {
        Status::Legacy
    } else {
        Status::Other(cmd)
    }
}

/// Автозапуск включён и запускает именно эту программу.
#[cfg(windows)]
pub fn is_enabled() -> bool {
    status() == Status::This
}

/// enable=true — создать/пересоздать задачу (args — аргументы запуска, например «profile apply Игры»).
#[cfg(windows)]
pub fn set(enable: bool, args: &str) -> Result<String, String> {
    if !enable {
        if status() == Status::Off {
            return Ok("Автозапуск и так выключен.".into());
        }
        return match schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]) {
            0 => Ok("Автозапуск выключен.".into()),
            c => Err(format!(
                "schtasks /Delete вернул {c} (нужны права администратора?)"
            )),
        };
    }
    let exe = target_exe().map_err(|e| e.to_string())?;
    let xml = task_xml(&exe.to_string_lossy(), args);
    // schtasks /XML ждёт UTF-16 LE с BOM.
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let tmp = write_task_file(&bytes)?;
    let tmp_s = tmp.to_string_lossy().to_string();
    let code = schtasks(&["/Create", "/TN", TASK_NAME, "/XML", &tmp_s, "/F"]);
    let _ = std::fs::remove_file(&tmp);
    if code != 0 {
        return Err(format!(
            "schtasks /Create вернул {code}. Запустите консоль от имени администратора."
        ));
    }
    let mut msg = "Автозапуск включён.".to_string();
    if !is_protected_location(&exe) {
        msg.push('\n');
        msg.push_str(UNSAFE_LOCATION_NOTE);
    }
    Ok(msg)
}

/// WriteTaskFile из C#: задача получит наивысшие права, поэтому файл не должны подменить между записью
/// и чтением — C:\Windows\Temp, случайное имя и create_new (не откроет файл, подложенный заранее).
#[cfg(windows)]
fn write_task_file(bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = format!("RigControl-task-{:x}-{nanos:x}.xml", std::process::id());
    let windir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into());
    let mut last = String::new();
    for dir in [windir.join("Temp"), std::env::temp_dir()] {
        let path = dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                return f.write_all(bytes).map(|_| path).map_err(|e| e.to_string());
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!(
        "Не удалось записать файл задачи автозапуска: {last}"
    ))
}

#[cfg(not(windows))]
pub fn status() -> Status {
    Status::Off
}

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set(_enable: bool, _args: &str) -> Result<String, String> {
    Err("Автозапуск через планировщик есть только в Windows.".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn xml_escapes_path() {
        let x = super::task_xml("C:/A&B/rigcontrol.exe", "profile apply \"Игры\"");
        assert!(x.contains("A&amp;B"));
        assert!(x.contains("&quot;Игры&quot;"));
        assert!(x.contains("HighestAvailable"));
    }

    #[test]
    fn command_from_task_xml() {
        let x = super::task_xml("C:\\Program Files\\R&D\\rigcontrol-gui.exe", "--tray");
        assert_eq!(
            super::task_command(&x).as_deref(),
            Some("C:\\Program Files\\R&D\\rigcontrol-gui.exe")
        );
        let mut utf16 = vec![0xFF, 0xFE];
        for u in x.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(
            super::task_command(&super::decode(&utf16)),
            super::task_command(&x)
        );
        assert_eq!(super::task_command("<Task/>"), None);
    }

    #[test]
    fn replace_rights_like_csharp() {
        use super::ace_lets_others_write as w;
        // Пользователи: чтение и запуск (0x1200A9) — не мешает.
        assert!(!w(true, false, 0x0012_00A9, false));
        // Пользователи: изменение (0x1301BF) — подмена возможна.
        assert!(w(true, false, 0x0013_01BF, false));
        // То же у администраторов или системы — можно.
        assert!(!w(true, false, 0x001F_01FF, true));
        // Запись только для вложенных объектов (InheritOnly) к самому объекту не относится.
        assert!(!w(true, true, super::GENERIC_ALL, false));
        assert!(w(true, false, super::GENERIC_WRITE, false));
        // Запрещающие записи не дают прав.
        assert!(!w(false, false, super::GENERIC_ALL, false));
    }

    #[cfg(windows)]
    #[test]
    fn protected_location_by_acl() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let cmd = std::path::Path::new(&windir)
            .join("System32")
            .join("cmd.exe");
        assert!(super::is_protected_location(&cmd));
        // Своя временная папка: писать в неё может сам пользователь, не только администраторы.
        let tmp = std::env::temp_dir().join(format!("rc-acl-{}.exe", std::process::id()));
        std::fs::write(&tmp, b"x").unwrap();
        let protected = super::is_protected_location(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert!(!protected);
        assert!(!super::is_protected_location(std::path::Path::new(
            "Z:\\нет\\такого.exe"
        )));
    }
}
