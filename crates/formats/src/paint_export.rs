//! Texture paint into exported files: each painted channel blended over the material's flat value,
//! padded past the UV islands' edges (so smaller mip levels do not show the seams), and encoded as
//! PNG for the glTF material: base colour, metallic-roughness (roughness in green, metallic in
//! blue), a normal map from the painted height, and emission.

use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::texpaint::brush::Surface;
use modelcraft_ops::texpaint::flatten::{coverage, dilate, flatten, height_to_normal, normal_strength, to_rgba8};
use modelcraft_ops::texpaint::{Channel, TexturePaint};
use modelcraft_scene::Material;

use crate::exchange::ItemMaps;
use crate::{FormatError, Result};

/// Largest side of an exported painted map (bigger paint is sampled down to it).
pub const MAX_EXPORT_SIDE: u32 = 4096;

fn png(side: u32, rgba: Vec<u8>) -> Result<Vec<u8>> {
    let image = Image::from_raw(side, side, ChannelLayout::Rgba, SampleType::U8, rgba).map_err(|e| FormatError::Malformed(e.to_string()))?;
    craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).map_err(|e| FormatError::Malformed(e.to_string()))
}

/// Rows the other way up: the paint keeps `v = 1` in its top row, glTF reads `v = 0` there.
fn flip_rows(values: &mut [[f32; 3]], side: u32) {
    let s = side as usize;
    for y in 0..s / 2 {
        let (top, bottom) = values.split_at_mut((s - 1 - y) * s);
        if let (Some(a), Some(b)) = (top.get_mut(y * s..(y + 1) * s), bottom.get_mut(..s)) {
            a.swap_with_slice(b);
        }
    }
}

/// The glTF maps of `paint` on `mesh` over `material`'s flat values. Channels with nothing visible
/// painted are left out.
pub fn item_maps(paint: &TexturePaint, material: &Material, mesh: &PolyMesh) -> Result<ItemMaps> {
    let side = paint.size.min(MAX_EXPORT_SIDE);
    // Which texels the UV islands cover, to pad from; a layout too costly to rasterize is not padded.
    let covered = Surface::new(mesh, side, 1.0).ok().and_then(|s| coverage(&s));
    let passes = (side / 128).clamp(4, 32);
    let finish = |mut v: Vec<[f32; 3]>| {
        if let Some(c) = &covered {
            dilate(&mut v, c, side, passes);
        }
        flip_rows(&mut v, side);
        v
    };
    let c = material.base_color;
    let base = flatten(paint, Channel::BaseColor, [c[0], c[1], c[2]], side).map(finish);
    let rough = flatten(paint, Channel::Roughness, [material.roughness; 3], side).map(finish);
    let metal = flatten(paint, Channel::Metallic, [material.metallic; 3], side).map(finish);
    let height = flatten(paint, Channel::Height, [0.5; 3], side);
    let emission = flatten(paint, Channel::Emission, material.emission, side).map(finish);
    let mut out = ItemMaps::default();
    if let Some(b) = base {
        out.base_color = Some(png(side, to_rgba8(&b, true))?);
    }
    if rough.is_some() || metal.is_some() {
        let n = (side as usize) * (side as usize);
        let r = rough.unwrap_or_else(|| vec![[material.roughness; 3]; n]);
        let m = metal.unwrap_or_else(|| vec![[material.metallic; 3]; n]);
        let packed: Vec<[f32; 3]> = r.iter().zip(&m).map(|(r, m)| [0.0, r[0], m[0]]).collect();
        out.metallic_roughness = Some(png(side, to_rgba8(&packed, false))?);
    }
    if let Some(h) = height {
        let strength = normal_strength(paint) * side as f32 / paint.size.max(1) as f32;
        out.normal = Some(png(side, to_rgba8(&finish(height_to_normal(&h, side, strength)), false))?);
    }
    if let Some(e) = emission {
        out.emissive = Some(png(side, to_rgba8(&e, true))?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use modelcraft_ops::primitives::Primitive;
    use modelcraft_ops::texpaint::TILE_BYTES;

    #[test]
    fn rows_flip_and_painted_channels_become_pngs() {
        let mut v: Vec<[f32; 3]> = (0..9).map(|i| [i as f32; 3]).collect();
        flip_rows(&mut v, 3);
        assert_eq!(v.iter().map(|p| p[0] as i32).collect::<Vec<_>>(), vec![6, 7, 8, 3, 4, 5, 0, 1, 2]);
        let mesh = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        let mut p = TexturePaint::new(128).unwrap();
        let a = p.add_layer(Channel::BaseColor, None).unwrap();
        let r = p.add_layer(Channel::Roughness, None).unwrap();
        // Red in the top-left tile of the paint, which is the bottom-left of a glTF image.
        let red: Vec<u8> = [255u8, 0, 0, 255].iter().copied().cycle().take(TILE_BYTES).collect();
        assert!(p.layer_mut(Channel::BaseColor, a).unwrap().texels.set_tile(0, red));
        assert!(p.layer_mut(Channel::Roughness, r).unwrap().texels.set_tile(0, vec![255; TILE_BYTES]));
        let m = item_maps(&p, &Material::default(), &mesh).unwrap();
        assert!(m.base_color.is_some() && m.metallic_roughness.is_some());
        assert!(m.normal.is_none() && m.emissive.is_none(), "unpainted channels are left out");
        let img = craft_image_codecs::decode(m.base_color.as_ref().unwrap()).unwrap();
        assert_eq!((img.width(), img.height()), (128, 128));
        let rgba = img.convert(craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8).data().to_vec();
        let px = |x: usize, y: usize| &rgba[(y * 128 + x) * 4..(y * 128 + x) * 4 + 4];
        assert_eq!(px(2, 125), &[255, 0, 0, 255], "bottom left");
        assert_ne!(px(2, 2)[1], 0, "top left keeps the material's grey");
    }
}
