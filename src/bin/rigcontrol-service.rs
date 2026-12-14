//! Совместимый с существующей задачей автозапуска запуск в трее.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use rigcontrol_core::service_link;

fn main() {
    if std::env::args().any(|a| a == "--quit") {
        service_link::quit();
    } else if !service_link::running() {
        if let Some(exe) = service_link::sibling(service_link::GUI_EXE) {
            if let Err(e) = std::process::Command::new(exe).arg("--tray").spawn() {
                rigcontrol_core::logfile::append("errors.log", &format!("RigControl: {e}\n"));
            }
        }
    }
}
