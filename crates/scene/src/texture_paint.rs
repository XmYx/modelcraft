//! Texture paint kept with the scene: per object, the layers painted on its material channels
//! ([`modelcraft_ops::texpaint`]). It lives beside the objects rather than in them, so a stroke does
//! not change the object's revision and its mesh is not evaluated again; the texels are shared
//! copy-on-write, so the scene snapshots of the undo history hold only the tiles a stroke changed.

use std::sync::Arc;

use modelcraft_ops::texpaint::TexturePaint;
use modelcraft_ops::texpaint::project::{MAX_IMAGES, PaintImage, clean_image_name, image_size_ok};
use serde::{Deserialize, Serialize};

use crate::{ObjectId, Scene};

/// The paint of one object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaintedObject {
    pub object: ObjectId,
    pub paint: Arc<TexturePaint>,
}

impl Scene {
    /// The texture paint of object `id`.
    pub fn paint(&self, id: ObjectId) -> Option<&Arc<TexturePaint>> {
        self.texture_paint.iter().find(|p| p.object == id).map(|p| &p.paint)
    }

    /// Give object `id` this paint, or (`None`) take its paint away.
    pub fn set_paint(&mut self, id: ObjectId, paint: Option<Arc<TexturePaint>>) {
        match (self.texture_paint.iter_mut().find(|p| p.object == id), paint) {
            (Some(slot), Some(p)) => slot.paint = p,
            (None, Some(p)) => self.texture_paint.push(PaintedObject { object: id, paint: p }),
            (_, None) => self.texture_paint.retain(|p| p.object != id),
        }
    }

    /// The projection image with this id.
    pub fn paint_image(&self, id: u64) -> Option<&PaintImage> {
        self.paint_images.iter().find(|i| i.id == id)
    }

    /// Bytes of painted texels over every object.
    pub fn paint_heap_bytes(&self) -> usize {
        self.texture_paint.iter().map(|p| p.paint.heap_bytes()).sum()
    }
}

/// Keep paint only for objects that exist, once each, and repair its values.
pub(crate) fn repair(scene: &mut Scene) {
    let mut seen = std::collections::HashSet::new();
    let ids: std::collections::HashSet<ObjectId> = scene.objects().iter().map(|o| o.id).collect();
    let mut list = std::mem::take(&mut scene.texture_paint);
    list.retain(|p| ids.contains(&p.object) && seen.insert(p.object));
    for p in &mut list {
        p.paint = Arc::new((*p.paint).clone().repaired());
    }
    scene.texture_paint = list;
    // Projection images: unique ids, allowed sizes, pixels that match (or none yet: a project
    // file fills them in from its blobs after this repair), at most MAX_IMAGES.
    let mut ids = std::collections::HashSet::new();
    let images: Vec<PaintImage> = scene
        .paint_images
        .iter()
        .filter(|i| {
            let n = i.rgba.0.len();
            i.id != 0 && image_size_ok(i.width, i.height) && (n == 0 || n == i.width as usize * i.height as usize * 4) && ids.insert(i.id)
        })
        .take(MAX_IMAGES)
        .map(|i| PaintImage { name: clean_image_name(&i.name), ..i.clone() })
        .collect();
    scene.paint_images = Arc::new(images);
}
