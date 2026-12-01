//! Loading a picture into an image field: the file is read as grey values (as stamp pictures
//! are, `crate::sculpt_alpha_ui::read_gray`), resampled to a square of [`SIDE`] pixels and set
//! on the field with one `set_field` command, so it is one undo step and the picture is saved
//! with the project.

use std::sync::Arc;

use modelcraft_engine::Command;
use modelcraft_engine::field::{Field, Shape};
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::sculpt::StampPicture;

use crate::app::ModelApp;

/// The side of the square picture a loaded image becomes.
pub const SIDE: u32 = 256;

/// The image at `path` as a square grey picture of [`SIDE`] pixels.
pub fn read_picture(path: &std::path::Path) -> Result<(u32, Vec<u8>), String> {
    let (w, h, values) = crate::sculpt_alpha_ui::read_gray(path)?;
    let p = StampPicture::from_gray("", w, h, &values, SIDE).map_err(|e| e.to_string())?;
    Ok((p.side, p.pixels))
}

/// Load the image at `path` into the image field `id`, keeping its size and tiling.
pub fn load_file(app: &mut ModelApp, id: ObjectId, path: &std::path::Path) -> bool {
    let Some(ObjectKind::Field { field }) = app.doc.scene.get(id).map(|o| o.kind.clone()) else { return false };
    let (size, tile) = match field.shape {
        Shape::Image { size, tile, .. } => (size, tile),
        _ => (2.0, false),
    };
    match read_picture(path) {
        Ok((side, pixels)) => {
            let field = Field { shape: Shape::Image { side, pixels: Arc::new(pixels), size, tile }, ..field };
            if app.run(Command::SetField { id, field }) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                app.status = crate::tlf!("Picture {name} loaded into the field", name = name);
                return true;
            }
            false
        }
        Err(e) => {
            app.status = crate::tlf!("Load picture failed: {error}", error = e);
            false
        }
    }
}

/// Ask for an image file, then [`load_file`].
pub fn load_dialog(app: &mut ModelApp, id: ObjectId) {
    let exts = ["png", "jpg", "jpeg", "tif", "tiff", "exr", "bmp", "tga", "webp", "psd"];
    if let Some(p) = rfd::FileDialog::new().add_filter(crate::tl!("Images"), &exts).pick_file() {
        load_file(app, id, &p);
    }
}
