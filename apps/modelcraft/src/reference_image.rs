//! Reference images: a picture standing in the scene as an image plane to model against.
//!
//! Create ▸ Reference Image… makes a plane facing the front view, as wide as the picture's
//! aspect, whose material is a graph with the picture as its base colour, so the viewport shows
//! it as a texture. It is reference only (drawn, not picked) and kept out of renders; Properties
//! and the tree can move it, unlock it or put it in renders like any object. It is one undo step.

use std::path::Path;

use glam::{Quat, Vec3};
use modelcraft_engine::scene::matgraph::{Graph, NodeKind};
use modelcraft_engine::scene::{Material, ObjectId, Tag, Transform};
use modelcraft_engine::{Command, OrganizeCommand};

use crate::app::ModelApp;

/// Largest picture file read for a reference image.
pub const MAX_BYTES: u64 = 256 << 20;

/// The picture's width over its height, read from the file.
fn aspect(path: &Path) -> Result<f32, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size > MAX_BYTES {
        return Err(format!("{} is larger than {} MB", path.display(), MAX_BYTES >> 20));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let image = craft_image_codecs::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let (w, h) = (image.width().max(1) as f32, image.height().max(1) as f32);
    Ok((w / h).clamp(0.01, 100.0))
}

/// A material graph that shows the picture at `path` as its base colour.
fn picture_graph(path: &Path) -> Option<Graph> {
    let mut g = Graph::with_surface();
    let surface = g.surface()?.id;
    let image = g.add(NodeKind::Image { path: path.to_string_lossy().into_owned() }).ok()?;
    g.link(surface, 0, Some(image)).ok()?;
    Some(g)
}

/// Add the picture at `path` as a reference image; returns the new object.
pub fn add(app: &mut ModelApp, path: &Path) -> Option<ObjectId> {
    let aspect = match aspect(path) {
        Ok(a) => a,
        Err(e) => {
            app.status = e;
            return None;
        }
    };
    let Some(graph) = picture_graph(path) else {
        app.status = tl!("The picture could not be made into a material");
        return None;
    };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tl!("Reference"));
    let mark = app.doc.undo_mark();
    let id = match app.doc.execute(Command::AddPrimitive { kind: "plane".into(), name: Some(name.clone()), parent: None }) {
        Ok(out) => out.created.first().copied()?,
        Err(e) => {
            app.status = e.to_string();
            return None;
        }
    };
    // The plane lies on the ground; stand it up to face the front view, scaled to the picture.
    let transform = Transform {
        translation: Vec3::ZERO,
        rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        scale: Vec3::new(aspect.max(1.0), 1.0, (1.0 / aspect).max(1.0)),
    };
    let material = Material { graph: Some(std::sync::Arc::new(graph)), base_color: [1.0; 4], ..Material::default() };
    let steps = [
        Command::SetTransform { id, transform },
        Command::SetMaterial { id, material },
        Command::SetTemplate { ids: vec![id], template: true },
        Command::Organize(OrganizeCommand::SetTag { ids: vec![id], tag: Tag::Render { visible: false } }),
    ];
    for c in steps {
        if let Err(e) = app.doc.execute(c) {
            app.status = e.to_string();
        }
    }
    app.doc.fold_undo_since(mark, "Add reference image", false);
    app.select_only(id);
    app.status = crate::tlf!("Added the reference image {name}", name = name);
    Some(id)
}

/// Create ▸ Reference Image…: choose a picture.
pub fn pick(app: &mut ModelApp) {
    if let Some(path) = rfd::FileDialog::new().add_filter(tl!("Pictures"), &["png", "jpg", "jpeg", "exr", "hdr", "tga", "bmp", "webp"]).pick_file() {
        add(app, &path);
    }
}
