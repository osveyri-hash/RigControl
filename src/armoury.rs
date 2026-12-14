//! Только служба ASUS AURA Sync. Запуск и остановка не меняют тип запуска Windows.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Missing,
    Stopped,
    Running,
    Pending,
}

#[cfg(windows)]
mod scm {
    use super::State;
    use std::{io, ptr};
    use windows_sys::Win32::System::Services::*;

    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns one successfully opened SCM handle.
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }

    fn open(access: u32) -> io::Result<Handle> {
        // SAFETY: null selects the local machine and default database.
        let raw = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let manager = Handle(raw);
        // SAFETY: the manager is live and the service name is static UTF-16 with a terminator.
        let svc = unsafe { OpenServiceW(manager.0, windows_sys::w!("LightingService"), access) };
        if svc.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Handle(svc))
        }
    }

    pub fn state() -> Result<State, String> {
        let svc = match open(SERVICE_QUERY_STATUS) {
            Ok(h) => h,
            Err(e) if e.raw_os_error() == Some(1060) => return Ok(State::Missing),
            Err(e) => return Err(e.to_string()),
        };
        let mut status = SERVICE_STATUS::default();
        // SAFETY: live query handle, writable SERVICE_STATUS.
        if unsafe { QueryServiceStatus(svc.0, &mut status) } == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(match status.dwCurrentState {
            SERVICE_RUNNING => State::Running,
            SERVICE_STOPPED => State::Stopped,
            _ => State::Pending,
        })
    }

    pub fn request(start: bool) -> Result<(), String> {
        let svc =
            open(if start { SERVICE_START } else { SERVICE_STOP }).map_err(|e| e.to_string())?;
        // SAFETY: the handle has the requested access. No start arguments; valid stop output.
        let ok = unsafe {
            if start {
                StartServiceW(svc.0, 0, ptr::null())
            } else {
                ControlService(svc.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default())
            }
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(if start { 1056 } else { 1062 }) {
                return Err(e.to_string());
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod scm {
    use super::State;
    pub fn state() -> Result<State, String> {
        Ok(State::Missing)
    }
    pub fn request(_: bool) -> Result<(), String> {
        Err("Только в Windows".into())
    }
}
pub use scm::state;

fn transition(
    start: bool,
    cancel: &AtomicBool,
    query: impl Fn() -> Result<State, String>,
    request: impl FnOnce(bool) -> Result<(), String>,
) -> Result<bool, String> {
    let target = if start {
        State::Running
    } else {
        State::Stopped
    };
    let from = query()?;
    if from == target || cancel.load(Ordering::Acquire) {
        return Ok(false);
    }
    if from == State::Missing {
        return Err("LightingService не установлена".into());
    }
    if from == State::Pending {
        return Err("Служба меняет состояние".into());
    }
    request(start)?;
    let begin = Instant::now();
    loop {
        if query()? == target {
            return Ok(true);
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(false);
        }
        if begin.elapsed() >= Duration::from_secs(8) {
            return Err("Windows не подтвердила смену состояния LightingService за 8 с".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn change(start: bool) -> Result<(), String> {
    transition(start, &AtomicBool::new(false), state, scm::request).map(|_| ())
}

fn check_conflict(
    current: State,
    present: impl FnOnce() -> Result<bool, String>,
    stop: impl FnOnce() -> Result<bool, String>,
) -> Result<bool, String> {
    if current != State::Running || !present()? {
        return Ok(false);
    }
    stop()
}

/// Запускается только вместе с активным управлением ARGB. Проверка USB нужна
/// и при занятом контроллере, когда открыть его для отправки кадров не удалось.
pub(crate) fn watch(cancel: &AtomicBool, refresh: &AtomicBool, mut report: impl FnMut(String)) {
    let mut previous = String::new();
    while !cancel.load(Ordering::Acquire) {
        let result = state().and_then(|current| {
            check_conflict(
                current,
                || {
                    let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
                    let found = api.device_list().any(|d| {
                        d.vendor_id() == crate::aura::VENDOR_ID
                            && d.usage_page() == crate::aura::USAGE_PAGE
                    });
                    Ok(found)
                },
                || transition(false, cancel, state, scm::request),
            )
        });
        let failed = result.is_err();
        let text = match result {
            Ok(true) => {
                refresh.store(true, Ordering::Release);
                "Служба ASUS LightingService остановлена автоматически.".to_owned()
            }
            Ok(false) => String::new(),
            Err(e) => format!("Не удалось проверить или остановить LightingService — {e}"),
        };
        if text != previous {
            if !text.is_empty() {
                crate::logfile::append(
                    "service.log",
                    &format!("{} AURA {text}\n", chrono::Local::now().format("%H:%M:%S")),
                );
            }
            report(text.clone());
            previous = text;
        }
        for _ in 0..if failed { 100 } else { 8 } {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn only_running_service_and_matching_hardware_trigger_stop() {
        for s in [State::Missing, State::Stopped, State::Pending] {
            assert!(!check_conflict(s, || panic!(), || panic!()).unwrap());
        }
        assert!(!check_conflict(State::Running, || Ok(false), || panic!()).unwrap());
        assert!(check_conflict(State::Running, || Ok(true), || Ok(true)).unwrap());
        assert!(check_conflict(State::Running, || Err("USB".into()), || panic!()).is_err());
    }
    #[test]
    fn stop_is_verified_and_duplicate_requests_are_skipped() {
        let service = Cell::new(State::Running);
        let cancel = AtomicBool::new(false);
        let query = || Ok(service.get());
        assert!(transition(false, &cancel, query, |start| {
            assert!(!start);
            service.set(State::Stopped);
            Ok(())
        })
        .unwrap());
        assert!(!transition(false, &cancel, query, |_| panic!()).unwrap());
        assert!(transition(true, &cancel, query, |start| {
            assert!(start);
            service.set(State::Running);
            Ok(())
        })
        .unwrap());
    }
    #[test]
    fn errors_and_cancellation_are_not_reported_as_success() {
        let cancel = AtomicBool::new(false);
        let query = || Ok(State::Running);
        assert!(transition(false, &cancel, query, |_| Err("denied".into())).is_err());
        let requested = Cell::new(false);
        assert!(transition(
            false,
            &cancel,
            || if requested.get() {
                Err("query".into())
            } else {
                Ok(State::Running)
            },
            |_| {
                requested.set(true);
                Ok(())
            }
        )
        .is_err());
        cancel.store(true, Ordering::Release);
        assert!(!transition(false, &cancel, query, |_| panic!()).unwrap());
    }
}
