//! Fonts for the Text generator: the faces the app carries (egui's own, and the craft-fonts
//! faces the build embedded) are registered with `modelcraft_text::fonts` at start-up, and the
//! Properties page picks one by name.

use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::text::fonts;

/// Register every face the app carries, once. Faces that do not parse are skipped.
pub fn register_fonts() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        for (name, data) in egui::FontDefinitions::default().font_data {
            let bytes: &[u8] = (*data.font).as_ref();
            let _ = fonts::register(&name, bytes.to_vec(), data.index);
        }
        for face in crate::i18n::CRAFT_FONTS {
            let _ = fonts::register(&face.name(), face.bytes, face.index);
        }
    });
}

/// The font picker: "Default" first, then every registered face. Returns the new font name (an
/// empty name is the default) when the choice changed.
pub fn pick_font(ui: &mut egui::Ui, id: ObjectId, current: &str) -> Option<String> {
    let names = fonts::names();
    let mut labels = vec![tl!("Default")];
    labels.extend(names.iter().cloned());
    let cur = if current.is_empty() { 0 } else { names.iter().position(|n| n == current).map_or(0, |i| i + 1) };
    let i = crate::generator_ui::pick(ui, ("text-font", id.0), tl!("Font"), cur, &labels)?;
    Some(if i == 0 { String::new() } else { names.get(i - 1).cloned().unwrap_or_default() })
}
