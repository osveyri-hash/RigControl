//! «Жидкое стекло» и 3D. Карточка — линза: её сетка берёт размытый фон со смещением у кромки
//! (преломление), сверху ложатся блики. [`Tilt`] поворачивает карточки и картинки в перспективе.
use crate::ui_kit as kit;
use crate::wallpaper::{self, Wallpaper};
use eframe::egui::{epaint::Vertex, *};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

#[derive(Clone, Default)]
struct Scene {
    t: f32,
    moving: bool,
    cursor: Option<Pos2>,
    screen: Rect2,
    /// Сглаженный сдвиг слоёв за курсором, −1..1.
    look: Vec2,
    wall: Option<Wallpaper>,
}
/// Прямоугольник окна (у egui::Rect нет Default).
#[derive(Clone, Copy, Default)]
struct Rect2 {
    center: Pos2,
    size: Vec2,
}

const PARALLAX: f32 = 16.;

fn scene(ctx: &Context) -> Scene {
    ctx.data(|d| d.get_temp(Id::new("optics")).unwrap_or_default())
}
pub fn phase(ctx: &Context) -> f32 {
    scene(ctx).t
}
pub fn motion(ctx: &Context) -> bool {
    scene(ctx).moving
}
/// Картинка целиком — для карточки на главной.
pub fn photo(ctx: &Context) -> Option<TextureHandle> {
    scene(ctx).wall.map(|w| w.photo)
}

/// Начало кадра: фон окна. Возвращает ошибку, если своя картинка не открылась.
pub fn begin(ctx: &Context, enabled: bool, picture: Option<&str>) -> Option<String> {
    let (screen, time, dt, focus, cursor, still) = ctx.input(|i| {
        (
            i.screen_rect(),
            i.time,
            i.stable_dt.min(0.1),
            i.focused,
            i.pointer.hover_pos(),
            i.pointer.time_since_last_movement(),
        )
    });
    let (wall, error) = wallpaper::ensure(ctx, picture);
    let old = scene(ctx).look;
    let target = match cursor {
        Some(c) if enabled && focus => {
            let v = (c - screen.center()) / (screen.size() * 0.5).max(Vec2::splat(1.));
            v.clamp(Vec2::splat(-1.), Vec2::splat(1.))
        }
        _ => Vec2::ZERO,
    };
    let look = if enabled {
        old + (target - old) * (1. - (-dt * 5.).exp())
    } else {
        Vec2::ZERO
    };
    let sc = Scene {
        t: if enabled { time as f32 } else { 0. },
        moving: enabled,
        cursor: cursor.filter(|_| enabled),
        screen: Rect2 {
            center: screen.center(),
            size: screen.size(),
        },
        look,
        wall,
    };
    ctx.data_mut(|d| d.insert_temp(Id::new("optics"), sc.clone()));
    let p = ctx.layer_painter(LayerId::background());
    p.rect_filled(screen, 0., kit::WINDOW);
    backdrop(&p, screen, &sc);
    if enabled {
        for h in HEARTS {
            floating_heart(&p, screen, &sc, h);
        }
        // Плавно, пока мышь движется; экономно, когда окно просто открыто.
        let ms = match (focus, still < 1.5) {
            (true, true) => 16,
            (true, false) => 33,
            _ => 125,
        };
        ctx.request_repaint_after(Duration::from_millis(ms));
    }
    error
}

#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    Panel,
    Tile,
    Dock,
    Selection,
}

fn bell(x: f32) -> f32 {
    1. / (1. + x * x)
}

impl Scene {
    /// Точка окна → координаты на картинке: картинка закрывает окно целиком, с запасом на сдвиг.
    fn uv(&self, p: Pos2, depth: f32) -> Pos2 {
        let tex = vec2(wallpaper::SIZE.0 as f32, wallpaper::SIZE.1 as f32);
        let room = self.screen.size + Vec2::splat(2. * PARALLAX);
        let s = (room.x / tex.x).max(room.y / tex.y).max(0.01);
        let d = p - self.screen.center + self.look * PARALLAX * depth;
        pos2(0.5 + d.x / (tex.x * s), 0.5 + d.y / (tex.y * s))
    }
    /// Две медленные световые волны, 0..1.
    fn waves(&self, pos: Pos2) -> (f32, f32) {
        let x = pos.x / self.screen.size.x.max(1.);
        let y = pos.y / self.screen.size.y.max(1.);
        let t = self.t * 0.22;
        let v = y - 0.42 - 0.31 * (5.3 * x + t * 0.52).cos() - 0.12 * (9. * x - t * 0.8).sin();
        let w = y - 0.70 - 0.32 * (4.2 * x - 0.6 * t + 1.4).sin();
        (bell(v / 0.09), bell(w / 0.08))
    }
}

/// Премультиплицированный цвет с нулевой альфой складывается с тем, что под ним: это свет.
fn glow(r: f32, g: f32, b: f32) -> Color32 {
    let c = |v: f32| v.clamp(0., 255.) as u8;
    Color32::from_rgba_premultiplied(c(r), c(g), c(b), 0)
}

fn grid(m: &mut Mesh, columns: usize, rows: usize, base: u32) {
    let w = columns as u32;
    for j in 1..rows as u32 {
        for i in 1..w {
            let id = base + j * w + i;
            m.add_triangle(id - w - 1, id - w, id);
            m.add_triangle(id - w - 1, id, id - 1);
        }
    }
}

fn backdrop(p: &Painter, screen: Rect, sc: &Scene) {
    const N: (usize, usize) = (49, 33);
    let mut light = Mesh::default();
    let mut image = sc.wall.as_ref().map(|w| Mesh::with_texture(w.sharp.id()));
    for j in 0..N.1 {
        for i in 0..N.0 {
            let f = vec2(i as f32 / (N.0 - 1) as f32, j as f32 / (N.1 - 1) as f32);
            let pos = screen.min + f * screen.size();
            if let Some(m) = &mut image {
                // Темнее сверху и по краям: там меню и заголовок.
                let edge = (f - Vec2::splat(0.5)).length();
                let k = (0.31 - 0.27 * edge) * (0.55 + 0.45 * (f.y * 4.).min(1.));
                let v = (k * 255.) as u8;
                m.vertices.push(Vertex {
                    pos,
                    uv: sc.uv(pos, 0.5),
                    color: Color32::from_rgb(v, v, v),
                });
            }
            let (a, b) = sc.waves(pos);
            light.colored_vertex(
                pos,
                glow(a * 20. + b * 26., a * 19. + b * 10., a * 20. + b * 17.),
            );
        }
    }
    if let Some(mut m) = image {
        grid(&mut m, N.0, N.1, 0);
        p.add(Shape::mesh(m));
    }
    grid(&mut light, N.0, N.1, 0);
    p.add(Shape::mesh(light));
}

// ── Перспектива ─────────────────────────────────────────────────────────────

/// Поворот плоскости вокруг своего центра с перспективой.
#[derive(Clone, Copy, Debug)]
pub struct Tilt {
    pub center: Pos2,
    /// Радианы: вокруг горизонтальной и вертикальной оси.
    pub pitch: f32,
    pub yaw: f32,
    pub scale: f32,
}
impl Tilt {
    pub fn flat(rect: Rect) -> Self {
        Self {
            center: rect.center(),
            pitch: 0.,
            yaw: 0.,
            scale: 1.,
        }
    }
    /// Наклон к курсору: край под мышью уходит вглубь, `k` — сила наведения 0..1.
    pub fn toward_cursor(ctx: &Context, rect: Rect, k: f32, max: f32) -> Self {
        let mut t = Self::flat(rect);
        let id = Id::new(("tilt", rect.min.x as i32, rect.min.y as i32));
        if let Some(c) = scene(ctx).cursor.filter(|c| rect.expand(12.).contains(*c)) {
            let v = (c - rect.center()) / (rect.size() * 0.5);
            ctx.data_mut(|d| d.insert_temp(id, v));
        }
        // Курсор ушёл — плитка возвращается из последнего положения, а не прыгает.
        let v = ctx.data(|d| d.get_temp::<Vec2>(id)).unwrap_or(Vec2::ZERO);
        t.pitch = -v.y * max * k;
        t.yaw = v.x * max * k;
        t
    }
    pub fn project(&self, p: Pos2, z: f32) -> Pos2 {
        const FOCAL: f32 = 900.;
        let v = p - self.center;
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let (x, z) = (v.x * cy + z * sy, z * cy - v.x * sy);
        let (y, z) = (v.y * cp - z * sp, v.y * sp + z * cp);
        self.center + vec2(x, y) * (self.scale * FOCAL / (FOCAL - z).max(FOCAL * 0.3))
    }
}

/// Картинка, парящая на высоте `z` над наклонённой плоскостью.
pub fn image(p: &Painter, tex: TextureId, rect: Rect, uv: Rect, tint: Color32, tilt: &Tilt, z: f32) {
    // Треугольники egui не учитывают перспективу текстуры, поэтому делим на клетки.
    const N: usize = 9;
    let mut m = Mesh::with_texture(tex);
    for j in 0..N {
        for i in 0..N {
            let f = vec2(i as f32, j as f32) / (N - 1) as f32;
            m.vertices.push(Vertex {
                pos: tilt.project(rect.min + f * rect.size(), z),
                uv: uv.min + f * uv.size(),
                color: tint,
            });
        }
    }
    grid(&mut m, N, N, 0);
    p.add(Shape::mesh(m));
}

/// Фотография со скруглёнными углами на наклонённой плоскости.
pub fn photo_plate(p: &Painter, tex: TextureId, rect: Rect, uv: Rect, r: f32, tilt: &Tilt, z: f32) {
    let mut m = Mesh::with_texture(tex);
    let (xs, ys) = (axis(rect.width(), r, 24.), axis(rect.height(), r, 24.));
    for &y in &ys {
        for &x in &xs {
            let pt = round_corner(rect, r, vec2(x, y));
            let f = (pt - rect.min) / rect.size();
            m.vertices.push(Vertex {
                pos: tilt.project(pt, z),
                uv: uv.min + f * uv.size(),
                color: Color32::WHITE,
            });
        }
    }
    grid(&mut m, xs.len(), ys.len(), 0);
    p.add(Shape::mesh(m));
    outline(p, rect, r, tilt, z, Stroke::new(1.5_f32, Color32::from_white_alpha(110)));
}

fn outline_shape(rect: Rect, r: f32, tilt: &Tilt, z: f32, stroke: Stroke) -> Shape {
    Shape::closed_line(contour(rect, r, tilt, z), stroke)
}
/// Контур карточки. Совпавшие точки убираем: у «таблетки» прямых сторон нет, и на повторах
/// сглаживание egui рисует зазубрины.
fn contour(rect: Rect, r: f32, tilt: &Tilt, z: f32) -> Vec<Pos2> {
    let mut pts = kit::rounded_points(rect, r, 8);
    pts.dedup_by(|a, b| a.distance(*b) < 0.05);
    if pts.len() > 1 && pts[0].distance(pts[pts.len() - 1]) < 0.05 {
        pts.pop();
    }
    pts.into_iter().map(|q| tilt.project(q, z)).collect()
}
pub fn outline(p: &Painter, rect: Rect, r: f32, tilt: &Tilt, z: f32, stroke: Stroke) {
    p.add(outline_shape(rect, r, tilt, z, stroke));
}

// ── Стекло ──────────────────────────────────────────────────────────────────

/// Деления сетки: у кромки чаще, там изгибается свет.
fn axis(len: f32, r: f32, step: f32) -> Vec<f32> {
    const EDGE: [f32; 7] = [0., 0.035, 0.10, 0.20, 0.36, 0.55, 0.77];
    let n = ((len - 2. * r) / step).ceil().clamp(1., 140.) as usize;
    let mut a = Vec::with_capacity(n + 16);
    if r > 0. {
        a.extend(EDGE.map(|f| f * r));
    }
    a.extend((0..=n).map(|j| r + (len - 2. * r) * j as f32 / n as f32));
    if r > 0. {
        a.extend(EDGE.iter().rev().map(|f| len - f * r));
    }
    a
}

/// Углы сетки стягиваются в дуги: кромка одной ширины по всему скруглению.
fn round_corner(rect: Rect, r: f32, at: Vec2) -> Pos2 {
    let pt = rect.min + at;
    let d = pt - rect.center();
    let corner = d.abs() - rect.size() * 0.5 + Vec2::splat(r);
    if corner.x > 0. && corner.y > 0. {
        let arc = corner.normalized() * corner.x.max(corner.y);
        return pt + (arc - corner) * vec2(d.x.signum(), d.y.signum());
    }
    pt
}

/// Две сетки: преломлённый фон и свет поверх него.
fn lens(rect: Rect, r: f32, sc: &Scene, kind: Surface, hover: f32, tilt: &Tilt) -> [Mesh; 2] {
    let size = rect.size();
    let r = r.min(0.49 * size.x.min(size.y));
    let (xs, ys) = (axis(size.x, r, 26.), axis(size.y, r, 26.));
    let mut body = match &sc.wall {
        Some(w) => Mesh::with_texture(w.blur.id()),
        None => Mesh::default(),
    };
    let mut light = Mesh::default();
    // Яркость преломлённого фона, плотность стекла и ширина изгиба.
    let (clear, alpha, bend) = match kind {
        Surface::Panel => (0.15, 0.91, 24.),
        Surface::Tile => (0.19, 0.84, 34.),
        Surface::Dock => (0.20, 0.82, 26.),
        Surface::Selection => (0.55, 0.60, 14.),
    };
    let clear = clear + 0.05 * hover;
    let half = size * 0.5 - Vec2::splat(r);
    let sweep = (sc.t * 0.35 + rect.center().x * 0.003 + rect.center().y * 0.006).sin();
    for &y in &ys {
        for &x in &xs {
            let pt = round_corner(rect, r, vec2(x, y));
            let s = pt - rect.center();
            let q = s.abs() - half;
            let outward = q.max(Vec2::ZERO);
            let edge = (r - outward.length() - q.x.max(q.y).min(0.)).max(0.);
            let normal = outward.normalized() * vec2(s.x.signum(), s.y.signum());
            let curve = bell(edge / 5.);
            let pos = tilt.project(pt, 0.);

            let k = clear + 0.30 * curve;
            let v = (k * 255.) as u8;
            body.vertices.push(Vertex {
                pos,
                uv: match &sc.wall {
                    Some(_) => sc.uv(pos - normal * (curve * bend), 0.8),
                    None => epaint::WHITE_UV,
                },
                color: Color32::from_rgba_premultiplied(v, v, v, (alpha * 255.) as u8),
            });

            // Свет падает слева сверху, отражённый — розовый — снизу справа.
            let facing = -(normal.x * 0.52 + normal.y * 0.85);
            let lit = facing.max(0.).powi(3);
            let back = (-facing).max(0.).powi(3);
            let halo = sc.cursor.map_or(0., |c| bell(c.distance(pos) / 95.));
            let rim = bell(edge / 1.1);
            let shine = bell(
                (x - 0.35 * size.x - y * 0.56 - 0.42 * size.x * sweep) / (0.16 * size.x.max(60.)),
            );
            let base = 6.
                + 9. * (1. - y / size.y).powi(3)
                + shine * (5. + 9. * hover)
                + halo * (7. + 12. * hover)
                + rim * (14. + 120. * lit + 60. * halo + 14. * hover)
                + curve * 14. * lit;
            let pink = rim * (95. * back + 46. * hover) + curve * 16. * back + halo * hover * 14.;
            let sel = if kind == Surface::Selection { 1. } else { 0. };
            light.colored_vertex(
                pos,
                glow(
                    base + pink + sel * 74.,
                    base * 0.97 + pink * 0.42 + sel * 30.,
                    base + pink * 0.68 + sel * 50.,
                ),
            );
        }
    }
    grid(&mut body, xs.len(), ys.len(), 0);
    grid(&mut light, xs.len(), ys.len(), 0);
    [body, light]
}

fn shapes(p: &Painter, rect: Rect, r: f32, kind: Surface, hover: f32, tilt: &Tilt) -> Shape {
    if !rect.is_positive() || !rect.is_finite() || !p.clip_rect().intersects(rect.expand(40.)) {
        return Shape::Noop;
    }
    let sc = scene(p.ctx());
    let mut layers = Vec::with_capacity(6);
    // Тень отрывается от фона, когда карточка приподнята.
    let lift = 3. + 9. * hover;
    for (w, a) in [(9., 20), (4., 34)] {
        let mut shadow = contour(rect.expand(w), r + w, tilt, -10.);
        for q in &mut shadow {
            q.y += lift;
        }
        layers.push(Shape::convex_polygon(
            shadow,
            Color32::from_black_alpha(a),
            Stroke::NONE,
        ));
    }
    layers.extend(lens(rect, r, &sc, kind, hover, tilt).map(Shape::mesh));
    layers.push(outline_shape(
        rect,
        r,
        tilt,
        0.,
        Stroke::new(1_f32, Color32::from_white_alpha(26)),
    ));
    if hover > 0. {
        let a = (hover * 120.) as u8;
        let c = kit::ACCENT;
        layers.push(outline_shape(
            rect,
            r,
            tilt,
            0.,
            Stroke::new(1.3_f32, Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)),
        ));
    }
    Shape::Vec(layers)
}
pub fn draw(p: &Painter, rect: Rect, r: f32, kind: Surface, hover: f32) {
    draw_tilted(p, rect, r, kind, hover, &Tilt::flat(rect));
}
pub fn draw_tilted(p: &Painter, rect: Rect, r: f32, kind: Surface, hover: f32, tilt: &Tilt) {
    p.add(shapes(p, rect, r, kind, hover, tilt));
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
            let tilt = Tilt::flat(rect);
            ui.painter().set(
                idx,
                shapes(ui.painter(), rect, 22., Surface::Panel, 0., &tilt),
            );
        }
        response
    }
}

// ── Объёмные сердечки ───────────────────────────────────────────────────────

/// Место (доли окна), размер, скорость, глубина, розовое ли.
struct Floating(f32, f32, f32, f32, f32, bool);
const HEARTS: [Floating; 9] = [
    Floating(0.03, 0.30, 13., 0.8, 1.3, true),
    Floating(0.985, 0.22, 10., 1.1, 0.9, false),
    Floating(0.50, 0.63, 9., 0.9, 0.8, false),
    Floating(0.015, 0.78, 9., 1.2, 1.0, false),
    Floating(0.975, 0.70, 15., 0.7, 1.6, true),
    Floating(0.23, 0.08, 8., 1.0, 0.7, false),
    Floating(0.76, 0.07, 9., 0.8, 1.0, true),
    Floating(0.34, 0.97, 10., 1.0, 1.1, true),
    Floating(0.68, 0.98, 8., 1.3, 0.8, false),
];

fn floating_heart(p: &Painter, screen: Rect, sc: &Scene, h: Floating) {
    let Floating(x, y, size, speed, depth, pink) = h;
    let drift = vec2(
        (sc.t * 0.31 * speed + y * 9.).sin() * 9.,
        (sc.t * 0.43 * speed + x * 7.).sin() * 13.,
    );
    let at = screen.min + vec2(x, y) * screen.size() + drift - sc.look * PARALLAX * depth;
    let color = if pink {
        kit::ACCENT
    } else {
        Color32::from_gray(205)
    };
    heart(p, at, size, sc.t * 0.7 * speed + x * 11., 0.25, color);
}

/// Выпуклое сердечко, повёрнутое на `yaw`: настоящая сетка с освещением, а не картинка.
pub fn heart(p: &Painter, center: Pos2, size: f32, yaw: f32, pitch: f32, color: Color32) {
    const N: usize = 36;
    // Кольца от середины к краю: доля радиуса и высота.
    const RINGS: [(f32, f32); 4] = [(0.35, 0.40), (0.68, 0.31), (0.90, 0.16), (1.0, 0.)];
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let spin = |v: [f32; 3]| {
        let (x, z) = (v[0] * cy + v[2] * sy, v[2] * cy - v[0] * sy);
        [x, v[1] * cp - z * sp, v[1] * sp + z * cp]
    };
    let vertex = |v: [f32; 3], n: [f32; 3]| {
        let v = spin(v);
        let n = spin(n);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-4);
        let lit = ((-0.45 * n[0] - 0.65 * n[1] + 0.62 * n[2]) / len).max(0.);
        let k = 0.24 + 0.72 * lit;
        let spec = lit.powi(18) * 190.;
        let c = |v: u8| (f32::from(v) * k + spec).min(255.) as u8;
        let pos = center + vec2(v[0], v[1]) * (size * 4. / (4. - v[2]));
        (pos, Color32::from_rgb(c(color.r()), c(color.g()), c(color.b())))
    };
    for side in [1_f32, -1.] {
        let mut m = Mesh::default();
        let (pos, c) = vertex([0., 0., 0.43 * side], [0., 0., side]);
        m.colored_vertex(pos, c);
        for (f, h) in RINGS {
            for i in 0..N {
                let a = i as f32 * TAU / N as f32;
                let x = a.sin().powi(3);
                let y = -(13. * a.cos() - 5. * (2. * a).cos() - 2. * (3. * a).cos() - (4. * a).cos())
                    / 16.;
                let (pos, c) = vertex(
                    [x * f, y * f, h * side],
                    [x * f, y * f, side * (1.05 - f)],
                );
                m.colored_vertex(pos, c);
            }
        }
        let front = |m: &Mesh, a: u32, b: u32, c: u32| {
            let v = |i: u32| m.vertices[i as usize].pos;
            let (e, f) = (v(b) - v(a), v(c) - v(a));
            (e.x * f.y - e.y * f.x) * side > 0.
        };
        for i in 0..N as u32 {
            let j = (i + 1) % N as u32;
            let mut tri = vec![(0, 1 + i, 1 + j)];
            for ring in 0..RINGS.len() as u32 - 1 {
                let (a, b) = (1 + ring * N as u32, 1 + (ring + 1) * N as u32);
                tri.extend([(a + i, b + i, b + j), (a + i, b + j, a + j)]);
            }
            for (a, b, c) in tri {
                if front(&m, a, b, c) {
                    m.add_triangle(a, b, c);
                }
            }
        }
        p.add(Shape::mesh(m));
    }
}

/// Кольцевая шкала 0..1 с подписью внутри.
pub fn gauge(p: &Painter, center: Pos2, radius: f32, value: Option<f32>, text: &str, name: &str) {
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        (0..=48)
            .map(|i| {
                let a = PI * 0.75 + PI * 1.5 * (from + (to - from) * i as f32 / 48.);
                center + radius * Vec2::angled(a)
            })
            .collect()
    };
    p.add(Shape::line(
        arc(0., 1.),
        Stroke::new(5_f32, Color32::from_white_alpha(28)),
    ));
    if let Some(v) = value {
        let v = v.clamp(0.02, 1.);
        let color = if v > 0.88 { kit::BAD } else { kit::ACCENT };
        let pts = arc(0., v);
        let end = pts[pts.len() - 1];
        p.add(Shape::line(pts, Stroke::new(5_f32, color)));
        p.circle_filled(end, 4.2, Color32::WHITE);
    }
    p.text(center - vec2(0., 2.), Align2::CENTER_CENTER, text, kit::semibold(18.), kit::TEXT);
    p.text(
        center + vec2(0., radius * 0.80),
        Align2::CENTER_CENTER,
        name,
        kit::semibold(11.),
        kit::MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc() -> Scene {
        Scene {
            screen: Rect2 {
                center: pos2(590., 400.),
                size: vec2(1180., 800.),
            },
            cursor: Some(pos2(60., 40.)),
            ..Default::default()
        }
    }

    #[test]
    fn lens_mesh_stays_inside_bounds() {
        for size in [vec2(11., 9.), vec2(200., 40.), vec2(800., 650.)] {
            let r = Rect::from_min_size(pos2(32., -80.), size);
            for m in lens(r, 24., &sc(), Surface::Tile, 1., &Tilt::flat(r)) {
                assert!(m.is_valid());
                assert!(m.vertices.iter().all(|v| r.expand(0.01).contains(v.pos)));
            }
        }
    }

    #[test]
    fn parallax_never_shows_the_picture_edge() {
        for size in [vec2(1020., 680.), vec2(1180., 800.), vec2(2560., 1080.)] {
            for look in [vec2(-1., -1.), vec2(1., 1.)] {
                let mut s = sc();
                s.screen = Rect2 {
                    center: (size * 0.5).to_pos2(),
                    size,
                };
                s.look = look;
                for corner in [Pos2::ZERO, size.to_pos2()] {
                    let uv = s.uv(corner, 1.);
                    assert!((0. ..=1.).contains(&uv.x) && (0. ..=1.).contains(&uv.y), "{uv:?}");
                }
            }
        }
    }

    #[test]
    fn tilt_keeps_center_and_adds_depth() {
        let r = Rect::from_min_size(pos2(10., 10.), vec2(300., 200.));
        let mut t = Tilt::flat(r);
        assert!((t.project(r.min, 0.) - r.min).length() < 0.01);
        t.yaw = 0.2;
        assert!((t.project(r.center(), 0.) - r.center()).length() < 0.01);
        let left = t.project(r.left_top(), 0.).distance(t.project(r.left_bottom(), 0.));
        let right = t.project(r.right_top(), 0.).distance(t.project(r.right_bottom(), 0.));
        assert!((left - right).abs() > 5., "стороны разной высоты — перспектива");
    }
}
