# Architecture

ModelCraft is a Cargo workspace of UI-free core crates with the app on top.

| Layer | Crate | What it holds | Depends on |
|---|---|---|---|
| L0 | `modelcraft-anim` | Keyed curves (stepped, linear, Bézier with automatic clamped tangents and weighted handles), extrapolation, baking, the scene clock and playback | glam |
| L0 | `modelcraft-sim` | The simulation kernel: a fixed-step solver loop with substeps (`Solver`, `bake`), the bounded `FrameCache` that plays back by scene frame and converts to a `.mcpc` point cache, seeded `Rng`, cancel and progress hooks, the simulation object's settings, rigid bodies and joints | glam, rapier3d |
| L0 | `modelcraft-spline` | Splines: segments of linear, Bézier (with handle modes) or uniform cubic B-spline knots, open or closed; exact evaluation as cubic pieces, fixed / uniform-length / adaptive tessellation with a point budget, point editing (handles, knot insertion that keeps the shape, nearest point) and a move/line/curve/close `PathBuilder` (for glyph outlines). The shared spline type: 3D text and any other outline source build a `Spline` | glam |
| L1 | `modelcraft-nurbs` | NURBS: rational B-spline curves and surfaces (degree, knots, weighted control points), points and first derivatives, knot insertion that keeps the shape, exact circles, extrude, revolve, loft (degree elevation and compatible sections, skinning through them), planar (star-shaped closed outlines), birail, interpolation through points, closest points and projection onto a surface (along a direction or to the nearest points) with curves on surfaces, and rebuilding a surface to a chosen degree and control-point count (tensor interpolation), and a rolling-ball fillet between two intersecting surfaces (the ball centres traced by Newton, exact circular cross-sections), tolerance-driven tessellation to a `PolyMesh` with seams and poles joined; validated on creation and capped in size. No reusable NURBS kernel exists in craft-libs yet: a candidate to share there | glam, modelcraft-mesh |
| L0 | `modelcraft-mesh` | `PolyMesh`: validated half-edge mesh, per-corner UVs, patches, polygon-list (de)serialisation | glam |
| L1 | `modelcraft-ops` | Parametric primitives, polygon edits (extrude, inset, bevel, loop cut, merge, weld, delete, move, flip, triangulate), smooth-cage subdivision, deformers | mesh |
| L1 | `modelcraft-uv` | Seams, islands, automatic cuts into discs, LSCM unwrap with pins (sparse Cholesky, nested dissection; conjugate gradients as fallback), island layout, distortion measures | mesh |
| L1 | `modelcraft-uvpack` | UV island packing (MaxRects with a work bound and a linear shelf fallback, margin, rotation, even texel density) and planar, box, cylindrical, spherical and camera projections | mesh |
| L1 | `modelcraft-hair` | Guide curves grown from a surface (density and length maps, seeded), render hairs interpolated from the guides (barycentric or nearest-k blend, clump, frizz, width taper), hard caps on counts and memory | mesh, rayon |
| L1 | `modelcraft-sculpt` | `SculptMesh` (flat arrays, CSR adjacency, BVH), brushes, falloff, stamps, symmetry, masks, dirty chunks, stroke undo and replay | mesh |
| L1 | `opengrid` | The grid kernel of the effect engines: a headless wgpu context with checked compute kernels, grids with a ghost border and cell kinds, and a multigrid pressure solver on the CPU and as WGSL | wgpu |
| L2 | `opensmoke`, `openfire` | The GPU gas solver (staggered grid, corrected advection with reflection, buoyancy, swirl, turbulence, obstacles) and its combustion stage with black-body colour | opengrid |
| L2 | `openwater` | A GPU liquid (affine particle-in-cell on the same pressure solver), a particle surface mesher, and a spectral ocean surface on the CPU | opengrid, rayon |
| L1 | `openflora` | A procedural plant generator: self-organising woody growth, palms, grasses and ferns, as wood meshes and leaf instances | glam |
| L2 | `modelcraft-scene` | Objects, hierarchy, transforms, materials, history steps, the `Evaluator` (dependency graph with per-step caches), picking | mesh, ops |
| L3 | `modelcraft-formats` | `.modelcraft` project (craft-zip + blobs), crash journal, glTF/GLB/OBJ/STL/PLY through craft-mesh, UV layout pictures (SVG, PNG) | scene, craft-mesh, craft-zip, craft-atomic |
| L4 | `modelcraft-engine` | `Document`, `Command`, undo (memory-bounded), journaling, sculpt session, export | all above |
| L1 | `craft-render-bvh` | Binned-SAH BVH (parallel build) or PLOC build, flat GPU-ready nodes, compressed 8-wide form, closest-hit and any-hit triangle queries, hair curves as round cones (`curves`) | glam, rayon |
| L1 | `craft-render-denoise` | Denoising without trained models: the spatiotemporal variance-guided filter and a first-order regression filter, steered by albedo, normal, depth and variance | rayon |
| L1 | `craft-render-guide` | Learned sampling: a hash grid over space holding a radiance cache and a directional distribution of incoming light per cell, recorded lock-free and deterministically | glam, rayon |
| L2 | `craft-render-core` | The path tracer's CPU reference: scene description, cameras, sampling, the surface model, lights, the integrator (plain, guided with adaptive roulette and splitting, and with resampled direct lighting), the fibre scattering model and curve sets for hair (`hair`), participating media for smoke, fog and fire (`medium`, with black-body colours in `spectrum`), the progressive film | craft-render-bvh, craft-render-guide, craft-render-denoise |
| L3 | `craft-render-substances` | Measured optical constants of real substances (metals, glasses, crystals, liquids, plastics, translucent materials, water, air) turned into engine materials and media; the diffusion profile and separable kernel for subsurface light | craft-render-core |
| L3 | `craft-render-farm` | One picture rendered by several machines: the wire protocol, a node's serve loop and the coordinator that hands out sample ranges and adds the films up ([render-engine.md](render-engine.md)) | craft-render-core |
| L3 | `craft-render-gpu` | The same path tracer as a wgpu compute pipeline (software BVH traversal, binary or 8-wide; optionally hardware ray queries); capabilities from the created device | craft-render-core, wgpu |
| L4 | `modelcraft-render` | Camera, CPU vertex data, wgpu pipelines (MSAA offscreen target, mesh/line/overlay passes, readback); `trace`: the scene graph exported to the path tracer | mesh, scene, craft-render-*, wgpu |
| L5 | `modelcraft-script` | Sandboxed Rhai engine over the command registry: scene and mesh API, undo groups, permissions and limits (see [scripting.md](scripting.md)) | engine, rhai |
| L5 | `modelcraft` (app) | egui UI: viewport, gizmos, panels, workspaces, palette, i18n, kittest tests | engine, render, egui/eframe |
| L5 | `modelcraft-cli` | Batch commands, scripts, JSON-lines control channel, benchmarks | engine, render, script |

`cargo xtask layers` fails if any L0–L4 crate depends on egui, eframe, winit or rfd.

## Data model

- **Mesh**: built only through `PolyMesh::build(positions, polygons)`, which repairs (drops degenerate
  faces, flips inconsistent ones, detaches faces on edges used three times) and then validates every
  half-edge invariant. Operations read adjacency, write a polygon list and rebuild: topology is
  valid after every operation by construction.
- **Scene**: a flat list of objects in tree order. A mesh object = source (primitive parameters or a
  stored mesh) + steps (`StepOp`). A smooth cage subdivides its first mesh child; deformer children
  bend their parent. Revisions come from one process-wide counter.
- **Splines**: a spline is an object (`ObjectKind::Spline`) with no mesh: a primitive's numbers or
  edited points (`modelcraft_spline::Spline`), and a tessellation mode; the evaluator caches the
  tessellated curve per object (`Evaluator::spline`). A spline generator
  (`ObjectKind::SplineGenerator`: extrude, revolve, loft, sweep, in `modelcraft_ops::spline_gen`)
  shows a mesh built from the splines inside it; its cache key covers its children, so moving a
  point re-evaluates it, and it nests inside arrays, symmetries and other generators like a mesh.
- **Evaluation**: `Evaluator::steps_output` caches the output of every step; when an object changes it
  compares the new step list with the cached one and re-runs only from the first difference. Final
  meshes (with deformers and cages) are cached by a combined revision of the subtree. A step whose
  selection no longer fits is skipped and reported (`StepError`).
- **Animation**: `Scene::anim` holds tracks (object + attribute path + curve), the time settings
  and the current frame. Every number an object stores is an attribute with a dotted path
  (`modelcraft_scene::attr`): the transform has fast paths, everything else is reached through the
  part's saved form, so a new parameter is keyable without animation code. The scene always holds
  the pose of the current frame: `Scene::set_frame` writes the curve values into the objects and
  bumps the revision only of objects whose values changed, so the evaluator re-runs exactly what
  the frame touched. Going to a frame is not an undo step and is journaled lazily (before the next
  command). Auto-key compares the scene before and after a command and keys what changed.
  Tracks live in layers: the base, then layers that add to or replace the value below by a weight
  (`Animation::value_at`); key commands work in the active layer.
- **Rigging**: a joint is an object (`ObjectKind::Joint`), so the tree, the gizmo, keys and layers
  work on it unchanged. A skin (`ObjectKind::Skin`) is a child of a mesh, like a deformer: it
  holds the joints, their inverse bind matrices and the per-point weights, and runs after the
  deformers. The evaluator's cache key for a mesh with a skin also hashes its joints' world
  matrices (`rig::pose_key`), so moving a joint re-runs the skin and nothing else. The maths
  (weights, linear blend, dual quaternions, heat weights, aiming and mirroring joints) is in
  `modelcraft-anim`, free of the scene.
- **Deformer stack**: blend shapes, lattices and clusters are one object kind
  (`ObjectKind::PointDeformer`, `modelcraft_scene::point_deform`), children of the mesh like a
  skin. `rig::apply_stack` runs them and the skins in child order on the mesh's points, after the
  parametric deformers; `Scene::move_in_stack` reorders them. Weights and control points are
  attributes (`target.<i>.weight`, `point.<i>.x`), so they are keyed like everything else. The
  maths (morph with in-betweens, free-form deformation, clusters) is in `modelcraft-anim::deform`.
- **Constraints**: `Scene::constraints` holds constraints, IK, driven keys and formulas
  (`modelcraft_scene::constraint`). Each names what it reads and writes (object and channel);
  `Scene::solve_constraints` sorts them topologically (a reader after its writers), skips and
  reports the ones in a cycle, and writes the results into the objects, after every command and
  frame change. The transform an object has without its constraints is kept beside it, and every
  solve starts from those, so weights and the IK/FK blend never accumulate and switching a
  constraint off restores the object. The solvers (two-bone, FABRIK, CCD) and the formula
  language are in `modelcraft-anim`.
- **Simulation**: a simulation is an object (`ObjectKind::Sim`) under the mesh it drives, holding its
  timing, seed and the `FrameCache` its last bake produced. The evaluator shows the cached points
  of the scene's current frame after the mesh's history, deformers and skin
  (`modelcraft_scene::sim`), and the mesh's cache key then also hashes the current frame, so
  scrubbing or playing never runs a solver: it only samples the cache (linear between frames, the
  first or last frame held outside it). Baking runs a `Solver` over the frame range on fixed steps
  from a seed, so a run is repeatable bit for bit; frame count, substeps, steps, points and cache
  bytes are all capped, and a bake can be cancelled between frames. The cache is saved in the
  project as a `.mcpc` blob, not in the JSON. A bake is three parts (`modelcraft_engine::sim_bake`):
  `prepare` reads the scene into plain data, `BakeJob::run` simulates (on any thread, with progress
  and cancelling), and the `bake` command stores the result as caches in one undo step. Rigid
  bodies are one world: baking any rigid body bakes all of them together, and each active body's
  cache is its mesh's points in the mesh's own space. Their dynamics run on Rapier 0.36
  (Apache-2.0, pure Rust; chosen over an own impulse solver for its convex hull, triangle-mesh
  and joint support, sleeping and continuous collision detection) built without threads and with
  `enhanced-determinism`, so a bake repeats bit for bit; the cloth and particle solvers are our own.
  Cloth is XPBD (Macklin, Müller and Chentanez 2016, with the small-steps idea of 2019): stretch on
  every edge, shear on quad diagonals, the dihedral bending constraint of Müller et al. 2007,
  stiffness given as a natural frequency so a setting means the same on a coarse and a fine mesh,
  vertex-versus-triangle collisions with continuous crossing tests, friction and the collider's own
  motion, optional self collision by a spatial hash, wind with turbulence from a seeded value noise.
  Particles are a fixed pool: slots fill in ascending order from one seeded generator, a slot is a
  cache point (NaN when dead), forces and swept triangle collisions run per substep, and the system
  evaluates to `Instances`, the clone generator's own type, so the viewport, the export and the
  path tracer draw it through the paths clones already use.
- **Sculpt**: entering sculpting adds (or reuses) a `Sculpt` step holding positions and mask for every
  vertex of its input. The session works on a `SculptMesh` and syncs back into the step on save,
  export, workspace change or any scene command.
- **Commands**: `Command` (serde, `"cmd"` tag) is the only way to change a document. Each run records
  undo (scene snapshots sharing meshes through `Arc`, or sparse stroke deltas) and writes the journal.

## Rendering

The viewport renders into an offscreen 4× MSAA colour + depth target with wgpu 30 (the version
egui-wgpu uses in the suite's fork) and shows the resolved texture as an egui image; each of the four
views has its own target. Evaluated meshes are uploaded once and cached by allocation; the sculpt mesh
is uploaded once per session and then patched per 4096-vertex chunk. Without a wgpu device the
viewport paints a bounded wireframe with the egui painter (also used by the UI tests).

## Path tracing

The `craft-render-*` crates know nothing about ModelCraft: they take triangles, materials, lights
and a camera, and could move to craft-libs under RFC-0032 as they are. `craft-render-core` is the
reference; every algorithm in it names the paper or specification it comes from, and no other
renderer's code was read. `craft-render-gpu` runs the same sample sequence and estimator in one
WGSL compute kernel over the same BVH bytes, so the two converge to the same image (tested).
`modelcraft-render::trace` is the only ModelCraft-specific part: it evaluates the visible surfaces,
bakes world transforms, converts the material and adds lighting (the scene graph has no light
objects yet). The Render View (`apps/modelcraft/src/render_view.rs`) and `modelcraft-cli render`
are thin callers; the render itself runs on a worker thread.

The kernel asks for rays through two functions, `trace_closest` and `trace_any`; today both are
BVH traversal in the shader, which is the default and the reference. A hardware ray-query backend
is planned behind the same two functions: off by default behind a cargo feature (`hw-ray-query`)
and a runtime setting, its one `unsafe` call (wgpu's experimental-features constructor) confined
to a module of its own and named as an exception in AGENTS.md when it lands, with a test that
compares it against the software traversal and an automatic fall-back. It is not implemented yet.

## Shared libraries and gaps (house rule 16)

Used from craft-libs at `0649a07`: `craft-mesh` (readers/writers), `craft-zip`, `craft-atomic`,
`craft-image-codecs` (screenshots), `craft-i18n`, `craft-fonts-build`, `craft-keymap` (catalog,
dispatch, the shared Keyboard Shortcuts dialog), `craft-settings` (preferences: navigation, recent
files, snapping, shortcut overrides), and `craft-svg` in xtask (icons).

Crash recovery is ModelCraft's own command journal (`modelcraft-formats::journal` plus
`Document::recover`), because it replays engine commands, sculpt strokes included. BoardCraft has an
app-local snapshot autosave; the two are candidates for one shared recovery crate in craft-libs
(see the sibling apps' shared plan), not to be copied between apps.

Gaps found, to raise in craft-libs rather than copy:
- `craft-mesh` ignores glTF `extras` and writes GLB only (no `.gltf` JSON); it cannot carry quads.
- `craft-mesh` has no skins, morph targets or animations: its glTF reader drops them and its
  writer cannot emit them. Until it can, `crates/craft-gltf-anim` carries them: a plain document
  model (nodes, one triangle list per mesh with up to four joints per vertex and position morph
  targets, skins, clips with translation / rotation / scale / weights channels, PBR factors), a
  GLB writer and a GLB / `.gltf` reader with limits. It depends on serde_json and thiserror only
  (no app type, no maths crate: plain arrays in glTF's conventions), follows craft-mesh's error
  and `Limits` shape, and is meant to move to craft-libs, as a module of craft-mesh or beside
  it. `modelcraft-formats::gltf_rig` maps it to and from the scene. Not opened upstream yet.
- `craft-mesh` reads Alembic at the first sample and does not write it. `crates/craft-abc` writes
  and reads Ogawa archives with every time sample (`Xform` matrices, `PolyMesh` points, UVs and
  normals), clean-room from the public Ogawa description; it depends on thiserror only, follows
  craft-mesh's error and `Limits` shape, and is meant to move to craft-libs.
  `modelcraft-formats::abc_write` maps export items to it.
- No shared GPU crate on main yet (RFC-0022 / craft-libs #663): the viewport uses wgpu directly
  behind `modelcraft-render`, with a CPU fallback, ready to move to `craft-gpu`. `craft-render-gpu`
  follows the RFC's rules too (capabilities from the created device, no adapter is a defined
  answer, its tests run on a real backend including a software one) and has one place,
  `GpuContext`, to swap for `craft-gpu`.
- No shared BVH on main (craft-libs #1233 `craft-mesh-ops` proposes one behind a feature):
  `craft-render-bvh` is written to be offered there; the sculpt BVH in `modelcraft-sculpt` stays
  separate because it refits under moving vertices.
- No shared mesh-processing crate on main (craft-libs #1233 `craft-mesh-ops` is open): ModelCraft's
  half-edge mesh, subdivision and validated polygon operations are candidates to contribute there,
  next to its tangents, UV unwrap and BVH. Its `OrbitCamera` and ours should converge.
- `craft-materialx` reads MaterialX (OpenPBR, Standard Surface, glTF PBR) and is used by
  `modelcraft-formats::materialx`, but its writer (`write_open_pbr`) writes texture inputs only:
  a material's own numbers (base colour, metalness, roughness, coat…) cannot be written, so
  ModelCraft does not export MaterialX yet. API gap to raise there: constant inputs in the writer.
- RFC-0032 (`craft-pbr`, `craft-raster3d`): ModelCraft can be the second consumer for headless
  renders, thumbnails and the no-GPU fallback. Our material is the glTF metallic-roughness core it
  names.

Checked for animation (house rule 16): `craft-timeline` is editorial interchange (EDL, FCPXML,
OTIO); it carries keyframes as data (`model::Keyframe`) but has no curve evaluation, tangent rules
or key editing. `craft-anicraft-format` is the file envelope only: AniCraft's document, keys
included, stays in the app, and there is no shared EffectCraft crate. So the curve kernel is
`modelcraft-anim`, which depends only on glam and serde and can move to craft-libs as the shared
one (API gap to raise there: curve evaluation and editing behind `craft-timeline`'s key model).

Not used yet but planned: `craft-ui` docking, `craft-control` and `craft-mcp-server`.

## The one `unsafe` exception: hardware ray queries

The workspace forbids `unsafe`. wgpu 30 exposes GPU ray queries only as an experimental feature, and
turning any experimental feature on needs `wgpu::ExperimentalFeatures::enabled()`, an `unsafe fn` whose
whole contract is that the caller accepts that wgpu's experimental APIs may still hold bugs. With the
user's approval this is allowed in exactly one place, as an option:

- It is compiled only with the cargo feature `hw-ray-query` of `craft-render-gpu` (forwarded by
  `modelcraft-render` and `modelcraft-cli`), which is off by default, and used only when a render asks for it
  (`GpuOptions::hardware_rays`, `--hardware-rays`), also off by default. The default build and CI contain no
  `unsafe`: without the feature the crate keeps `#![forbid(unsafe_code)]`.
- The call lives in one function of `crates/craft-render-gpu/src/hw.rs` with `#[allow(unsafe_code)]` and a
  `// SAFETY:` comment. It is the only `#[allow(unsafe_code)]` in the crate (the crate's lint is `deny`
  instead of `forbid` so that the one allowance can exist; the attribute in `lib.rs` restores `forbid` when
  the feature is off).
- The backend answers the same two queries as the software traversal (`trace_closest` and `trace_any`, the
  functions `intersect` of `bvh_binary.wgsl`, `bvh_wide.wgsl` and `bvh_rayquery.wgsl`), over the same triangles
  in the same slot order. A scene with cut-outs, one too large for the device, a device without the feature or
  an acceleration structure that fails to build all fall back to software tracing with a log line.
- A test (`hw_tests.rs`) compares hardware and software results on fixed rays and skips, with a message, on a
  machine without ray-query support.
