//! Texture paint kept with the scene: per object, the layers painted on its material channels
//! ([`modelcraft_ops::texpaint`]). It lives beside the objects rather than in them, so a stroke does
//! not change the object's revision and its mesh is not evaluated again; the texels are shared
//! copy-on-write, so the scene snapshots of the undo history hold only the tiles a stroke changed.

use std::sync::Arc;

use modelcraft_ops::texpaint::TexturePaint;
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
}
