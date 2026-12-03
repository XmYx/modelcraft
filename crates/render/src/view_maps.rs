//! The material maps the viewport shows, from the same sources the path tracer reads: a linked
//! `.mcmat` material's maps and a material graph's maps ([`crate::trace`]'s `full_material`) and
//! an object's painted channels ([`crate::paint_maps`]). Each map is resampled to at most
//! [`MAX_VIEW_SIDE`] and packed as RGBA8 rows for one of the viewport's texture slots
//! ([`crate::gpu::Renderer::map`]).
//!
//! **Orientation.** The path tracer turns `v` over when it exports a mesh
//! ([`crate::trace::trace_mesh`]), so the first row of each of its images is at the mesh's
//! `v = 1`. The viewport samples a texture with the mesh's own `v`, so the first row of an
//! uploaded texture is at `v = 0`. [`pack`] fills each viewport texel with the value the path
//! tracer reads at that point of the mesh, which turns the rows over (and resamples a large map);
//! every source goes through it.

use craft_render_core::SceneBuilder;
use craft_render_core::texture::{Image, linear_to_srgb};
use modelcraft_ops::texpaint::flatten::{flatten, height_to_normal, normal_strength};
use modelcraft_ops::texpaint::{Channel, TexturePaint};

/// Largest side of a map in the viewport (bigger maps are sampled down to it).
pub const MAX_VIEW_SIDE: u32 = 1024;

/// Largest emission the viewport takes from a map's peak or a material (linear radiance).
const MAX_EMISSION: f32 = 1.0e4;

/// A texture slot of a viewport draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Linear colour, stored sRGB-encoded; multiplies the draw's colour.
    BaseColor,
    /// Read from the green channel, as the path tracer reads a roughness map; multiplies the
    /// draw's roughness.
    Roughness,
    /// Read from the blue channel, as the path tracer reads a metalness map.
    Metallic,
    /// A tangent-space normal (`0.5 n + 0.5`, green up), as the path tracer reads it.
    Normal,
    /// Linear radiance divided by the map's peak, stored sRGB-encoded; the peak is the map's
    /// [`PackedMap::scale`].
    Emission,
}

impl Slot {
    pub const ALL: [Slot; 5] = [Slot::BaseColor, Slot::Roughness, Slot::Metallic, Slot::Normal, Slot::Emission];

    /// The slot's place in a draw's texture set.
    pub fn index(self) -> usize {
        match self {
            Slot::BaseColor => 0,
            Slot::Roughness => 1,
            Slot::Metallic => 2,
            Slot::Normal => 3,
            Slot::Emission => 4,
        }
    }

    /// Whether the slot's texels are sRGB-encoded colours (else plain numbers).
    pub fn srgb(self) -> bool {
        matches!(self, Slot::BaseColor | Slot::Emission)
    }

    /// The one texel a draw without a map in this slot samples: it leaves the shading as the
    /// material's numbers make it.
    pub fn neutral(self) -> [u8; 4] {
        match self {
            Slot::Normal => [128, 128, 255, 255],
            _ => [255; 4],
        }
    }
}

/// One map packed for upload: `width × height` RGBA8 texels, the first row at `v = 0`.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedMap {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<u8>,
    /// What the texels are multiplied by (the peak of an emission map; 1 for the other slots).
    pub scale: f32,
}

/// The maps of one material (or one paint), by slot; a slot without a map is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewMaps {
    pub maps: [Option<PackedMap>; 5],
}

impl ViewMaps {
    pub fn get(&self, slot: Slot) -> Option<&PackedMap> {
        self.maps.get(slot.index()).and_then(Option::as_ref)
    }

    fn set(&mut self, slot: Slot, map: Option<PackedMap>) {
        if let Some(s) = self.maps.get_mut(slot.index()) {
            *s = map;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.maps.iter().all(Option::is_none)
    }
}

/// What the viewport shows of an object's material: the path tracer's numbers for it (a map
/// present sets its number to 1, as the path tracer does) and its maps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewMaterial {
    /// Linear.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// Linear radiance (colour × strength).
    pub emission: [f32; 3],
    pub maps: ViewMaps,
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

fn to_u8(v: f32) -> u8 {
    (unit(v) * 255.0 + 0.5) as u8
}

/// Pack `image` (one of the path tracer's images, linear, first row at `v = 1`) for `slot`, at
/// most `max_side` (and [`MAX_VIEW_SIDE`]) a side. Each texel is the value the path tracer reads
/// at the texel's centre: rows turned over, and a larger map sampled down. `None` for an empty
/// image, or an emission map that does not glow.
pub fn pack(image: &Image, slot: Slot, max_side: u32) -> Option<PackedMap> {
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let cap = max_side.clamp(1, MAX_VIEW_SIDE);
    let (w, h) = (image.width().min(cap), image.height().min(cap));
    let same = w == image.width() && h == image.height();
    let mut samples: Vec<[f32; 4]> = Vec::new();
    samples.try_reserve_exact(w as usize * h as usize).ok()?;
    for r in 0..h {
        // Viewport row r is at the mesh's v = (r + 0.5) / h, which the path tracer reads at
        // 1 - v of its image: its row h - 1 - r at the same size.
        let v = 1.0 - (r as f32 + 0.5) / h as f32;
        for c in 0..w {
            samples.push(if same { image.get(i64::from(c), i64::from(h - 1 - r), true) } else { image.sample((c as f32 + 0.5) / w as f32, v, true) });
        }
    }
    let mut scale = 1.0;
    if slot == Slot::Emission {
        let peak = samples.iter().flat_map(|p| [p[0], p[1], p[2]]).filter(|v| v.is_finite()).fold(0.0f32, f32::max).min(MAX_EMISSION);
        if peak <= 0.0 {
            return None;
        }
        scale = peak;
    }
    let mut texels = Vec::new();
    texels.try_reserve_exact(samples.len() * 4).ok()?;
    for p in samples {
        let rgb = [p[0], p[1], p[2]];
        let enc = match slot {
            Slot::BaseColor => rgb.map(|v| to_u8(linear_to_srgb(unit(v)))),
            Slot::Emission => rgb.map(|v| to_u8(linear_to_srgb(unit(v / scale)))),
            Slot::Roughness | Slot::Metallic | Slot::Normal => rgb.map(to_u8),
        };
        texels.extend_from_slice(&[enc[0], enc[1], enc[2], 255]);
    }
    Some(PackedMap { width: w, height: h, texels, scale })
}

/// The viewport's view of `object`'s material with its linked `.mcmat` maps (read from disk when
/// `read_files`) and its material graph applied, exactly as the path tracer builds it. A material
/// graph's emission map, which the path tracer averages, is shown as a map.
pub fn material(object: &modelcraft_scene::Object, read_files: bool) -> ViewMaterial {
    let options = crate::trace::ExportOptions { linked_materials: read_files, ..crate::trace::ExportOptions::default() };
    let mut b = SceneBuilder::new();
    let tm = crate::trace::full_material(object, &options, &mut b);
    let mut maps = ViewMaps::default();
    for (slot, id) in [
        (Slot::BaseColor, tm.base_color_texture),
        (Slot::Roughness, tm.roughness_texture),
        (Slot::Metallic, tm.metalness_texture),
        (Slot::Normal, tm.normal_texture),
    ] {
        maps.set(slot, id.and_then(|t| b.texture(t)).and_then(|i| pack(i, slot, MAX_VIEW_SIDE)));
    }
    let mut emission = (tm.emission_color * tm.emission_luminance).to_array();
    if let Some(graph) = &object.material.graph
        && let Ok(c) = crate::trace::compile_graph(graph, crate::trace::GRAPH_MAP_SIZE, read_files)
        && let Some(map) = c.emission.as_ref().and_then(crate::trace::graph_image).and_then(|i| pack(&i, Slot::Emission, MAX_VIEW_SIDE))
    {
        maps.set(Slot::Emission, Some(map));
        emission = [1.0; 3];
    }
    ViewMaterial {
        base_color: tm.base_color.to_array().map(unit),
        roughness: unit(tm.specular_roughness),
        metallic: unit(tm.base_metalness),
        emission: emission.map(|e| if e.is_finite() { e.clamp(0.0, MAX_EMISSION) } else { 0.0 }),
        maps,
    }
}

/// The painted channels of `paint` over `material`'s flat values, as the path tracer's
/// [`crate::paint_maps`] makes them (the height as a normal map), at most `max_side` a side.
/// Painted emission is a map here, at the material's emission strength (1 when it has none).
pub fn paint(paint: &TexturePaint, material: &modelcraft_scene::Material, max_side: u32) -> ViewMaps {
    let side = paint.size.min(max_side.clamp(1, MAX_VIEW_SIDE));
    let c = material.base_color;
    let scalar = |v: f32| [v; 3];
    let image = |v: Option<Vec<[f32; 3]>>| v.and_then(|v| crate::paint_maps::image(&v, side));
    let mut maps = ViewMaps::default();
    let base = image(flatten(paint, Channel::BaseColor, [c[0], c[1], c[2]], side));
    let rough = image(flatten(paint, Channel::Roughness, scalar(material.roughness), side));
    let metal = image(flatten(paint, Channel::Metallic, scalar(material.metallic), side));
    // The bump keeps its steepness when the map is sampled down.
    let strength = normal_strength(paint) * side as f32 / paint.size.max(1) as f32;
    let normal = image(flatten(paint, Channel::Height, scalar(0.5), side).map(|h| height_to_normal(&h, side, strength)));
    let emission = image(flatten(paint, Channel::Emission, material.emission, side));
    for (slot, img) in [(Slot::BaseColor, base), (Slot::Roughness, rough), (Slot::Metallic, metal), (Slot::Normal, normal), (Slot::Emission, emission)] {
        maps.set(slot, img.as_ref().and_then(|i| pack(i, slot, side)));
    }
    if let Some(Some(e)) = maps.maps.get_mut(Slot::Emission.index()) {
        let s = material.emission_strength;
        let s = if s.is_finite() && s > 0.0 { s } else { 1.0 };
        e.scale = (e.scale * s).min(MAX_EMISSION);
    }
    maps
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_render_core::texture::{Kind, Limits};
    use glam::{Vec2, Vec3};
    use modelcraft_mesh::{PolyMesh, Polygon};

    /// A `w × h` image whose texel (x, y) holds (x, y) / 16 in red and green.
    fn ramp(w: u32, h: u32) -> Image {
        let data: Vec<f32> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [x as f32 / 16.0, y as f32 / 16.0, 0.25, 1.0])).collect();
        Image::from_data(w, h, Kind::Color, data, &Limits::default()).unwrap()
    }

    /// The path tracer's `v` for a mesh `v`: read from the UVs `trace_mesh` exports for a quad
    /// whose corners have `v` 0 and 1 (the map is affine, so two corners give it).
    fn traced_v() -> impl Fn(f32) -> f32 {
        let mut m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        m.set_uvs(&corners).unwrap();
        let viewport: Vec<[f32; 2]> = crate::buffers::mesh_data(&m).vertices.iter().map(|v| v.uv).collect();
        let traced = crate::trace::trace_mesh(&m);
        let tris = traced.uvs.unwrap();
        // Pair each exported corner with the viewport's UV of the same vertex.
        let mut at0 = None;
        let mut at1 = None;
        for (t, uvs) in traced.indices.iter().zip(&tris) {
            for (i, uv) in t.iter().zip(uvs) {
                let mesh_v = viewport[*i as usize][1];
                if mesh_v == 0.0 {
                    at0 = Some(uv.y);
                } else if mesh_v == 1.0 {
                    at1 = Some(uv.y);
                }
            }
        }
        let (a, b) = (at0.unwrap(), at1.unwrap());
        move |v| a + (b - a) * v
    }

    #[test]
    fn every_viewport_texel_holds_what_the_path_tracer_reads_at_that_point() {
        let flip = traced_v();
        // The path tracer turns v over.
        assert_eq!((flip(0.0), flip(1.0)), (1.0, 0.0));
        // Same size (rows turned over) and sampled down (rows turned over and averaged).
        for (w, h, cap) in [(4, 8, 1024), (64, 32, 8)] {
            let img = ramp(w, h);
            let p = pack(&img, Slot::Roughness, cap).unwrap();
            assert_eq!(p.texels.len(), (p.width * p.height * 4) as usize);
            for r in 0..p.height {
                for c in 0..p.width {
                    // The viewport samples texel (c, r) at the mesh's (u, v) of its centre.
                    let (u, v) = ((c as f32 + 0.5) / p.width as f32, (r as f32 + 0.5) / p.height as f32);
                    let traced = img.sample(u, flip(v), true);
                    let i = ((r * p.width + c) * 4) as usize;
                    let got = [p.texels[i], p.texels[i + 1]];
                    let want = [to_u8(traced[0]), to_u8(traced[1])];
                    assert!(got[0].abs_diff(want[0]) <= 1 && got[1].abs_diff(want[1]) <= 1, "{w}x{h} texel ({c}, {r}): {got:?} != {want:?}");
                }
            }
        }
        // The first viewport row is the path tracer's last.
        let p = pack(&ramp(2, 4), Slot::Normal, 1024).unwrap();
        assert_eq!(p.texels[1], to_u8(3.0 / 16.0));
    }

    #[test]
    fn colours_are_srgb_encoded_emission_is_scaled_to_its_peak_and_bad_values_are_clear() {
        let img = Image::from_data(2, 1, Kind::Color, vec![0.5, 0.5, 0.5, 1.0, 4.0, 2.0, f32::NAN, 1.0], &Limits::default()).unwrap();
        let base = pack(&img, Slot::BaseColor, 1024).unwrap();
        // Linear 0.5 is sRGB 188; 4 is clamped to white; NaN is black.
        assert_eq!(&base.texels[..4], &[188, 188, 188, 255]);
        assert_eq!(&base.texels[4..], &[255, 255, 0, 255]);
        let glow = pack(&img, Slot::Emission, 1024).unwrap();
        assert_eq!(glow.scale, 4.0);
        assert_eq!(&glow.texels[4..7], &[255, 188, 0]);
        let dark = Image::from_data(1, 1, Kind::Color, vec![0.0, 0.0, 0.0, 1.0], &Limits::default()).unwrap();
        assert!(pack(&dark, Slot::Emission, 1024).is_none(), "a black emission map is no map");
        let big = ramp(2048, 16);
        let p = pack(&big, Slot::Metallic, 4096).unwrap();
        assert_eq!((p.width, p.height), (MAX_VIEW_SIDE, 16), "capped at the viewport's side");
    }

    #[test]
    fn painted_channels_become_viewport_maps_and_unpainted_ones_stay_empty() {
        let mut p = TexturePaint::new(16).unwrap();
        let rough = p.add_layer(Channel::Roughness, None).unwrap();
        let height = p.add_layer(Channel::Height, None).unwrap();
        let glow = p.add_layer(Channel::Emission, None).unwrap();
        p.layer_mut(Channel::Roughness, rough).unwrap().texels.fill([26, 26, 26, 255]);
        // A height ramp so the normal map tilts.
        let tile = modelcraft_ops::texpaint::TILE;
        let bytes: Vec<u8> = (0..tile * tile)
            .flat_map(|i| {
                let v = ((i % tile) * 16).min(255) as u8;
                [v, v, v, 255]
            })
            .collect();
        assert!(p.layer_mut(Channel::Height, height).unwrap().texels.set_tile(0, bytes));
        p.layer_mut(Channel::Emission, glow).unwrap().texels.fill([255, 128, 0, 255]);
        let material = modelcraft_scene::Material { emission_strength: 3.0, ..Default::default() };
        let maps = paint(&p, &material, 1024);
        assert!(maps.get(Slot::BaseColor).is_none() && maps.get(Slot::Metallic).is_none());
        let r = maps.get(Slot::Roughness).unwrap();
        assert_eq!((r.width, r.height), (16, 16));
        assert!(r.texels[1] < 60, "painted low roughness: {}", r.texels[1]);
        let n = maps.get(Slot::Normal).unwrap();
        assert!(n.texels.chunks(4).any(|t| t[0].abs_diff(128) > 4), "the painted height tilts the normal");
        let e = maps.get(Slot::Emission).unwrap();
        assert!(e.scale > 2.9, "painted emission at the material's strength: {}", e.scale);
    }
}
