//! Фон окна: картинка → чёрно-белая с розовыми акцентами. Из неё готовятся две текстуры:
//! резкая (сам фон) и размытая (её преломляют стеклянные карточки, см. [`crate::liquid`]).
use eframe::egui::{ColorImage, Context, Id, TextureFilter, TextureHandle, TextureOptions};
use image::{imageops, imageops::FilterType, DynamicImage, RgbImage};

/// Картинка по умолчанию.
const DEFAULT: &[u8] = include_bytes!("../assets/chocola.jpg");
/// Размер подготовленного фона.
pub const SIZE: (u32, u32) = (1280, 800);
const BLUR: (u32, u32) = (160, 100);
/// Картинки показываются мельче, чем хранятся: с mip-уровнями у них нет «пикселей» и ряби.
pub const SMOOTH: TextureOptions =
    TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

#[derive(Clone)]
pub struct Wallpaper {
    key: String,
    pub sharp: TextureHandle,
    pub blur: TextureHandle,
    /// Исходный кадр целиком, в своих цветах — для карточки на главной.
    pub photo: TextureHandle,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Чёрно-белый кадр, в котором остаётся только розовый (банты, сердечки). Кожа и волосы — серые.
pub fn tone([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (f32::from(r), f32::from(g), f32::from(b));
    let gray = 0.299 * r + 0.587 * g + 0.114 * b;
    let contrast = 236. * smooth(-0.10, 1.08, gray / 255.);
    let pink = smooth(2., 14., b - g) * smooth(8., 34., r - g);
    let mix = |v: f32| (contrast + (v - contrast) * pink).clamp(0., 255.) as u8;
    [mix(r), mix(g * 0.90), mix(b * 0.97)]
}

fn toned(img: &DynamicImage) -> RgbImage {
    let mut img = img.to_rgb8();
    for p in img.pixels_mut() {
        p.0 = tone(p.0);
    }
    img
}

fn upload(ctx: &Context, name: &str, img: &RgbImage, options: TextureOptions) -> TextureHandle {
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        name,
        ColorImage::from_rgb(size, img.as_raw()),
        options,
    )
}

fn open(path: &str) -> Result<DynamicImage, String> {
    if path.is_empty() {
        return image::load_from_memory(DEFAULT).map_err(|e| e.to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    image::load_from_memory(&bytes).map_err(|e| format!("{path}: {e}"))
}

/// Квадрат с лицом для логотипа, значка окна и трея (RGBA, круглая маска).
pub fn avatar(size: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(DEFAULT).ok()?;
    let face = img.crop_imm(130, 60, 500, 500);
    let mut face = face.resize_exact(size, size, FilterType::Lanczos3).to_rgba8();
    let r = size as f32 / 2.;
    for (x, y, p) in face.enumerate_pixels_mut() {
        let [a, b, c] = [p[0], p[1], p[2]];
        let d = (x as f32 + 0.5 - r).hypot(y as f32 + 0.5 - r);
        let alpha = (r - d).clamp(0., 1.);
        // Тонкий розовый ободок, чтобы значок читался и на светлой панели задач.
        let ring = smooth(r * 0.88, r * 0.91, d);
        let k = |v: u8, rim: f32| (f32::from(v) + (rim - f32::from(v)) * ring) as u8;
        p.0 = [k(a, 255.), k(b, 158.), k(c, 196.), (alpha * 255.) as u8];
    }
    Some(face.into_raw())
}

/// Текстуры фона; готовятся один раз и заново — только при смене картинки.
/// Не открылась своя картинка — остаётся стандартная, а ошибка возвращается один раз.
pub fn ensure(ctx: &Context, path: Option<&str>) -> (Option<Wallpaper>, Option<String>) {
    let key = path.unwrap_or_default().trim().to_string();
    let id = Id::new("wallpaper");
    if let Some(w) = ctx.data(|d| d.get_temp::<Wallpaper>(id)) {
        if w.key == key {
            return (Some(w), None);
        }
    }
    let (img, error) = match open(&key) {
        Ok(img) => (Some(img), None),
        Err(e) => (open("").ok(), Some(e)),
    };
    let Some(img) = img else {
        return (None, error);
    };
    let full = toned(&img.resize_to_fill(SIZE.0, SIZE.1, FilterType::CatmullRom));
    let small = imageops::resize(&full, BLUR.0, BLUR.1, FilterType::Triangle);
    let photo = img.resize(640, 640, FilterType::Lanczos3).to_rgb8();
    let w = Wallpaper {
        key,
        // Фон растянут на всё окно и мельче почти не бывает: уменьшенные копии ему не нужны.
        sharp: upload(ctx, "wall", &full, TextureOptions::LINEAR),
        blur: upload(ctx, "wall-blur", &imageops::blur(&small, 4.5), TextureOptions::LINEAR),
        photo: upload(ctx, "wall-photo", &photo, SMOOTH),
    };
    ctx.data_mut(|d| d.insert_temp(id, w.clone()));
    (Some(w), error)
}

/// Окно закрыто в трей: текстуры фона не нужны, при открытии подготовятся снова.
pub fn release(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Wallpaper>(Id::new("wallpaper")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pink_keeps_color() {
        let [r, g, b] = tone([250, 130, 165]);
        assert!(r > g + 80 && b > g, "бант остаётся розовым");
        for skin in [[255, 226, 214], [92, 66, 64], [170, 82, 70]] {
            let [r, g, b] = tone(skin);
            assert!(r.abs_diff(g) < 3 && g.abs_diff(b) < 3, "{skin:?} → серый");
        }
    }

    #[test]
    fn default_picture_and_avatar() {
        assert!(open("").is_ok());
        assert!(open("нет такого файла.png").is_err());
        assert_eq!(avatar(32).map(|v| v.len()), Some(32 * 32 * 4));
    }
}
