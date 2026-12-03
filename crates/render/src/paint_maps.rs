//! Texture paint into renders: an object's painted channels, blended over its material's flat
//! values ([`modelcraft_ops::texpaint::flatten`]), go into the path tracer's material texture
//! slots: base colour, roughness, metallic, and a normal map made from the painted height. The
//! path tracer has no emission map, so painted emission gives the surface its mean colour (as a
//! material graph's emission map does).

use std::sync::{Arc, Mutex};

use craft_render_core::texture::{Image, Kind, Limits};
use craft_render_core::{Material as TraceMaterial, SceneBuilder};
use glam::Vec3;
use modelcraft_ops::texpaint::Channel;
use modelcraft_ops::texpaint::TexturePaint;
use modelcraft_ops::texpaint::flatten::{flatten, height_to_normal, normal_strength};

/// Largest side of a painted map in a render (bigger paint is sampled down to it).
pub const MAX_RENDER_SIDE: u32 = 2048;

/// The maps of one object's paint, ready for the path tracer.
#[derive(Clone, Default)]
pub struct Maps {
    pub base_color: Option<Image>,
    pub roughness: Option<Image>,
    pub metallic: Option<Image>,
    pub normal: Option<Image>,
    /// The painted height itself (0.5 is flat), for render-time displacement.
    pub height: Option<Image>,
    /// The mean of the painted emission, linear.
    pub emission: Option<Vec3>,
}

/// What the maps were made from: the paint (kept alive, compared by address) and the material's
/// flat values they are blended over.
type Key = (Arc<TexturePaint>, [u32; 10]);

const CACHE_LEN: usize = 8;
static CACHE: Mutex<Vec<(Key, Arc<Maps>)>> = Mutex::new(Vec::new());

fn flat_values(m: &modelcraft_scene::Material) -> [f32; 10] {
    let c = m.base_color;
    [c[0], c[1], c[2], m.roughness, m.metallic, m.emission[0], m.emission[1], m.emission[2], m.emission_strength, 0.0]
}

pub(crate) fn image(values: &[[f32; 3]], side: u32) -> Option<Image> {
    let data: Vec<f32> = values.iter().flat_map(|p| [p[0], p[1], p[2], 1.0]).collect();
    Image::from_data(side, side, Kind::Color, data, &Limits::default()).ok()
}

/// The render maps of `paint` over `material`'s flat values, from a cache when neither changed.
pub fn maps(paint: &Arc<TexturePaint>, material: &modelcraft_scene::Material) -> Arc<Maps> {
    let flat = flat_values(material);
    let bits = flat.map(f32::to_bits);
    {
        let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = cache.iter().position(|((p, b), _)| Arc::ptr_eq(p, paint) && *b == bits) {
            let hit = cache.remove(i);
            let maps = hit.1.clone();
            cache.push(hit);
            return maps;
        }
    }
    let side = paint.size.min(MAX_RENDER_SIDE);
    let scalar = |v: f32| [v; 3];
    let base = flatten(paint, Channel::BaseColor, [flat[0], flat[1], flat[2]], side);
    let rough = flatten(paint, Channel::Roughness, scalar(flat[3]), side);
    let metal = flatten(paint, Channel::Metallic, scalar(flat[4]), side);
    let height = flatten(paint, Channel::Height, scalar(0.5), side);
    let emission = flatten(paint, Channel::Emission, [flat[5], flat[6], flat[7]], side);
    // The bump keeps its steepness when the map is sampled down.
    let strength = normal_strength(paint) * side as f32 / paint.size.max(1) as f32;
    let out = Arc::new(Maps {
        base_color: base.as_deref().and_then(|v| image(v, side)),
        roughness: rough.as_deref().and_then(|v| image(v, side)),
        metallic: metal.as_deref().and_then(|v| image(v, side)),
        normal: height.as_deref().and_then(|h| image(&height_to_normal(h, side, strength), side)),
        height: height.as_deref().and_then(|h| image(h, side)),
        emission: emission.map(|e| {
            let n = e.len().max(1) as f32;
            e.iter().fold(Vec3::ZERO, |a, p| a + Vec3::from_array(*p)) / n
        }),
    });
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if cache.len() >= CACHE_LEN {
        cache.remove(0);
    }
    cache.push(((paint.clone(), bits), out.clone()));
    out
}

/// The painted height of `paint` (0.5 is flat), when anything is painted on that channel.
pub fn height(paint: &Arc<TexturePaint>, material: &modelcraft_scene::Material) -> Option<Image> {
    maps(paint, material).height.clone()
}

/// Point `tm` at the painted maps of `paint`: each painted channel replaces the material's flat
/// value (or a graph's map) for that input.
pub fn apply(paint: &Arc<TexturePaint>, material: &modelcraft_scene::Material, builder: &mut SceneBuilder, tm: &mut TraceMaterial) {
    let m = maps(paint, material);
    if let Some(id) = m.base_color.clone().and_then(|i| builder.add_texture(i).ok()) {
        tm.base_color_texture = Some(id);
        tm.base_color = Vec3::ONE;
    }
    if let Some(id) = m.roughness.clone().and_then(|i| builder.add_texture(i).ok()) {
        tm.roughness_texture = Some(id);
        tm.specular_roughness = 1.0;
    }
    if let Some(id) = m.metallic.clone().and_then(|i| builder.add_texture(i).ok()) {
        tm.metalness_texture = Some(id);
        tm.base_metalness = 1.0;
    }
    // A displaced surface takes its relief from the painted height itself, so the bump made
    // from it would count the relief twice.
    let displaced = material.displacement.on && m.height.is_some();
    if !displaced && let Some(id) = m.normal.clone().and_then(|i| builder.add_texture(i).ok()) {
        tm.normal_texture = Some(id);
    }
    if let Some(e) = m.emission {
        // Painted emission glows at the material's strength, or at 1 when it has none.
        let e = e * if material.emission_strength > 0.0 { material.emission_strength } else { 1.0 };
        let strength = e.max_element().max(0.0);
        tm.emission_color = if strength > 0.0 { e / strength } else { Vec3::ZERO };
        tm.emission_luminance = strength;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{ExportOptions, export_scene};
    use modelcraft_ops::primitives::Primitive;
    use modelcraft_scene::{Evaluator, ObjectKind, Scene, Source};

    #[test]
    fn painted_channels_become_the_render_materials_maps() {
        let mut s = Scene::new();
        let id =
            s.add("Ball", ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::default_of("sphere").unwrap() }, steps: vec![] }, None).unwrap();
        let mut p = TexturePaint::new(64).unwrap();
        let base = p.add_layer(Channel::BaseColor, None).unwrap();
        let rough = p.add_layer(Channel::Roughness, None).unwrap();
        let height = p.add_layer(Channel::Height, None).unwrap();
        p.layer_mut(Channel::BaseColor, base).unwrap().texels.fill([255, 0, 0, 255]);
        p.layer_mut(Channel::Roughness, rough).unwrap().texels.fill([26, 26, 26, 255]);
        p.layer_mut(Channel::Height, height).unwrap().texels.fill([200, 200, 200, 255]);
        s.set_paint(id, Some(Arc::new(p)));
        let opts = ExportOptions { ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut Evaluator::new(), &crate::camera::Camera::default(), &opts).unwrap();
        let m = t.materials.iter().find(|m| m.base_color_texture.is_some()).expect("a painted material");
        assert!(m.roughness_texture.is_some() && m.normal_texture.is_some());
        assert!(m.metalness_texture.is_none(), "an unpainted channel keeps the flat number");
        let img = &t.textures[m.base_color_texture.unwrap() as usize];
        assert_eq!((img.width(), img.height()), (64, 64));
        // The same paint again comes from the cache.
        let a = maps(s.paint(id).unwrap(), &s.get(id).unwrap().material);
        let b = maps(s.paint(id).unwrap(), &s.get(id).unwrap().material);
        assert!(Arc::ptr_eq(&a, &b));
    }
}
