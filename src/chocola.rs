//! Chocola — оформление и обнаружение микрофона без открытия канала управления.
use eframe::egui::*;

use rigcontrol_core::ui_kit as kit;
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
            let model = hidapi::HidApi::new().ok().and_then(|api| {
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
pub fn mic(p: &Painter, r: Rect) {
    let s = r.height().min(144.) / 124.;
    let c = r.center();
    let at = |x: f32, y: f32| c + vec2(x, y) * s;
    let box_at = |x, y, w, h| Rect::from_center_size(at(x, y), vec2(w, h) * s);
    let steel = Color32::from_rgb(95, 87, 107);
    let dark = Color32::from_rgb(25, 24, 32);
    p.line_segment([at(0., 35.), at(0., 56.)], Stroke::new(7. * s, steel));
    p.rect_filled(box_at(0., 57., 60., 6.), 3., steel);
    p.rect_stroke(
        box_at(0., 8., 61., 68.),
        14. * s,
        Stroke::new(5. * s, steel),
    );
    p.rect_filled(box_at(0., -2., 47., 100.), 13. * s, dark);
    p.rect_stroke(
        box_at(0., -2., 47., 100.),
        13. * s,
        Stroke::new(1_f32, steel),
    );
    kit::gradient_rounded(
        p,
        box_at(0., -33., 48., 48.),
        13. * s,
        Color32::from_rgb(85, 77, 91),
        dark,
    );
    for j in 0..10 {
        for i in -5..=5 {
            p.circle_filled(at(i as f32 * 3.65, -50. + j as f32 * 4.), 1.13 * s, dark);
        }
    }
    p.rect_filled(box_at(0., -9., 48., 4.), 1., kit::ACCENT);
    p.circle_filled(at(0., 11.), 10. * s, steel);
    p.circle_filled(at(0., 11.), 8. * s, Color32::BLACK);
    p.line_segment([at(0., 11.), at(3., 5.)], Stroke::new(1.5_f32, kit::TEXT));
    p.text(
        at(0., 32.),
        Align2::CENTER_CENTER,
        "MAONO",
        kit::semibold(8. * s),
        kit::TEXT,
    );
}
