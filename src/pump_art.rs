//! Встроенные картинки тем экрана помпы. В settings.json они записаны как
//! «pack://application:,,,/Assets/Pink.jpg» (CoolerBackground).

/// Префикс встроенной картинки (LcdRender.IsResource в C#).
pub const PACK: &str = "pack://application:,,,/Assets/";

/// Встроенная картинка по имени файла. У каждой есть вертикальный вариант …Tall.jpg.
pub fn bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "Pink.jpg" => include_bytes!("../assets/themes/Pink.jpg"),
        "PinkTall.jpg" => include_bytes!("../assets/themes/PinkTall.jpg"),
        "Winter.jpg" => include_bytes!("../assets/themes/Winter.jpg"),
        "WinterTall.jpg" => include_bytes!("../assets/themes/WinterTall.jpg"),
        "Gothic.jpg" => include_bytes!("../assets/themes/Gothic.jpg"),
        "GothicTall.jpg" => include_bytes!("../assets/themes/GothicTall.jpg"),
        "Sketch.jpg" => include_bytes!("../assets/themes/Sketch.jpg"),
        "SketchTall.jpg" => include_bytes!("../assets/themes/SketchTall.jpg"),
        "Maid.jpg" => include_bytes!("../assets/themes/Maid.jpg"),
        "MaidTall.jpg" => include_bytes!("../assets/themes/MaidTall.jpg"),
        _ => return None,
    })
}

/// Картинка под форму экрана: для вертикального — вертикальный вариант.
pub fn for_screen(name: &str, tall: bool) -> Option<&'static [u8]> {
    let vertical = tall.then(|| name.replace(".jpg", "Tall.jpg"));
    vertical.as_deref().and_then(bytes).or_else(|| bytes(name))
}

/// Путь к встроенной картинке: «pack://…/Assets/Имя» → «Имя».
pub fn resource_name(path: &str) -> Option<&str> {
    let p = path.trim();
    if !p.to_ascii_lowercase().starts_with("pack://") {
        return None;
    }
    p.rsplit('/').next()
}

/// Путь для settings.json (как пишет C#).
pub fn pack_uri(name: &str) -> String {
    format!("{PACK}{name}")
}

/// Встроенная ли это картинка (pack://…).
pub fn is_resource(path: &str) -> bool {
    resource_name(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_paths() {
        let p = pack_uri("Pink.jpg");
        assert_eq!(resource_name(&p), Some("Pink.jpg"));
        assert_eq!(resource_name("C:/pic.gif"), None);
        for name in crate::lcdscene::all_themes().iter().filter_map(|t| t.image) {
            assert!(bytes(name).is_some(), "{name}");
            assert_ne!(for_screen(name, true), bytes(name), "{name}: нет вертикальной");
        }
    }
}
