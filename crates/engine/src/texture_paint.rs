//! Texture paint commands. One command, `texture_paint`, with the operation in `op`:
//! `{"cmd":"texture_paint","op":"stroke","id":3,"channel":"base_color","layer":1,…}`.
//!
//! An object's paint is a texture size and, per material channel, a stack of layers
//! ([`modelcraft_ops::texpaint`]). Strokes are points on the object's evaluated surface in its own
//! space; they are painted into the layer's texels through the mesh's UVs. Every operation is one
//! undo step: the scene snapshots share every tile a stroke did not touch, so an undo step costs
//! the touched tiles only, and a stroke replays to the same texels from the journal.
//!
//! Projection painting ([`modelcraft_ops::texpaint::project`]) adds pictures to the document
//! (`add_image`, the pixels as base64 in the command and as a PNG blob in the project) and paints
//! them through a view: `project` lays the whole picture onto every texel it reaches, and
//! `project_stroke` is a brush stroke whose colour (or stencil mask) comes from the picture. Both
//! carry the view's matrix, the viewport and the picture's place, so they replay without the
//! live camera.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_ops::texpaint::brush::{MAX_DABS, Mask, Surface, SurfaceError, apply as apply_mask, dabs};
use modelcraft_ops::texpaint::project::{ImageBytes, MAX_IMAGES, PaintImage, Projection, Projector};
use modelcraft_ops::texpaint::{Blend, Channel, DEFAULT_SIDE, MAX_LAYERS, MAX_PAINT_BYTES, MAX_SIDE, MIN_SIDE, TexturePaint, Tiles, encode};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};
use modelcraft_sculpt::brush::Falloff;
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TexturePaintCommand {
    /// Give a mesh object texture paint `size` texels square (default 1024) with one empty
    /// base-colour layer. An object whose paint has nothing painted yet takes the new size.
    Setup {
        id: ObjectId,
        #[serde(default)]
        size: Option<u32>,
    },
    /// Take an object's texture paint away.
    Remove {
        id: ObjectId,
    },
    /// Add an empty layer on top of a channel.
    AddLayer {
        id: ObjectId,
        channel: Channel,
        #[serde(default)]
        name: Option<String>,
    },
    DeleteLayer {
        id: ObjectId,
        channel: Channel,
        layer: u64,
    },
    /// Move a layer to place `to` in its stack (0 is the bottom).
    MoveLayer {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        to: usize,
    },
    /// Change a layer's name, opacity, blend mode or visibility.
    SetLayer {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        blend: Option<Blend>,
        #[serde(default)]
        visible: Option<bool>,
    },
    /// Cover a whole layer with `value` (linear colour, or the value in the first number).
    Fill {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        value: [f32; 3],
    },
    /// Make a layer clear again.
    Clear {
        id: ObjectId,
        channel: Channel,
        layer: u64,
    },
    /// How steep a full step of painted height is in the normal map.
    SetBump {
        id: ObjectId,
        bump: f32,
    },
    /// A brush stroke: dabs at `points` (the object's space, on its surface), each reaching
    /// `radius` with `strength` × the pen `pressure` at its centre and the falloff towards the rim;
    /// `normals` (the surface's, where known) keep a dab off faces turned away from it.
    Stroke {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        points: Vec<Vec3>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        normals: Vec<Vec3>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pressure: Vec<f32>,
        radius: f32,
        strength: f32,
        #[serde(default)]
        falloff: Falloff,
        value: [f32; 3],
        #[serde(default)]
        erase: bool,
    },
    /// Add a picture to project: `width` × `height` RGBA pixels (eight bits each, sRGB, rows from
    /// the top) as base64 in `rgba`. Projections name it by its id, a hash of the pixels; adding
    /// the same picture again only renames it.
    AddImage {
        name: String,
        width: u32,
        height: u32,
        rgba: ImageBytes,
    },
    /// Remove a projection picture (paint it left behind stays).
    RemoveImage {
        image: u64,
    },
    /// Lay the projection's picture onto every texel of the layer it reaches through the view, at
    /// `strength`; the stencil modes paint `value` where the picture is light (or dark).
    Project {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        projection: Projection,
        #[serde(default = "full")]
        strength: f32,
        #[serde(default = "white")]
        value: [f32; 3],
    },
    /// A brush stroke (as `stroke`) that paints the projection's picture, or `value` through it as
    /// a stencil, wherever its dabs reach.
    ProjectStroke {
        id: ObjectId,
        channel: Channel,
        layer: u64,
        projection: Projection,
        points: Vec<Vec3>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        normals: Vec<Vec3>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pressure: Vec<f32>,
        radius: f32,
        strength: f32,
        #[serde(default)]
        falloff: Falloff,
        value: [f32; 3],
    },
}

fn full() -> f32 {
    1.0
}

fn white() -> [f32; 3] {
    [1.0; 3]
}

impl TexturePaintCommand {
    pub fn label(&self) -> String {
        match self {
            TexturePaintCommand::Setup { .. } => "Set up texture paint",
            TexturePaintCommand::Remove { .. } => "Remove texture paint",
            TexturePaintCommand::AddLayer { .. } => "Add paint layer",
            TexturePaintCommand::DeleteLayer { .. } => "Delete paint layer",
            TexturePaintCommand::MoveLayer { .. } => "Move paint layer",
            TexturePaintCommand::SetLayer { .. } => "Paint layer settings",
            TexturePaintCommand::Fill { .. } => "Fill paint layer",
            TexturePaintCommand::Clear { .. } => "Clear paint layer",
            TexturePaintCommand::SetBump { .. } => "Paint bump strength",
            TexturePaintCommand::Stroke { erase: true, .. } => "Texture erase stroke",
            TexturePaintCommand::Stroke { .. } => "Texture paint stroke",
            TexturePaintCommand::AddImage { .. } => "Add projection image",
            TexturePaintCommand::RemoveImage { .. } => "Remove projection image",
            TexturePaintCommand::Project { .. } => "Project image",
            TexturePaintCommand::ProjectStroke { .. } => "Projection paint stroke",
        }
        .into()
    }
}

/// Why a mesh cannot take paint, in words for the status bar.
pub fn surface_message(name: &str, e: &SurfaceError) -> String {
    match e {
        SurfaceError::NoUvs => format!("{name} has no UVs to paint through: unwrap it first (UV menu, Unwrap)"),
        other => format!("{name}: {other}"),
    }
}

fn paint_of(doc: &Document, id: ObjectId) -> Result<Arc<TexturePaint>, EngineError> {
    let o = doc.scene.get(id).ok_or(SceneError::NoObject(id))?;
    doc.scene.paint(id).cloned().ok_or_else(|| EngineError::Invalid(format!("{} has no texture paint: set it up first", o.name)))
}

fn check_target(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    let o = doc.scene.get(id).ok_or(SceneError::NoObject(id))?;
    if !matches!(o.kind, ObjectKind::Mesh { .. }) {
        return invalid("only mesh objects take texture paint");
    }
    if o.locked {
        return invalid(format!("{} is locked; unlock it first", o.name));
    }
    Ok(())
}

/// A stroke's points and numbers checked.
fn check_stroke(points: &[Vec3], normals: &[Vec3], pressure: &[f32], radius: f32, strength: f32, value: &[f32; 3]) -> Result<(), EngineError> {
    if points.is_empty() {
        return invalid("a stroke needs at least one point");
    }
    if points.len() > MAX_DABS || normals.len() > MAX_DABS || pressure.len() > MAX_DABS {
        return invalid(format!("a stroke has at most {MAX_DABS} points"));
    }
    if !points.iter().all(|p| p.is_finite()) {
        return invalid("every stroke point must be a finite position");
    }
    if !(radius.is_finite() && radius > 0.0 && radius < 1e6) {
        return invalid("the radius must be a number above zero");
    }
    if !strength.is_finite() || !value.iter().all(|v| v.is_finite()) {
        return invalid("the strength and the value must be numbers");
    }
    Ok(())
}

/// The projection picture with this id.
fn image_of(doc: &Document, image: u64) -> Result<PaintImage, EngineError> {
    doc.scene.paint_image(image).cloned().ok_or_else(|| EngineError::Invalid(format!("there is no projection image {image}: load the image again")))
}

fn no_layer(channel: Channel, layer: u64) -> EngineError {
    EngineError::Invalid(format!("there is no layer {layer} in {}", channel.title()))
}

/// Store the changed paint, counting the tiles the change did not share with the paint before.
fn store(doc: &mut Document, id: ObjectId, before: &TexturePaint, after: TexturePaint) -> Result<(), EngineError> {
    if after.heap_bytes() > MAX_PAINT_BYTES {
        return invalid(format!("the paint of one object is limited to {} MiB", MAX_PAINT_BYTES >> 20));
    }
    doc.undo_extra_bytes = doc.undo_extra_bytes.saturating_add(after.changed_bytes(Some(before)));
    doc.scene.set_paint(id, Some(Arc::new(after)));
    Ok(())
}

pub fn apply(doc: &mut Document, cmd: &TexturePaintCommand, _out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        TexturePaintCommand::Setup { id, size } => {
            check_target(doc, *id)?;
            let size = size.unwrap_or(DEFAULT_SIDE);
            if !(MIN_SIDE..=MAX_SIDE).contains(&size) {
                return invalid(format!("a paint texture is {MIN_SIDE} to {MAX_SIDE} texels square, not {size}"));
            }
            let name = doc.scene.get(*id).map(|o| o.name.clone()).unwrap_or_default();
            let mesh = doc.eval.evaluate(&doc.scene, *id).mesh;
            if !mesh.has_uvs() {
                return invalid(surface_message(&name, &SurfaceError::NoUvs));
            }
            if let Some(old) = doc.scene.paint(*id) {
                if old.heap_bytes() > 0 && old.channels.iter().flat_map(|c| &c.layers).any(|l| !l.texels.is_empty()) {
                    if old.size == size {
                        return Ok(());
                    }
                    return invalid(format!("{name} already has paint at {} texels; remove it first to change the size", old.size));
                }
                // Nothing painted: keep the layers, at the new size.
                let mut p = (**old).clone();
                p.size = size;
                let p = p.repaired();
                doc.scene.set_paint(*id, Some(Arc::new(p)));
                return Ok(());
            }
            let mut p = TexturePaint::new(size).ok_or_else(|| EngineError::Invalid("bad size".into()))?;
            p.add_layer(Channel::BaseColor, None).map_err(EngineError::Invalid)?;
            doc.scene.set_paint(*id, Some(Arc::new(p)));
        }
        TexturePaintCommand::Remove { id } => {
            check_target(doc, *id)?;
            paint_of(doc, *id)?;
            doc.scene.set_paint(*id, None);
        }
        TexturePaintCommand::AddLayer { id, channel, name } => {
            check_target(doc, *id)?;
            let before = paint_of(doc, *id)?;
            if before.layers(*channel).len() >= MAX_LAYERS {
                return invalid(format!("a channel holds at most {MAX_LAYERS} layers"));
            }
            let mut p = (*before).clone();
            p.add_layer(*channel, name.clone()).map_err(EngineError::Invalid)?;
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::DeleteLayer { id, channel, layer } => {
            check_target(doc, *id)?;
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            let list = p.layers_mut(*channel).ok_or_else(|| no_layer(*channel, *layer))?;
            let at = list.iter().position(|l| l.id == *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            list.remove(at);
            p.channels.retain(|c| !c.layers.is_empty());
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::MoveLayer { id, channel, layer, to } => {
            check_target(doc, *id)?;
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            let list = p.layers_mut(*channel).ok_or_else(|| no_layer(*channel, *layer))?;
            let at = list.iter().position(|l| l.id == *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            let to = (*to).min(list.len().saturating_sub(1));
            if at == to {
                return Ok(());
            }
            let l = list.remove(at);
            list.insert(to, l);
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::SetLayer { id, channel, layer, name, opacity, blend, visible } => {
            check_target(doc, *id)?;
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            let l = p.layer_mut(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            if let Some(n) = name {
                l.name = modelcraft_ops::texpaint::clean_name(n.clone()).ok_or_else(|| EngineError::Invalid("a layer needs a name".into()))?;
            }
            if let Some(o) = opacity {
                if !o.is_finite() {
                    return invalid("the opacity must be a number from 0 to 1");
                }
                l.opacity = o.clamp(0.0, 1.0);
            }
            if let Some(b) = blend {
                l.blend = *b;
            }
            if let Some(v) = visible {
                l.visible = *v;
            }
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::Fill { id, channel, layer, value } => {
            check_target(doc, *id)?;
            if !value.iter().all(|v| v.is_finite()) {
                return invalid("the value must be finite numbers");
            }
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            let l = p.layer_mut(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            l.texels.fill(encode(*channel, [value[0], value[1], value[2], 1.0]));
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::Clear { id, channel, layer } => {
            check_target(doc, *id)?;
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            let l = p.layer_mut(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            l.texels.fill([0; 4]);
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::SetBump { id, bump } => {
            check_target(doc, *id)?;
            if !(bump.is_finite() && (0.0..=100.0).contains(bump)) {
                return invalid("the bump strength is a number from 0 to 100");
            }
            let before = paint_of(doc, *id)?;
            let mut p = (*before).clone();
            p.bump = *bump;
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::Stroke { id, channel, layer, points, normals, pressure, radius, strength, falloff, value, erase } => {
            check_target(doc, *id)?;
            check_stroke(points, normals, pressure, *radius, *strength, value)?;
            let before = paint_of(doc, *id)?;
            let target = before.layer(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            let name = doc.scene.get(*id).map(|o| o.name.clone()).unwrap_or_default();
            let mesh = doc.eval.evaluate(&doc.scene, *id).mesh;
            let surface = Surface::new(&mesh, before.size, *radius).map_err(|e| EngineError::Invalid(surface_message(&name, &e)))?;
            let mut mask = Mask::new(before.size);
            let f = *falloff;
            mask.add(&surface, &dabs(points, normals, pressure, *radius, strength.clamp(0.0, 1.0)), &|x| f.weight(x))
                .map_err(|e| EngineError::Invalid(e.to_string()))?;
            let texels = apply_mask(&target.texels, &mask, *channel, *value, *erase).map_err(|e| EngineError::Invalid(e.to_string()))?;
            let mut p = (*before).clone();
            if let Some(l) = p.layer_mut(*channel, *layer) {
                l.texels = texels;
            }
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::AddImage { name, width, height, rgba } => {
            let image = PaintImage::new(name, *width, *height, rgba.0.clone()).map_err(|e| EngineError::Invalid(e.to_string()))?;
            let bytes = image.heap_bytes();
            let images = Arc::make_mut(&mut doc.scene.paint_images);
            if let Some(old) = images.iter_mut().find(|i| i.id == image.id) {
                old.name = image.name;
            } else {
                if images.len() >= MAX_IMAGES {
                    return invalid(format!("a document keeps at most {MAX_IMAGES} projection images; remove one first"));
                }
                images.push(image);
                doc.undo_extra_bytes = doc.undo_extra_bytes.saturating_add(bytes);
            }
        }
        TexturePaintCommand::RemoveImage { image } => {
            image_of(doc, *image)?;
            Arc::make_mut(&mut doc.scene.paint_images).retain(|i| i.id != *image);
        }
        TexturePaintCommand::Project { id, channel, layer, projection, strength, value } => {
            check_target(doc, *id)?;
            if !strength.is_finite() || !value.iter().all(|v| v.is_finite()) {
                return invalid("the strength and the value must be numbers");
            }
            let before = paint_of(doc, *id)?;
            let target = before.layer(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            let image = image_of(doc, projection.image)?;
            let name = doc.scene.get(*id).map(|o| o.name.clone()).unwrap_or_default();
            let mesh = doc.eval.evaluate(&doc.scene, *id).mesh;
            let surface = Surface::new(&mesh, before.size, 1.0).map_err(|e| EngineError::Invalid(surface_message(&name, &e)))?;
            let mut projector = Projector::new(&image, projection, &surface, *channel, *value).map_err(|e| EngineError::Invalid(e.to_string()))?;
            let texels = projector.paint(&surface, &target.texels, strength.clamp(0.0, 1.0), None).map_err(|e| EngineError::Invalid(e.to_string()))?;
            if texels == target.texels {
                // Nothing changed: either the picture reaches no part of the object that faces
                // the view, or the layer already holds what it paints (projecting twice).
                let empty = Tiles::new(target.texels.side());
                let reach = projector.paint(&surface, &empty, 1.0, None).map_err(|e| EngineError::Invalid(e.to_string()))?;
                let covers = reach.painted().any(|i| reach.tile(i).is_some_and(|b| b.chunks_exact(4).any(|px| px.get(3).is_some_and(|a| *a > 0))));
                if !covers {
                    return invalid(format!("the image does not cover any part of {name} that faces the view"));
                }
                return invalid(format!("nothing to change: the layer already holds what the image paints on {name}"));
            }
            let mut p = (*before).clone();
            if let Some(l) = p.layer_mut(*channel, *layer) {
                l.texels = texels;
            }
            store(doc, *id, &before, p)?;
        }
        TexturePaintCommand::ProjectStroke { id, channel, layer, projection, points, normals, pressure, radius, strength, falloff, value } => {
            check_target(doc, *id)?;
            check_stroke(points, normals, pressure, *radius, *strength, value)?;
            let before = paint_of(doc, *id)?;
            let target = before.layer(*channel, *layer).ok_or_else(|| no_layer(*channel, *layer))?;
            let image = image_of(doc, projection.image)?;
            let name = doc.scene.get(*id).map(|o| o.name.clone()).unwrap_or_default();
            let mesh = doc.eval.evaluate(&doc.scene, *id).mesh;
            let surface = Surface::new(&mesh, before.size, *radius).map_err(|e| EngineError::Invalid(surface_message(&name, &e)))?;
            let mut mask = Mask::new(before.size);
            let f = *falloff;
            mask.add(&surface, &dabs(points, normals, pressure, *radius, strength.clamp(0.0, 1.0)), &|x| f.weight(x))
                .map_err(|e| EngineError::Invalid(e.to_string()))?;
            let mut projector = Projector::new(&image, projection, &surface, *channel, *value).map_err(|e| EngineError::Invalid(e.to_string()))?;
            let texels = projector.paint(&surface, &target.texels, 1.0, Some(&mask)).map_err(|e| EngineError::Invalid(e.to_string()))?;
            let mut p = (*before).clone();
            if let Some(l) = p.layer_mut(*channel, *layer) {
                l.texels = texels;
            }
            store(doc, *id, &before, p)?;
        }
    }
    Ok(())
}
