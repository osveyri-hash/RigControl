//! «Жидкое стекло» и 3D. Карточка — линза: её сетка берёт размытый фон со смещением у кромки
//! (преломление), сверху ложатся блики. [`Tilt`] поворачивает карточки и картинки в перспективе.
use crate::ui_kit as kit;
use crate::wallpaper::{self, Wallpaper};
use eframe::egui::{epaint::Vertex, *};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

#[derive(Clone, Default)]
struct Scene {
    /// Часы анимации: идут, только пока окном пользуются.
    t: f32,
    /// Время прошлого кадра (egui) и последнего действия мышью или клавиатурой.
    seen: f64,
    used: f64,
    /// Размер физического пикселя в точках окна.
    pixel: f32,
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

/// Окно закрыто в трей: отпустить текстуры фона.
pub fn release(ctx: &Context) {
    let mut sc = scene(ctx);
    sc.wall = None;
    ctx.data_mut(|d| d.insert_temp(Id::new("optics"), sc));
    wallpaper::release(ctx);
}

/// Попросить следующий кадр не раньше чем через `ms`. egui вычитает из паузы длительность кадра,
/// поэтому «16 мс» превращались в ноль и окно рисовалось с частотой монитора. Без фокуса — реже.
pub fn next_frame(ctx: &Context, ms: u64) {
    let (focus, frame) = ctx.input(|i| (i.focused, i.predicted_dt));
    let ms = if focus { ms } else { ms.max(250) };
    ctx.request_repaint_after(Duration::from_millis(ms) + Duration::from_secs_f32(frame));
}

/// Декор замирает, если окном не пользуются столько секунд.
const REST: f64 = 30.;

/// Начало кадра: фон окна. Возвращает ошибку, если своя картинка не открылась.
pub fn begin(ctx: &Context, enabled: bool, picture: Option<&str>) -> Option<String> {
    let (screen, time, focus, cursor, still, touched) = ctx.input(|i| {
        (
            i.screen_rect(),
            i.time,
            i.focused,
            i.pointer.hover_pos(),
            i.pointer.time_since_last_movement(),
            !i.events.is_empty(),
        )
    });
    let (wall, error) = wallpaper::ensure(ctx, picture);
    let last = scene(ctx);
    let used = if touched || last.seen == 0. { time } else { last.used };
    let alive = enabled && focus && time - used < REST;
    let dt = if alive { (time - last.seen).clamp(0., 0.1) as f32 } else { 0. };
    let old = last.look;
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
        t: if enabled { last.t + dt } else { 0. },
        seen: time,
        used,
        pixel: 1. / ctx.pixels_per_point(),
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
    p.rect_filled(screen, 0., kit::colors().window);
    backdrop(&p, screen, &sc);
    if enabled {
        for h in HEARTS {
            floating_heart(&p, screen, &sc, h);
        }
        // Плавно, пока мышь движется; экономно, когда окно просто открыто; без фокуса — стоп.
        if alive {
            next_frame(ctx, if still < 1. { 25 } else { 50 });
        }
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

/// Сглаженная кромка сетки `columns`×`rows`: у обычной сетки egui край ступенчатый («пиксели»),
/// поэтому по контуру добавляется полоска шириной в пиксель, уходящая в прозрачность.
fn feather(m: &mut Mesh, columns: usize, rows: usize, pixel: f32) {
    let (w, h) = (columns as u32, rows as u32);
    let border: Vec<u32> = (0..w)
        .chain((1..h).map(|j| j * w + w - 1))
        .chain((0..w - 1).rev().map(|i| (h - 1) * w + i))
        .chain((1..h - 1).rev().map(|j| j * w))
        .collect();
    let n = border.len();
    let at: Vec<Pos2> = border.iter().map(|i| m.vertices[*i as usize].pos).collect();
    let base = m.vertices.len() as u32;
    for i in 0..n {
        let along = at[(i + 1) % n] - at[(i + n - 1) % n];
        let out = vec2(along.y, -along.x).normalized() * pixel;
        let inner = &mut m.vertices[border[i] as usize];
        inner.pos = at[i] - out * 0.5;
        let uv = inner.uv;
        m.vertices.push(Vertex {
            pos: at[i] + out * 0.5,
            uv,
            color: Color32::TRANSPARENT,
        });
    }
    for i in 0..n as u32 {
        let j = (i + 1) % n as u32;
        let (a, b) = (border[i as usize], border[j as usize]);
        m.add_triangle(a, b, base + j);
        m.add_triangle(a, base + j, base + i);
    }
}

fn backdrop(p: &Painter, screen: Rect, sc: &Scene) {
    const N: (usize, usize) = (37, 25);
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
                // В белой теме картинка, наоборот, проступает сквозь белую дымку.
                let v = if kit::is_light() { (k * 0.85 * 255.) as u8 } else { (k * 255.) as u8 };
                let alpha = if kit::is_light() { v } else { 255 };
                m.vertices.push(Vertex {
                    pos,
                    uv: sc.uv(pos, 0.5),
                    color: Color32::from_rgba_premultiplied(v, v, v, alpha),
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
    feather(&mut m, xs.len(), ys.len(), 1. / p.ctx().pixels_per_point());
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
    let (xs, ys) = (axis(size.x, r, 40.), axis(size.y, r, 40.));
    let mut body = match &sc.wall {
        Some(w) => Mesh::with_texture(w.blur.id()),
        None => Mesh::default(),
    };
    let mut light = Mesh::default();
    // Яркость преломлённого фона, плотность стекла и ширина изгиба.
    // Последнее — сила бликов: у карточек с настройками их нет совсем.
    let (clear, alpha, bend, gloss) = match kind {
        Surface::Panel => (0.13, 0.88, 6., 0.),
        Surface::Tile => (0.14, 0.86, 12., 0.16),
        Surface::Dock => (0.13, 0.88, 8., 0.10),
        Surface::Selection => (0.55, 0.60, 6., 0.30),
    };
    let clear = clear + 0.05 * hover;
    let white = kit::is_light();
    let clear = if white { clear * 0.5 } else { clear };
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

            let k = clear + 0.30 * curve * gloss;
            let v = (k * 255.) as u8;
            // Метка выбранной вкладки в белой теме сплошная: на ней белый значок.
            let (v, alpha) = if white && kind == Surface::Selection { (0, 1.) } else { (v, alpha) };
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
            let base = 5.
                + 4. * (1. - y / size.y).powi(3)
                + gloss
                    * (shine * (5. + 9. * hover)
                        + halo * (7. + 12. * hover)
                        + rim * (14. + 120. * lit + 60. * halo + 14. * hover)
                        + curve * 14. * lit);
            let pink = gloss
                * (rim * (95. * back + 46. * hover) + curve * 16. * back + halo * hover * 14.);
            let sel = if kind == Surface::Selection { 1. } else { 0. };
            if white {
                // Белое стекло: светлая основа, а блик по кромке чуть розовый.
                let c = kit::colors().accent;
                let shade = gloss * (rim * (60. * back + 30. * hover) + curve * 14. * back);
                light.colored_vertex(
                    pos,
                    if sel > 0. {
                        glow(f32::from(c.r()), f32::from(c.g()), f32::from(c.b()))
                    } else {
                        glow(222., 222. - shade, 222. - shade * 0.5)
                    },
                );
                continue;
            }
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
    let pixel = sc.pixel.max(0.25);
    feather(&mut body, xs.len(), ys.len(), pixel);
    feather(&mut light, xs.len(), ys.len(), pixel);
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
    let shade = if kind == Surface::Panel { [(5., 10), (2., 16)] } else { [(9., 14), (4., 24)] };
    for (w, a) in shade {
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
        Stroke::new(1_f32, kit::veil(if kit::is_light() { 26 } else { 11 })),
    ));
    if hover > 0. {
        let a = (hover * 120.) as u8;
        let c = kit::colors().accent;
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
                shapes(ui.painter(), rect, 16., Surface::Panel, 0., &tilt),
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
    heart(p, at, size, sc.t * 0.7 * speed + x * 11., pink);
}

/// Половина ширины сердечка в его текстуре, доля стороны.
const HEART_R: f32 = 0.42;

/// Глянцевое сердечко `n`×`n`: форма надувается как подушка (уравнение Пуассона), поэтому нет ни
/// граней, ни швов; кромка сглажена.
fn heart_image(n: usize, [r, g, b]: [f32; 3]) -> ColorImage {
    let outline: Vec<Vec2> = (0..96)
        .map(|i| {
            let a = i as f32 * TAU / 96.;
            let y = 13. * a.cos() - 5. * (2. * a).cos() - 2. * (3. * a).cos() - (4. * a).cos();
            vec2(a.sin().powi(3), -y / 16. - 0.08)
        })
        .collect();
    let inside = |p: Vec2| {
        let mut odd = false;
        for i in 0..outline.len() {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
                odd = !odd;
            }
        }
        odd
    };
    let place = |v: f32| (v / n as f32 - 0.5) / HEART_R;
    let mut cover = vec![0_f32; n * n];
    for (i, c) in cover.iter_mut().enumerate() {
        for k in 0..16 {
            let (dx, dy) = ((k % 4) as f32 * 0.25 + 0.125, (k / 4) as f32 * 0.25 + 0.125);
            let at = vec2(place((i % n) as f32 + dx), place((i / n) as f32 + dy));
            *c += f32::from(u8::from(inside(at))) / 16.;
        }
    }
    let mut u = vec![0_f32; n * n];
    let f = 1. / (n as f32 * HEART_R).powi(2);
    for _ in 0..n * 2 {
        for y in 1..n - 1 {
            for x in 1..n - 1 {
                let i = y * n + x;
                if cover[i] > 0. {
                    let near = u[i - 1] + u[i + 1] + u[i - n] + u[i + n];
                    u[i] += 1.85 * ((near + f) * 0.25 - u[i]);
                }
            }
        }
    }
    let height: Vec<f32> = u.iter().map(|v| v.max(0.).sqrt() * n as f32 * HEART_R).collect();
    let mut img = ColorImage::new([n, n], Color32::TRANSPARENT);
    for y in 1..n - 1 {
        for x in 1..n - 1 {
            let i = y * n + x;
            if cover[i] <= 0. {
                continue;
            }
            let (dx, dy) = (
                (height[i + 1] - height[i - 1]) * 0.5,
                (height[i + n] - height[i - n]) * 0.5,
            );
            let len = (dx * dx + dy * dy + 1.).sqrt();
            let (nx, ny, nz) = (-dx / len, -dy / len, 1. / len);
            let lit = (-0.42 * nx - 0.62 * ny + 0.66 * nz).max(0.);
            let k = 0.50 + 0.58 * lit;
            let spec = lit.powi(26) * 215. + (1. - nz).powi(3) * 38.;
            let c = |v: f32| ((v * k + spec).min(255.) * cover[i]) as u8;
            img.pixels[i] =
                Color32::from_rgba_premultiplied(c(r), c(g), c(b), (cover[i] * 255.) as u8);
        }
    }
    img
}

/// Объёмное сердечко размера `size` (половина ширины). Рисуется один раз, дальше это два
/// треугольника; `sway` — фаза покачивания, лицом сердечко всегда к нам.
pub fn heart(p: &Painter, center: Pos2, size: f32, sway: f32, pink: bool) {
    let ctx = p.ctx();
    let id = Id::new(("heart", pink));
    let tex = ctx.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        let color = if pink { [255., 132., 180.] } else { [226., 222., 230.] };
        let tex = ctx.load_texture("heart", heart_image(96, color), wallpaper::SMOOTH);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    let half = size / HEART_R * 0.5;
    let (sin, cos) = ((sway * 0.7).sin() * 0.20).sin_cos();
    let turn = 1. - 0.22 * sway.sin().powi(2);
    let mut m = Mesh::with_texture(tex.id());
    for (x, y) in [(-1_f32, -1_f32), (1., -1.), (1., 1.), (-1., 1.)] {
        let v = vec2(x * half * turn, y * half);
        m.vertices.push(Vertex {
            pos: center + vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos),
            uv: pos2((x + 1.) * 0.5, (y + 1.) * 0.5),
            color: Color32::WHITE,
        });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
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
        Stroke::new(5_f32, kit::veil(28)),
    ));
    if let Some(v) = value {
        let v = v.clamp(0.02, 1.);
        let color = if v > 0.88 { kit::colors().bad } else { kit::colors().accent };
        let pts = arc(0., v);
        let end = pts[pts.len() - 1];
        p.add(Shape::line(pts, Stroke::new(5_f32, color)));
        p.circle_filled(end, 4.2, kit::colors().knob);
    }
    p.text(center - vec2(0., 2.), Align2::CENTER_CENTER, text, kit::semibold(18.), kit::colors().text);
    p.text(
        center + vec2(0., radius * 0.80),
        Align2::CENTER_CENTER,
        name,
        kit::semibold(11.),
        kit::colors().muted,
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
                assert!(m.vertices.iter().all(|v| r.expand(0.6).contains(v.pos)));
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
    fn heart_is_smooth_and_fits_its_texture() {
        let img = heart_image(96, [255., 132., 180.]);
        let alpha = |x: usize, y: usize| img.pixels[y * 96 + x].a();
        assert_eq!(alpha(48, 50), 255);
        assert!((0..96).all(|i| alpha(i, 0) == 0 && alpha(0, i) == 0 && alpha(95, i) == 0));
        assert!(img.pixels.iter().any(|c| (40..220).contains(&c.a())), "кромка сглажена");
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
