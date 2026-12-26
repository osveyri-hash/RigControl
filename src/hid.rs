//! Доступ к HID без лишних обходов шины.
//!
//! `HidApi::new()` каждый раз опрашивает все HID-устройства ПК и читает их строки. Пока идёт такой
//! обход, запись в контроллер AURA и в клавиатуру может задержаться. Проверки связи делали это
//! каждые 3 секунды. Здесь готовые контексты живут в запасе, а подробности читаются только
//! у устройств нужных производителей.

use std::ops::Deref;
use std::sync::Mutex;

use hidapi::HidApi;

static POOL: Mutex<Vec<HidApi>> = Mutex::new(Vec::new());

/// Контекст из запаса; вернётся туда сам.
pub struct Api(Option<HidApi>);

impl Deref for Api {
    type Target = HidApi;
    fn deref(&self) -> &HidApi {
        self.0.as_ref().expect("контекст забирает только Drop")
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        if let Some(api) = self.0.take() {
            let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
            if pool.len() < 4 {
                pool.push(api);
            }
        }
    }
}

/// Список устройств только этих производителей.
pub fn api(vendors: &[u16]) -> Result<Api, String> {
    let ready = POOL.lock().unwrap_or_else(|e| e.into_inner()).pop();
    let err = |e: hidapi::HidError| format!("hidapi: {e}");
    let mut api = match ready {
        Some(api) => api,
        None => HidApi::new().map_err(err)?,
    };
    api.reset_devices().map_err(err)?;
    for (i, v) in vendors.iter().enumerate() {
        if !vendors[..i].contains(v) {
            // «Таких устройств нет» — не ошибка: список просто останется пустым.
            let _ = api.add_devices(*v, 0);
        }
    }
    Ok(Api(Some(api)))
}

/// Клавиатура по кабелю и её донгл (производитель у них один).
pub fn keyboard() -> Result<Api, String> {
    api(&[crate::protocol::VENDOR_ID])
}

pub fn mouse() -> Result<Api, String> {
    api(&crate::mouse::VENDORS)
}

pub fn aura() -> Result<Api, String> {
    api(&[crate::aura::VENDOR_ID])
}

pub fn pump() -> Result<Api, String> {
    api(&[crate::cooler::VENDOR_ID])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_goes_back_to_the_pool() {
        drop(api(&[1, 1, 2]).unwrap());
        assert!(!POOL.lock().unwrap().is_empty());
    }
}
