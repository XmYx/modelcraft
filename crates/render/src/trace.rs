//! From the ModelCraft scene graph to the Craft render engine.
//!
//! [`export_scene`] evaluates every visible surface (meshes and smooth cages, not cage inputs,
//! groups or deformers: the same set the viewport draws), bakes world transforms, converts the
//! glTF metallic-roughness material and adds lighting: the scene's own light objects, or a studio
//! rig when it has none. The camera is the scene's render camera object, else the viewport's.
//! The path tracer itself lives in the UI-free `craft-render-*` crates.

use craft_render_core::bvh::instance::MAX_INSTANCES;
use craft_render_core::shapes::{disk, quad, uv_sphere};
use craft_render_core::sky::Sky;
use craft_render_core::texture::{Image, Kind, Limits, srgb_to_linear};
use craft_render_core::{
    Camera as TraceCamera, Light as TraceLight, LightLink, LinkCap, Material as TraceMaterial, MeshData, MeshKey, Scene as TraceScene, SceneBuilder, SceneError,
};
use glam::{Mat4, Vec2, Vec3};
use modelcraft_mesh::PolyMesh;
use modelcraft_scene::stage::{AreaShape, LightData, LightKind, LinkMode, Placement};
use modelcraft_scene::{Evaluator, ObjectId, ObjectKind, Scene};
use std::sync::Arc;

use crate::buffers::mesh_data;
use crate::camera::{Camera, Projection};

/// Lighting added on export.
#[derive(Clone, Debug, PartialEq)]
pub enum Lighting {
    /// A soft sky plus one large key light above and to the side, sized to the scene.
    Studio,
    /// Uniform light from every direction with this radiance.
    Sky(Vec3),
    /// A physical daytime sky with the sun at `elevation` above the horizon and compass angle
    /// `azimuth` (radians).
    Daylight { elevation: f32, azimuth: f32 },
    /// An image of the surroundings (latitude–longitude, linear radiance), turned by `rotation`
    /// radians about the vertical axis.
    Image { image: Image, rotation: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    pub lighting: Lighting,
    /// Add a matte ground plane under the scene to catch shadows.
    pub ground: bool,
    /// Read the maps of linked MaterialCraft materials and dome pictures from disk.
    pub linked_materials: bool,
    /// Width over height of the picture, which a camera object's lens is fitted to.
    pub aspect: f32,
    /// Look through the scene's render camera when it has one; otherwise (or when false) use the
    /// viewport camera given to the export.
    pub scene_camera: bool,
    /// World matrices of the objects in the previous frame ([`world_matrices`]), for the motion
    /// image: an object whose matrix changed is given its motion. `None`: nothing moved.
    pub previous_world: Option<Arc<std::collections::HashMap<ObjectId, Mat4>>>,
    /// Height of the picture in pixels: render-time displacement sizes its triangles in pixels.
    pub picture_height: u32,
    /// Most displaced triangles in the render (each instance counted); more detail than this is
    /// reduced and reported ([`crate::displace::DisplacementReport`]).
    pub max_displaced_triangles: usize,
    /// Motion blur: the frames (fractional) at which the shutter opens and closes
    /// ([`modelcraft_scene::stage::RenderConfig::shutter_interval`]). The scene itself is the one
    /// at the frame rendered. `None`: no motion blur.
    pub shutter: Option<(f64, f64)>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            lighting: Lighting::Studio,
            ground: true,
            linked_materials: true,
            aspect: 16.0 / 9.0,
            scene_camera: true,
            previous_world: None,
            picture_height: 1080,
            max_displaced_triangles: crate::displace::MAX_TOTAL_TRIANGLES,
            shutter: None,
        }
    }
}

/// The world matrix of every object a render shows (meshes, clone generators and particle
/// systems), to pass as [`ExportOptions::previous_world`] when rendering the next frame.
pub fn world_matrices(scene: &Scene) -> std::collections::HashMap<ObjectId, Mat4> {
    renderable(scene).into_iter().chain(instanced(scene)).map(|id| (id, scene.world_matrix(id))).collect()
}

/// The matrix taking object `id`'s points now (its world matrix `now`) to where they were in
/// the previous frame, when it moved.
fn to_previous(options: &ExportOptions, id: ObjectId, now: Mat4) -> Option<Mat4> {
    let before = options.previous_world.as_ref()?.get(&id)?;
    let m = *before * now.inverse();
    (m.is_finite() && !m.abs_diff_eq(Mat4::IDENTITY, 1e-6)).then_some(m)
}

/// Moments of the shutter at which object placements are read; each object keeps the fewest of
/// them (2, 3 or all 5) that follow its path closely enough.
const SHUTTER_SAMPLES: usize = 5;

/// Width of the picture a physical sky light is baked into (half as tall). The picture is read
/// pixel by pixel, the same on the CPU and the GPU and matching how it is sampled; at this width a
/// pixel spans 0.35°, so a wide lens aimed at the sky shows no steps.
pub const SKY_LIGHT_WIDTH: u32 = 1024;
/// The key subsets tried, fewest first.
const KEY_SETS: [&[usize]; 3] = [&[0, 4], &[0, 2, 4], &[0, 1, 2, 3, 4]];

/// The scene at the moments of an open shutter (motion blur): every object's world matrix at
/// [`SHUTTER_SAMPLES`] moments, and the scene when the shutter opens and closes, whose meshes
/// are evaluated for deformation.
struct ShutterKeys {
    worlds: Vec<std::collections::HashMap<ObjectId, Mat4>>,
    open: Scene,
    close: Scene,
    eval: Evaluator,
}

/// One moment of a moving mesh: its world matrix and, when it deforms, its shape then.
type Key = (Mat4, Option<MeshData>);

impl ShutterKeys {
    fn new(scene: &Scene, render: bool, open: f64, close: f64) -> Option<ShutterKeys> {
        if !(open.is_finite() && close.is_finite() && close > open) {
            return None;
        }
        let at = |t: f64| {
            let mut s = scene.clone();
            s.set_frame(t);
            s
        };
        let times: Vec<f64> = (0..SHUTTER_SAMPLES).map(|j| open + (close - open) * j as f64 / (SHUTTER_SAMPLES - 1) as f64).collect();
        let mut scenes: Vec<Scene> = times.iter().map(|t| at(*t)).collect();
        let worlds = scenes.iter().map(world_matrices).collect();
        let close = scenes.pop()?;
        let open = scenes.into_iter().next()?;
        Some(ShutterKeys { worlds, open, close, eval: if render { Evaluator::for_render() } else { Evaluator::new() } })
    }

    /// Object `id`'s matrix at every sample, or `None` when one is missing.
    fn matrices(&self, id: ObjectId) -> Option<Vec<Mat4>> {
        self.worlds.iter().map(|w| w.get(&id).copied().filter(|m| m.is_finite())).collect()
    }

    /// Its shape when the shutter opens and closes, when it deforms in between and keeps its
    /// triangles (`centre` is its shape at the frame); otherwise `None` (with a note when the
    /// triangles change, which leaves its deformation unblurred).
    fn deformation(&mut self, id: ObjectId, centre: &MeshData) -> Option<(MeshData, MeshData)> {
        let a = self.eval.evaluate(&self.open, id).mesh;
        let b = self.eval.evaluate(&self.close, id).mesh;
        if Arc::ptr_eq(&a, &b) {
            return None;
        }
        let (a, b) = (trace_mesh(&a), trace_mesh(&b));
        let same = |m: &MeshData| m.indices == centre.indices && m.positions.len() == centre.positions.len();
        if !(same(&a) && same(&b)) {
            log::info!("object {}: its triangles change while the shutter is open, so its deformation is not blurred", id.0);
            return None;
        }
        (a.positions != centre.positions || b.positions != centre.positions).then_some((a, b))
    }

    /// The keys of object `id` (shape `centre` at the frame, local bounds `lo..hi`) placed by
    /// `local` in its object: `None` when it neither moves nor deforms.
    fn keys(&mut self, id: ObjectId, centre: &MeshData, local: Mat4, (lo, hi): (Vec3, Vec3), deforms: bool) -> Option<Vec<Key>> {
        let mats: Vec<Mat4> = self.matrices(id)?.into_iter().map(|m| m * local).collect();
        let shape = if deforms { self.deformation(id, centre) } else { None };
        let first = *mats.first()?;
        let moves = mats.iter().any(|m| *m != first);
        if !moves && shape.is_none() {
            return None;
        }
        let set = if moves { pick_keys(&mats, lo, hi) } else { KEY_SETS[0] };
        Some(
            set.iter()
                .map(|j| {
                    let t = *j as f32 / (SHUTTER_SAMPLES - 1) as f32;
                    let mesh = shape.as_ref().map(|(a, b)| MeshData {
                        positions: a.positions.iter().zip(&b.positions).map(|(p, q)| p.lerp(*q, t)).collect(),
                        normals: a
                            .normals
                            .as_ref()
                            .zip(b.normals.as_ref())
                            .map(|(na, nb)| na.iter().zip(nb).map(|(x, y)| [0, 1, 2].map(|c| x[c].lerp(y[c], t))).collect()),
                        ..a.clone()
                    });
                    (mats.get(*j).copied().unwrap_or(Mat4::IDENTITY), mesh)
                })
                .collect(),
        )
    }
}

/// The fewest keys among [`KEY_SETS`] whose straight-line steps keep the corners of the box
/// `lo..hi` within half a percent of its size of where `mats` put them at the other samples.
fn pick_keys(mats: &[Mat4], lo: Vec3, hi: Vec3) -> &'static [usize] {
    let corners: Vec<Vec3> =
        (0..8).map(|k| Vec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z })).collect();
    let size = mats.get(SHUTTER_SAMPLES / 2).map_or(0.0, |m| (m.transform_point3(hi) - m.transform_point3(lo)).length());
    let tolerance = 0.005 * size.max(1e-3);
    for set in KEY_SETS {
        let fits = set.windows(2).all(|w| {
            let (a, b) = (w[0], w[1]);
            (a + 1..b).all(|j| {
                let f = (j - a) as f32 / (b - a) as f32;
                let (Some(ma), Some(mb), Some(mj)) = (mats.get(a), mats.get(b), mats.get(j)) else { return false };
                corners.iter().all(|c| (ma.transform_point3(*c).lerp(mb.transform_point3(*c), f) - mj.transform_point3(*c)).length() <= tolerance)
            })
        });
        if fits {
            return set;
        }
    }
    KEY_SETS[KEY_SETS.len() - 1]
}

/// Add a mesh still or, with keys, moving (see [`SceneBuilder::add_moving_mesh`]).
fn add_keyed(b: &mut SceneBuilder, data: &MeshData, world: Mat4, keys: Option<&[Key]>, material: u32) -> Result<u32, SceneError> {
    match keys {
        Some(keys) => {
            let refs: Vec<MeshKey<'_>> = keys.iter().map(|(m, d)| MeshKey { transform: *m, mesh: d.as_ref() }).collect();
            let before = b.motion_refused();
            let object = b.add_moving_mesh(data, &refs, material)?;
            if b.motion_refused() > before {
                log::warn!("motion blur: the scene has too many moving triangles; one moving object renders still");
            }
            Ok(object)
        }
        None => b.add_mesh(data, world, material),
    }
}

/// Triangles with auto-smoothed corner normals, as the viewport shades them, and the mesh's
/// texture coordinates (meshes too dense for per-corner data are exported without them).
pub fn trace_mesh(m: &PolyMesh) -> MeshData {
    let data = mesh_data(m);
    let positions: Vec<Vec3> = data.vertices.iter().map(|v| Vec3::from_array(v.pos)).collect();
    // `mesh_data` makes one vertex per face corner, in face order, unless the mesh is very dense.
    let corner_uvs: Option<Vec<Vec2>> = (m.has_uvs() && data.vertices.len() == (0..m.face_count() as u32).map(|f| m.face_len(f)).sum::<usize>())
        .then(|| (0..m.face_count() as u32).flat_map(|f| m.face_half_edges(f).map(|h| m.uv(h))).collect());
    let mut indices = Vec::with_capacity(data.indices.len() / 3);
    let mut normals = Vec::with_capacity(data.indices.len() / 3);
    let mut uvs = corner_uvs.as_ref().map(|_| Vec::with_capacity(data.indices.len() / 3));
    let (triangles, _) = data.indices.as_chunks::<3>();
    for t in triangles {
        let n = |i: u32| data.vertices.get(i as usize).map_or(Vec3::ZERO, |v| Vec3::from_array(v.normal));
        indices.push(*t);
        normals.push([n(t[0]), n(t[1]), n(t[2])]);
        if let (Some(out), Some(src)) = (&mut uvs, &corner_uvs) {
            // Image rows run downwards while `v` runs upwards.
            out.push(t.map(|i| src.get(i as usize).map_or(Vec2::ZERO, |uv| Vec2::new(uv.x, 1.0 - uv.y))));
        }
    }
    MeshData { positions, indices, normals: Some(normals), uvs }
}

/// Largest linked material file that is read.
const MAX_LINKED_BYTES: u64 = 256 << 20;

/// Largest side of a map a linked material's graph is evaluated to.
const LINKED_MAP_SIDE: u32 = 1024;
/// Bytes of evaluated linked-material maps kept between renders (the Render View restarts often).
const LINKED_CACHE_BYTES: usize = 768 << 20;

type LinkedMaps = Arc<std::collections::BTreeMap<craft_sbs_eval::Usage, craft_sbs_eval::Map>>;

/// Evaluated MCMAT v3 materials by file, size and modification time, oldest first.
static LINKED_CACHE: std::sync::Mutex<Vec<((String, u64, u128), LinkedMaps)>> = std::sync::Mutex::new(Vec::new());

fn map_bytes(maps: &LinkedMaps) -> usize {
    maps.values().map(|m| m.pixels.len() * 16).sum()
}

/// The maps of an MCMAT v3 material, evaluated from its SBS graph, or from the cache when the
/// file has not changed.
fn linked_v3_maps(path: &str, size: u64, material: &craft_mcmat::Material) -> Result<LinkedMaps, String> {
    let stamp =
        std::fs::metadata(path).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let key = (path.to_string(), size, stamp);
    let cache = LINKED_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, maps)) = cache.iter().find(|(k, _)| *k == key) {
        return Ok(maps.clone());
    }
    drop(cache);
    let limits = craft_sbs_eval::Limits { max_side: LINKED_MAP_SIDE, ..craft_sbs_eval::Limits::default() };
    let maps: LinkedMaps = Arc::new(craft_sbs_eval::evaluate(&material.source, &material.resources, &limits).map_err(|e| e.to_string())?);
    let mut cache = LINKED_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|(k, _)| k.0 != key.0);
    cache.push((key, maps.clone()));
    while cache.iter().map(|(_, m)| map_bytes(m)).sum::<usize>() > LINKED_CACHE_BYTES && cache.len() > 1 {
        cache.remove(0);
    }
    Ok(maps)
}

/// Read the maps of a linked MaterialCraft material (`.mcmat`) into `builder` and point `material`
/// at them. Version 3 holds an SBS graph, evaluated here ([`craft_sbs_eval`]); versions 1 and 2
/// hold finished maps. Anything unreadable is skipped: the plain parameters still render.
fn apply_linked(path: &str, builder: &mut SceneBuilder, material: &mut TraceMaterial) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_LINKED_BYTES {
        return Err(format!("{size} bytes is more than the {MAX_LINKED_BYTES} read for a linked material"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    match craft_mcmat::Material::open(&bytes, craft_mcmat::Limits::default()) {
        Ok(v3) => {
            let maps = linked_v3_maps(path, size, &v3)?;
            for (usage, map) in maps.iter() {
                let name = usage.sbs_name();
                let mut values: Vec<f32> = map.pixels.iter().flat_map(|p| *p).collect();
                // A base colour graph works in sRGB-encoded values; the renderer's are linear.
                if *usage == craft_sbs_eval::Usage::BaseColor {
                    for (i, c) in values.iter_mut().enumerate() {
                        if i % 4 != 3 {
                            *c = srgb_to_linear(c.clamp(0.0, 1.0));
                        }
                    }
                }
                let Ok(image) = Image::from_data(map.width, map.height, Kind::Color, values, &Limits::default()) else { continue };
                if !set_linked_map(name, image, builder, material) {
                    break;
                }
            }
            Ok(())
        }
        Err(craft_mcmat::Error::Version(v)) if v < craft_mcmat::VERSION => apply_linked_v2(&bytes, builder, material),
        Err(e) => Err(e.to_string()),
    }
}

/// Put `image` in the texture slot `usage` names; `false` when the scene can take no more textures.
fn set_linked_map(usage: &str, image: Image, builder: &mut SceneBuilder, material: &mut TraceMaterial) -> bool {
    let slot = match usage {
        "baseColor" => &mut material.base_color_texture,
        "roughness" => &mut material.roughness_texture,
        "metallic" => &mut material.metalness_texture,
        "normal" => &mut material.normal_texture,
        "opacity" => &mut material.opacity_texture,
        "height" => &mut material.bump_texture,
        _ => return true,
    };
    let Ok(id) = builder.add_texture(image) else { return false };
    *slot = Some(id);
    match usage {
        // A map replaces the flat value it stands for.
        "baseColor" => material.base_color = Vec3::ONE,
        "roughness" => material.specular_roughness = 1.0,
        "metallic" => material.base_metalness = 1.0,
        "height" => material.bump_scale = 0.02,
        _ => {}
    }
    true
}

/// A version 1 or 2 material: its finished maps, read as they were before version 3.
fn apply_linked_v2(bytes: &[u8], builder: &mut SceneBuilder, material: &mut TraceMaterial) -> Result<(), String> {
    let limits = craft_mcmat_v2::Limits {
        min_version: 1,
        max_version: u32::MAX,
        max_entries: 256,
        max_maps: 64,
        max_manifest_bytes: 4 << 20,
        max_entry_bytes: 128 << 20,
        max_total_bytes: 512 << 20,
    };
    let mut archive = craft_mcmat_v2::Material::open(bytes, limits).map_err(|e| e.to_string())?;
    let maps = archive.manifest.maps.clone();
    for map in maps {
        if !matches!(map.usage.as_str(), "baseColor" | "roughness" | "metallic" | "normal" | "opacity" | "height") {
            continue;
        }
        let Ok(encoded) = archive.read(&map.file) else { continue };
        let Ok(decoded) = craft_image_codecs::decode(&encoded) else { continue };
        let integer = matches!(decoded.sample_type(), craft_image_codecs::SampleType::U8 | craft_image_codecs::SampleType::U16);
        let rgba = decoded.convert(craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::F32);
        let Some(mut values) = rgba.to_f32_samples() else { continue };
        if map.usage == "baseColor" && integer {
            for (i, c) in values.iter_mut().enumerate() {
                if i % 4 != 3 {
                    *c = srgb_to_linear(*c);
                }
            }
        }
        let Ok(image) = Image::from_data(rgba.width(), rgba.height(), Kind::Color, values, &Limits::default()) else { continue };
        if !set_linked_map(&map.usage, image, builder, material) {
            break;
        }
    }
    Ok(())
}

/// Largest picture file a graph's image node reads.
const MAX_GRAPH_IMAGE_BYTES: u64 = 256 << 20;

/// Reads the pictures a material graph's image nodes name, once each, as linear colour.
#[derive(Default)]
pub struct FileImages {
    cache: std::sync::Mutex<std::collections::HashMap<String, Option<Arc<modelcraft_matgraph::Picture>>>>,
}

impl modelcraft_matgraph::Resolver for FileImages {
    fn picture(&self, path: &str) -> Option<Arc<modelcraft_matgraph::Picture>> {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache
            .entry(path.to_string())
            .or_insert_with(|| {
                let size = std::fs::metadata(path).ok()?.len();
                if size > MAX_GRAPH_IMAGE_BYTES {
                    return None;
                }
                let decoded = craft_image_codecs::decode(&std::fs::read(path).ok()?).ok()?;
                let integer = matches!(decoded.sample_type(), craft_image_codecs::SampleType::U8 | craft_image_codecs::SampleType::U16);
                let rgba = decoded.convert(craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::F32);
                let values = rgba.to_f32_samples()?;
                let rgb = values
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| if integer { [srgb_to_linear(p[0]), srgb_to_linear(p[1]), srgb_to_linear(p[2])] } else { [p[0], p[1], p[2]] })
                    .collect::<Vec<_>>();
                (rgb.len() == rgba.width() as usize * rgba.height() as usize)
                    .then(|| Arc::new(modelcraft_matgraph::Picture { width: rgba.width(), height: rgba.height(), rgb }))
            })
            .clone()
    }
}

/// Compiled graphs kept between renders are bounded by the memory their maps take, not by
/// their number: a scene with many distinct graphs (one per prop, say) must not evaluate every
/// graph again for each frame of an animation. About 60 graphs with five 512² maps each fit.
const GRAPH_CACHE_BYTES: usize = 1 << 30;
/// A cap on entries as well, so many tiny graphs cannot make the lookups slow.
const GRAPH_CACHE_ENTRIES: usize = 1024;

/// Compiled graphs by key, most recent last, with the bytes their maps take.
#[derive(Default)]
struct GraphCache {
    entries: Vec<(u64, Arc<modelcraft_matgraph::Compiled>, usize)>,
    bytes: usize,
}

impl GraphCache {
    const fn new() -> GraphCache {
        GraphCache { entries: Vec::new(), bytes: 0 }
    }

    /// The entry for `key`, marked as the most recently used.
    fn get(&mut self, key: u64) -> Option<Arc<modelcraft_matgraph::Compiled>> {
        let i = self.entries.iter().position(|(k, ..)| *k == key)?;
        let hit = self.entries.remove(i);
        let compiled = hit.1.clone();
        self.entries.push(hit);
        Some(compiled)
    }

    /// Keep `compiled`, dropping the least recently used entries until it fits in `budget` bytes
    /// and `max_entries`. A graph larger than the whole budget is not kept.
    fn insert(&mut self, key: u64, compiled: Arc<modelcraft_matgraph::Compiled>, budget: usize, max_entries: usize) {
        let size = compiled_bytes(&compiled);
        if size > budget || max_entries == 0 {
            return;
        }
        if let Some(i) = self.entries.iter().position(|(k, ..)| *k == key) {
            let old = self.entries.remove(i);
            self.bytes = self.bytes.saturating_sub(old.2);
        }
        while !self.entries.is_empty() && (self.bytes + size > budget || self.entries.len() >= max_entries) {
            let old = self.entries.remove(0);
            self.bytes = self.bytes.saturating_sub(old.2);
        }
        self.bytes += size;
        self.entries.push((key, compiled, size));
    }
}

/// The bytes a compiled graph's maps take.
fn compiled_bytes(c: &modelcraft_matgraph::Compiled) -> usize {
    [&c.base_color, &c.metallic, &c.roughness, &c.emission, &c.normal]
        .into_iter()
        .flatten()
        .map(|m| m.rgb.len().saturating_mul(std::mem::size_of::<[f32; 3]>()))
        .fold(std::mem::size_of::<modelcraft_matgraph::Compiled>(), usize::saturating_add)
}

static GRAPH_CACHE: std::sync::Mutex<GraphCache> = std::sync::Mutex::new(GraphCache::new());

/// What a compiled graph depends on: the graph itself, the map size, whether pictures are read,
/// and the size and time of each picture file it names.
fn graph_key(graph: &modelcraft_matgraph::Graph, size: u32, read_files: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // Where nodes sit in the editor does not change the maps.
    graph.hash_output(&mut h);
    (size, read_files).hash(&mut h);
    for n in &graph.nodes {
        if let modelcraft_matgraph::NodeKind::Image { path } = &n.kind
            && read_files
            && let Ok(m) = std::fs::metadata(path)
        {
            (m.len(), m.modified().ok()).hash(&mut h);
        }
    }
    h.finish()
}

/// A graph compiled at `size`, from the cache when nothing it depends on changed, so restarting a
/// render after an unrelated edit does not evaluate every graph again.
pub fn compile_graph(
    graph: &modelcraft_matgraph::Graph,
    size: u32,
    read_files: bool,
) -> Result<Arc<modelcraft_matgraph::Compiled>, modelcraft_matgraph::GraphError> {
    let key = graph_key(graph, size, read_files);
    {
        let mut cache = GRAPH_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(compiled) = cache.get(key) {
            return Ok(compiled);
        }
    }
    let compiled = Arc::new(if read_files { graph.compile(size, &FileImages::default())? } else { graph.compile(size, &modelcraft_matgraph::NoImages)? });
    GRAPH_CACHE.lock().unwrap_or_else(|p| p.into_inner()).insert(key, compiled.clone(), GRAPH_CACHE_BYTES, GRAPH_CACHE_ENTRIES);
    Ok(compiled)
}

/// An image of a graph's map for the path tracer.
pub(crate) fn graph_image(map: &modelcraft_matgraph::Map) -> Option<Image> {
    let values: Vec<f32> = map.rgb.iter().flat_map(|p| [p[0], p[1], p[2], 1.0]).collect();
    Image::from_data(map.width, map.height, Kind::Color, values, &Limits::default()).ok()
}

/// Evaluate a material graph and point `material` at its maps: a linked input becomes a texture
/// that replaces the flat number it stands for, as a linked material's maps do. Emission has no
/// map in the engine, so a linked emission is its mean colour. A graph that cannot be compiled is
/// reported and the flat material renders.
fn apply_graph(graph: &modelcraft_matgraph::Graph, read_files: bool, builder: &mut SceneBuilder, material: &mut TraceMaterial) -> Result<(), String> {
    let compiled = compile_graph(graph, graph.map_side(), read_files).map_err(|e| e.to_string())?;
    material.base_color = Vec3::from_array(compiled.flat_base_color);
    material.base_metalness = compiled.flat_metallic;
    material.specular_roughness = compiled.flat_roughness;
    let mut emission = Vec3::from_array(compiled.flat_emission);
    // Objects that share a graph share its maps: one texture per map, not one per object.
    let key = graph_key(graph, graph.map_side(), read_files);
    let mut map = |slot: u64, m: &Option<modelcraft_matgraph::Map>| {
        let m = m.as_ref()?;
        builder.add_texture_keyed(key ^ slot.wrapping_mul(0x9E37_79B9_7F4A_7C15), || graph_image(m))
    };
    if let Some(id) = map(1, &compiled.base_color) {
        material.base_color_texture = Some(id);
        material.base_color = Vec3::ONE;
    }
    if let Some(id) = map(2, &compiled.metallic) {
        material.metalness_texture = Some(id);
        material.base_metalness = 1.0;
    }
    if let Some(id) = map(3, &compiled.roughness) {
        material.roughness_texture = Some(id);
        material.specular_roughness = 1.0;
    }
    if let Some(id) = map(4, &compiled.normal) {
        material.normal_texture = Some(id);
    }
    if let Some(map) = &compiled.emission {
        let n = map.rgb.len().max(1) as f32;
        emission = map.rgb.iter().fold(Vec3::ZERO, |a, p| a + Vec3::from_array(*p)) / n;
    }
    // The colour is radiance: its largest part is the strength, the rest is the hue.
    let strength = emission.max_element().max(0.0);
    material.emission_color = if strength > 0.0 { emission / strength } else { Vec3::ZERO };
    material.emission_luminance = strength;
    Ok(())
}

/// Largest panorama file that is read.
const MAX_PANORAMA_BYTES: u64 = 1 << 30;

/// Largest panorama, in pixels (16384 × 8192).
const MAX_PANORAMA_PIXELS: u64 = 1 << 27;

/// Read a panorama as an environment image: a Radiance HDR (`.hdr`) or an OpenEXR (`.exr`)
/// picture, told apart by their first bytes. EXR pixels are linear and kept as they are; the
/// first part's `R`, `G`, `B` (and `A`, else opaque) channels are read, placed in its display window.
pub fn load_panorama(path: &str) -> Result<Image, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?.len();
    if size > MAX_PANORAMA_BYTES {
        return Err(format!("{path}: {size} bytes is more than the {MAX_PANORAMA_BYTES} read for a panorama"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if bytes.starts_with(&[0x76, 0x2f, 0x31, 0x01]) {
        return exr_panorama(&bytes).map_err(|e| format!("{path}: {e}"));
    }
    if !craft_hdr::sniff(&bytes) {
        return Err(format!("{path}: not a Radiance HDR (.hdr) or OpenEXR (.exr) picture"));
    }
    let picture = craft_hdr::decode_rgba(&bytes, &craft_hdr::Limits::default()).map_err(|e| format!("{path}: {e}"))?;
    Image::from_data(picture.width, picture.height, Kind::Color, picture.rgba, &Limits::default()).map_err(|e| format!("{path}: {e}"))
}

/// An OpenEXR picture's colour as an environment image. The size is checked against
/// [`MAX_PANORAMA_PIXELS`] before any plane is allocated.
fn exr_panorama(bytes: &[u8]) -> Result<Image, String> {
    use craft_exr::decode::{Limits as ExrLimits, decode_display_part};
    let mut limits = ExrLimits::default();
    limits.max_pixels = MAX_PANORAMA_PIXELS;
    limits.max_bytes = MAX_PANORAMA_PIXELS * 16;
    let keep = |name: &str| matches!(name, "R" | "G" | "B" | "A");
    let fill = |name: &str| if name == "A" { 1.0 } else { 0.0 };
    let part = decode_display_part(bytes, 0, &keep, &fill, &limits).map_err(|e| e.to_string())?;
    let window = part.info.display_window;
    let pixels = usize::try_from(u64::from(window.width) * u64::from(window.height)).map_err(|e| e.to_string())?;
    let plane = |name: &str| part.channels.iter().find(|c| c.name == name).map(|c| c.samples.as_slice()).filter(|s| s.len() == pixels);
    let (Some(r), Some(g), Some(b)) = (plane("R"), plane("G"), plane("B")) else {
        return Err("an OpenEXR panorama needs R, G and B channels".into());
    };
    let a = plane("A");
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(pixels.saturating_mul(4)).map_err(|e| e.to_string())?;
    let finite = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    // Without an alpha plane every pixel is opaque.
    let alpha = a.unwrap_or_default().iter().chain(std::iter::repeat(&1.0f32));
    for (((r, g), b), a) in r.iter().zip(g).zip(b).zip(alpha) {
        // `clamp` keeps a NaN, so alpha is made finite first, like the colours.
        let alpha = if a.is_finite() { a.clamp(0.0, 1.0) } else { 1.0 };
        rgba.extend_from_slice(&[finite(*r), finite(*g), finite(*b), alpha]);
    }
    Image::from_data(window.width, window.height, Kind::Color, rgba, &Limits::default()).map_err(|e| e.to_string())
}

/// The path tracer's material for a scene material (without its linked maps).
pub fn trace_material(m: &modelcraft_scene::Material) -> TraceMaterial {
    TraceMaterial {
        base_color: Vec3::new(m.base_color[0], m.base_color[1], m.base_color[2]),
        base_metalness: m.metallic,
        specular_roughness: m.roughness,
        specular_ior: m.ior,
        transmission_weight: m.transmission,
        transmission_color: Vec3::from_array(m.transmission_color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 })),
        transmission_depth: if m.transmission_depth.is_finite() { m.transmission_depth.clamp(0.0, 1.0e6) } else { 0.0 },
        // Light scattered inside (random walks); the engine clamps every value to its range.
        subsurface_weight: m.subsurface,
        subsurface_color: Vec3::from_array(m.subsurface_color),
        subsurface_radius: m.subsurface_radius,
        subsurface_radius_scale: Vec3::from_array(m.subsurface_radius_scale),
        subsurface_anisotropy: m.subsurface_anisotropy,
        coat_weight: m.coat,
        coat_roughness: m.coat_roughness,
        fuzz_weight: m.sheen,
        emission_color: Vec3::from_array(m.emission),
        emission_luminance: m.emission_strength,
        geometry_opacity: m.base_color[3],
        map_sampling: trace_map_sampling(&m.maps),
        ..TraceMaterial::default()
    }
}

/// The path tracer's projection and filtering for a material's map settings.
pub fn trace_map_sampling(maps: &modelcraft_scene::MapSettings) -> craft_render_core::material::MapSampling {
    use craft_render_core::material::{MapFilter, MapProjection, MapSampling};
    MapSampling {
        projection: match maps.projection {
            modelcraft_scene::MapProjection::Uv => MapProjection::Uv,
            modelcraft_scene::MapProjection::Triplanar => MapProjection::Triplanar,
        },
        triplanar_scale: maps.triplanar_scale,
        triplanar_sharpness: maps.triplanar_sharpness,
        filter: match maps.filter {
            modelcraft_scene::MapFilter::Mipmapped => MapFilter::Mipmapped,
            modelcraft_scene::MapFilter::Bilinear => MapFilter::Bilinear,
        },
    }
}

/// The path tracer's camera for a viewport camera.
pub fn trace_camera(c: &Camera) -> TraceCamera {
    TraceCamera {
        eye: c.eye(),
        target: c.target,
        up: Vec3::Y,
        fov_y: c.fov_y,
        ortho_height: (c.projection == Projection::Orthographic).then(|| 2.0 * c.distance * (c.fov_y * 0.5).tan()),
        aperture_radius: 0.0,
        focus_distance: c.distance,
        ..TraceCamera::default()
    }
}

/// The path tracer's camera for a camera object, in a picture of `aspect` (width / height).
pub fn trace_camera_object(scene: &Scene, id: ObjectId, aspect: f32) -> Option<TraceCamera> {
    let (p, d) = scene.camera_view(id)?;
    Some(TraceCamera {
        eye: p.eye,
        target: p.eye + p.forward * d.focus_distance,
        up: p.up,
        fov_y: d.fov_y(aspect),
        ortho_height: d.orthographic.then_some(d.ortho_height),
        aperture_radius: d.aperture_radius(),
        focus_distance: d.focus_distance,
        blades: d.blades,
        blade_rotation: d.blade_rotation.to_radians(),
        distortion: d.distortion,
        white_balance: Vec3::from_array(d.white_balance_gain()),
    })
}

/// The surfaces a render shows, in tree order.
pub fn renderable(scene: &Scene) -> Vec<ObjectId> {
    scene
        .tree_order()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| scene.renders(*id) && !scene.is_cage_input(*id))
        .filter(|id| {
            matches!(
                scene.get(*id).map(|o| &o.kind),
                Some(
                    ObjectKind::Mesh { .. }
                        | ObjectKind::SmoothCage { .. }
                        | ObjectKind::Array { .. }
                        | ObjectKind::Symmetry { .. }
                        | ObjectKind::Generator { .. }
                        | ObjectKind::SplineGenerator { .. }
                        | ObjectKind::Instance { .. }
                )
            ) || scene.is_particles(*id)
                // A signed-distance volume renders as its surface (fog renders as a medium).
                || matches!(scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Volume { volume }) if volume.class() == modelcraft_ops::sparse_volume::GridClass::Sdf)
                // A clone generator moving its source's own pieces makes a mesh, not instances.
                || matches!(scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Cloner { cloner, .. }) if cloner.moves_pieces())
        })
        .collect()
}

/// The generators a render shows as instances of one mesh: clone generators and particle systems.
/// Most tinted materials one instanced object adds to a render.
const MAX_TINTS: usize = 64;

pub fn instanced(scene: &Scene) -> Vec<ObjectId> {
    scene
        .tree_order()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| scene.visible(*id) && !scene.is_cage_input(*id))
        .filter(|id| matches!(scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Cloner { .. })) || scene.is_instancer(*id))
        .collect()
}

/// World-space bounds of everything [`renderable`] and [`instanced`], or `None` for an empty scene.
pub fn scene_bounds(scene: &Scene, eval: &mut Evaluator) -> Option<(Vec3, Vec3)> {
    eval.prepare(scene, &renderable(scene));
    let mut bounds: Option<(Vec3, Vec3)> = None;
    for id in renderable(scene) {
        let mesh = eval.evaluate(scene, id).mesh;
        if mesh.vertex_count() == 0 {
            continue;
        }
        let (lo, hi) = mesh.bounds();
        let w = scene.world_matrix(id);
        for k in 0..8 {
            let corner = Vec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z });
            let p = w.transform_point3(corner);
            if p.is_finite() {
                bounds = Some(bounds.map_or((p, p), |(a, b)| (a.min(p), b.max(p))));
            }
        }
    }
    for id in instanced(scene) {
        let Some(inst) = eval.evaluate(scene, id).instances else { continue };
        if inst.source.vertex_count() == 0 {
            continue;
        }
        let (lo, hi) = inst.source.bounds();
        let w = scene.world_matrix(id);
        for c in &inst.clones.instances {
            let m = w * c.matrix;
            for k in 0..8 {
                let corner = Vec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z });
                let p = m.transform_point3(corner);
                if p.is_finite() {
                    bounds = Some(bounds.map_or((p, p), |(a, b)| (a.min(p), b.max(p))));
                }
            }
        }
    }
    bounds
}

/// An object's material for the path tracer with its linked `.mcmat` maps and its material
/// graph applied; either one that cannot be read is reported and the plain parameters render.
pub(crate) fn full_material(object: &modelcraft_scene::Object, options: &ExportOptions, b: &mut SceneBuilder) -> TraceMaterial {
    full_slot_material(object, 0, options, b)
}

/// [`full_material`] of one surface-material slot of an object (0: its own material).
fn full_slot_material(object: &modelcraft_scene::Object, slot: u32, options: &ExportOptions, b: &mut SceneBuilder) -> TraceMaterial {
    let material = object.slot_material(slot);
    let mut converted = trace_material(material);
    if options.linked_materials
        && let Some(path) = &material.linked
        && let Err(e) = apply_linked(path, b, &mut converted)
    {
        log::warn!("linked material {path}: {e}; rendering its plain parameters");
    }
    if let Some(graph) = &material.graph
        && let Err(e) = apply_graph(graph, options.linked_materials, b, &mut converted)
    {
        log::warn!("material graph of {}: {e}; rendering its flat material", object.name);
    }
    converted
}

/// The triangles of [`trace_mesh`] split by the surface-material slot of the face each comes
/// from, in increasing slot order, each part with only the points it uses. A mesh without
/// painted materials is one part of slot 0.
pub fn slot_parts(m: &PolyMesh, data: MeshData) -> Vec<(u32, MeshData)> {
    let (_, owner) = m.triangulate();
    if !m.has_materials() || owner.len() != data.indices.len() {
        return vec![(0, data)];
    }
    let mut by_slot: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for (t, f) in owner.iter().enumerate() {
        by_slot.entry(m.material(*f)).or_default().push(t);
    }
    by_slot
        .into_iter()
        .map(|(slot, tris)| {
            let mut remap: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
            let mut part = MeshData {
                positions: Vec::new(),
                indices: Vec::with_capacity(tris.len()),
                normals: data.normals.as_ref().map(|_| Vec::with_capacity(tris.len())),
                uvs: data.uvs.as_ref().map(|_| Vec::with_capacity(tris.len())),
            };
            for t in tris {
                let Some(tri) = data.indices.get(t) else { continue };
                let local = tri.map(|i| {
                    *remap.entry(i).or_insert_with(|| {
                        part.positions.push(data.positions.get(i as usize).copied().unwrap_or(Vec3::ZERO));
                        (part.positions.len() - 1) as u32
                    })
                });
                part.indices.push(local);
                if let (Some(out), Some(src)) = (&mut part.normals, &data.normals) {
                    out.push(src.get(t).copied().unwrap_or([Vec3::ZERO; 3]));
                }
                if let (Some(out), Some(src)) = (&mut part.uvs, &data.uvs) {
                    out.push(src.get(t).copied().unwrap_or([Vec2::ZERO; 3]));
                }
            }
            (slot, part)
        })
        .collect()
}

/// Give a render object what the scene object's Render tag says: which rays see it, whether it is
/// a matte, and its object ID (the tag's, else `fallback_id`, so all clones of one generator
/// share one ID).
fn apply_render_tag(b: &mut SceneBuilder, scene: &Scene, id: ObjectId, object: u32, fallback_id: u32) {
    let (camera, reflections, shadows, matte, tag_id) = scene.render_visibility(id);
    b.set_object_visibility(object, craft_render_core::ObjectVisibility { camera, secondary: reflections, shadows, matte });
    b.set_object_id(object, if tag_id != 0 { tag_id } else { fallback_id });
}

/// Build the scene the path tracer renders. Call `Document::sync_sculpt` first so an open sculpt
/// session is included.
pub fn export_scene(scene: &Scene, eval: &mut Evaluator, camera: &Camera, options: &ExportOptions) -> Result<TraceScene, SceneError> {
    Ok(export_builder(scene, eval, camera, options)?.build())
}

/// [`export_scene`] without the last step: the returned builder still has to build its
/// acceleration structure, which a caller can do on another thread.
pub fn export_builder(scene: &Scene, eval: &mut Evaluator, camera: &Camera, options: &ExportOptions) -> Result<SceneBuilder, SceneError> {
    let (b, report) = export_builder_report(scene, eval, camera, options)?;
    if report.cap_hit() {
        log::warn!("render-time displacement reduced to stay under the triangle cap: {}", report.capped.join(", "));
    }
    Ok(b)
}

/// The height map a displaced material reads: the painted height when the object has one, else
/// the material's own height map (a linked `.mcmat`'s, set as its bump). The flag says the map
/// is the bump, which a displaced surface must then drop so its relief is not counted twice.
fn displacement_height(b: &SceneBuilder, painted: Option<Image>, converted: &TraceMaterial) -> Option<(Image, bool)> {
    if let Some(image) = painted {
        return Some((image, false));
    }
    converted.bump_texture.and_then(|t| b.texture(t)).cloned().map(|image| (image, true))
}

/// The triangles of `mesh` for the path tracer, displaced when `material` asks for it and has a
/// height map. `world` is the placement the detail is measured at, `copies` how many times the
/// result is placed (instances), both counted against the render's displacement budget.
/// Returns whether the surface was displaced.
fn displaced_surface(
    data: MeshData,
    name: &str,
    material: &modelcraft_scene::Material,
    height: Option<&Image>,
    view: &crate::displace::View,
    world: Mat4,
    copies: usize,
    options: &ExportOptions,
    report: &mut crate::displace::DisplacementReport,
) -> (MeshData, bool) {
    let settings = material.displacement.sanitized();
    if !settings.on {
        return (data, false);
    }
    let Some(height) = height else {
        report.skipped.push(name.to_string());
        return (data, false);
    };
    let copies = copies.max(1);
    let remaining = options.max_displaced_triangles.saturating_sub(report.triangles);
    let budget = (remaining / copies).min(crate::displace::MAX_OBJECT_TRIANGLES);
    match crate::displace::displace(&data, height, &settings, view, world, budget) {
        Some(d) => {
            report.objects += 1;
            report.triangles = report.triangles.saturating_add(d.mesh.indices.len().saturating_mul(copies));
            if d.capped {
                report.capped.push(name.to_string());
            }
            (d.mesh, true)
        }
        None => {
            report.skipped.push(name.to_string());
            (data, false)
        }
    }
}

/// [`export_builder`], also saying what render-time displacement did (objects displaced,
/// triangles made, objects whose detail the triangle caps reduced).
pub fn export_builder_report(
    scene: &Scene,
    eval: &mut Evaluator,
    camera: &Camera,
    options: &ExportOptions,
) -> Result<(SceneBuilder, crate::displace::DisplacementReport), SceneError> {
    // Smooth cages with their own render levels evaluate apart from the viewport's cache.
    if scene.has_render_levels() && !eval.is_render() {
        return export_builder_report(scene, &mut Evaluator::for_render(), camera, options);
    }
    eval.prepare(scene, &renderable(scene));
    let mut b = SceneBuilder::new();
    let meshes: Vec<(ObjectId, Arc<PolyMesh>)> = renderable(scene).into_iter().map(|id| (id, eval.evaluate(scene, id).mesh)).collect();
    // A mesh several objects show (an object and its instance objects) is stored once and placed
    // by render-time instances; a mesh only one object shows is copied into the world as before.
    // An object that moves while the shutter is open is always a copy with its keys (instances
    // carry no motion keys).
    let mut users: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (_, mesh) in &meshes {
        *users.entry(Arc::as_ptr(mesh) as usize).or_default() += 1;
    }
    let mut shared: std::collections::HashMap<usize, (craft_render_core::MeshHandle, u32)> = std::collections::HashMap::new();
    let mut report = crate::displace::DisplacementReport::default();
    let view = crate::displace::View::new(&export_camera(scene, camera, options), options.picture_height);
    let mut shutter = options.shutter.and_then(|(open, close)| ShutterKeys::new(scene, eval.is_render(), open, close));
    // The render objects each scene object became, for light linking.
    let mut objects: std::collections::HashMap<ObjectId, Vec<u32>> = std::collections::HashMap::new();
    for (id, mesh) in meshes {
        let Some(object) = scene.get(id) else { continue };
        if mesh.face_count() == 0 {
            continue;
        }
        let world = scene.world_matrix(id);
        // One mesh per surface-material slot painted on it, each with its slot's material. All of
        // an object's parts take one object ID, the first part's, so the ID pass shows one object.
        // Motion blur keys each part; a deformation is blurred only on an object of one part (a
        // part's triangles cannot be matched against the whole shape at the shutter's ends), and
        // not on a displaced part (its triangles are not the shape's either).
        // Each part is displaced by its own slot's settings and height map.
        // A mesh of one part that several objects show is stored once and placed by instances
        // unless it moves (instances carry no motion keys) or is displaced (displacement is made
        // for each object's own placement); anything else is copied.
        let key = Arc::as_ptr(&mesh) as usize;
        let users_of = users.get(&key).copied().unwrap_or(0);
        // Without a shutter nothing moves: a mesh already stored is placed without converting it
        // again, with the material of the slot it was stored for, when this object displaces
        // nothing.
        let undisplaced = !mesh.has_materials() && !object.material.displacement.on;
        let stored = if shutter.is_none() && users_of > 1 && undisplaced { shared.get(&key).copied() } else { None };
        let parts = match stored {
            Some((_, slot)) => vec![(slot, None)],
            None => slot_parts(&mesh, trace_mesh(&mesh)).into_iter().map(|(slot, part)| (slot, Some(part))).collect(),
        };
        let whole = parts.len() == 1;
        let is_shared = whole && users_of > 1;
        let mut first: Option<u32> = None;
        for (slot, part) in parts {
            let slot_material = object.slot_material(slot);
            let mut converted = full_slot_material(object, slot, options, &mut b);
            let displaces = slot_material.displacement.on;
            let mut painted = None;
            // Texture paint layers lie over every region's material.
            if let Some(paint) = scene.paint(id) {
                crate::paint_maps::apply(paint, slot_material, &mut b, &mut converted);
                if displaces {
                    painted = crate::paint_maps::height(paint, slot_material);
                }
            }
            let height = if displaces { displacement_height(&b, painted, &converted) } else { None };
            let (data, displaced) = match part {
                Some(part) => {
                    let (d, displaced) =
                        displaced_surface(part, &object.name, slot_material, height.as_ref().map(|h| &h.0), &view, world, 1, options, &mut report);
                    (Some(d), displaced)
                }
                None => (None, false),
            };
            if displaced && height.as_ref().is_some_and(|h| h.1) {
                converted.bump_texture = None;
            }
            let material = b.add_material(converted)?;
            let added = match (stored, data) {
                (Some((handle, _)), _) => b.add_instance(handle, world, material)?,
                (None, Some(data)) => {
                    let keys = shutter.as_mut().and_then(|k| k.keys(id, &data, Mat4::IDENTITY, mesh.bounds(), whole && !displaced));
                    if keys.is_some() || !is_shared || displaced {
                        add_keyed(&mut b, &data, world, keys.as_deref(), material)?
                    } else {
                        let handle = match shared.get(&key) {
                            Some((h, _)) => *h,
                            None => {
                                let h = b.add_shared_mesh(&data)?;
                                shared.insert(key, (h, slot));
                                h
                            }
                        };
                        b.add_instance(handle, world, material)?
                    }
                }
                (None, None) => continue,
            };
            objects.entry(id).or_default().push(added);
            let id_of_first = *first.get_or_insert(added);
            apply_render_tag(&mut b, scene, id, added, id_of_first.saturating_add(1));
            if let Some(m) = to_previous(options, id, world) {
                b.set_object_motion(added, m);
            }
        }
    }
    // Smoke and fire: participating media at the scene's frame, in place of the cells the viewport
    // draws as small cubes.
    let mut as_media = std::collections::HashSet::new();
    for crate::smoke_media::Gas { id, medium, lights } in crate::smoke_media::smoke_media(scene, options.shutter) {
        match b.add_medium_object(&medium) {
            Ok(object) => {
                if !lights.is_empty() {
                    // Under a wide sky the flame would get next to no samples by power alone.
                    b.set_near_share(0.5);
                }
                for light in lights {
                    b.add_light(light)?;
                }
                objects.entry(id).or_default().push(object);
                as_media.insert(id);
            }
            Err(e) => log::warn!("{}: its smoke cannot be rendered as a volume: {e}", scene.get(id).map_or("?", |o| o.name.as_str())),
        }
    }
    // Fog volume objects: their voxels as media, the same sparse blocks the smoke uses.
    for (id, medium) in crate::volume_media::volume_media(scene) {
        match b.add_medium_object(&medium) {
            Ok(object) => objects.entry(id).or_default().push(object),
            Err(e) => log::warn!("{}: its fog cannot be rendered as a volume: {e}", scene.get(id).map_or("?", |o| o.name.as_str())),
        }
    }
    // The scene's air: one medium over everything the picture can see (the scene's objects and
    // the cameras, with a margin), thinning with height as the atmosphere says.
    if scene.render.atmosphere.is_on() {
        let mut points: Vec<Vec3> = vec![camera.eye()];
        if let Some((lo, hi)) = scene_bounds(scene, eval) {
            points.extend([lo, hi]);
        }
        if let Some(cam) = scene.render_camera() {
            points.push(scene.world_matrix(cam).transform_point3(Vec3::ZERO));
        }
        let (lo, hi) = points.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let medium = crate::atmosphere_media::air_box(lo, hi).and_then(|(lo, hi)| crate::atmosphere_media::atmosphere_medium(&scene.render.atmosphere, lo, hi));
        if let Some(m) = medium
            && let Err(e) = b.add_medium(&m)
        {
            log::warn!("the scene's air cannot be rendered: {e}");
        }
    }
    // Clones and particles: the one source mesh stored once and placed by a render-time instance
    // per clone (each its own object, for motion and the like).
    for id in instanced(scene) {
        if as_media.contains(&id) {
            continue;
        }
        let Some(object) = scene.get(id) else { continue };
        let Some(inst) = eval.evaluate(scene, id).instances else { continue };
        if inst.source.face_count() == 0 || inst.clones.instances.is_empty() {
            continue;
        }
        // The source object's own material, else the generator's.
        let owner = inst.source_object.and_then(|s| scene.get(s)).unwrap_or(object);
        // Linked maps and graphs too, as for any object; a tint scales the colour (or the
        // colour map) the way the viewport does.
        let mut converted = full_material(owner, options, &mut b);
        let clones = inst.clones.instances.len();
        if b.instance_count().saturating_add(clones) > MAX_INSTANCES {
            log::warn!("{}: its {clones} clones would take the render past {MAX_INSTANCES} instances; the render stops here", object.name);
            return Err(SceneError::TooManyInstances);
        }
        // The source mesh (displaced once, as detailed as the nearest copy needs) is stored once,
        // when the first clone that stays still needs it; clones that move while the shutter is
        // open are copies with their keys (instances carry none).
        let mut source: Option<craft_render_core::MeshHandle> = None;
        // Every clone takes the ID of the first, so the ID pass shows the generator as one object.
        let mut first_clone: Option<u32> = None;
        let world = scene.world_matrix(id);
        // Displacement is made once for the source, as detailed as the nearest copy needs.
        let height = if owner.material.displacement.on { displacement_height(&b, None, &converted) } else { None };
        let nearest = if height.is_some() { nearest_placement(&view, &inst.source, world, &inst.clones.instances) } else { world };
        let (data, displaced) = displaced_surface(
            trace_mesh(&inst.source),
            &owner.name,
            &owner.material,
            height.as_ref().map(|h| &h.0),
            &view,
            nearest,
            inst.clones.instances.len(),
            options,
            &mut report,
        );
        if displaced && height.as_ref().is_some_and(|h| h.1) {
            converted.bump_texture = None;
        }
        let material = b.add_material(converted.clone())?;
        let bounds = inst.source.bounds();
        // Particles drawn as cards turn to face the render camera.
        let turn = scene.draws_cards(id).then(|| modelcraft_scene::sim::camera_turn(camera.view()));
        // Tinted instances (particles coloured by age or speed): one material per tint, the tints
        // rounded to 1/16 so a cloud of particles makes at most a few dozen materials.
        let mut tints: std::collections::HashMap<[u8; 3], _> = std::collections::HashMap::new();
        for c in &inst.clones.instances {
            let m = if c.color == [1.0; 4] || tints.len() >= MAX_TINTS {
                material
            } else {
                let key = [0, 1, 2].map(|k| (c.color[k].clamp(0.0, 1.0) * 16.0).round() as u8);
                match tints.get(&key) {
                    Some(m) => *m,
                    None => {
                        let mut tinted = converted.clone();
                        tinted.base_color *= Vec3::from_array(key.map(|k| f32::from(k) / 16.0));
                        let m = b.add_material(tinted)?;
                        tints.insert(key, m);
                        m
                    }
                }
            };
            // Motion blur: clones move with their generator (their own placement as at the frame).
            // Cards face the camera at every key too.
            let keys = shutter.as_mut().and_then(|k| k.keys(id, &data, c.matrix, bounds, false)).map(|keys| match turn {
                Some(t) => keys.into_iter().map(|(m, d)| (modelcraft_scene::sim::facing(m, t), d)).collect(),
                None => keys,
            });
            let placed = world * c.matrix;
            let placed = turn.map_or(placed, |t| modelcraft_scene::sim::facing(placed, t));
            let object = if keys.is_some() {
                add_keyed(&mut b, &data, placed, keys.as_deref(), m).inspect_err(|e| log::warn!("{}: its clones cannot all be rendered: {e}", object.name))?
            } else {
                let handle = match source {
                    Some(h) => h,
                    None => {
                        let h = b.add_shared_mesh(&data).inspect_err(|e| log::warn!("{}: its source mesh cannot be added to the render: {e}", object.name))?;
                        source = Some(h);
                        h
                    }
                };
                // An emissive source is copied per clone (lights are sampled per world triangle).
                b.add_instance(handle, placed, m).inspect_err(|e| log::warn!("{}: its clones cannot all be rendered: {e}", object.name))?
            };
            objects.entry(id).or_default().push(object);
            let shared = *first_clone.get_or_insert(object.saturating_add(1));
            apply_render_tag(&mut b, scene, id, object, shared);
            // Clones move with their generator (their own placement is taken as unchanged).
            if let Some(motion) = to_previous(options, id, world) {
                b.set_object_motion(object, motion);
            }
        }
    }
    crate::hair_trace::add_hair(&mut b, scene, eval)?;
    let (lo, hi) = scene_bounds(scene, eval).unwrap_or((Vec3::splat(-1.0), Vec3::splat(1.0)));
    let centre = (lo + hi) * 0.5;
    let radius = ((hi - lo).length() * 0.5).max(1e-3);
    if options.ground && b.triangle_count() > 0 {
        let ground = b.add_material(TraceMaterial { base_color: Vec3::splat(0.45), specular_roughness: 0.7, ..TraceMaterial::default() })?;
        let s = radius * 40.0;
        // A hair below the lowest point so resting faces do not coincide with it.
        let y = lo.y - radius * 1e-4;
        b.add_mesh(&quad(Vec3::new(centre.x - s, y, centre.z - s), Vec3::Z * (2.0 * s), Vec3::X * (2.0 * s)), Mat4::IDENTITY, ground)?;
    }
    let scene_lights = scene.lights();
    match &options.lighting {
        Lighting::Sky(radiance) => b.set_environment(*radiance),
        Lighting::Daylight { elevation, azimuth } => {
            let sky = Sky::from_angles(*elevation, *azimuth);
            b.set_environment_map(sky.bake(256), 0.0);
            if let Some(sun) = sky.sun_light() {
                b.add_light(sun)?;
            }
        }
        Lighting::Image { image, rotation } => b.set_environment_map(image.clone(), *rotation),
        // The scene has lights of its own: they are all the light there is.
        Lighting::Studio if !scene_lights.is_empty() => b.set_environment(Vec3::ZERO),
        Lighting::Studio => {
            b.set_environment(Vec3::new(0.32, 0.36, 0.42));
            // The key: a square of side 1.5 radii, 3 radii away, up and to the camera's left,
            // facing the scene. Its radiance gives a matte surface facing it about 2.5 units of
            // irradiance whatever the scene's size.
            let back = camera.back();
            let side = back.cross(Vec3::Y).normalize_or(Vec3::X);
            let dir = (back * 0.5 - side * 0.7 + Vec3::Y * 0.9).normalize_or(Vec3::Y);
            let pos = centre + dir * radius * 3.0;
            let u = dir.cross(Vec3::Y).normalize_or(Vec3::X);
            let v = dir.cross(u);
            let half = radius * 0.75;
            let solid_angle = (2.0 * half) * (2.0 * half) / (radius * 3.0).powi(2);
            let key = b.add_material(TraceMaterial::emitter(Vec3::new(1.0, 0.96, 0.9) * (2.5 / solid_angle)))?;
            // `u × v` is `dir`, so the front face would look away from the scene; swap the edges.
            b.add_mesh(&quad(pos - u * half - v * half, v * (2.0 * half), u * (2.0 * half)), Mat4::IDENTITY, key)?;
        }
    }
    add_scene_lights(&mut b, scene, &scene_lights, options, &objects)?;
    b.set_camera(export_camera(scene, camera, options));
    if let Some(k) = &shutter {
        b.set_shutter_cameras(export_camera(&k.open, camera, options), export_camera(&k.close, camera, options));
    }
    Ok((b, report))
}

/// The placement of the instance of `source` nearest the camera (its bounds' centre), which
/// sets the detail every copy of a displaced source gets.
fn nearest_placement(view: &crate::displace::View, source: &PolyMesh, world: Mat4, instances: &[modelcraft_scene::CloneInstance]) -> Mat4 {
    let (lo, hi) = source.bounds();
    let centre = (lo + hi) * 0.5;
    let mut best = (f32::INFINITY, world);
    for c in instances {
        let m = world * c.matrix;
        let d = view.distance(m.transform_point3(centre));
        if d < best.0 {
            best = (d, m);
        }
    }
    best.1
}

/// The camera an export with `options` looks through: the scene's render camera when the options
/// allow it and it has one, otherwise `camera`. Cheap: nothing is evaluated.
pub fn export_camera(scene: &Scene, camera: &Camera, options: &ExportOptions) -> TraceCamera {
    let from_object = options.scene_camera.then(|| scene.render_camera()).flatten().and_then(|id| trace_camera_object(scene, id, options.aspect));
    from_object.unwrap_or_else(|| trace_camera(camera))
}

/// Scale an environment picture by `power`.
fn scaled(image: &Image, power: Vec3) -> Image {
    if power == Vec3::ONE {
        return image.clone();
    }
    image.try_map(Kind::Color, &Limits::default(), |p| [p[0] * power.x, p[1] * power.y, p[2] * power.z, p[3]]).unwrap_or_else(|_| image.clone())
}

/// Segments around a disk or sphere area light: round enough that its light differs from a true
/// circle by under a percent (the inscribed polygon's area is 0.25 % short at 64).
const AREA_SEGMENTS: u32 = 64;

/// A light object's link and group for the renderer: its listed scene objects become the render
/// objects they were exported as (objects that render nothing drop out); a listed group stands
/// for everything inside it, however deep. Over the engine's caps the link or group is dropped
/// with a warning.
fn light_tag(
    b: &mut SceneBuilder,
    scene: &Scene,
    name: &str,
    light: &LightData,
    objects: &std::collections::HashMap<ObjectId, Vec<u32>>,
) -> craft_render_core::LightTag {
    let listed = || {
        let wanted: std::collections::HashSet<ObjectId> = light.link_objects.iter().copied().collect();
        // An object is listed when it or one of its parents is (the walk up stops at a cycle's
        // length, which a scene never has, so a broken parent chain cannot hang the export).
        let in_list = |id: ObjectId| {
            let mut at = Some(id);
            for _ in 0..=objects.len().max(64) {
                let Some(here) = at else { return false };
                if wanted.contains(&here) {
                    return true;
                }
                at = scene.get(here).and_then(|o| o.parent);
            }
            false
        };
        let mut out: Vec<u32> = objects.iter().filter(|(id, _)| in_list(**id)).flat_map(|(_, r)| r.iter().copied()).collect();
        out.sort_unstable();
        out
    };
    let link = match light.link {
        LinkMode::All => LightLink::All,
        LinkMode::Include => LightLink::Include(listed()),
        LinkMode::Exclude => LightLink::Exclude(listed()),
    };
    let (tag, capped) = b.light_tag(&light.group, &link);
    for cap in capped {
        match cap {
            LinkCap::TooManyGroups => {
                log::warn!("{name}: more than {} light groups; its light is in none", craft_render_core::MAX_LIGHT_GROUPS)
            }
            LinkCap::TooManyLinkedLights => {
                log::warn!("{name}: more than {} linked lights; it lights every object", craft_render_core::MAX_LINKED_LIGHTS)
            }
        }
    }
    tag
}

/// The scene's light objects as engine lights: points, spots and suns as analytic lights, an area
/// light as a glowing rectangle, disk or sphere, a dome as the environment. Each carries its light
/// link and group (`objects`: the render objects each scene object became).
fn add_scene_lights(
    b: &mut SceneBuilder,
    scene: &Scene,
    lights: &[ObjectId],
    options: &ExportOptions,
    objects: &std::collections::HashMap<ObjectId, Vec<u32>>,
) -> Result<(), SceneError> {
    for id in lights {
        let Some(object) = scene.get(*id) else { continue };
        let ObjectKind::Light { light } = &object.kind else { continue };
        let light = light.sanitized();
        let tag = light_tag(b, scene, &object.name, &light, objects);
        let power = light.power();
        let world = scene.world_matrix(*id);
        let place = Placement::of(world);
        match light.kind {
            LightKind::Point => b.add_tagged_light(TraceLight::Point { position: place.eye, intensity: power }, tag)?,
            LightKind::Spot => b.add_tagged_light(
                TraceLight::Spot {
                    position: place.eye,
                    direction: place.forward,
                    intensity: power,
                    cone_angle: (light.spread * 0.5).to_radians(),
                    blend: light.softness,
                },
                tag,
            )?,
            LightKind::Sun => {
                b.add_tagged_light(TraceLight::Sun { direction: -place.forward, irradiance: power, angular_radius: (light.size * 0.5).to_radians() }, tag)?
            }
            LightKind::Area => {
                let flat = light.shape == AreaShape::Rectangle;
                if power.max_element() <= 0.0 || light.size <= 0.0 || (flat && light.height <= 0.0) {
                    continue;
                }
                let material = b.add_material(TraceMaterial::emitter(power))?;
                let mesh = match light.shape {
                    // The rectangle faces -Z: `e1 × e2` is its front.
                    AreaShape::Rectangle => {
                        let (hw, hh) = (light.size * 0.5, light.height * 0.5);
                        quad(Vec3::new(-hw, -hh, 0.0), Vec3::Y * (2.0 * hh), Vec3::X * (2.0 * hw))
                    }
                    AreaShape::Disk => disk(Vec3::ZERO, Vec3::NEG_Z, light.size * 0.5, AREA_SEGMENTS),
                    AreaShape::Sphere => uv_sphere(Vec3::ZERO, light.size * 0.5, AREA_SEGMENTS, AREA_SEGMENTS / 2),
                };
                let panel = b.add_mesh(&mesh, world, material)?;
                b.set_object_light(panel, tag);
            }
            LightKind::Sky => {
                // The sun comes from where the object's arrow points away from.
                let sky = Sky { sun_direction: -place.forward, haze: light.haze, intensity: light.intensity };
                let tint = Vec3::from_array(light.color);
                b.set_environment_map(scaled(&sky.bake(SKY_LIGHT_WIDTH), tint), 0.0);
                // Linked for its sun only: the glow reaches everything (same group).
                let glow =
                    if light.link_sun_only { light_tag(b, scene, &object.name, &LightData { link: LinkMode::All, ..light.clone() }, objects) } else { tag };
                b.set_environment_tag(glow);
                if let Some(craft_render_core::Light::Sun { direction, irradiance, angular_radius }) = sky.sun_light() {
                    b.add_tagged_light(TraceLight::Sun { direction, irradiance: irradiance * tint, angular_radius }, tag)?;
                }
            }
            LightKind::Dome => {
                b.set_environment_tag(tag);
                let picture = light.image.as_deref().filter(|_| options.linked_materials).and_then(|path| match load_panorama(path) {
                    Ok(image) => Some(image),
                    Err(e) => {
                        log::warn!("dome light {path}: {e}; using its colour");
                        None
                    }
                });
                match picture {
                    Some(image) => {
                        // The picture turns with the object about the vertical axis.
                        let x = world.transform_vector3(Vec3::X);
                        b.set_environment_map(scaled(&image, Vec3::from_array(light.color) * light.intensity), x.z.atan2(x.x));
                    }
                    None => b.set_environment(power),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "sample_mcmat_tests.rs"]
mod sample_mcmat_tests;

#[cfg(test)]
mod tests {

    #[test]
    fn a_render_tag_reaches_the_path_tracer_as_visibility_and_an_object_id() {
        use modelcraft_scene::{ObjectKind, Primitive, Source, Tag};
        let mut scene = Scene::default();
        let add = |scene: &mut Scene, name: &str| {
            let primitive = Primitive::default_of("cube").unwrap();
            scene.add(name, ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: Vec::new() }, None).unwrap()
        };
        let plain = add(&mut scene, "Plain");
        let tagged = add(&mut scene, "Tagged");
        scene.edit(tagged).unwrap().tags.push(Tag::Render { visible: true, camera: false, reflections: true, shadows: false, matte: true, object_id: 7 });
        let options = ExportOptions { ground: false, ..ExportOptions::default() };
        let t = export_scene(&scene, &mut Evaluator::new(), &Camera::default(), &options).unwrap();
        let order = renderable(&scene);
        let (p, q) = (order.iter().position(|i| *i == plain).unwrap() as u32, order.iter().position(|i| *i == tagged).unwrap() as u32);
        let v = t.visibility_of(q);
        assert!(!v.camera && v.secondary && !v.shadows && v.matte, "{v:?}");
        assert_eq!(t.id_of(q), 7);
        let v = t.visibility_of(p);
        assert!(v.camera && v.secondary && v.shadows && !v.matte, "an untagged object is seen everywhere");
        assert_eq!(t.id_of(p), p + 1, "an untagged object is numbered by its order");
    }

    /// An OpenEXR panorama is read as linear colour; a damaged or oversized one is an error.
    #[test]
    fn exr_panorama_is_read_and_hostile_ones_are_refused() {
        use craft_exr::decode::{Channel, Compression, Samples, write};
        let dir = std::env::temp_dir().join(format!("modelcraft-exr-pano-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plane = |name: &str, v: f32| Channel { name: name.into(), samples: Samples::F32(vec![v; 8]) };
        let bytes = write(4, 2, &[plane("R", 4.0), plane("G", 0.5), plane("B", f32::NAN), plane("Z", 9.0)], Compression::Zip16).unwrap();
        // A NaN alpha plane reads as opaque, never as NaN.
        let nan_alpha = write(4, 2, &[plane("R", 1.0), plane("G", 1.0), plane("B", 1.0), plane("A", f32::NAN)], Compression::Zip16).unwrap();
        let nan_path = dir.join("nan-alpha.exr");
        std::fs::write(&nan_path, &nan_alpha).unwrap();
        assert_eq!(load_panorama(nan_path.to_str().unwrap()).unwrap().get(0, 0, false)[3], 1.0);
        let path = dir.join("sky.exr");
        std::fs::write(&path, &bytes).unwrap();
        let image = load_panorama(path.to_str().unwrap()).unwrap();
        assert_eq!((image.width(), image.height()), (4, 2));
        // Radiance above 1 is kept, a NaN becomes black, and no alpha plane means opaque.
        assert_eq!(image.get(1, 1, false), [4.0, 0.5, 0.0, 1.0]);
        // Every truncation of the file is an error, never a panic.
        for cut in (0..bytes.len()).step_by(7) {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            assert!(load_panorama(path.to_str().unwrap()).is_err(), "cut at {cut}");
        }
        // No colour channels.
        std::fs::write(&path, write(4, 2, &[plane("Z", 1.0)], Compression::None).unwrap()).unwrap();
        assert!(load_panorama(path.to_str().unwrap()).unwrap_err().contains("R, G and B"));
        // A picture over the pixel cap is refused before its planes are allocated.
        assert!(exr_panorama_with_size(&dir, 1 << 15, 1 << 13).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A material graph's image node reads EXR and HDR textures as linear colour, unchanged.
    #[test]
    fn float_textures_are_read_linear() {
        use craft_exr::decode::{Channel, Compression, Samples, write};
        use modelcraft_matgraph::Resolver as _;
        let dir = std::env::temp_dir().join(format!("modelcraft-exr-tex-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plane = |name: &str, v: f32| Channel { name: name.into(), samples: Samples::F32(vec![v; 4]) };
        let exr = dir.join("t.exr");
        std::fs::write(&exr, write(2, 2, &[plane("R", 2.5), plane("G", 0.25), plane("B", 0.0)], Compression::Zip16).unwrap()).unwrap();
        let picture = FileImages::default().picture(exr.to_str().unwrap()).unwrap();
        assert_eq!((picture.width, picture.height), (2, 2));
        assert_eq!(picture.rgb[3], [2.5, 0.25, 0.0]);
        // Radiance HDR: RGBE of mantissas 128,64,0 and exponent 129 is (1, 0.5, 0).
        let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n".to_vec();
        hdr.extend_from_slice(&[128, 64, 0, 129, 128, 64, 0, 129]);
        let path = dir.join("t.hdr");
        std::fs::write(&path, &hdr).unwrap();
        let picture = FileImages::default().picture(path.to_str().unwrap()).unwrap();
        let p = picture.rgb[1];
        assert!((p[0] - 1.0).abs() < 0.01 && (p[1] - 0.5).abs() < 0.01 && p[2] == 0.0, "{p:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A tiny EXR whose header claims `w × h` pixels: the data window is patched after writing.
    fn exr_panorama_with_size(dir: &std::path::Path, w: i32, h: i32) -> Result<Image, String> {
        use craft_exr::decode::{Channel, Compression, Samples, write};
        let c = |n: &str| Channel { name: n.into(), samples: Samples::F32(vec![1.0]) };
        let mut bytes = write(1, 1, &[c("R"), c("G"), c("B")], Compression::None).unwrap();
        for attr in [&b"dataWindow\0box2i\0"[..], &b"displayWindow\0box2i\0"[..]] {
            let at = bytes.windows(attr.len()).position(|x| x == attr).unwrap() + attr.len() + 4;
            bytes[at + 8..at + 12].copy_from_slice(&(w - 1).to_le_bytes());
            bytes[at + 12..at + 16].copy_from_slice(&(h - 1).to_le_bytes());
        }
        let path = dir.join("huge.exr");
        std::fs::write(&path, &bytes).unwrap();
        load_panorama(path.to_str().unwrap())
    }
    use super::*;
    use craft_render_core::{RenderSettings, mean_rgb, render_image};
    use modelcraft_scene::{Material, Primitive, Source};
    use std::sync::Arc;

    fn cube_scene() -> Scene {
        let mut s = Scene::new();
        let cube = s
            .add(
                "Cube",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(2.0), segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        s.edit(cube).unwrap().material = Material { base_color: [0.9, 0.1, 0.1, 1.0], metallic: 0.0, roughness: 0.5, ..Material::default() };
        let hidden = s
            .add(
                "Hidden",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(50.0), segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        s.edit(hidden).unwrap().visible = false;
        s.add("Group", ObjectKind::Group, None).unwrap();
        s
    }

    #[test]
    fn motion_blur_exports_moving_objects_at_the_shutters_ends_and_leaves_still_ones() {
        let opts = |shutter| ExportOptions { ground: false, lighting: Lighting::Sky(Vec3::ONE), shutter, ..ExportOptions::default() };
        let export = |s: &Scene, shutter| export_scene(s, &mut Evaluator::new(), &Camera::default(), &opts(shutter)).unwrap();
        // Nothing animated: a shutter changes nothing.
        let still = cube_scene();
        assert!(export(&still, Some((4.5, 5.5))).motion.is_none());
        // The cube slides along x from frame 0 to 10; at frame 5 the shutter is open a frame.
        let mut s = cube_scene();
        let cube = renderable(&s)[0];
        s.set_key(cube, "translate.x", 0.0, Some(0.0)).unwrap();
        s.set_key(cube, "translate.x", 10.0, Some(10.0)).unwrap();
        s.set_frame(5.0);
        assert!(export(&s, None).motion.is_none(), "no shutter, no motion blur");
        let blurred = export(&s, Some((4.5, 5.5)));
        let m = blurred.motion.as_ref().expect("the cube moves");
        assert_eq!(m.tris.len(), 12);
        assert!((2..=5).contains(&m.bvh.keys));
        let x = |s: &Scene, f: f64| {
            let mut s = s.clone();
            s.set_frame(f);
            s.world_matrix(cube).w_axis.x
        };
        let travel = x(&s, 5.5) - x(&s, 4.5);
        assert!(travel > 0.1, "{travel}");
        for slot in 0..m.bvh.triangle_count() {
            let (a, b) = (m.bvh.corners_at(slot, 0.0).unwrap(), m.bvh.corners_at(slot, 1.0).unwrap());
            for c in 0..3 {
                let d = b[c] - a[c];
                assert!((d.x - travel).abs() < 1e-3 && d.y.abs() < 1e-4 && d.z.abs() < 1e-4, "{d:?} against {travel}");
            }
        }
        // The middle of the shutter is the frame itself.
        assert!((blurred.bounds.max.x - still_bounds_max(&s) - travel * 0.5).abs() < 1e-3);
        // Hostile intervals are no blur.
        for bad in [(5.5, 4.5), (f64::NAN, 5.0), (5.0, f64::INFINITY), (5.0, 5.0)] {
            assert!(export(&s, Some(bad)).motion.is_none(), "{bad:?}");
        }
    }

    fn still_bounds_max(s: &Scene) -> f32 {
        export_scene(
            s,
            &mut Evaluator::new(),
            &Camera::default(),
            &ExportOptions { ground: false, lighting: Lighting::Sky(Vec3::ONE), ..ExportOptions::default() },
        )
        .unwrap()
        .bounds
        .max
        .x
    }

    #[test]
    fn exports_visible_surfaces_with_materials_ground_and_light() {
        let scene = cube_scene();
        let mut eval = Evaluator::new();
        let mut cam = Camera::default();
        let (lo, hi) = scene_bounds(&scene, &mut eval).unwrap();
        assert!((lo - Vec3::splat(-1.0)).length() < 1e-5 && (hi - Vec3::splat(1.0)).length() < 1e-5);
        cam.frame(lo, hi);
        let t = export_scene(&scene, &mut eval, &cam, &ExportOptions::default()).unwrap();
        // 12 cube triangles, 2 ground, 2 key light; the hidden cube and the group add nothing.
        assert_eq!(t.triangle_count(), 16);
        assert_eq!(t.lights.emissive.len(), 2);
        assert_eq!(t.materials.len(), 3);
        // The key light faces the scene: its front side sees the cube's centre.
        let e = t.lights.emissive[0];
        let p = t.positions[e.tri as usize];
        assert!((p[1] - p[0]).cross(p[2] - p[0]).dot(Vec3::ZERO - p[0]) > 0.0);

        let film = render_image(Arc::new(t), RenderSettings { width: 48, height: 48, ..RenderSettings::default() }, 32).unwrap();
        let img = film.mean();
        // The cube is red and lit; the image is not black and not blown out.
        let c = img[24 * 48 + 24];
        assert!(c[0] > 2.0 * c[1] && c[0] > 0.05, "{c:?}");
        let mean = mean_rgb(&img);
        assert!(mean[1] > 0.05 && mean[1] < 2.0, "{mean:?}");
    }

    #[test]
    fn painted_surface_materials_render_on_their_own_triangles() {
        use modelcraft_scene::{Step, StepOp, SurfaceMaterial};
        let mut scene = cube_scene();
        let cube = scene.objects()[0].id;
        let gold = Material { base_color: [1.0, 0.8, 0.1, 1.0], metallic: 1.0, roughness: 0.2, ..Material::default() };
        let glow = Material { base_color: [0.1, 0.2, 1.0, 1.0], emission: [0.1, 0.2, 1.0], emission_strength: 2.0, ..Material::default() };
        let o = scene.edit(cube).unwrap();
        o.surface_materials = vec![SurfaceMaterial { name: "Gold".into(), material: gold }, SurfaceMaterial { name: "Glow".into(), material: glow }];
        if let ObjectKind::Mesh { steps, .. } = &mut o.kind {
            steps.push(Step { id: 900, enabled: true, op: StepOp::FillMaterial { faces: vec![0, 1], slot: 1 } });
            steps.push(Step { id: 901, enabled: true, op: StepOp::FillMaterial { faces: vec![4], slot: 2 } });
        }
        let mut eval = Evaluator::new();
        let mesh = eval.evaluate(&scene, cube).mesh;
        let mut cam = Camera::default();
        cam.frame(Vec3::splat(-1.0), Vec3::splat(1.0));
        let t = export_scene(&scene, &mut eval, &cam, &ExportOptions::default()).unwrap();
        assert_eq!(t.triangle_count(), 16);
        // Three cube materials (own, gold, glow), the ground and the key light.
        assert_eq!(t.materials.len(), 5);
        let count = |pred: &dyn Fn(&TraceMaterial) -> bool| t.tri_material.iter().filter(|m| t.materials.get(**m as usize).is_some_and(pred)).count();
        assert_eq!(count(&|m| m.base_metalness == 1.0), 4, "faces 0 and 1 are gold");
        assert_eq!(count(&|m| m.emission_luminance == 2.0), 2, "face 4 glows");
        // The gold triangles are exactly the ones of faces 0 and 1.
        let gold_tris: Vec<[Vec3; 3]> =
            t.positions.iter().zip(&t.tri_material).filter(|(_, m)| t.materials[**m as usize].base_metalness == 1.0).map(|(p, _)| *p).collect();
        for tri in gold_tris {
            let c = (tri[0] + tri[1] + tri[2]) / 3.0;
            let near = (0..6u32).min_by(|a, b| mesh.face_center(*a).distance(c).total_cmp(&mesh.face_center(*b).distance(c))).unwrap();
            assert!(near == 0 || near == 1, "a gold triangle on face {near}");
        }
    }

    #[test]
    fn particles_and_clones_render_as_instances_of_their_source() {
        use modelcraft_sim::{FrameCache, SimKind, SimObject, particles::ParticleSettings};
        let mut s = Scene::new();
        let emitter = s.add("Emitter", ObjectKind::Group, None).unwrap();
        let mut cache = FrameCache::new(24.0, 1.0, 1.0, 4);
        cache.push(&[Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), modelcraft_sim::DEAD, Vec3::new(0.0, 3.0, 0.0)], usize::MAX).unwrap();
        let mut sim = SimObject::new(SimKind::Particles(ParticleSettings { size: 0.2, size_variation: 0.0, ..Default::default() }));
        sim.cache = Some(Arc::new(cache));
        let id = s.add("Spray", ObjectKind::Sim { sim: Arc::new(sim) }, Some(emitter)).unwrap();
        s.edit(id).unwrap().material = Material { base_color: [0.1, 0.9, 0.1, 1.0], ..Material::default() };
        s.set_frame(1.0);
        let mut eval = Evaluator::new();
        let (lo, hi) = scene_bounds(&s, &mut eval).unwrap();
        assert!(hi.y > 3.1 && lo.y < -0.1 && hi.x > 2.1, "the bounds cover the particles: {lo:?} {hi:?}");
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        let per = trace_mesh(&modelcraft_scene::sim::particle_sphere()).indices.len();
        assert_eq!(t.triangle_count(), 3 * per, "three live particles, each a sphere");
        assert_eq!((t.instance_count(), t.stored_triangle_count()), (3, per), "the sphere is stored once and placed three times");
        assert_eq!(t.materials.len(), 1);
        // Hidden, they are gone.
        s.edit(id).unwrap().visible = false;
        assert_eq!(export_scene(&s, &mut eval, &Camera::default(), &options).unwrap().triangle_count(), 0);
    }

    /// With motion blur, the clones of a generator that moves while the shutter is open are keyed
    /// copies (instances carry no motion keys) and blur; a still generator's clones stay instances.
    #[test]
    fn moving_clones_are_keyed_copies_and_still_clones_stay_instances() {
        use modelcraft_scene::Cloner;
        let mut s = Scene::new();
        let generator = |s: &mut Scene, name: &str, z: f32| {
            let g = s.add(name, ObjectKind::Cloner { cloner: Cloner::default_of("linear").unwrap(), target: None }, None).unwrap();
            s.edit(g).unwrap().transform.translation = Vec3::new(0.0, 0.0, z);
            s.add(
                "Box",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(0.5), segments: 1 } }, steps: vec![] },
                Some(g),
            )
            .unwrap();
            g
        };
        let moving = generator(&mut s, "Moving", 0.0);
        generator(&mut s, "Still", 4.0);
        s.set_key(moving, "translate.x", 0.0, Some(0.0)).unwrap();
        s.set_key(moving, "translate.x", 10.0, Some(10.0)).unwrap();
        s.set_frame(5.0);
        let opts = |shutter| ExportOptions { ground: false, lighting: Lighting::Sky(Vec3::ONE), shutter, ..ExportOptions::default() };
        let export = |s: &Scene, shutter| export_scene(s, &mut Evaluator::new(), &Camera::default(), &opts(shutter)).unwrap();
        // Without a shutter every clone of both generators is an instance of its box.
        let plain = export(&s, None);
        assert!(plain.motion.is_none());
        let clones = plain.instance_count() / 2;
        assert!(clones > 0 && plain.instance_count() == 2 * clones, "{}", plain.instance_count());
        // With one, the moving generator's clones become keyed copies; the still ones stay instances.
        let blurred = export(&s, Some((4.5, 5.5)));
        assert_eq!(blurred.instance_count(), clones, "only the still generator's clones are instances");
        let m = blurred.motion.as_ref().expect("the moving clones are keyed");
        assert_eq!(m.tris.len(), 12 * clones, "every moving clone is a keyed copy of the box");
        assert_eq!(blurred.triangle_count(), plain.triangle_count(), "the same triangles either way");
        for slot in 0..m.bvh.triangle_count() {
            let (a, b) = (m.bvh.corners_at(slot, 0.0).unwrap(), m.bvh.corners_at(slot, 1.0).unwrap());
            assert!((b[0] - a[0]).x > 0.1, "the clone travels along x while the shutter is open");
        }
        // Both kinds render together.
        let film = render_image(Arc::new(blurred), RenderSettings { width: 24, height: 24, ..RenderSettings::default() }, 2).unwrap();
        assert!(mean_rgb(&film.mean()).iter().all(|c| c.is_finite()));
    }

    /// Instance objects share their master's mesh at render time; each keeps its own material
    /// and object, and the picture is the one copies would give.
    #[test]
    fn instance_objects_share_their_masters_mesh() {
        let mut s = cube_scene();
        let cube = s.tree_order().into_iter().map(|(id, _)| id).find(|id| s.get(*id).is_some_and(|o| o.name == "Cube")).unwrap();
        let copy = s.add("Copy", ObjectKind::Instance { of: cube }, None).unwrap();
        s.edit(copy).unwrap().transform.translation = Vec3::new(3.0, 0.0, 0.0);
        s.edit(copy).unwrap().material = Material { base_color: [0.1, 0.1, 0.9, 1.0], ..Material::default() };
        let mut eval = Evaluator::new();
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: true, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.instance_count(), 2, "the cube and its instance");
        assert_eq!(t.triangle_count(), 12 * 2 + 2, "two cubes and the ground");
        assert_eq!(t.stored_triangle_count(), 12 + 2, "the cube is stored once");
        assert_eq!(t.inst_material.iter().map(|m| t.materials[*m as usize].base_color.z > 0.5).collect::<Vec<_>>(), [false, true]);
        assert!(t.bounds.max.x > 3.9, "the bounds cover the instance: {:?}", t.bounds);
        let film = render_image(Arc::new(t), RenderSettings { width: 24, height: 24, ..RenderSettings::default() }, 2).unwrap();
        assert!(mean_rgb(&film.mean())[0] > 0.01);
    }

    #[test]
    fn baked_smoke_and_fire_render_as_media_in_their_grid() {
        use modelcraft_sim::smoke::{Grid, SmokeSettings};
        use modelcraft_sim::{FrameCache, SimKind, SimObject};
        let grid = Grid { origin: Vec3::new(-1.0, 0.0, -0.5), cell: 0.5, size: [4, 3, 2] };
        // Smoke everywhere, heat rising with height, a flame in one cell.
        let cells: Vec<Vec3> = (0..grid.cells()).map(|n| Vec3::new(1.0, (n / 8) as f32 * 0.5, if n == 9 { 1.0 } else { 0.0 })).collect();
        let mut cache = FrameCache::new(24.0, 1.0, 1.0, grid.cells());
        cache.push(&cells, usize::MAX).unwrap();
        let mut s = Scene::new();
        let mut sim = SimObject::new(SimKind::Smoke(SmokeSettings::fire()));
        sim.cache = Some(Arc::new(cache));
        sim.grid = Some(grid);
        let id = s.add("Fire", ObjectKind::Sim { sim: Arc::new(sim) }, None).unwrap();
        s.set_frame(1.0);
        let mut eval = Evaluator::new();
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.media.len(), 1, "one medium for the fire");
        assert_eq!(t.triangle_count(), 0, "its cells are not also drawn as the viewport's cubes");
        assert!(eval.evaluate(&s, id).instances.is_some_and(|i| !i.clones.instances.is_empty()), "the viewport still has its cubes");
        let b = t.media[0].bounds;
        assert!((Vec3::from(b.min) - Vec3::new(-1.0, 0.0, -0.5)).length() < 1e-5, "{b:?}");
        assert!((Vec3::from(b.max) - Vec3::new(1.0, 1.5, 0.5)).length() < 1e-5, "{b:?}");
        let m = &crate::smoke_media::smoke_media(&s, None)[0].medium;
        assert!(m.emission.x > 0.0 && m.temperature.is_some(), "the fire glows by its heat");
        assert!(m.detail.is_none());
        assert_eq!(m.anisotropy, modelcraft_sim::smoke::DEFAULT_SMOKE_ANISOTROPY, "smoke scatters a little forward by default");
        // Sooty smoke that scatters on: the medium follows the settings.
        let mut sooty = SmokeSettings::fire();
        sooty.smoke_color = [0.2, 0.18, 0.15];
        sooty.anisotropy = 0.6;
        sooty.detail = Some(modelcraft_sim::VolumeDetail { amount: 0.5, size: 0.25, ..Default::default() });
        let ObjectKind::Sim { sim } = &s.get(id).unwrap().kind else { panic!("the fire is a simulation") };
        let mut sim = (**sim).clone();
        sim.kind = SimKind::Smoke(sooty);
        s.edit(id).unwrap().kind = ObjectKind::Sim { sim: Arc::new(sim) };
        let m = &crate::smoke_media::smoke_media(&s, None)[0].medium;
        assert_eq!(m.anisotropy, 0.6);
        assert!(m.absorption.x > m.scattering.x && m.scattering.z < m.scattering.x, "{:?} {:?}", m.absorption, m.scattering);
        // Render detail is laid out in metres across its box.
        assert!((m.detail.unwrap().cells - Vec3::new(8.0, 6.0, 4.0)).length() < 1e-4, "{:?}", m.detail);
        // Hidden, or not baked, it is gone.
        s.edit(id).unwrap().visible = false;
        assert!(export_scene(&s, &mut eval, &Camera::default(), &options).unwrap().media.is_empty());
    }

    #[test]
    fn the_scenes_air_is_one_medium_around_the_scene_and_the_camera() {
        let mut s = cube_scene();
        let mut eval = Evaluator::new();
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() };
        assert!(export_scene(&s, &mut eval, &Camera::default(), &options).unwrap().media.is_empty(), "no air by default");
        s.render.atmosphere = modelcraft_scene::stage::Atmosphere { density: 0.05, falloff: 3.0, anisotropy: 0.6, ..Default::default() };
        let cam = Camera::default();
        let t = export_scene(&s, &mut eval, &cam, &options).unwrap();
        assert_eq!(t.media.len(), 1, "one medium for the air");
        let b = t.media[0].bounds;
        let (lo, hi) = scene_bounds(&s, &mut eval).unwrap();
        for p in [lo, hi, cam.eye()] {
            assert!(Vec3::from(b.min).cmple(p).all() && Vec3::from(b.max).cmpge(p).all(), "{p} is inside {b:?}");
        }
        // Thin air is left out.
        s.render.atmosphere.density = 0.0;
        assert!(export_scene(&s, &mut eval, &cam, &options).unwrap().media.is_empty());
    }

    #[test]
    fn empty_scenes_and_orthographic_views_export() {
        let mut eval = Evaluator::new();
        let empty = export_scene(&Scene::new(), &mut eval, &Camera::default(), &ExportOptions::default()).unwrap();
        // Only the key light.
        assert_eq!(empty.triangle_count(), 2);
        assert!(scene_bounds(&Scene::new(), &mut eval).is_none());
        let ortho = trace_camera(&Camera::preset(crate::camera::ViewPreset::Front));
        assert!(ortho.ortho_height.is_some_and(|h| h > 0.0));
        let sky = export_scene(
            &cube_scene(),
            &mut eval,
            &Camera::default(),
            &ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() },
        )
        .unwrap();
        assert_eq!((sky.triangle_count(), sky.lights.emissive.len()), (12, 0));
    }

    #[test]
    fn material_layers_uvs_and_linked_maps_reach_the_render() {
        use modelcraft_mesh::{PolyMesh, Polygon};
        let mut s = Scene::new();
        // A unit square with texture coordinates, facing +z.
        let quad = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::with_uvs(vec![0, 1, 2, 3], vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)])],
        )
        .unwrap()
        .0;
        let id = s.add("Card", ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(quad) }, steps: vec![] }, None).unwrap();

        // A linked material whose base-colour map is red on its left half and green on its right.
        let dir = std::env::temp_dir().join(format!("modelcraft-mcmat-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut px = Vec::new();
        for _y in 0..4 {
            for x in 0..8 {
                px.extend_from_slice(if x < 4 { &[255u8, 0, 0, 255] } else { &[0u8, 255, 0, 255] });
            }
        }
        let image = craft_image_codecs::Image::from_raw(8, 4, craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8, px).unwrap();
        let png = craft_image_codecs::encode(&image, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default()).unwrap();
        let manifest = craft_mcmat_v2::Manifest {
            format: craft_mcmat_v2::FORMAT.into(),
            version: 1,
            name: "Two tone".into(),
            graph: String::new(),
            size: [8, 4],
            maps: vec![craft_mcmat_v2::MapEntry { usage: "baseColor".into(), file: "maps/base.png".into(), extra: Default::default() }],
            parameters: vec![],
            inputs: vec![],
            presets: vec![],
            source: "source.json".into(),
            extra: Default::default(),
        };
        let archive = craft_mcmat_v2::write(&manifest, &[("maps/base.png".to_string(), png)], b"{}").unwrap();
        let path = dir.join("two-tone.mcmat");
        std::fs::write(&path, archive).unwrap();

        s.edit(id).unwrap().material = Material {
            linked: Some(path.display().to_string()),
            coat: 0.5,
            sheen: 0.25,
            transmission: 0.0,
            ior: 1.33,
            emission_strength: 0.0,
            ..Material::default()
        };
        let mut eval = Evaluator::new();
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 6.0, ..Camera::default() };
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &cam, &options).unwrap();
        assert_eq!(t.textures.len(), 1);
        let m = &t.materials[0];
        assert_eq!((m.coat_weight, m.fuzz_weight, m.specular_ior, m.base_color_texture), (0.5, 0.25, 1.33, Some(0)));
        let film = render_image(Arc::new(t), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 64).unwrap();
        let img = film.mean();
        let (left, right) = (img[16 * 32 + 11], img[16 * 32 + 20]);
        assert!(left[0] > 3.0 * left[1] && right[1] > 3.0 * right[0], "left {left:?} right {right:?}");

        // The same picture in an MCMAT v3 archive: an SBS graph whose bitmap feeds the base colour,
        // evaluated on export (and taken from the cache the second time).
        let sbs = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><package><identifier v="t"/><content><graph><identifier v="m"/><uid v="1"/><options><option><name v="defaultParentSize"/><value v="3x3"/></option></options><graphOutputs><graphoutput><identifier v="basecolor"/><uid v="90"/><usages><usage><name v="baseColor"/></usage></usages></graphoutput></graphOutputs><compNodes><compNode><uid v="10"/><compImplementation><compFilter><filter v="bitmap"/><parameters><parameter><name v="bitmapresourcepath"/><paramValue><constantValueString v="pkg:///Resources/asset_1?dependency=1"/></paramValue></parameter></parameters></compFilter></compImplementation></compNode><compNode><uid v="11"/><connections><connection><identifier v="inputNodeOutput"/><connRef v="10"/></connection></connections><compImplementation><compOutputBridge><output v="90"/></compOutputBridge></compImplementation></compNode></compNodes></graph><group><identifier v="Resources"/><content><resource><identifier v="asset_1"/><source><externalcopy><filename v="{file}"/></externalcopy></source></resource></content></group></content></package>"#,
            file = "resources/two-tone.png"
        );
        let png3 = craft_image_codecs::encode(&image, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default()).unwrap();
        let v3 = craft_mcmat::write(sbs.as_bytes(), [("resources/two-tone.png", png3.as_slice())]).unwrap();
        let path3 = dir.join("two-tone-v3.mcmat");
        std::fs::write(&path3, v3).unwrap();
        s.edit(id).unwrap().material = Material { linked: Some(path3.display().to_string()), ..Material::default() };
        for _ in 0..2 {
            let t = export_scene(&s, &mut eval, &cam, &options).unwrap();
            assert_eq!((t.textures.len(), t.materials[0].base_color_texture), (1, Some(0)), "the v3 graph's base colour is a texture");
            let film = render_image(Arc::new(t), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 64).unwrap();
            let img = film.mean();
            let (left, right) = (img[16 * 32 + 11], img[16 * 32 + 20]);
            assert!(left[0] > 3.0 * left[1] && right[1] > 3.0 * right[0], "v3: left {left:?} right {right:?}");
        }
        // A v3 graph that cannot be read yet falls back to the plain colour, without a texture.
        let unsupported = sbs.replace(r#"<filter v="bitmap"/>"#, r#"<filter v="fxmaps"/>"#);
        std::fs::write(&path3, craft_mcmat::write(unsupported.as_bytes(), std::iter::empty()).unwrap()).unwrap();
        let t = export_scene(&s, &mut eval, &cam, &options).unwrap();
        assert!(t.textures.is_empty(), "a changed file is evaluated again, and an unsupported graph adds nothing");

        // An emissive material becomes a light; a missing link falls back to the plain colour.
        s.edit(id).unwrap().material = Material { linked: Some(dir.join("gone.mcmat").display().to_string()), emission_strength: 5.0, ..Material::default() };
        let t = export_scene(&s, &mut eval, &cam, &options).unwrap();
        assert_eq!((t.textures.len(), t.lights.emissive.len()), (0, 2));
        // With links turned off nothing is read.
        s.edit(id).unwrap().material = Material { linked: Some(path.display().to_string()), ..Material::default() };
        let t = export_scene(&s, &mut eval, &cam, &ExportOptions { linked_materials: false, ..options.clone() }).unwrap();
        assert!(t.textures.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn daylight_and_image_lighting_export() {
        let mut eval = Evaluator::new();
        let scene = cube_scene();
        let cam = Camera::default();
        let day =
            export_scene(&scene, &mut eval, &cam, &ExportOptions { lighting: Lighting::Daylight { elevation: 0.9, azimuth: 0.5 }, ..ExportOptions::default() })
                .unwrap();
        assert!(day.lights.env_map.is_some());
        assert!(matches!(day.lights.analytic.as_slice(), [craft_render_core::Light::Sun { .. }]));
        let film = render_image(Arc::new(day), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 32).unwrap();
        let m = mean_rgb(&film.mean());
        assert!(m[1] > 0.05 && m[1] < 5.0, "{m:?}");
        // After sunset there is no sun light, and the export still works.
        let night = export_scene(
            &scene,
            &mut eval,
            &cam,
            &ExportOptions { lighting: Lighting::Daylight { elevation: -0.5, azimuth: 0.0 }, ..ExportOptions::default() },
        )
        .unwrap();
        assert!(night.lights.analytic.is_empty());
        let image = Image::filled(16, 8, Kind::Color, [0.5, 0.5, 0.5, 1.0]);
        let lit =
            export_scene(&scene, &mut eval, &cam, &ExportOptions { lighting: Lighting::Image { image, rotation: 1.0 }, ..ExportOptions::default() }).unwrap();
        assert!(lit.lights.env_map.is_some() && lit.lights.emissive.is_empty());
    }

    /// A big plane with a grey matte material, a spot light 2 m above its middle shining down and a
    /// camera 5 m above looking straight down through a long lens.
    fn spot_scene(intensity: f32) -> Scene {
        use modelcraft_scene::Transform;
        use modelcraft_scene::stage::{CameraData, LightData, LightKind};
        let mut s = Scene::new();
        let plane = s
            .add(
                "Floor",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Plane { width: 20.0, depth: 20.0, segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        s.edit(plane).unwrap().material = Material { base_color: [0.5, 0.5, 0.5, 1.0], metallic: 0.0, roughness: 1.0, ..Material::default() };
        let down = glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let lamp = s.add("Lamp", ObjectKind::Light { light: LightData { intensity, ..LightData::of(LightKind::Spot) } }, None).unwrap();
        s.edit(lamp).unwrap().transform = Transform { translation: Vec3::new(0.0, 2.0, 0.0), rotation: down, scale: Vec3::ONE };
        let cam = s.add("Camera", ObjectKind::Camera { camera: CameraData { focal_length: 400.0, ..CameraData::default() } }, None).unwrap();
        s.edit(cam).unwrap().transform = Transform { translation: Vec3::new(0.0, 5.0, 0.0), rotation: down, scale: Vec3::ONE };
        s.render.camera = Some(cam);
        s
    }

    fn centre_value(film: &craft_render_core::Film) -> f64 {
        let img = film.mean();
        let (w, h) = (film.width as usize, film.height as usize);
        let mut sum = 0.0f64;
        let mut n = 0;
        for y in h / 2 - 2..h / 2 + 2 {
            for x in w / 2 - 2..w / 2 + 2 {
                sum += f64::from(img[y * w + x][1]);
                n += 1;
            }
        }
        sum / f64::from(n)
    }

    #[test]
    fn a_scene_lit_only_by_a_spot_light_matches_the_formula_on_cpu_and_gpu() {
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
        let mut render = |intensity: f32, gpu: bool| -> Option<f64> {
            let scene = spot_scene(intensity);
            let t = export_scene(&scene, &mut eval, &Camera::default(), &options).unwrap();
            // Only the spot lights the scene: no studio key, no sky.
            assert_eq!((t.lights.emissive.len(), t.lights.analytic.len()), (0, 1), "the scene's own light replaces the studio rig");
            assert!(matches!(t.lights.analytic[0], craft_render_core::Light::Spot { .. }));
            let settings = RenderSettings { width: 16, height: 16, ..RenderSettings::default() };
            if gpu {
                let _turn = crate::gpu::test_turn();
                let ctx = craft_render_gpu::GpuContext::new()?;
                let mut r = craft_render_gpu::GpuRenderer::new(&ctx, &t, settings).unwrap();
                r.render(&ctx, 32).unwrap();
                return Some(centre_value(&r.film(&ctx).unwrap()));
            }
            Some(centre_value(&render_image(Arc::new(t), settings, 64).unwrap()))
        };
        // Lambert: L = albedo/π · I·cosθ/d², straight below the lamp: 0.5/π · 100/2² = 3.98 (the
        // rough dielectric lobe adds a little).
        let want = 0.5 / std::f64::consts::PI * 100.0 / 4.0;
        let cpu = render(100.0, false).unwrap();
        assert!((cpu - want).abs() < 0.1 * want, "cpu {cpu} want {want}");
        let double = render(200.0, false).unwrap();
        assert!((double / cpu - 2.0).abs() < 0.05, "twice the intensity, twice the light: {double} vs {cpu}");
        match render(100.0, true) {
            Some(gpu) => assert!((gpu - cpu).abs() < 0.03 * cpu, "gpu {gpu} cpu {cpu}"),
            None => eprintln!("skipped the GPU half: no adapter on this machine; the CPU reference covers the formula"),
        }
    }

    /// Light linking and light groups from the scene's light objects to the renderer, on the CPU
    /// and the GPU: a spot kept off the floor adds nothing to it, a point light in another group
    /// lights it, and the groups add up to the picture.
    #[test]
    fn light_links_and_groups_reach_the_renderer_on_cpu_and_gpu() {
        use modelcraft_scene::Transform;
        use modelcraft_scene::stage::{LightData, LightKind, LinkMode};
        let mut scene = spot_scene(100.0);
        let floor = scene.objects().iter().find(|o| o.name == "Floor").map(|o| o.id).unwrap();
        let lamp = scene.lights()[0];
        if let ObjectKind::Light { light } = &mut scene.edit(lamp).unwrap().kind {
            light.link = LinkMode::Exclude;
            light.link_objects = vec![floor];
            light.group = "key".into();
        }
        let fill = scene.add("Fill", ObjectKind::Light { light: LightData { group: "fill".into(), ..LightData::of(LightKind::Point) } }, None).unwrap();
        scene.edit(fill).unwrap().transform = Transform { translation: Vec3::new(0.5, 2.0, 0.0), ..Transform::default() };
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
        let t = export_scene(&scene, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.links.group_names, ["key", "fill"]);
        assert_eq!(t.links.object_mask, vec![1], "the floor (render object 0) is kept from the first linked light");
        let settings = RenderSettings { width: 16, height: 16, ..RenderSettings::default() };
        let check = |f: &craft_render_core::Film, what: &str| {
            assert_eq!(f.light_groups.len(), 2, "{what}");
            let total = |sums: &[[f32; 3]]| sums.iter().map(|p| f64::from(p[1])).sum::<f64>();
            let (key, fill, all) = (total(&f.light_groups[0].sum), total(&f.light_groups[1].sum), total(&f.sum));
            assert_eq!(key, 0.0, "{what}: the spot does not light the floor");
            assert!(fill > 0.0 && (fill - all).abs() < 1e-3 * all, "{what}: fill {fill} against the picture {all}");
        };
        let cpu = render_image(Arc::new(t.clone()), settings, 16).unwrap();
        check(&cpu, "cpu");
        let _turn = crate::gpu::test_turn();
        match craft_render_gpu::GpuContext::new() {
            Some(ctx) => {
                let mut r = craft_render_gpu::GpuRenderer::new(&ctx, &t, settings).unwrap();
                r.render(&ctx, 16).unwrap();
                let g = r.film(&ctx).unwrap();
                check(&g, "gpu");
                let (gm, cm) =
                    (g.light_groups[1].sum.iter().map(|p| f64::from(p[1])).sum::<f64>(), cpu.light_groups[1].sum.iter().map(|p| f64::from(p[1])).sum::<f64>());
                assert!((gm - cm).abs() < 0.05 * cm, "gpu {gm} cpu {cm}");
            }
            None => eprintln!("skipped the GPU half: no adapter on this machine"),
        }
    }

    /// A light linked to leave out a clone generator leaves out every clone, now that clones are
    /// render-time instances (each its own render object), and still lights a plain mesh.
    #[test]
    fn a_light_excluding_a_clone_generator_skips_its_instances_on_the_cpu() {
        use modelcraft_scene::stage::{CameraData, LightData, LightKind, LinkMode};
        use modelcraft_scene::{Cloner, Transform};
        let mut s = Scene::new();
        let floor = s
            .add(
                "Floor",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Plane { width: 20.0, depth: 20.0, segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        s.edit(floor).unwrap().material = Material { base_color: [0.5, 0.5, 0.5, 1.0], metallic: 0.0, roughness: 1.0, ..Material::default() };
        let gen_id = s.add("Clones", ObjectKind::Cloner { cloner: Cloner::default_of("linear").unwrap(), target: None }, None).unwrap();
        s.edit(gen_id).unwrap().transform.translation = Vec3::new(-2.0, 1.0, 0.0);
        s.add(
            "Box",
            ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(0.5), segments: 1 } }, steps: vec![] },
            Some(gen_id),
        )
        .unwrap();
        let key = s
            .add(
                "Key",
                ObjectKind::Light {
                    light: LightData { group: "key".into(), link: LinkMode::Exclude, link_objects: vec![gen_id], ..LightData::of(LightKind::Point) },
                },
                None,
            )
            .unwrap();
        s.edit(key).unwrap().transform = Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..Transform::default() };
        let down = glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let cam = s.add("Camera", ObjectKind::Camera { camera: CameraData { focal_length: 18.0, ..CameraData::default() } }, None).unwrap();
        s.edit(cam).unwrap().transform = Transform { translation: Vec3::new(0.0, 6.0, 0.0), rotation: down, scale: Vec3::ONE };
        s.render.camera = Some(cam);
        let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
        let settings = RenderSettings { width: 16, height: 16, ..RenderSettings::default() };
        let key_light = |s: &Scene| -> (craft_render_core::Scene, f64) {
            let t = export_scene(s, &mut Evaluator::new(), &Camera::default(), &options).unwrap();
            let film = render_image(Arc::new(t.clone()), settings, 16).unwrap();
            assert_eq!(film.light_groups.len(), 1);
            let total = film.light_groups[0].sum.iter().map(|p| f64::from(p[1])).sum::<f64>();
            (t, total)
        };
        let (t, with_floor) = key_light(&s);
        assert_eq!(t.instance_count(), 5, "the five clones are instances");
        assert_eq!(t.links.object_mask.len(), 6, "a mask for the floor and for each clone");
        let floor_object = t.tri_object.first().copied().unwrap() as usize;
        assert_eq!(t.links.object_mask[floor_object], 0, "the key reaches the floor");
        for o in &t.inst_object {
            assert_eq!(t.links.object_mask[*o as usize] & 1, 1, "the key is kept from clone object {o}");
        }
        assert!(with_floor > 0.0, "the key lights the plain mesh");
        // Only the clones left: the key adds nothing, though it lights them when not linked.
        s.edit(floor).unwrap().visible = false;
        let (t, clones_only) = key_light(&s);
        assert!(t.positions.is_empty() && t.instance_count() == 5, "only the clones render");
        assert_eq!(clones_only, 0.0, "the key does not light the generator's clones");
        if let ObjectKind::Light { light } = &mut s.edit(key).unwrap().kind {
            light.link = LinkMode::All;
        }
        let (_, unlinked) = key_light(&s);
        assert!(unlinked > 0.0, "unlinked, the key lights the clones the camera sees");
    }

    /// A physical sky linked for its sun only keeps the sun off the listed objects while its
    /// glow still reaches them; linked as a whole it keeps both off.
    #[test]
    fn a_sky_linked_for_its_sun_only_still_lights_with_its_glow() {
        use modelcraft_scene::stage::{LightData, LightKind, LinkMode};
        let mut s = Scene::new();
        let floor = s
            .add(
                "Floor",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Plane { width: 4.0, depth: 4.0, segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        let sky = s
            .add(
                "Sky",
                ObjectKind::Light {
                    light: LightData { link: LinkMode::Exclude, link_objects: vec![floor], link_sun_only: true, ..LightData::of(LightKind::Sky) },
                },
                None,
            )
            .unwrap();
        // The sun above the horizon, so the sky has one.
        s.edit(sky).unwrap().transform.rotation = glam::Quat::from_rotation_x(-0.8);
        let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
        let reached = |s: &Scene| {
            let t = export_scene(s, &mut Evaluator::new(), &Camera::default(), &options).unwrap();
            assert!(t.lights.has_environment());
            assert_eq!(t.lights.analytic_tags.len(), 1, "the sky's sun");
            let o = Some(t.tri_object[0]);
            (t.reaches(t.lights.env_tag, o), t.reaches(t.lights.analytic_tags[0], o))
        };
        assert_eq!(reached(&s), (true, false), "the glow reaches the floor, the sun does not");
        if let ObjectKind::Light { light } = &mut s.edit(sky).unwrap().kind {
            light.link_sun_only = false;
        }
        assert_eq!(reached(&s), (false, false), "linked as a whole, neither does");
    }

    /// A light linked to a group reaches (or, excluding, skips) everything inside it, groups
    /// inside groups too, and nothing outside it.
    #[test]
    fn a_light_linked_to_a_group_reaches_everything_inside_it() {
        use modelcraft_scene::stage::{LightData, LightKind, LinkMode};
        let mut s = Scene::new();
        let cube = |s: &mut Scene, name: &str, x: f32, parent: Option<ObjectId>| {
            let id = s
                .add(
                    name,
                    ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(0.5), segments: 1 } }, steps: vec![] },
                    parent,
                )
                .unwrap();
            s.edit(id).unwrap().transform.translation = Vec3::new(x, 0.0, 0.0);
            id
        };
        let ground = s.add("Ground", ObjectKind::Group, None).unwrap();
        let rubble = s.add("Rubble", ObjectKind::Group, Some(ground)).unwrap();
        cube(&mut s, "Bed", 0.0, Some(ground));
        cube(&mut s, "Stone", 1.0, Some(rubble));
        cube(&mut s, "Cloud", 3.0, None);
        let lamp = s
            .add(
                "Lamp",
                ObjectKind::Light { light: LightData { link: LinkMode::Include, link_objects: vec![ground], ..LightData::of(LightKind::Point) } },
                None,
            )
            .unwrap();
        let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
        let kept_from = |s: &Scene| {
            let t = export_scene(s, &mut Evaluator::new(), &Camera::default(), &options).unwrap();
            assert_eq!(t.links.object_mask.len(), 3, "a mask for each cube");
            t.links.object_mask.iter().filter(|m| **m & 1 == 1).count()
        };
        assert_eq!(kept_from(&s), 1, "including the group lights its two cubes, the nested one too, and not the third");
        if let ObjectKind::Light { light } = &mut s.edit(lamp).unwrap().kind {
            light.link = LinkMode::Exclude;
        }
        assert_eq!(kept_from(&s), 2, "excluding the group keeps the light from both its cubes");
        if let ObjectKind::Light { light } = &mut s.edit(lamp).unwrap().kind {
            light.link_objects = vec![rubble];
        }
        assert_eq!(kept_from(&s), 1, "excluding the inner group keeps it only from the stone");
    }

    #[test]
    fn disk_and_sphere_area_lights_match_their_closed_forms() {
        use modelcraft_scene::Transform;
        use modelcraft_scene::stage::{AreaShape, CameraData, LightData, LightKind};
        // A grey floor (albedo 0.5) lit only by one area light of radiance 8 whose centre is 2 m
        // above the floor point the camera looks at. The floor sends back albedo/π · E, with E
        // on the axis: a disk of radius r facing down, π·L·r²/(r² + h²); a sphere of radius R
        // at distance d, π·L·(R/d)² (Lambert's results for those shapes).
        let render = |shape: AreaShape, size: f32| -> f64 {
            let mut s = Scene::new();
            let plane = s
                .add(
                    "Floor",
                    ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Plane { width: 20.0, depth: 20.0, segments: 1 } }, steps: vec![] },
                    None,
                )
                .unwrap();
            s.edit(plane).unwrap().material = Material { base_color: [0.5, 0.5, 0.5, 1.0], metallic: 0.0, roughness: 1.0, ..Material::default() };
            let down = glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            let lamp = s.add("Lamp", ObjectKind::Light { light: LightData { size, shape, ..LightData::of(LightKind::Area) } }, None).unwrap();
            s.edit(lamp).unwrap().transform = Transform { translation: Vec3::new(0.0, 2.0, 0.0), rotation: down, scale: Vec3::ONE };
            // From the side and low, so the camera's rays pass under the lamp.
            let eye = Vec3::new(6.0, 0.6, 0.0);
            let look = glam::Quat::from_rotation_arc(Vec3::NEG_Z, (Vec3::ZERO - eye).normalize());
            let cam = s.add("Camera", ObjectKind::Camera { camera: CameraData { focal_length: 600.0, ..CameraData::default() } }, None).unwrap();
            s.edit(cam).unwrap().transform = Transform { translation: eye, rotation: look, scale: Vec3::ONE };
            s.render.camera = Some(cam);
            let options = ExportOptions { ground: false, aspect: 1.0, ..ExportOptions::default() };
            let t = export_scene(&s, &mut Evaluator::new(), &Camera::default(), &options).unwrap();
            assert!(t.lights.analytic.is_empty() && !t.lights.emissive.is_empty(), "{shape:?}: the area light is glowing geometry, no studio rig");
            centre_value(&render_image(Arc::new(t), RenderSettings { width: 16, height: 16, ..RenderSettings::default() }, 256).unwrap())
        };
        let (l, h) = (8.0f64, 2.0f64);
        let disk = render(AreaShape::Disk, 1.0);
        let want_disk = 0.5 * l * 0.25 / (0.25 + h * h);
        assert!((disk - want_disk).abs() < 0.1 * want_disk, "disk {disk} want {want_disk}");
        let sphere = render(AreaShape::Sphere, 1.0);
        let want_sphere = 0.5 * l * (0.5f64 / h).powi(2);
        assert!((sphere - want_sphere).abs() < 0.1 * want_sphere, "sphere {sphere} want {want_sphere}");
        // A sphere lights the floor more than a disk of the same size, as the formulas say.
        assert!(sphere > disk);
    }

    #[test]
    fn every_light_kind_reaches_the_renderer_and_a_camera_object_sets_the_view() {
        use modelcraft_scene::Transform;
        use modelcraft_scene::stage::{CameraData, LightData, LightKind};
        let mut s = Scene::new();
        for kind in LightKind::ALL {
            let id = s.add(kind.title(), ObjectKind::Light { light: LightData::of(kind) }, None).unwrap();
            s.edit(id).unwrap().transform = Transform { translation: Vec3::new(1.0, 2.0, 3.0), ..Transform::default() };
        }
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        use craft_render_core::Light as L;
        assert_eq!(t.lights.analytic.len(), 3, "point, spot and sun");
        assert!(matches!(t.lights.analytic[0], L::Point { position, .. } if (position - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5));
        // A light faces -Z, so the sun's direction towards the light is +Z.
        assert!(t.lights.analytic.iter().any(|l| matches!(l, L::Sun { direction, .. } if (*direction - Vec3::Z).length() < 1e-5)));
        assert!(t.lights.analytic.iter().any(|l| matches!(l, L::Spot { direction, .. } if (*direction - Vec3::NEG_Z).length() < 1e-5)));
        assert_eq!(t.lights.emissive.len(), 2, "the area light is a glowing rectangle");
        assert_eq!(t.lights.environment, Vec3::ONE, "the dome is the sky");
        // Hidden lights add nothing.
        for id in s.lights() {
            s.edit(id).unwrap().visible = false;
        }
        let hidden = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!((hidden.lights.analytic.len(), hidden.lights.emissive.len()), (0, 2), "hidden: only the studio key remains");

        // The render camera sets eye, direction, lens and blur; the viewport camera is ignored.
        let cam = s
            .add("Cam", ObjectKind::Camera { camera: CameraData { focal_length: 100.0, f_stop: 2.0, focus_distance: 3.0, ..CameraData::default() } }, None)
            .unwrap();
        s.edit(cam).unwrap().transform = Transform { translation: Vec3::new(0.0, 1.0, 4.0), ..Transform::default() };
        let viewport = Camera::default();
        let plain = export_scene(&s, &mut eval, &viewport, &ExportOptions { ground: false, ..ExportOptions::default() }).unwrap();
        assert_eq!(plain.camera.eye, viewport.eye(), "no render camera chosen: the viewport's");
        s.render.camera = Some(cam);
        let t = export_scene(&s, &mut eval, &viewport, &ExportOptions { ground: false, aspect: 1.5, ..ExportOptions::default() }).unwrap();
        assert!((t.camera.eye - Vec3::new(0.0, 1.0, 4.0)).length() < 1e-5);
        assert!((t.camera.target - Vec3::new(0.0, 1.0, 1.0)).length() < 1e-5, "{:?}", t.camera.target);
        assert!((t.camera.fov_y - 2.0 * (0.18f32 / 1.5).atan()).abs() < 1e-5, "the 36 mm film is fitted across a 3:2 picture");
        assert!((t.camera.aperture_radius - 0.025).abs() < 1e-6 && t.camera.focus_distance == 3.0);
        // Switched off (a viewport render), the viewport camera is used again.
        let off = export_scene(&s, &mut eval, &viewport, &ExportOptions { ground: false, scene_camera: false, ..ExportOptions::default() }).unwrap();
        assert_eq!(off.camera.eye, viewport.eye());
    }

    /// The physical sky used to be a command-line flag only; as a light object its sun follows
    /// the object's keyed rotation, and below the horizon the sun is gone.
    #[test]
    fn a_physical_sky_light_puts_its_sun_where_the_keyed_object_points() {
        use modelcraft_scene::stage::{LightData, LightKind};
        let mut s = Scene::new();
        let sky = s.add("Sky", ObjectKind::Light { light: LightData::of(LightKind::Sky) }, None).unwrap();
        s.set_key(sky, "rotate.x", 0.0, Some(-60.0)).unwrap();
        s.set_key(sky, "rotate.x", 10.0, Some(10.0)).unwrap();
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, ..ExportOptions::default() };
        s.set_frame(0.0);
        let noon = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert!(noon.lights.env_map.is_some(), "the sky lights the scene");
        // Fine enough that a wide lens looking at the sky sees no steps between its pixels.
        assert_eq!(noon.lights.env_map.as_ref().map(|m| m.image.width()), Some(SKY_LIGHT_WIDTH));
        let [craft_render_core::Light::Sun { direction, irradiance, .. }] = noon.lights.analytic.as_slice() else {
            panic!("one sun: {:?}", noon.lights.analytic)
        };
        assert!((direction.y - 60f32.to_radians().sin()).abs() < 1e-3 && direction.z > 0.4, "the sun is 60° up, behind the arrow: {direction:?}");
        assert!(irradiance.x > 0.5 && irradiance.x > irradiance.z * 0.8, "white-ish noon sun: {irradiance:?}");
        let film = render_image(Arc::new(noon), RenderSettings { width: 16, height: 16, ..RenderSettings::default() }, 16).unwrap();
        let m = mean_rgb(&film.mean());
        assert!(m[2] > m[0] && m[2] > 1e-3, "the sky lights the view, bluer than red: {m:?}");
        // Keyed below the horizon at frame 10: night, no sun, and still a valid export.
        s.set_frame(10.0);
        let night = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert!(night.lights.analytic.is_empty());
        // Haze is keyable and kept in range.
        s.set_key(sky, "light.haze", 0.0, Some(1e9)).unwrap();
        s.set_frame(0.0);
        let Some(ObjectKind::Light { light }) = s.get(sky).map(|o| &o.kind) else { panic!() };
        assert_eq!(light.haze, modelcraft_scene::stage::MAX_HAZE);
    }

    #[test]
    fn a_dome_light_turns_with_its_object_and_lights_by_its_colour() {
        use modelcraft_scene::stage::{LightData, LightKind};
        let mut s = Scene::new();
        let dome =
            s.add("Sky", ObjectKind::Light { light: LightData { color: [0.0, 0.0, 1.0], intensity: 2.0, ..LightData::of(LightKind::Dome) } }, None).unwrap();
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.lights.environment, Vec3::new(0.0, 0.0, 2.0));
        // A picture that cannot be read falls back to the colour.
        if let ObjectKind::Light { light } = &mut s.edit(dome).unwrap().kind {
            light.image = Some("/nonexistent/sky.hdr".into());
        }
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert!(t.lights.env_map.is_none() && t.lights.environment == Vec3::new(0.0, 0.0, 2.0));
    }

    /// A glossy metal sphere whose roughness comes from a noise node of a material graph.
    fn graph_sphere(with_noise: bool) -> Scene {
        use modelcraft_matgraph::{Graph, NodeKind};
        let mut s = Scene::new();
        let id = s
            .add(
                "Ball",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Sphere { radius: 1.0, segments: 24, rings: 12 } }, steps: vec![] },
                None,
            )
            .unwrap();
        let mut graph = Graph::new();
        let surface = graph.add(NodeKind::Surface { base_color: [0.9, 0.7, 0.3], metallic: 1.0, roughness: 0.15, emission: [0.0; 3] }).unwrap();
        if with_noise {
            let noise = graph.add(NodeKind::Noise { scale: 6.0, detail: 3, roughness: 0.6, seed: 2 }).unwrap();
            graph.link(surface, 2, Some(noise)).unwrap();
        }
        s.edit(id).unwrap().material = Material { graph: Some(Arc::new(graph)), ..Material::default() };
        s
    }

    /// Hundreds of sleepers painted with one graph upload its maps once: a texture per map, not
    /// per object, so the scene stays within the GPU's texture memory.
    #[test]
    fn objects_that_share_a_graph_share_its_maps() {
        let mut s = graph_sphere(true);
        let ball = s.objects()[0].id;
        let material = s.get(ball).unwrap().material.clone();
        for n in 0..40 {
            let id = s
                .add(
                    format!("Ball {n}"),
                    ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Sphere { radius: 0.5, segments: 8, rings: 4 } }, steps: vec![] },
                    None,
                )
                .unwrap();
            s.edit(id).unwrap().material = material.clone();
        }
        let mut eval = Evaluator::new();
        let options = ExportOptions { ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.textures.len(), 1, "41 objects, one roughness map");
        let reading: Vec<_> = t.materials.iter().filter_map(|m| m.roughness_texture).collect();
        assert!(reading.len() >= 41 && reading.iter().all(|&id| id == 0), "every ball reads the shared map: {reading:?}");
        // A different graph still gets maps of its own.
        let mut other = (*material.graph.clone().unwrap()).clone();
        other.nodes.iter_mut().for_each(|n| {
            if let modelcraft_matgraph::NodeKind::Noise { seed, .. } = &mut n.kind {
                *seed = 9;
            }
        });
        s.edit(ball).unwrap().material = Material { graph: Some(Arc::new(other)), ..material };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        assert_eq!(t.textures.len(), 2);
    }

    #[test]
    fn a_material_graph_with_noise_roughness_renders_the_same_on_cpu_and_gpu() {
        let mut eval = Evaluator::new();
        let options = ExportOptions { aspect: 1.0, ..ExportOptions::default() };
        let mut cam = Camera::default();
        cam.frame(Vec3::splat(-1.0), Vec3::splat(1.0));
        let settings = RenderSettings { width: 32, height: 32, ..RenderSettings::default() };
        let mut film = |with_noise: bool, gpu: bool| -> Option<craft_render_core::Film> {
            let t = export_scene(&graph_sphere(with_noise), &mut eval, &cam, &options).unwrap();
            assert_eq!(t.textures.len(), usize::from(with_noise), "the noise node becomes one map");
            if gpu {
                let _turn = crate::gpu::test_turn();
                let ctx = craft_render_gpu::GpuContext::new()?;
                let mut r = craft_render_gpu::GpuRenderer::new(&ctx, &t, settings).unwrap();
                r.render(&ctx, 32).unwrap();
                return Some(r.film(&ctx).unwrap());
            }
            Some(render_image(Arc::new(t), settings, 32).unwrap())
        };
        let flat = film(false, false).unwrap();
        let noisy = film(true, false).unwrap();
        let different = craft_render_core::relative_mse(&noisy.mean(), &flat.mean());
        assert!(different > 1e-4, "the noise changes the picture: {different}");
        match film(true, true) {
            Some(gpu) => {
                let err = craft_render_core::relative_mse(&gpu.mean(), &noisy.mean());
                assert!(err < 2e-3, "GPU and CPU agree on a graph-driven material: relative MSE {err}");
            }
            None => eprintln!("skipped the GPU half: no adapter on this machine"),
        }
    }

    #[test]
    fn a_compiled_graph_is_reused_until_the_graph_changes() {
        use modelcraft_matgraph::{Graph, NodeKind};
        let mut g = Graph::with_surface();
        let surface = g.surface().map(|n| n.id).unwrap();
        let noise = g.add(NodeKind::Noise { scale: 5.0, detail: 2, roughness: 0.5, seed: 31 }).unwrap();
        g.link(surface, 2, Some(noise)).unwrap();
        let first = compile_graph(&g, 32, false).unwrap();
        assert!(Arc::ptr_eq(&first, &compile_graph(&g, 32, false).unwrap()), "an unchanged graph is not evaluated again");
        g.set(noise, NodeKind::Noise { scale: 5.0, detail: 2, roughness: 0.5, seed: 32 }).unwrap();
        let second = compile_graph(&g, 32, false).unwrap();
        assert!(!Arc::ptr_eq(&first, &second) && first.roughness != second.roughness, "an edit compiles again");
        assert!(!Arc::ptr_eq(&second, &compile_graph(&g, 16, false).unwrap()), "another size is another entry");
    }

    /// The showcase's castle had about 30 distinct graphs; with a cache of 16 entries every frame
    /// evaluated all of them again. Forty graphs at the render's map size now stay cached.
    #[test]
    fn many_distinct_graphs_stay_cached_between_frames() {
        use modelcraft_matgraph::{Graph, NodeKind};
        let graphs: Vec<Graph> = (0..40)
            .map(|seed| {
                let mut g = Graph::with_surface();
                let surface = g.surface().map(|n| n.id).unwrap();
                let noise = g.add(NodeKind::Noise { scale: 3.0, detail: 1, roughness: 0.5, seed: 9000 + seed }).unwrap();
                g.link(surface, 0, Some(noise)).unwrap();
                g.link(surface, 2, Some(noise)).unwrap();
                g
            })
            .collect();
        let first: Vec<_> = graphs.iter().map(|g| compile_graph(g, g.map_side(), false).unwrap()).collect();
        for (g, f) in graphs.iter().zip(&first) {
            assert!(Arc::ptr_eq(f, &compile_graph(g, g.map_side(), false).unwrap()), "the second frame reuses every graph");
        }
    }

    #[test]
    fn the_graph_cache_drops_the_least_recently_used_to_stay_in_its_budget() {
        use modelcraft_matgraph::{Graph, NodeKind};
        let compiled = |seed| {
            let mut g = Graph::with_surface();
            let surface = g.surface().map(|n| n.id).unwrap();
            let noise = g.add(NodeKind::Noise { scale: 3.0, detail: 1, roughness: 0.5, seed }).unwrap();
            g.link(surface, 2, Some(noise)).unwrap();
            Arc::new(g.compile(16, &modelcraft_matgraph::NoImages).unwrap())
        };
        let one = compiled_bytes(&compiled(1));
        assert!(one >= 16 * 16 * 12, "a 16² map counts its bytes: {one}");
        let mut cache = GraphCache::new();
        for k in 0..3 {
            cache.insert(k, compiled(k as u32), 2 * one, 100);
        }
        assert_eq!(cache.entries.len(), 2, "only two fit in the budget");
        assert!(cache.bytes <= 2 * one);
        assert!(cache.get(0).is_none() && cache.get(1).is_some(), "the oldest went first");
        // 1 is now the most recent, so 2 goes when 3 arrives.
        cache.insert(3, compiled(3), 2 * one, 100);
        assert!(cache.get(2).is_none() && cache.get(1).is_some() && cache.get(3).is_some());
        // Too big for the whole budget: not kept, nothing dropped.
        cache.insert(4, compiled(4), one - 1, 100);
        assert!(cache.get(4).is_none());
        // The entry cap holds as well.
        let mut small = GraphCache::new();
        for k in 0..5 {
            small.insert(k, compiled(k as u32), usize::MAX, 3);
        }
        assert_eq!(small.entries.len(), 3);
        // Inserting the same key again replaces it without counting it twice.
        let before = small.bytes;
        small.insert(4, compiled(4), usize::MAX, 3);
        assert_eq!((small.entries.len(), small.bytes), (3, before));
    }

    #[test]
    fn a_broken_graph_renders_the_flat_material_and_says_so() {
        use modelcraft_matgraph::{Graph, NodeKind};
        let mut s = graph_sphere(false);
        let id = s.objects()[0].id;
        // A graph without a surface node cannot compile.
        let mut broken = Graph::new();
        broken.add(NodeKind::Value { value: 1.0 }).unwrap();
        s.edit(id).unwrap().material.graph = Some(Arc::new(broken));
        let mut eval = Evaluator::new();
        let t = export_scene(&s, &mut eval, &Camera::default(), &ExportOptions::default()).unwrap();
        assert_eq!(t.textures.len(), 0);
        assert!(t.triangle_count() > 0, "the object still renders");
    }

    /// The showcase's study: clones tinted by a modifier rendered in the source's colour, and a
    /// clone's source with a material graph rendered flat. Clones now carry both.
    #[test]
    fn clones_keep_their_tint_and_their_source_graph() {
        use modelcraft_matgraph::{Graph, NodeKind};
        use modelcraft_scene::{Cloner, Modifier};
        let mut s = Scene::new();
        let gen_id = s.add("Clones", ObjectKind::Cloner { cloner: Cloner::default_of("linear").unwrap(), target: None }, None).unwrap();
        let src = s
            .add(
                "Book",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: Vec3::splat(0.5), segments: 1 } }, steps: vec![] },
                Some(gen_id),
            )
            .unwrap();
        let mut g = Graph::with_surface();
        let surface = g.surface().map(|n| n.id).unwrap();
        let noise = g.add(NodeKind::Noise { scale: 4.0, detail: 1, roughness: 0.5, seed: 5 }).unwrap();
        g.link(surface, 0, Some(noise)).unwrap();
        s.edit(src).unwrap().material = Material { base_color: [1.0; 4], graph: Some(Arc::new(g)), ..Material::default() };
        let mut tint = Modifier::default_of("plain").unwrap();
        tint.position = Vec3::ZERO;
        tint.tint = [1.0, 0.0, 0.0];
        tint.tint_mix = 1.0;
        s.add("Tint", ObjectKind::CloneModifier { modifier: tint, target: None }, Some(gen_id)).unwrap();
        let mut eval = Evaluator::new();
        let inst = eval.evaluate(&s, gen_id).instances.unwrap();
        assert!(inst.clones.instances.iter().all(|c| c.color[1] < 0.01), "the modifier tints every clone red");
        let options = ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, ..ExportOptions::default() };
        let t = export_scene(&s, &mut eval, &Camera::default(), &options).unwrap();
        let tinted: Vec<_> = t.materials.iter().filter(|m| m.base_color.y < 0.01 && m.base_color.x > 0.9).collect();
        assert!(!tinted.is_empty(), "a red material for the tinted clones: {:?}", t.materials.iter().map(|m| m.base_color).collect::<Vec<_>>());
        assert!(tinted.iter().all(|m| m.base_color_texture.is_some()), "the tinted clones keep the graph's colour map");
    }

    #[test]
    fn translucent_presets_carry_the_measured_coefficients_to_the_path_tracer() {
        use craft_render_substances::media::{MARBLE, SKIN_2, WHOLE_MILK};
        use modelcraft_scene::MaterialPreset;
        for (preset, substance) in [(MaterialPreset::Skin, SKIN_2), (MaterialPreset::Marble, MARBLE), (MaterialPreset::Milk, WHOLE_MILK)] {
            let traced = trace_material(&preset.material()).sanitized();
            let got = traced.subsurface().unwrap();
            // The scene is in metres; the table is per millimetre.
            let want = substance.subsurface_material(1000.0).subsurface().unwrap();
            for k in 0..3 {
                let (g_absorb, w_absorb) = (got.extinction[k] - got.scattering[k], want.extinction[k] - want.scattering[k]);
                assert!((got.extinction[k] / want.extinction[k] - 1.0).abs() < 2e-3, "{preset:?} extinction {got:?} against {want:?}");
                assert!((g_absorb / w_absorb - 1.0).abs() < 0.02, "{preset:?} absorption {g_absorb} against {w_absorb}");
                assert!((got.extinction[k] / 1000.0 - (substance.reduced_scattering[k] + substance.absorption[k])).abs() < 0.01 * got.extinction[k] / 1000.0);
            }
            assert_eq!((traced.specular_ior, traced.subsurface_weight), (substance.index, 1.0), "{preset:?}");
            // What the viewport shows is the light the paper measured coming back.
            let back = craft_render_substances::subsurface::Profile::new(&substance).reflectance();
            assert!((traced.base_color - back).abs().max_element() < 0.05, "{preset:?}: {} against {back}", traced.base_color);
        }
        let jade = trace_material(&MaterialPreset::JadeWax.material()).sanitized();
        assert!(jade.subsurface().is_some_and(|c| c.anisotropy > 0.0));
        // A plain material takes no walk; hostile numbers are clamped by the engine.
        assert!(trace_material(&Material::default()).sanitized().subsurface().is_none());
        let hostile = Material {
            subsurface: f32::NAN,
            subsurface_color: [f32::INFINITY, -1.0, f32::NAN],
            subsurface_radius: -5.0,
            subsurface_radius_scale: [f32::NAN; 3],
            subsurface_anisotropy: 9.0,
            ..Material::default()
        };
        assert!(trace_material(&hostile).sanitized().subsurface().is_none());
        let hostile = Material { subsurface: 1.0, ..hostile };
        let c = trace_material(&hostile).sanitized().subsurface().unwrap();
        assert!(c.extinction.is_finite() && c.scattering.is_finite() && c.extinction.min_element() > 0.0 && c.anisotropy <= 0.95, "{c:?}");
    }

    #[test]
    fn the_tint_inside_reaches_the_path_tracer_and_hostile_values_are_clear() {
        let water = trace_material(&modelcraft_scene::MaterialPreset::Water.material());
        assert_eq!((water.specular_ior, water.transmission_weight, water.transmission_depth), (1.333, 1.0, 1.0));
        let a = water.absorption();
        assert!(a.x > a.y && a.y > a.z && a.z > 0.0, "red is absorbed most: {a:?}");
        let hostile = Material { transmission: 1.0, transmission_color: [f32::NAN, -3.0, 7.0], transmission_depth: f32::INFINITY, ..Material::default() };
        let t = trace_material(&hostile);
        assert_eq!((t.transmission_color, t.transmission_depth), (Vec3::new(1.0, 0.0, 1.0), 0.0));
        assert!(t.absorption().is_finite());
    }
}
