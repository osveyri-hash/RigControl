//! Только одна копия окна RigControl. Замок — локальный порт 127.0.0.1:PORT:
//! первая копия его занимает и слушает, вторая не может занять, стучится в первую
//! («покажи окно») и сразу выходит. Порт освобождается сам, даже если программа упала.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 47821;
const HELLO: &str = "RIGCONTROL-SHOW";
const REPLY: &str = "RIGCONTROL-OK";

pub enum Instance {
    /// Мы первые: держим замок и слушаем просьбы показать окно.
    First(TcpListener),
    /// Уже запущена другая копия RigControl — ей отправлена просьба показать окно.
    AlreadyRunning,
}

pub fn acquire() -> Instance {
    match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => Instance::First(l),
        Err(_) => {
            if ping_existing() {
                Instance::AlreadyRunning
            } else {
                // Порт занят чем-то чужим — не мешаем запуску.
                match TcpListener::bind(("127.0.0.1", 0)) {
                    Ok(l) => Instance::First(l),
                    Err(_) => Instance::AlreadyRunning,
                }
            }
        }
    }
}

/// Дождаться, пока прежняя копия закроется (после обновления).
pub fn wait_free(limit: Duration) {
    let start = std::time::Instant::now();
    while start.elapsed() < limit && TcpListener::bind(("127.0.0.1", PORT)).is_err() {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Стучимся в уже запущенную копию. true — это действительно RigControl.
fn ping_existing() -> bool {
    let Ok(mut s) =
        TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(500))
    else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1000)));
    if writeln!(s, "{HELLO}").is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).is_ok() && line.trim() == REPLY
}

type ShowFn = Box<dyn Fn() + Send>;

/// Что делать по просьбе второй копии; задаётся, когда окно уже создано.
#[derive(Clone, Default)]
pub struct ShowHook(Arc<Mutex<(Option<ShowFn>, bool)>>);

impl ShowHook {
    /// Задать действие «показать окно». Если просьба пришла раньше — выполнить её сразу.
    pub fn set(&self, on_show: impl Fn() + Send + 'static) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let pending = std::mem::take(&mut g.1);
        if pending {
            on_show();
        }
        g.0 = Some(Box::new(on_show));
    }

    fn show(&self) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match &g.0 {
            Some(f) => f(),
            None => g.1 = true,
        }
    }
}

/// Фоновый поток: отвечает второй копии сразу после захвата замка (а не когда окно уже готово,
/// иначе вторая копия, не дождавшись ответа, сочтёт порт чужим и запустится тоже).
/// На каждую просьбу вызывает действие из [`ShowHook::set`].
pub fn listen(listener: TcpListener) -> ShowHook {
    let hook = ShowHook::default();
    let h = hook.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut s) = conn else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_millis(1000)));
            let mut line = String::new();
            if BufReader::new(&s).read_line(&mut line).is_ok() && line.trim() == HELLO {
                let _ = writeln!(s, "{REPLY}");
                h.show();
            }
        }
    });
    hook
}
