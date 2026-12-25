//! Обнаружение микрофона без открытия канала управления.
use eframe::egui::Context;

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Maono {
    pub model: Option<&'static str>,
    last: Option<Instant>,
    rx: Option<mpsc::Receiver<Option<&'static str>>>,
}
impl Maono {
    pub fn pending(&self) -> bool {
        self.rx.is_some()
    }
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(value) => {
                    self.model = value;
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
                Err(_) => return,
            }
        }
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let wake = ctx.clone();
        std::thread::spawn(move || {
            use pd200x_core::{model::MicModel, protocol};
            let model = rigcontrol_core::hid::api(&[protocol::VENDOR_ID]).ok().and_then(|api| {
                api.device_list()
                    .find(|d| {
                        d.vendor_id() == protocol::VENDOR_ID
                            && protocol::PRODUCT_IDS.contains(&d.product_id())
                    })
                    .map(|d| MicModel::from_product_id(d.product_id()).name())
            });
            let _ = tx.send(model);
            wake.request_repaint();
        });
    }
}
