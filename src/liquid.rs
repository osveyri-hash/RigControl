//! One continuous, animated light field. Panels resample it through a rounded
//! lens and broaden the highlights to simulate diffusion in smoked glass.
use eframe::egui::*;
use std::time::Duration;

#[derive(Clone, Copy, Default)]
struct Scene {
    t: f32,
    moving: bool,
    cursor: Option<Pos2>,
    size: Vec2,
}
fn scene(ctx: &Context) -> Scene {
    ctx.data(|d| d.get_temp(Id::new("optics")).unwrap_or_default())
}
pub fn phase(ctx: &Context) -> f32 {
    scene(ctx).t
}
pub fn motion(ctx: &Context) -> bool {
    scene(ctx).moving
}

pub fn begin(ctx: &Context, enabled: bool) {
    let (screen, time, focus, cursor) =
        ctx.input(|i| (i.screen_rect(), i.time, i.focused, i.pointer.hover_pos()));
    let sc = Scene {
        size: screen.size(),
        t: if enabled { (time * 0.22) as f32 } else { 0. },
        moving: enabled,
        cursor: if enabled { cursor } else { None },
    };
    ctx.data_mut(|d| d.insert_temp(Id::new("optics"), sc));
    let p = ctx.layer_painter(LayerId::background());
    p.add(field(screen, 0., sc, Surface::Sky, 0.));
    if enabled {
        ctx.request_repaint_after(Duration::from_millis(if focus { 33 } else { 125 }));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    Sky,
    Panel,
    Tile,
    Dock,
    Hero,
    Selection,
}
fn bell(x: f32) -> f32 {
    1. / (1. + x * x)
}
fn light(sc: Scene, pos: Pos2, frost: f32) -> [f32; 3] {
    let x = pos.x / sc.size.x.max(1.);
    let y = pos.y / sc.size.y.max(1.);
    let t = sc.t;
    let v = y - 0.42 - 0.31 * (5.3 * x + t * 0.52).cos() - 0.12 * (9. * x - t * 0.8).sin();
    let w = y - 0.70 - 0.32 * (4.2 * x - 0.60 * t + 1.4).sin();
    let a = bell(v / (0.12 + frost)) * 0.52 + bell((v - 0.038) / (0.025 + frost)) * 0.48;
    let b = bell(w / (0.11 + frost)) * 0.66 + bell((w + 0.07) / (0.029 + frost)) * 0.34;
    let c = bell((x - 0.73 - 0.12 * t.sin()) * 5.) * bell((y - 0.05) * 5.);
    [
        7. + a * 144. + b * 51. + c * 65.,
        5. + a * 33. + b * 42. + c * 39.,
        14. + a * 82. + b * 133. + c * 107.,
    ]
}

fn axis(len: f32, r: f32, step: f32) -> Vec<f32> {
    let n = ((len - 2. * r) / step).ceil().clamp(1., 140.) as usize;
    let mut a = Vec::with_capacity(n + 16);
    if r > 0. {
        for f in [0., 0.035, 0.10, 0.20, 0.36, 0.55, 0.77] {
            a.push(f * r);
        }
    }
    for j in 0..=n {
        a.push(r + (len - 2. * r) * j as f32 / n as f32);
    }
    if r > 0. {
        for f in [0.77, 0.55, 0.36, 0.20, 0.10, 0.035, 0.] {
            a.push(len - f * r);
        }
    }
    a
}

fn field(rect: Rect, r: f32, sc: Scene, kind: Surface, hover: f32) -> Shape {
    if !rect.is_positive() || !rect.is_finite() {
        return Shape::Noop;
    }
    let sky = kind == Surface::Sky;
    let step = if sky { 10. } else { 22. };
    let size = rect.size();
    let r = r.min(0.49 * size.x.min(size.y));
    let xs = axis(size.x, r, step);
    let ys = axis(size.y, r, step);
    let mut m = Mesh::default();
    m.reserve_vertices(xs.len() * ys.len());
    m.reserve_triangles(2 * (xs.len() - 1) * (ys.len() - 1));
    let stride = xs.len() as u32;
    let (density, shade) = match kind {
        Surface::Dock => (0.13, [8., 7., 16.]),
        Surface::Hero => (0.56, [19., 10., 27.]),
        Surface::Tile => (0.135, [8., 8., 14.]),
        Surface::Selection => (0.14, [54., 26., 47.]),
        _ => (0.12, [10., 10., 16.]),
    };
    let center = rect.center();
    for (j, &y) in ys.iter().enumerate() {
        for (i, &x) in xs.iter().enumerate() {
            // Compress only the corner squares. Concentric arcs keep the
            // optical rim at a constant width all the way around a bend.
            let mut pt = rect.min + vec2(x, y);
            let d = pt - center;
            let corner = d.abs() - size * 0.5 + Vec2::splat(r);
            if corner.x > 0. && corner.y > 0. {
                let arc = corner.normalized() * corner.x.max(corner.y);
                pt += (arc - corner) * vec2(d.x.signum(), d.y.signum());
            }
            let rgb = if sky {
                light(sc, pt, 0.008).map(|v| v * 0.44)
            } else {
                let s = pt - center;
                let half = size * 0.5 - Vec2::splat(r);
                let q = s.abs() - half;
                let outward = q.max(Vec2::ZERO);
                let edge = (r - outward.length() - q.x.max(q.y).min(0.)).max(0.);
                let normal = outward.normalized() * vec2(s.x.signum(), s.y.signum());
                let lens = bell(edge / 4.);
                let uv = pt - normal * (lens * 21.);
                let env = light(sc, uv, 0.058 * (1. - lens));
                let spec = (normal.x * 0.52 + normal.y * 0.85).abs().powi(6);
                let halo = sc.cursor.map_or(0., |c| bell(c.distance(pt) / 103.));
                let rim = bell(edge / 0.95) * (8. + 43. * spec + 48. * halo + 18. * hover);
                let shine = bell(
                    (x - 0.28 * size.x - y * 0.56 - 0.4 * size.x * (sc.t + center.y * 0.006).sin())
                        / (0.22 * size.x),
                );
                let fog =
                    4. + 5. * (1. - y / size.y).powi(3) + shine * 4. + hover * 9. + halo * 11.;
                let refl = rim + fog + 9. * lens * spec;
                let k = density + 0.105 * lens;
                [
                    shade[0] + env[0] * k + refl + halo * hover * 27.,
                    shade[1] + env[1] * k + refl * 0.88,
                    shade[2] + env[2] * k + refl * 1.08 + hover * 11.,
                ]
            };
            let id = m.vertices.len() as u32;
            m.colored_vertex(
                pt,
                Color32::from_rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8),
            );
            if i > 0 && j > 0 {
                m.add_triangle(id - stride - 1, id - stride, id);
                m.add_triangle(id - stride - 1, id, id - 1);
            }
        }
    }
    Shape::mesh(m)
}
fn shapes(p: &Painter, rect: Rect, r: f32, kind: Surface, hover: f32) -> Shape {
    if !p.clip_rect().intersects(rect) {
        return Shape::Noop;
    }
    let sc = scene(p.ctx());
    let mut layers = Vec::with_capacity(5);
    for (w, a) in [(7., 24), (3., 41)] {
        layers.push(Shape::rect_filled(
            rect.translate(vec2(0., 3.)).expand(w),
            r + w,
            Color32::from_black_alpha(a),
        ));
    }
    layers.push(field(rect, r, sc, kind, hover));
    layers.push(Shape::rect_stroke(
        rect,
        r,
        Stroke::new(1_f32, Color32::from_white_alpha(15)),
    ));
    if hover > 0. {
        layers.push(Shape::rect_stroke(
            rect,
            r,
            Stroke::new(
                1.3_f32,
                Color32::from_rgba_unmultiplied(255, 168, 225, (hover * 110.) as u8),
            ),
        ));
    }
    Shape::Vec(layers)
}
pub fn draw(p: &Painter, rect: Rect, r: f32, kind: Surface, hover: f32) {
    p.add(shapes(p, rect, r, kind, hover));
}

pub struct Card(pub Frame);
impl Card {
    pub fn inner_margin(mut self, m: Margin) -> Self {
        self.0 = self.0.inner_margin(m);
        self
    }
    pub fn stroke(mut self, s: Stroke) -> Self {
        self.0 = self.0.stroke(s);
        self
    }
    pub fn fill(mut self, c: Color32) -> Self {
        self.0 = self.0.fill(c);
        self
    }
    pub fn show<T>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> T) -> InnerResponse<T> {
        let idx = ui.painter().add(Shape::Noop);
        let response = self.0.show(ui, body);
        let rect = response.response.rect;
        if ui.is_rect_visible(rect) {
            ui.painter()
                .set(idx, shapes(ui.painter(), rect, 16., Surface::Panel, 0.));
        }
        response
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lens_mesh_stays_inside_bounds() {
        for size in [vec2(11., 9.), vec2(200., 40.), vec2(800., 650.)] {
            let r = Rect::from_min_size(pos2(32., -80.), size);
            let Shape::Mesh(m) = field(
                r,
                24.,
                Scene {
                    size: vec2(1180., 800.),
                    ..Default::default()
                },
                Surface::Tile,
                1.,
            ) else {
                panic!()
            };
            assert!(m.is_valid());
            assert!(m.vertices.iter().all(|v| r.expand(0.01).contains(v.pos)));
        }
    }
}
