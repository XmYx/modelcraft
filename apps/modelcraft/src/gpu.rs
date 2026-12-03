//! The app side of the GPU path: offscreen targets shown as egui textures, a cache of uploaded
//! meshes, and the sculpt mesh with chunked updates.

use std::collections::HashMap;
use std::sync::Arc;

use modelcraft_engine::SculptSession;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_render::buffers::LineVertex;
use modelcraft_render::buffers::{self, MeshVertex};
use modelcraft_render::gpu::{DrawItem, Frame, GpuMap, GpuMesh, GpuTexture, Renderer, Target, TextureSetKey};
use modelcraft_render::hair_gpu::{GpuHair, HairDraw};
use modelcraft_render::subdiv_gpu::{GpuSubdivision, StencilTable};
use modelcraft_render::view_maps::{self, Slot, ViewMaps};

/// One object to draw: a cached mesh (`key`) or the sculpt mesh (`None`).
#[derive(Clone)]
pub struct DrawSpec {
    pub key: Option<usize>,
    pub model: glam::Mat4,
    pub color: [f32; 4],
    pub selected: bool,
    pub show_mask: bool,
    pub patch_tint: bool,
    pub uv_checker: bool,
    pub roughness: f32,
    pub metallic: f32,
    /// Emitted radiance (linear colour × strength).
    pub emission: [f32; 3],
    /// The object whose texture set to draw with ([`GpuState::material_view`]).
    pub texture: Option<u64>,
}

/// What the viewport draws an object's material with ([`GpuState::material_view`]): the numbers
/// for [`DrawSpec`] and the object whose texture set to use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialView {
    pub base_color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    pub emission: [f32; 3],
    pub texture: Option<u64>,
}

/// One uploaded map per [`Slot`] (by [`Slot::index`]).
type Slots = [Option<GpuMap>; 5];

/// The maps of an object's linked material and material graph, uploaded, with what they were
/// made from and the frame they were last used.
struct MaterialMaps {
    /// Kept alive so the address compared stays this graph's.
    graph: Option<Arc<modelcraft_engine::scene::matgraph::Graph>>,
    linked: Option<LinkedStamp>,
    flat: [u32; 10],
    /// The path tracer's numbers for the material (a graph replaces the flat ones).
    numbers: ([f32; 3], f32, f32, [f32; 3]),
    maps: Slots,
    used: u64,
}

/// An object's painted channels uploaded, with the paint and flat values they show.
struct PaintMaps {
    paint: Arc<modelcraft_engine::ops::texpaint::TexturePaint>,
    flat: [u32; 10],
    maps: Slots,
    used: u64,
}

/// The texture set an object draws with: its paint's maps over its material's.
struct SetEntry {
    key: TextureSetKey,
    set: GpuTexture,
    used: u64,
}

/// A linked material file: its path, size and modification time (a changed file is read again).
type LinkedStamp = (String, u64, u128);

fn linked_stamp(path: &str) -> LinkedStamp {
    let meta = std::fs::metadata(path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    (path.to_string(), meta.map_or(0, |m| m.len()), modified)
}

fn flat_bits(m: &modelcraft_engine::scene::Material) -> [u32; 10] {
    let c = m.base_color;
    [c[0], c[1], c[2], m.roughness, m.metallic, m.emission[0], m.emission[1], m.emission[2], m.emission_strength, c[3]].map(f32::to_bits)
}

/// Upload every map of `maps`.
fn upload(renderer: &Renderer, rs: &egui_wgpu::RenderState, maps: &ViewMaps) -> Slots {
    Slot::ALL.map(|slot| maps.get(slot).and_then(|m| renderer.map(&rs.device, &rs.queue, slot, m)))
}

/// Largest side of a painted map in the viewport.
pub const PAINT_VIEW_SIDE: u32 = 1024;

/// Most objects whose linked material or material graph maps are kept at once; further ones show
/// their plain numbers.
pub const MAX_TEXTURES: usize = 64;

/// One hair object to draw: its uploaded strands (`key`, see [`GpuState::hair`]), the emitter's
/// world matrix, a colour and the share of the strands to draw.
pub struct HairSpec {
    pub key: u64,
    pub model: glam::Mat4,
    pub color: [f32; 4],
    pub fraction: f32,
}

/// Hair strands uploaded for one object: the revision they were made at and how many were made.
struct HairEntry {
    rev: u64,
    generated: usize,
    gpu: GpuHair,
    used: u64,
}

/// The high bit marks a key of a GPU-subdivided Smooth Cage (the rest is its object id); other
/// keys are mesh allocations, which never have it set.
const CAGE_KEY: usize = 1 << (usize::BITS - 1);

/// A Smooth Cage subdivided on the GPU.
struct CageEntry {
    topo: u64,
    change: Option<u64>,
    gpu: GpuSubdivision,
    used: u64,
}

pub struct GpuState {
    pub rs: egui_wgpu::RenderState,
    pub renderer: Renderer,
    targets: HashMap<usize, (Target, egui::TextureId)>,
    meshes: HashMap<usize, (Arc<PolyMesh>, GpuMesh, u64)>,
    sculpt: Option<(u64, u64, usize, GpuMesh)>,
    /// The sculpt mesh's patch and visibility revision last uploaded, and the patch each vertex
    /// shows (empty while every triangle is in patch 0).
    sculpt_view: (u64, Vec<f32>),
    hairs: HashMap<u64, HairEntry>,
    /// Linked-material and material-graph maps, by object.
    materials: HashMap<u64, MaterialMaps>,
    /// Painted maps, by object (a new stroke replaces them).
    paints: HashMap<u64, PaintMaps>,
    /// The texture set each object draws with, by object.
    sets: HashMap<u64, SetEntry>,
    /// Smooth Cages subdivided on the GPU, by object: the cage topology, the last cage drawn and
    /// the GPU's refined mesh.
    cages: HashMap<u64, CageEntry>,
    frame: u64,
    /// Time of the last sculpt upload, milliseconds (status bar and benchmarks).
    pub upload_ms: f32,
    pub uploaded_vertices: usize,
}

impl GpuState {
    pub fn new(rs: egui_wgpu::RenderState) -> Self {
        let renderer = Renderer::new(&rs.device);
        GpuState {
            rs,
            renderer,
            targets: HashMap::new(),
            meshes: HashMap::new(),
            sculpt: None,
            sculpt_view: (0, Vec::new()),
            hairs: HashMap::new(),
            materials: HashMap::new(),
            paints: HashMap::new(),
            sets: HashMap::new(),
            cages: HashMap::new(),
            frame: 0,
            upload_ms: 0.0,
            uploaded_vertices: 0,
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        // Drop meshes no view drew for a while.
        self.meshes.retain(|_, (_, _, used)| f.saturating_sub(*used) < 30);
        self.hairs.retain(|_, e| f.saturating_sub(e.used) < 30);
        self.cages.retain(|_, e| f.saturating_sub(e.used) < 30);
        self.materials.retain(|_, e| f.saturating_sub(e.used) < 120);
        self.paints.retain(|_, e| f.saturating_sub(e.used) < 120);
        self.sets.retain(|_, e| f.saturating_sub(e.used) < 120);
    }

    /// How the viewport draws object `object` with the material of `source` (its own object, or
    /// the source of clones) and its `paint`: the path tracer's numbers and maps for it, from its
    /// linked `.mcmat` material, its material graph and its painted channels, a painted channel
    /// over the material's map for it ([`view_maps`]). Maps are uploaded again only when what
    /// they are made from changed.
    pub fn material_view(
        &mut self,
        object: u64,
        source: &modelcraft_engine::scene::Object,
        paint: Option<&Arc<modelcraft_engine::ops::texpaint::TexturePaint>>,
    ) -> MaterialView {
        let f = self.frame;
        let GpuState { renderer, rs, materials, paints, sets, .. } = self;
        let m = &source.material;
        let flat = flat_bits(m);
        let linked = m.linked.as_deref().map(linked_stamp);
        if m.graph.is_none() && linked.is_none() {
            materials.remove(&object);
        } else {
            let same_graph = |e: &MaterialMaps| match (&e.graph, &m.graph) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            };
            // A graph's numbers follow the flat values it falls back to; linked maps do not.
            let stale = materials.get(&object).is_none_or(|e| !same_graph(e) || e.linked != linked || (m.graph.is_some() && e.flat != flat));
            if stale && (materials.contains_key(&object) || materials.len() < MAX_TEXTURES) {
                let v = view_maps::material(source, true);
                let maps = upload(renderer, rs, &v.maps);
                let numbers = (v.base_color, v.roughness, v.metallic, v.emission);
                materials.insert(object, MaterialMaps { graph: m.graph.clone(), linked, flat, numbers, maps, used: f });
            }
        }
        match paint {
            Some(p) => {
                if paints.get(&object).is_none_or(|e| !Arc::ptr_eq(&e.paint, p) || e.flat != flat) {
                    let maps = upload(renderer, rs, &view_maps::paint(p, m, PAINT_VIEW_SIDE));
                    paints.insert(object, PaintMaps { paint: p.clone(), flat, maps, used: f });
                }
            }
            None => {
                paints.remove(&object);
            }
        }
        let material = materials.get_mut(&object);
        let painted = paints.get_mut(&object);
        let numbers = match &material {
            Some(e) if m.graph.is_some() => e.numbers,
            _ => ([m.base_color[0], m.base_color[1], m.base_color[2]], m.roughness, m.metallic, m.emission.map(|e| e * m.emission_strength)),
        };
        // Each slot: the painted map, else the material's.
        let pick = |i: usize| {
            painted
                .as_ref()
                .and_then(|e| e.maps.get(i))
                .and_then(Option::as_ref)
                .or_else(|| material.as_ref().and_then(|e| e.maps.get(i)).and_then(Option::as_ref))
        };
        let chosen: [Option<&GpuMap>; 5] = std::array::from_fn(pick);
        let key = TextureSetKey(chosen.map(|c| c.map_or(0, GpuMap::id)));
        let texture = if key == TextureSetKey::default() {
            sets.remove(&object);
            None
        } else {
            if sets.get(&object).is_none_or(|e| e.key != key) {
                let set = renderer.texture_set(&rs.device, chosen);
                sets.insert(object, SetEntry { key, set, used: f });
            } else if let Some(e) = sets.get_mut(&object) {
                e.used = f;
            }
            Some(object)
        };
        let mapped_base = chosen.get(Slot::BaseColor.index()).is_some_and(Option::is_some);
        let (base, roughness, metallic, emission) = numbers;
        if let Some(e) = material {
            e.used = f;
        }
        if let Some(e) = painted {
            e.used = f;
        }
        MaterialView {
            // A base-colour map stands for the whole colour, as in the path tracer.
            base_color: if mapped_base { [1.0; 4] } else { [base[0], base[1], base[2], m.base_color[3]] },
            roughness,
            metallic,
            emission,
            texture,
        }
    }

    /// Make sure the strands of hair object `key` at revision `rev` are uploaded, at least `wanted`
    /// of them (a prefix of the groom). `build` makes that many strands. Returns the share of the uploaded strands that `wanted` is, or `None` when there is
    /// nothing to draw.
    pub fn hair(&mut self, key: u64, rev: u64, wanted: usize, build: impl FnOnce(usize) -> Option<modelcraft_hair::HairCurves>) -> Option<f32> {
        let f = self.frame;
        let fresh = self.hairs.get(&key).is_none_or(|e| e.rev != rev || e.generated < wanted);
        if fresh {
            let curves = build(wanted)?;
            let gpu = GpuHair::new(&self.rs.device, curves.all_points(), curves.points_per_strand())?;
            self.hairs.insert(key, HairEntry { rev, generated: gpu.strands, gpu, used: f });
        }
        let e = self.hairs.get_mut(&key)?;
        e.used = f;
        Some((wanted as f32 / e.gpu.strands.max(1) as f32).min(1.0))
    }

    /// The target of a view, (re)created at this size, and its egui texture.
    pub fn target(&mut self, view: usize, size: [u32; 2]) -> Option<(&Target, egui::TextureId)> {
        let device = self.rs.device.clone();
        let stale = self.targets.get(&view).is_none_or(|(t, _)| t.size != size);
        if stale {
            let t = Target::new(&device, size);
            let mut r = self.rs.renderer.write();
            let id = match self.targets.get(&view) {
                Some((_, id)) => {
                    r.update_egui_texture_from_wgpu_texture(&device, &t.view, wgpu::FilterMode::Linear, *id);
                    *id
                }
                None => r.register_native_texture(&device, &t.view, wgpu::FilterMode::Linear),
            };
            drop(r);
            self.targets.insert(view, (t, id));
        }
        self.targets.get(&view).map(|(t, id)| (t, *id))
    }

    /// Upload (or reuse) an evaluated mesh. Keyed by the mesh's allocation, kept alive here so
    /// the key cannot be reused while cached.
    pub fn mesh(&mut self, m: &Arc<PolyMesh>) -> usize {
        let key = Arc::as_ptr(m) as usize;
        let f = self.frame;
        if let Some(e) = self.meshes.get_mut(&key) {
            e.2 = f;
            return key;
        }
        // A mesh not seen before: triangles, normals and the upload. A deforming mesh comes
        // through here every frame, so this is what playback of a skinned mesh pays.
        let t0 = std::time::Instant::now();
        let g = GpuMesh::new(&self.rs.device, &buffers::mesh_data(m));
        self.upload_ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.uploaded_vertices = m.vertex_count();
        self.meshes.insert(key, (m.clone(), g, f));
        key
    }

    /// Like [`GpuState::mesh`], with one normal per face (flat shading). The key is the mesh's
    /// plus one: allocations are aligned, so the two never collide.
    pub fn mesh_flat(&mut self, m: &Arc<PolyMesh>) -> usize {
        let key = (Arc::as_ptr(m) as usize) | 1;
        let f = self.frame;
        if let Some(e) = self.meshes.get_mut(&key) {
            e.2 = f;
            return key;
        }
        let g = GpuMesh::new(&self.rs.device, &buffers::flat_data(m));
        self.meshes.insert(key, (m.clone(), g, f));
        key
    }

    /// Draw the Smooth Cage `object` by GPU subdivision: returns the key of its refined mesh, or
    /// `None` when the GPU cannot take it (the caller draws the CPU's mesh). The stencils are
    /// built when the cage's topology or level count changes; otherwise a changed cage only
    /// uploads its points.
    pub fn subdivided(&mut self, object: u64, cage: &crate::gpu_cage::Cage) -> Option<usize> {
        let f = self.frame;
        let topo = crate::gpu_cage::topology_key(&cage.mesh, cage.levels);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        if self.cages.get(&object).is_none_or(|e| e.topo != topo) {
            // A new cage, or one whose faces, creases or levels changed: new stencils.
            self.cages.remove(&object);
            let (refined, s) = modelcraft_engine::ops::subdivide_stencil::stencils(&cage.mesh, cage.levels).ok()?;
            let table = StencilTable { offsets: &s.offsets, indices: &s.indices, weights: &s.weights, cage_points: s.cage_points };
            let gpu = GpuSubdivision::new(device, &refined, &table).ok()?;
            self.cages.insert(object, CageEntry { topo, change: None, gpu, used: f });
        }
        let entry = self.cages.get_mut(&object)?;
        if entry.change != Some(cage.change) {
            if !entry.gpu.update(device, queue, cage.mesh.positions()) {
                return None;
            }
            entry.change = Some(cage.change);
        }
        entry.used = f;
        Some(CAGE_KEY | object as usize)
    }

    /// Smooth Cages currently subdivided on the GPU (tests).
    #[cfg(test)]
    pub fn gpu_cages(&self) -> usize {
        self.cages.len()
    }

    /// The GPU's refined vertices of the Smooth Cage `object`, read back (tests).
    #[cfg(test)]
    pub fn cage_vertices(&self, object: u64) -> Option<Vec<modelcraft_render::MeshVertex>> {
        self.cages.get(&object)?.gpu.read_vertices(&self.rs.device, &self.rs.queue)
    }

    /// The look the next views are shaded with.
    pub fn set_look(&mut self, look: modelcraft_render::gpu::Look) {
        self.renderer.set_look(look);
    }

    /// Render a view into its target; returns the texture to show.
    pub fn draw(
        &mut self,
        view: usize,
        size: [u32; 2],
        view_proj: glam::Mat4,
        eye: glam::Vec3,
        clear: [f32; 4],
        specs: &[DrawSpec],
        lines: &[LineVertex],
        overlay: &[LineVertex],
        hair: &[HairSpec],
    ) -> Option<egui::TextureId> {
        self.target(view, size)?;
        let GpuState { renderer, targets, meshes, sculpt, hairs, sets, cages, rs, .. } = self;
        let (target, id) = targets.get(&view)?;
        let draws = specs
            .iter()
            .filter_map(|s| {
                let mesh = match s.key {
                    Some(k) if k & CAGE_KEY != 0 => cages.get(&((k & !CAGE_KEY) as u64)).map(|e| e.gpu.mesh()),
                    Some(k) => meshes.get(&k).map(|e| &e.1),
                    None => sculpt.as_ref().map(|x| &x.3),
                }?;
                Some(DrawItem {
                    mesh,
                    model: s.model,
                    color: s.color,
                    selected: s.selected,
                    show_mask: s.show_mask,
                    patch_tint: s.patch_tint,
                    uv_checker: s.uv_checker,
                    roughness: s.roughness,
                    metallic: s.metallic,
                    emission: s.emission,
                    texture: s.texture.and_then(|k| sets.get(&k).map(|e| &e.set)),
                })
            })
            .collect();
        let hair =
            hair.iter().filter_map(|h| hairs.get(&h.key).map(|e| HairDraw { hair: &e.gpu, model: h.model, color: h.color, fraction: h.fraction })).collect();
        renderer.render(&rs.device, &rs.queue, target, &Frame { view_proj, eye, clear, draws, lines, overlay, hair });
        Some(*id)
    }

    /// Bring the sculpt mesh up to date: a full upload when the session, its patches or what is
    /// hidden changed, otherwise only what changed.
    ///
    /// Live detail changes the triangles. Splits add vertices and triangles at the end; collapses
    /// and flips rewrite triangles in place. On the plain path (no patches shown, nothing hidden)
    /// triangle t sits at indices 3t..3t+3. So once the triangles have changed, the mesh is
    /// uploaded with room to grow, and later changes set the drawn counts and rewrite the ranges
    /// `take_dirty_triangles` and `take_dirty_chunks` report. When they do not fit (no room
    /// left, patches or hidden parts) it falls back to a full upload.
    pub fn sync_sculpt(&mut self, s: &mut SculptSession) {
        let t0 = std::time::Instant::now();
        let n = s.mesh.vertex_count();
        // The vertex count on the GPU before this update (vertices past it were never written).
        let prev = self.sculpt.as_ref().map_or(n, |(_, _, count, _)| *count);
        let dirty_tris = s.mesh.take_dirty_triangles();
        let same = self.sculpt.as_ref().is_some_and(|(id, step, _, _)| *id == s.id.0 && *step == s.step_id) && self.sculpt_view.0 == s.mesh.view_rev();
        let topology = self.sculpt.as_ref().is_some_and(|(_, _, count, _)| *count != n) || !dirty_tris.is_empty();
        let mut fresh = !same;
        let mut indices_written = 0usize;
        if same && topology {
            let plain = self.sculpt_view.1.is_empty() && sculpt_is_plain(&s.mesh);
            let tris = s.mesh.triangles();
            let indices = tris.len().saturating_mul(3);
            let queue = &self.rs.queue;
            fresh = match &mut self.sculpt {
                Some((_, _, count, g)) if fits_in_place(plain, n, indices, g.vertex_capacity(), g.index_capacity()) => {
                    let mut ok = g.set_counts(n, indices);
                    for (start, len) in &dirty_tris {
                        let (Some(idx), Some(first)) = (triangle_indices(tris, *start, *len), start.checked_mul(3)) else {
                            ok = false;
                            break;
                        };
                        if idx.is_empty() {
                            continue;
                        }
                        ok &= g.update_indices(queue, first, &idx);
                        indices_written += idx.len();
                    }
                    if ok {
                        *count = n;
                    }
                    !ok
                }
                _ => true,
            };
        }
        if fresh {
            let (indices, patch) = sculpt_view(&s.mesh);
            let mut data = buffers::shared_data(&s.mesh.positions, &s.mesh.normals, Some(&s.mesh.mask), &[]);
            for (v, p) in data.vertices.iter_mut().zip(&patch) {
                v.patch = *p;
            }
            data.indices = indices;
            // A mesh live detail is changing gets room to grow; any other stays exactly sized.
            let grow = topology || s.mesh.topology_changed();
            let g = grow
                .then(|| {
                    let (vcap, icap) = (modelcraft_render::gpu::grown_capacity(n), modelcraft_render::gpu::grown_capacity(data.indices.len()));
                    GpuMesh::with_capacity(&self.rs.device, &data, vcap, icap)
                })
                .flatten()
                .unwrap_or_else(|| GpuMesh::new(&self.rs.device, &data));
            let _ = s.mesh.take_dirty_chunks();
            self.sculpt = Some((s.id.0, s.step_id, n, g));
            self.sculpt_view = (s.mesh.view_rev(), patch);
            self.uploaded_vertices = n;
        } else if let Some((_, _, _, g)) = &self.sculpt {
            let mut total = 0;
            let patch = &self.sculpt_view.1;
            for (start, len) in vertex_ranges(s.mesh.take_dirty_chunks(), prev, n) {
                let verts: Vec<MeshVertex> = (start..start + len)
                    .map(|i| MeshVertex {
                        patch: patch.get(i).copied().unwrap_or(0.0),
                        ..buffers::vertex_at(&s.mesh.positions, &s.mesh.normals, Some(&s.mesh.mask), i)
                    })
                    .collect();
                g.update(&self.rs.queue, start, &verts);
                total += len;
            }
            if total == 0 && indices_written == 0 {
                return;
            }
            self.uploaded_vertices = total;
        }
        self.upload_ms = t0.elapsed().as_secs_f32() * 1000.0;
    }
}

/// The vertex ranges to upload after the sculpt mesh changed in place: the chunks it reports
/// dirty, plus every vertex appended since the last upload (`prev..n`) whether or not its chunk
/// was marked, clipped to `n`, sorted and merged. Without the appended range a new triangle could
/// draw a vertex that was never written (the buffer's filler at the origin).
fn vertex_ranges(mut ranges: Vec<(usize, usize)>, prev: usize, n: usize) -> Vec<(usize, usize)> {
    if n > prev {
        ranges.push((prev, n - prev));
    }
    let mut ranges: Vec<(usize, usize)> = ranges.into_iter().filter(|(s, l)| *l > 0 && *s < n).map(|(s, l)| (s, l.min(n - s))).collect();
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, l) in ranges {
        match out.last_mut() {
            Some((ps, pl)) if s <= ps.saturating_add(*pl) => *pl = (ps.saturating_add(*pl)).max(s.saturating_add(l)) - *ps,
            _ => out.push((s, l)),
        }
    }
    out
}

/// True when the sculpt mesh shows no patches and hides nothing: [`sculpt_view`] then lists
/// every triangle in order, triangle t at indices 3t..3t+3.
fn sculpt_is_plain(mesh: &modelcraft_engine::sculpt::SculptMesh) -> bool {
    mesh.hidden_triangles().is_empty() && mesh.triangle_patches().iter().all(|p| *p == 0)
}

/// Whether changed triangles can be written into the sculpt mesh already on the GPU: only on
/// the plain path, and only while `vertices` and `indices` fit the buffers.
fn fits_in_place(plain: bool, vertices: usize, indices: usize, vertex_capacity: usize, index_capacity: usize) -> bool {
    plain && vertices <= vertex_capacity && indices <= index_capacity
}

/// The indices of triangles `start..start + len` (cut to the triangles there are), for writing at
/// index 3 · `start`. None when the range overflows.
fn triangle_indices(tris: &[[u32; 3]], start: usize, len: usize) -> Option<Vec<u32>> {
    let end = start.checked_add(len)?.min(tris.len());
    Some(tris.get(start.min(end)..end)?.iter().flatten().copied().collect())
}

/// The index list of the visible triangles and the patch each vertex shows. The shader takes a
/// triangle's patch from its first vertex, so every triangle is turned to start at a vertex
/// that shows its patch; where three patches meet at three shared vertices one triangle may
/// show its neighbour's tint.
pub fn sculpt_view(mesh: &modelcraft_engine::sculpt::SculptMesh) -> (Vec<u32>, Vec<f32>) {
    let (tris, patches, hidden) = (mesh.triangles(), mesh.triangle_patches(), mesh.hidden_triangles());
    let plain = patches.iter().all(|p| *p == 0);
    if plain && hidden.is_empty() {
        return (tris.iter().flatten().copied().collect(), Vec::new());
    }
    let mut claim: Vec<Option<u32>> = vec![None; if plain { 0 } else { mesh.vertex_count() }];
    let mut indices = Vec::with_capacity(tris.len() * 3);
    for (t, tri) in tris.iter().enumerate() {
        if hidden.get(t).copied().unwrap_or(false) {
            continue;
        }
        // A slot live detail collapsed away draws nothing and claims no vertex's patch.
        if modelcraft_engine::sculpt::live::is_dead(tri) {
            indices.extend_from_slice(tri);
            continue;
        }
        let p = patches.get(t).copied().unwrap_or(0);
        let owned = |k: &usize| tri.get(*k).and_then(|v| claim.get(*v as usize)).copied().flatten() == Some(p);
        let free = |k: &usize| tri.get(*k).and_then(|v| claim.get(*v as usize)).is_some_and(|c| c.is_none());
        let k = (0..3).find(owned).or_else(|| (0..3).find(free)).unwrap_or(0);
        if let Some(c) = tri.get(k).and_then(|v| claim.get_mut(*v as usize))
            && c.is_none()
        {
            *c = Some(p);
        }
        indices.extend((0..3).filter_map(|j| tri.get((k + j) % 3).copied()));
    }
    (indices, claim.iter().map(|c| c.unwrap_or(0) as f32).collect())
}

/// One real GPU device at a time in the app's test binary. Tests that open a device (the
/// display-mode pictures, the GPU subdivision check) hold this from before the device is made
/// until after it is dropped: several devices made or dropped at once from one process have
/// crashed inside a vendor driver on a busy machine (a SIGSEGV that kills the whole test binary,
/// as `modelcraft-render`'s and craft-render-gpu's tests found too). Do not remove it to speed
/// the tests up.
#[cfg(test)]
pub(crate) fn gpu_test_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding it leaves it poisoned; the next one still takes its turn.
    TURN.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_engine::ops::primitives::Primitive;
    use modelcraft_engine::sculpt::SculptMesh;

    #[test]
    fn appended_vertices_are_uploaded_even_when_no_chunk_names_them() {
        // Nothing marked dirty, ten vertices appended: the new ones are written.
        assert_eq!(vertex_ranges(Vec::new(), 100, 110), vec![(100, 10)]);
        // Chunks that overlap or touch the appended range merge into one write.
        assert_eq!(vertex_ranges(vec![(64, 64)], 100, 140), vec![(64, 76)]);
        assert_eq!(vertex_ranges(vec![(0, 64), (64, 36)], 100, 120), vec![(0, 120)]);
        // Apart ranges stay apart and sorted; nothing reaches past the vertex count.
        assert_eq!(vertex_ranges(vec![(256, 64), (0, 64)], 300, 300), vec![(0, 64), (256, 44)]);
        assert_eq!(vertex_ranges(vec![(400, 64), (10, 0)], 300, 300), Vec::<(usize, usize)>::new());
        // A mesh that lost vertices uploads only what is left.
        assert_eq!(vertex_ranges(vec![(0, 64)], 100, 50), vec![(0, 50)]);
    }

    #[test]
    fn live_detail_changes_are_written_in_place_only_while_they_fit() {
        use modelcraft_engine::sculpt::{BrushKind, BrushSettings, Dab};
        let m = Primitive::default_of("round_cube").and_then(|p| p.build().ok()).unwrap();
        let mut s = SculptMesh::new(&m, None, None);
        // The round cube gives each side its own patch; with none the view is the plain one.
        assert!(!sculpt_is_plain(&s));
        assert!(s.set_face_patches(&vec![0; m.face_count()]));
        assert!(sculpt_is_plain(&s));
        let _ = s.take_dirty_triangles();
        let mut b = BrushSettings::new(BrushKind::Draw, 0.4);
        b.live_detail = Some(0.02);
        b.live_collapse = true;
        s.begin_stroke(b);
        s.dab(Dab { center: glam::Vec3::Y, view_dir: -glam::Vec3::Y, pressure: 1.0, grab_delta: glam::Vec3::ZERO, scale: 1.0 });
        let dirty = s.take_dirty_triangles();
        assert!(!dirty.is_empty(), "a split dab reports its triangles");
        // Every reported range, written at 3 · start, gives the same indices as a full upload.
        let (full, patch) = sculpt_view(&s);
        assert!(patch.is_empty());
        let mut patched = full.clone();
        for (start, len) in &dirty {
            let idx = triangle_indices(s.triangles(), *start, *len).unwrap();
            patched[start * 3..start * 3 + idx.len()].copy_from_slice(&idx);
        }
        assert_eq!(patched, full);
        // Ranges past the end are cut, overflowing ones refused.
        assert_eq!(triangle_indices(s.triangles(), s.triangle_count() + 5, 10), Some(Vec::new()));
        assert_eq!(triangle_indices(s.triangles(), usize::MAX, 2), None);
        // In place only on the plain path, within the room the buffers have.
        assert!(fits_in_place(true, 10, 30, 16, 48));
        assert!(!fits_in_place(true, 17, 30, 16, 48));
        assert!(!fits_in_place(true, 10, 49, 16, 48));
        assert!(!fits_in_place(false, 10, 30, 16, 48));
        let _ = s.end_stroke();
    }

    #[test]
    fn the_first_vertex_of_a_triangle_carries_its_patch() {
        let m = Primitive::default_of("cube").and_then(|p| p.build().ok()).unwrap();
        let mut s = SculptMesh::new(&m, None, None);
        assert!(s.set_face_patches(&vec![0; m.face_count()]));
        let (idx, patch) = sculpt_view(&s);
        assert_eq!(idx.len(), s.triangle_count() * 3);
        assert!(patch.is_empty(), "no patches: nothing to carry");
        let faces: Vec<u32> = (0..m.face_count() as u32).collect();
        assert!(s.set_face_patches(&faces));
        let mut hidden = vec![false; m.face_count()];
        hidden[0] = true;
        assert!(s.set_face_hidden(&hidden));
        let (idx, patch) = sculpt_view(&s);
        let shown: Vec<usize> = (0..s.triangle_count()).filter(|t| !s.hidden_triangles()[*t]).collect();
        assert_eq!(idx.len(), shown.len() * 3);
        let mut right = 0;
        for (k, t) in shown.iter().enumerate() {
            let tri = s.triangles()[*t];
            let got = [idx[k * 3], idx[k * 3 + 1], idx[k * 3 + 2]];
            assert!((0..3).any(|r| (0..3).all(|j| got[j] == tri[(r + j) % 3])), "the triangle is only turned, never flipped");
            if patch[got[0] as usize] == s.triangle_patches()[*t] as f32 {
                right += 1;
            }
        }
        // A cube's eight corners are each shared by three patches, so not every triangle can
        // find a corner of its own; most do.
        assert!(right * 3 >= shown.len() * 2, "{right} of {}", shown.len());
    }
}
