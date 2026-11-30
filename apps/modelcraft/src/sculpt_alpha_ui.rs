//! Imported stamp pictures for the sculpt brushes: an image file becomes a grey square picture
//! in the document (`Command::AddStampPicture`), listed in the Stamp box after the built-in ones
//! and chosen like them. Strokes name the picture by id, so they replay exactly.

use modelcraft_engine::Command;
use modelcraft_engine::sculpt::{Stamp, StampPicture, alpha};

use crate::app::ModelApp;

/// Largest image file read for a stamp picture.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Most pixels an image read for a stamp picture may have (decoding is capped by the codec's
/// limits as well).
pub const MAX_SOURCE_PIXELS: u64 = 64 * 1024 * 1024;

/// Read an image file (PNG, JPEG, EXR and the rest `craft-image-codecs` reads) as grey values:
/// the luminance times the alpha, 0..1.
pub fn read_gray(path: &std::path::Path) -> Result<(u32, u32, Vec<f32>), String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(crate::tlf!("the file is larger than {mb} MB", mb = MAX_FILE_BYTES / (1024 * 1024)));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let image = craft_image_codecs::decode(&bytes).map_err(|e| e.to_string())?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_SOURCE_PIXELS {
        return Err(crate::tlf!(
            "the image is {w} by {h} pixels; a stamp picture takes up to {n} million",
            w = w,
            h = h,
            n = MAX_SOURCE_PIXELS / (1024 * 1024)
        ));
    }
    let gray = image.convert(craft_image_codecs::ChannelLayout::GrayA, craft_image_codecs::SampleType::F32);
    let samples = gray.to_f32_samples().ok_or_else(|| crate::tl!("the image has no samples to read"))?;
    let values: Vec<f32> = samples.chunks_exact(2).map(|c| c.first().copied().unwrap_or(0.0) * c.get(1).copied().unwrap_or(1.0)).collect();
    Ok((w, h, values))
}

/// Import the image at `path` as a stamp picture and choose it for the brush. Returns its id.
pub fn import_file(app: &mut ModelApp, path: &std::path::Path) -> Option<u32> {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let picture = match read_gray(path).and_then(|(w, h, v)| StampPicture::from_gray(&name, w, h, &v, alpha::IMPORT_SIDE).map_err(|e| e.to_string())) {
        Ok(p) => p,
        Err(e) => {
            app.status = crate::tlf!("Import stamp picture failed: {error}", error = e);
            return None;
        }
    };
    let id = picture.id;
    if !app.run(Command::AddStampPicture { name: picture.name, side: picture.side, pixels: picture.pixels }) {
        return None;
    }
    app.brush.stamp = Stamp::Picture { id, turn: 0.0 };
    app.status = crate::tlf!("Stamp picture {name} imported", name = name);
    Some(id)
}

/// Ask for an image file, then [`import_file`].
pub fn import_dialog(app: &mut ModelApp) {
    let exts = ["png", "jpg", "jpeg", "tif", "tiff", "exr", "bmp", "tga", "webp", "psd"];
    if let Some(p) = rfd::FileDialog::new().add_filter(crate::tl!("Images"), &exts).pick_file() {
        import_file(app, &p);
    }
}

/// The name the Stamp box shows for an imported picture.
pub fn picture_name(app: &ModelApp, id: u32) -> String {
    match app.doc.scene.stamps.iter().find(|p| p.id == id) {
        Some(p) if !p.name.is_empty() => p.name.clone(),
        Some(_) => crate::tl!("Imported picture"),
        None => crate::tl!("Missing picture"),
    }
}

/// The Stamp box's entries for imported pictures, then the import entry.
pub fn stamp_entries(app: &mut ModelApp, ui: &mut egui::Ui) {
    let pictures: Vec<(u32, String)> = app.doc.scene.stamps.iter().map(|p| (p.id, p.name.clone())).collect();
    if !pictures.is_empty() {
        ui.separator();
    }
    for (id, name) in pictures {
        let on = matches!(app.brush.stamp, Stamp::Picture { id: now, .. } if now == id);
        let label = if name.is_empty() { crate::tl!("Imported picture") } else { name };
        if ui.selectable_label(on, label).clicked() {
            app.brush.stamp = Stamp::Picture { id, turn: 0.0 };
        }
    }
    ui.separator();
    if ui.button(crate::sculpt_groups_ui::SculptAction::ImportStamp.label()).clicked() {
        ui.close();
        import_dialog(app);
    }
}
