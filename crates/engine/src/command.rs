//! The command set. `cmd` is the tag in JSON: `{"cmd":"add_primitive","kind":"cube"}`.

use modelcraft_ops::deform::Deformer;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{Array, Cloner, Field, Material, Modifier, ObjectId, StepOp, Transform};
use modelcraft_sculpt::Stroke;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskOp {
    Clear,
    Fill,
    Invert,
    /// Mask the patch of a triangle.
    Patch {
        triangle: u32,
    },
    /// Soften the mask's edge.
    Blur,
    /// Harden the mask's edge.
    Sharpen,
    /// Widen the mask by one ring of vertices.
    Grow,
    /// Narrow the mask by one ring of vertices.
    Shrink,
    /// Mask the hollows of the surface.
    Hollows,
    /// Mask the ridges and bumps of the surface.
    Ridges,
    /// Mask what the sky cannot reach: folds, holes and where parts meet.
    Occlusion,
}

/// Step between detail levels (each level up subdivides once and keeps the sculpted detail).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailOp {
    Up,
    Down,
    /// Keep the level shown as the mesh being sculpted and drop the others (live detail needs
    /// one level). JSON `"flatten"`.
    Flatten,
    /// Find the lower levels under a dense mesh of quads that came from subdividing: the mesh
    /// becomes the top level, the coarse ones below it (see `modelcraft_sculpt::reconstruct`).
    Reconstruct,
}

/// The morph target of the mesh being sculpted: the shape the Restore brush brings it back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MorphOp {
    /// Keep the current shape as the target.
    Store,
    /// Forget the target.
    Clear,
    /// Swap the current shape and the target.
    Switch,
}

/// Edit the shape layers of a sculpt layer (named offsets, each blended with its own strength).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeOp {
    /// Add an empty shape layer and make it the one strokes are recorded into.
    Add {
        #[serde(default)]
        name: Option<String>,
    },
    /// Remove a shape layer and what it added.
    Remove {
        index: u32,
    },
    /// Remove a shape layer but keep what it added, at its current strength.
    Merge {
        index: u32,
    },
    /// Blend strength, -1..1.
    Strength {
        index: u32,
        strength: f32,
    },
    /// Record strokes into this shape layer (null: into the base sculpt).
    Select {
        index: Option<u32>,
    },
    Rename {
        index: u32,
        name: String,
    },
}

// `Stage` carries the whole render settings (see `StageCommand`).
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Add a parametric primitive (`cube`, `plane`, `sphere`, `round_cube`, `cylinder`, `cone`, `torus`, `disc`, `polygon`, `tube`, `capsule`, `pyramid`, `tetrahedron`, `octahedron`, `dodecahedron`, `icosahedron`, `landscape`).
    AddPrimitive {
        kind: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        parent: Option<ObjectId>,
    },
    /// Add an empty group.
    AddGroup {
        #[serde(default)]
        name: Option<String>,
    },
    /// Add a smooth cage generator; the given object becomes its input.
    AddSmoothCage {
        #[serde(default)]
        input: Option<ObjectId>,
        #[serde(default = "two")]
        levels: u32,
    },
    /// Add an array generator (`linear`, `radial`): real copies of the input joined into one mesh.
    AddArray {
        kind: String,
        #[serde(default)]
        input: Option<ObjectId>,
    },
    /// Add a clone generator (`linear`, `radial`, `grid`, `scatter`, `surface`, `vertices`). The
    /// given object becomes the source it clones; without one, a small cube is made.
    AddCloner {
        kind: String,
        #[serde(default)]
        input: Option<ObjectId>,
    },
    /// Add a symmetry generator: the input mirrored across a plane through its origin.
    AddSymmetry {
        #[serde(default)]
        input: Option<ObjectId>,
        #[serde(default = "default_axis")]
        axis: u32,
    },
    /// Add a deformer (`bend`, `twist`, `taper`, `ripple`, `round`, … `formula`) under a mesh.
    AddDeformer {
        kind: String,
        target: ObjectId,
    },
    /// Add a clone modifier (`plain`, `random`, `noise`, `step`, `delay`, `target`, `formula`) inside a clone
    /// generator.
    AddCloneModifier {
        kind: String,
        cloner: ObjectId,
    },
    /// Add a falloff field (`sphere`, `box`, `linear`, `noise`) inside a deformer or a clone
    /// modifier; it then acts only where the field is.
    AddField {
        kind: String,
        target: ObjectId,
    },
    Delete {
        ids: Vec<ObjectId>,
    },
    Duplicate {
        id: ObjectId,
    },
    Rename {
        id: ObjectId,
        name: String,
    },
    Reparent {
        id: ObjectId,
        parent: Option<ObjectId>,
    },
    /// Move an object under `parent` (`None`: the top level) at `index` among that parent's
    /// children, counted without the object itself; past the last child puts it last. The scene
    /// tree's drops between rows and its Move Up, Move Down, Move Out and Move Under Previous.
    PlaceInTree {
        id: ObjectId,
        parent: Option<ObjectId>,
        index: usize,
    },
    SetTransform {
        id: ObjectId,
        transform: Transform,
    },
    SetVisible {
        id: ObjectId,
        visible: bool,
    },
    SetMaterial {
        id: ObjectId,
        material: Material,
    },
    SetPrimitive {
        id: ObjectId,
        primitive: Primitive,
    },
    SetCageLevels {
        id: ObjectId,
        levels: u32,
    },
    /// Give a smooth cage its own subdivision levels for final renders (none: the viewport's).
    SetCageRenderLevels {
        id: ObjectId,
        #[serde(default)]
        levels: Option<u32>,
    },
    SetDeformer {
        id: ObjectId,
        deformer: Deformer,
        /// The box the deformer works over (unchanged when left out).
        #[serde(default)]
        limits: Option<modelcraft_ops::deform::Limits>,
        /// The object a shrink-wrap pulls onto (unchanged when left out).
        #[serde(default)]
        target: Option<ObjectId>,
        /// Take the target away.
        #[serde(default)]
        clear_target: bool,
    },
    /// Bind a wrap deformer to its target as both are now: each point of the mesh keeps where it
    /// sits from the target surface from then on.
    BindWrap {
        id: ObjectId,
    },
    /// Paint, fill, set, invert, smooth or clear a deformer's per-point weights
    /// ([`crate::deformer_weights`]).
    DeformerWeights {
        id: ObjectId,
        #[serde(flatten)]
        op: crate::deformer_weights::WeightsOp,
    },
    SetArray {
        id: ObjectId,
        array: Array,
    },
    SetSymmetry {
        id: ObjectId,
        axis: u32,
        #[serde(default)]
        weld: f32,
    },
    /// Change a falloff field's shape, remap curve and blend mode.
    SetField {
        id: ObjectId,
        field: Field,
    },
    /// Change a clone modifier's mode and channels, and the object its `target` mode points at.
    SetCloneModifier {
        id: ObjectId,
        modifier: Modifier,
        #[serde(default)]
        target: Option<ObjectId>,
    },
    /// Change a clone generator's layout and seed, and the target object of the surface and
    /// vertices layouts.
    SetCloner {
        id: ObjectId,
        cloner: Cloner,
        #[serde(default)]
        target: Option<ObjectId>,
    },
    /// Append a build-history step to a mesh object.
    AddStep {
        id: ObjectId,
        op: StepOp,
    },
    /// A boolean on the selected `faces` of mesh `id`, as one history step: without `cutter` the
    /// selected faces act on the rest of the mesh; with `cutter` (another object, placed where it
    /// is in the world) that object acts on the selected faces. `mode` is union, difference,
    /// intersect or slice (both sides, as separate shells); `caps` (default on) closes the cut
    /// with the cutting faces. An open cutter stands for the side its normals point to. A
    /// boolean that cannot be made is refused and adds nothing; the outcome's `edges` are the
    /// new edges along the cut.
    BooleanFaces {
        id: ObjectId,
        faces: Vec<u32>,
        #[serde(default)]
        mode: modelcraft_ops::boolean::CutOp,
        #[serde(default = "yes")]
        caps: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutter: Option<ObjectId>,
    },
    /// Change a step's parameters (its selection or amounts).
    SetStep {
        id: ObjectId,
        index: usize,
        op: StepOp,
    },
    EnableStep {
        id: ObjectId,
        index: usize,
        enabled: bool,
    },
    RemoveStep {
        id: ObjectId,
        index: usize,
    },
    /// Bake the history into the source mesh.
    Collapse {
        id: ObjectId,
    },
    /// Replace a generator (generator, spline generator, array, symmetry, smooth cage or clone
    /// generator) with a mesh object of what it shows. The inputs it used are removed; its
    /// other children, name, transform and material stay.
    BakeToMesh {
        id: ObjectId,
    },
    /// Protect objects from edits (or allow them again).
    SetLocked {
        ids: Vec<ObjectId>,
        locked: bool,
    },
    /// Show objects for reference only: drawn, not picked in the viewport.
    SetTemplate {
        ids: Vec<ObjectId>,
        template: bool,
    },
    /// Remember a selection under a name.
    AddSelectionSet {
        name: String,
        ids: Vec<ObjectId>,
    },
    RemoveSelectionSet {
        index: usize,
    },
    /// Add an imported sculpt stamp picture to the document: `side * side` grey values (0..255,
    /// row by row from the top). Strokes name it by its id (`Stamp::Picture`), a hash of the
    /// values; adding the same picture again only renames it.
    AddStampPicture {
        name: String,
        side: u32,
        pixels: Vec<u8>,
    },
    /// Remove the imported stamp picture with this id (strokes that name it keep their result).
    RemoveStampPicture {
        id: u32,
    },
    /// Import a glTF/GLB/OBJ/STL/PLY file as new objects.
    Import {
        path: String,
        /// The file's up axis (`auto`: what the file says, FBX only; else Y).
        #[serde(default, skip_serializing_if = "is_auto")]
        up: modelcraft_formats::exchange::Up,
        /// Metres per file unit (`None`: what the file says, FBX only; else 1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
    },
    /// Start sculpting a mesh object (adds a sculpt layer if its last step is not one).
    BeginSculpt {
        id: ObjectId,
    },
    EndSculpt,
    SculptStroke {
        id: ObjectId,
        stroke: Stroke,
    },
    SculptMask {
        id: ObjectId,
        op: MaskOp,
    },
    SculptDetail {
        id: ObjectId,
        op: DetailOp,
    },
    SculptShape {
        id: ObjectId,
        op: ShapeOp,
    },
    /// Store, clear or switch the morph target of the mesh being sculpted.
    SculptMorph {
        id: ObjectId,
        op: MorphOp,
    },
    /// Make patches on the mesh being sculpted.
    SculptGroups {
        id: ObjectId,
        op: crate::groups::GroupOp,
    },
    /// Hide and show faces of the mesh being sculpted.
    SculptVisibility {
        id: ObjectId,
        op: crate::groups::VisibilityOp,
    },
    /// Mask or hide what lies inside a rectangle or lasso drawn on the screen.
    SculptRegion {
        id: ObjectId,
        region: modelcraft_sculpt::ScreenRegion,
        action: crate::groups::RegionAction,
    },
    /// Move everything on the normal's side of a plane onto the plane (object space).
    SculptClip {
        id: ObjectId,
        point: glam::Vec3,
        normal: glam::Vec3,
    },
    /// Make a new object from the masked faces, thickened into a closed shell.
    SculptExtract {
        id: ObjectId,
        thickness: f32,
    },
    /// Rebuild the surface of `id` (as evaluated, sculpting included) as a new mesh object of
    /// quads whose edge loops follow its shape, its creases (edges bending more than
    /// `crease_angle` degrees, or marked hard), its borders and the guide edges `guides` (edge
    /// numbers of the evaluated mesh). It aims for `target_faces` faces, or for edges of
    /// `edge_length` when `target_faces` is 0; `symmetry` makes the result mirror-symmetric across
    /// the object's X = 0 plane. `density` scales the edge length by region (from the sculpt
    /// mask, the vertex colours' lightness or one weight a vertex), and the curves of the spline
    /// objects `guide_splines`, projected onto the surface, become edge loops too. The source
    /// stays as it is. See [`crate::quad_remesh`].
    QuadRemesh {
        id: ObjectId,
        #[serde(default = "default_quad_faces")]
        target_faces: u32,
        #[serde(default)]
        edge_length: f32,
        #[serde(default = "default_quad_crease")]
        crease_angle: f32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        guides: Vec<u32>,
        #[serde(default)]
        symmetry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        density: Option<modelcraft_ops::quad_remesh::DensitySpec>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        guide_splines: Vec<ObjectId>,
    },
    /// Extrude the faces `faces` of the mesh object `id` along the spline object `spline` (its
    /// first curve, as placed in the scene): the curve is taken into the mesh's space, its start
    /// is put on the centre of the faces, and it is stored in an Extrude Along Spline history step
    /// (so the step replays without the spline), resampled to `segments` rings. `twist`
    /// (degrees) and `taper` (end scale) are spread along it by length.
    ExtrudeAlongSpline {
        id: ObjectId,
        faces: Vec<u32>,
        spline: ObjectId,
        #[serde(default = "eight")]
        segments: u32,
        #[serde(default)]
        twist: f32,
        #[serde(default = "one_f32")]
        taper: f32,
        #[serde(default = "yes")]
        caps: bool,
        #[serde(default)]
        individual: bool,
    },
    /// Give the mesh object `id` the UVs of the mesh object `source`: each corner takes the UV at
    /// the closest point of the source's surface (in world space, so the objects may sit
    /// anywhere), as a history step on `id`. `max_distance` is in world units; corners further
    /// than that keep their UV. With `per_island` (the default) a face is looked up on one source
    /// island only, so it never straddles a source seam.
    TransferUvs {
        id: ObjectId,
        source: ObjectId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_distance: Option<f32>,
        #[serde(default = "yes")]
        per_island: bool,
    },
    /// Give the mesh object `id` the point positions and/or shading normals of the mesh object
    /// `source`, as history steps on `id` (one undo step). `sample` `closest` (the default) looks
    /// each point up at the closest point of the source's surface in world space, so the objects
    /// may sit anywhere and differ in topology; points further than `max_distance` (world units)
    /// keep their values. `order` copies point by point and corner by corner in object space,
    /// for meshes of the same topology.
    TransferAttributes {
        id: ObjectId,
        source: ObjectId,
        #[serde(default)]
        positions: bool,
        #[serde(default)]
        normals: bool,
        #[serde(default)]
        sample: modelcraft_ops::transfer::Sample,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_distance: Option<f32>,
    },
    /// Move the vertices of the mesh being sculpted onto the surface of another object, no
    /// further than `reach` (in the sculpted object's units; a tenth of its size when left out).
    SculptProject {
        id: ObjectId,
        source: ObjectId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reach: Option<f32>,
    },
    /// Bend, twist, taper, shear, bulge or squash the mesh being sculpted, as far as the mask
    /// allows (hidden vertices stay put). The deformer's Y axis is `axis` (the object's Y when
    /// left out) through `center` (the middle of the mesh's box when left out), over the box that
    /// fits the mesh in that frame.
    SculptDeform {
        id: ObjectId,
        deformer: Deformer,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<glam::Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<glam::Vec3>,
    },
    /// Insert a copy of a part on the surface of the mesh being sculpted: a built-in part
    /// (`"sphere"`, `"cube"`, `"cylinder"`, `"torus"`, `"ring"`) or a mesh object
    /// (`{"object": id}`), its +Y along `place.normal`, as new shells in a new patch (and a copy
    /// for every symmetry pass). One undo step.
    SculptInsert {
        id: ObjectId,
        #[serde(default)]
        part: crate::sculpt_insert::InsertPart,
        place: modelcraft_sculpt::insert::Placement,
        #[serde(default)]
        symmetry: modelcraft_sculpt::Symmetry,
    },
    /// Lay a tube along a stroke on the mesh being sculpted (points in object space), as a new
    /// shell in a new patch (and a copy for every symmetry pass). One undo step.
    SculptTube {
        id: ObjectId,
        tube: modelcraft_sculpt::insert::TubeSpec,
        #[serde(default)]
        symmetry: modelcraft_sculpt::Symmetry,
    },
    /// Find which vertex of the mesh being sculpted mirrors which, from how it is connected
    /// (topological symmetry): from the edge between the two vertices of `edge` (lying on the
    /// mirror plane, else crossing it), or without one from an edge on the plane through the
    /// origin across `axis` (0 X, 1 Y, 2 Z). Changes nothing in the document; a stroke whose
    /// brush names the seed (`symmetry.topo`) mirrors through the pairing. Fails, naming how
    /// many vertices have no partner, when the topology is not symmetric.
    SculptTopoPairs {
        id: ObjectId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<[u32; 2]>,
        #[serde(default)]
        axis: u8,
    },
    /// Add a mesh object from raw geometry: `positions` as [x, y, z] and `faces` as lists of
    /// vertex indices (counter-clockwise). Faces that do not fit the vertices are dropped and
    /// reported as a warning, like an import.
    AddMesh {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        parent: Option<ObjectId>,
        positions: Vec<[f32; 3]>,
        faces: Vec<Vec<u32>>,
    },
    /// Replace the vertex positions of an object that stores its own mesh (an import, an
    /// `add_mesh`, a collapsed object). One [x, y, z] per vertex.
    SetPositions {
        id: ObjectId,
        positions: Vec<[f32; 3]>,
    },
    /// Run several scene commands as one undo step; all of them or none.
    Batch {
        #[serde(default)]
        label: Option<String>,
        commands: Vec<Command>,
    },
    Undo,
    Redo,
    /// Keys, curves and time: `{"cmd":"anim","op":"set_key",…}` ([`crate::anim::AnimCommand`]).
    Anim(crate::anim::AnimCommand),
    /// Joints and skins: `{"cmd":"rig","op":"add_joint",…}` ([`crate::rig::RigCommand`]).
    Rig(crate::rig::RigCommand),
    /// Tags, layers, user attributes, presets, pivots and instances:
    /// `{"cmd":"organize","op":"set_tag",…}` ([`crate::organize::OrganizeCommand`]).
    Organize(crate::organize::OrganizeCommand),
    /// Hair and grooming: `{"cmd":"hair","op":"add","mesh":3}` ([`crate::hair::HairCommand`]).
    Hair(crate::hair::HairCommand),
    /// Simulation caches and settings: `{"cmd":"sim","op":"attach_cache",…}` ([`crate::sim::SimCommand`]).
    Sim(crate::sim::SimCommand),
    /// Procedural generators: `{"cmd":"procedural","op":"add_generator","kind":"thicken"}`
    /// ([`crate::procedural::ProceduralCommand`]).
    Procedural(crate::procedural::ProceduralCommand),
    /// Boolean parts: `{"cmd":"live_bool","op":"group","ids":[3,4]}`
    /// ([`crate::live_bool::LiveBoolCommand`]).
    LiveBool(crate::live_bool::LiveBoolCommand),
    /// Volume modeling: `{"cmd":"volume","op":"from_mesh","id":3,"voxel":0.05}`
    /// ([`crate::volume::VolumeCommand`]).
    Volume(crate::volume::VolumeCommand),
    /// Mesh parts and arrangement: `{"cmd":"parts","op":"separate","id":3}`
    /// ([`crate::parts::PartsCommand`]).
    Parts(crate::parts::PartsCommand),
    /// Retopology on a reference surface: `{"cmd":"retopo","op":"face","reference":2,…}`
    /// ([`crate::retopo::RetopoCommand`]).
    Retopo(crate::retopo::RetopoCommand),
    /// Lights and cameras: `{"cmd":"stage","op":"add_light","kind":"spot"}` ([`crate::stage::StageCommand`]).
    Stage(crate::stage::StageCommand),
    /// Splines: `{"cmd":"spline","op":"add","kind":"circle"}` ([`crate::spline::SplineCommand`]).
    Spline(crate::spline::SplineCommand),
    /// Scene variants: `{"cmd":"variant","op":"switch","id":1}` ([`crate::variants::VariantCommand`]).
    Variant(crate::variants::VariantCommand),
    /// Splines through a clone generator's clones: their paths over a range of frames, or one
    /// spline through them now ([`crate::trace`]).
    TraceClones {
        cloner: ObjectId,
        #[serde(flatten)]
        mode: crate::trace::TraceMode,
    },
    /// Simulate the clones of the generator holding Dynamics clone modifier `id` as rigid bodies
    /// over the playback range and bake the motion into the modifier ([`crate::clone_dynamics`]).
    SimulateClones {
        id: ObjectId,
    },
    /// The attribute graph: `{"cmd":"attr_graph","op":"link","from":1,"to":2}`
    /// ([`crate::attr_graph::GraphCommand`]).
    AttrGraph(crate::attr_graph::GraphCommand),
    /// The pose library: `{"cmd":"pose","op":"save","name":"Wave","ids":[3]}`
    /// ([`crate::pose::PoseCommand`]).
    Pose(crate::pose::PoseCommand),
    /// File references: `{"cmd":"link","op":"add","path":"parts/wheel.glb"}` ([`crate::links::LinkCommand`]).
    Link(crate::links::LinkCommand),
    /// Materials painted on regions of a mesh: `{"cmd":"surface_material","op":"add","id":3}`
    /// ([`crate::surface_materials::SurfaceMaterialCommand`]).
    SurfaceMaterial(crate::surface_materials::SurfaceMaterialCommand),
    /// Texture paint layers and strokes: `{"cmd":"texture_paint","op":"stroke",…}`
    /// ([`crate::texture_paint::TexturePaintCommand`]).
    TexturePaint(crate::texture_paint::TexturePaintCommand),
}

fn default_axis() -> u32 {
    0
}

/// Most commands one batch may hold, and how deep batches may nest.
pub const MAX_BATCH: usize = 100_000;
pub const MAX_BATCH_DEPTH: usize = 8;

fn two() -> u32 {
    2
}

fn eight() -> u32 {
    8
}

fn one_f32() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

/// Command names with a one-line description (for `modelcraft-cli commands` and the agent channel).
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "add_primitive",
        "Add a parametric primitive: kind (cube, plane, sphere, round_cube, cylinder, cone, torus, disc, polygon, tube, capsule, pyramid, tetrahedron, octahedron, dodecahedron, icosahedron, landscape), name?, parent?",
    ),
    ("add_group", "Add an empty group: name?"),
    ("add_smooth_cage", "Add a smooth cage generator around input? with levels"),
    ("add_array", "Add an array generator (linear, radial) around input?: real copies joined into one mesh"),
    ("add_symmetry", "Add a symmetry generator around input? mirrored across axis (0 X, 1 Y, 2 Z)"),
    (
        "add_deformer",
        "Add a deformer (bend, twist, taper, ripple, round, shear, bulge, squash, smooth, delta_smooth, relax, displace, shrink_wrap, collide, wrap, along_spline, explode, formula) under target",
    ),
    ("simulate_clones", "Simulate a clone generator's clones as rigid bodies over the playback range into its Dynamics clone modifier: id"),
    (
        "trace_clones",
        "Splines through a clone generator's clones: cloner, mode paths (start, end, step?: one spline per clone over the frames) or connect (closed?: one spline through them now)",
    ),
    ("add_cloner", "Add a clone generator (linear, radial, grid, honeycomb, scatter, surface, vertices) around input?; clones are instances of the input"),
    ("add_clone_modifier", "Add a clone modifier (plain, random, noise, step, delay, target) inside the clone generator cloner"),
    (
        "add_field",
        "Add a falloff field (sphere, box, linear, noise, radial, cylinder, cone, capsule, torus, random, formula) inside the target deformer or clone modifier",
    ),
    ("delete", "Delete objects and their children: ids"),
    ("duplicate", "Duplicate an object and its children: id"),
    ("rename", "Rename an object: id, name"),
    ("reparent", "Move an object under parent (null: top level)"),
    ("place_in_tree", "Move an object under parent (null: top level) at index among its children: id, parent, index"),
    ("set_transform", "Set translation, rotation (quaternion x,y,z,w) and scale: id, transform"),
    ("set_visible", "Show or hide an object: id, visible"),
    ("set_material", "Set base_color, metallic, roughness: id, material"),
    ("set_primitive", "Change a primitive's parameters: id, primitive"),
    ("set_cage_levels", "Change a smooth cage's levels: id, levels"),
    ("set_cage_render_levels", "Give a smooth cage its own levels for final renders (none or null: the viewport's): id, levels?"),
    (
        "set_deformer",
        "Change a deformer's parameters, limits (mode limited / unlimited / within_box, fit_to_parent, size) or target (shrink-wrap, collide, wrap): id, deformer, limits?, target?, clear_target?",
    ),
    ("bind_wrap", "Bind a wrap deformer to its target as both are now: id"),
    (
        "deformer_weights",
        "A deformer's weight per point of its mesh: id, op paint (center, radius, strength) | fill (value) | set (points, value) | invert | smooth (passes) | clear",
    ),
    ("set_array", "Change an array's layout, copies and steps: id, array"),
    ("set_symmetry", "Change a symmetry's axis and join distance: id, axis, weld"),
    ("set_field", "Change a falloff field (shape, remap curve, invert, strength, blend, opacity, enabled): id, field"),
    (
        "set_clone_modifier",
        "Change a clone modifier (mode, strength, position, rotation, scale, tint, weights per clone) and its target object: id, modifier, target?",
    ),
    ("set_cloner", "Change a clone generator's layout (mode, counts, offsets, seed) and target: id, cloner, target?"),
    (
        "add_step",
        "Append a history step (extrude, extrude_edges, inset, bevel, bevel_vertices, loop_cut, slice_plane {point, normal, faces}, cut_line {a, b, view, front_only}, connect {verts}, add_polygon {points, toward}, merge, weld, delete_faces, delete_edges, delete_vertices, move_vertices, flip, triangulate, subdivide, set_patch, bridge, fill_hole, mirror, even_remesh, close_holes {max_edges}, corner_colors {rgba}, trim_plane {point, normal, cap}, split_plane {point, normal, apart, cap}, decimate {ratio, keep?}, set_normals {mode, elements, ids?}): id, op",
    ),
    (
        "boolean_faces",
        "Boolean on selected faces, one history step: id, faces, mode (union, difference, intersect, slice), caps?, cutter? (another object; without it the selected faces act on the rest of the mesh). Answers the new cut edges",
    ),
    ("set_step", "Change a history step: id, index, op"),
    ("enable_step", "Switch a history step on or off: id, index, enabled"),
    ("remove_step", "Remove a history step: id, index"),
    ("collapse", "Bake an object's history into its mesh: id"),
    ("bake_to_mesh", "Replace a generator, array, symmetry, smooth cage or clone generator with a mesh of what it shows (its inputs are removed): id"),
    ("set_locked", "Protect objects from edits or allow them again: ids, locked"),
    ("set_template", "Show objects for reference only (not picked in the viewport): ids, template"),
    ("add_selection_set", "Remember a selection: name, ids"),
    ("remove_selection_set", "Forget a selection set: index"),
    (
        "add_stamp_picture",
        "Add an imported sculpt stamp picture: name, side (4 to 256), pixels (side × side grey values 0..255, rows from the top); strokes name it with stamp {kind: picture, id, turn}",
    ),
    ("remove_stamp_picture", "Remove an imported stamp picture: id"),
    ("import", "Import a glTF, GLB, OBJ, STL, PLY, FBX or 3MF file: path, up? (auto, y, z), scale? (metres per file unit)"),
    ("begin_sculpt", "Start sculpting a mesh object: id"),
    ("end_sculpt", "Stop sculpting"),
    (
        "sculpt_stroke",
        "Apply a brush stroke: id, stroke {brush {…, live_detail?: edge length, live_collapse?: bool, symmetry?: {x, y, z, radial?, topo?}}, dabs}",
    ),
    ("sculpt_mask", "Change the mask: id, op (clear, fill, invert, blur, sharpen, grow, shrink, hollows, ridges, occlusion, {patch: {triangle}})"),
    ("sculpt_groups", "Make patches while sculpting: id, op ({by_normal: {angle}}, by_uv_island, by_part, from_mask)"),
    (
        "sculpt_visibility",
        "Hide and show faces while sculpting: id, op (show_all, invert, hide_masked, hide_unmasked, {hide_patch: {triangle}}, {show_patch: {triangle}}, {isolate: {triangle}})",
    ),
    (
        "sculpt_region",
        "Mask or hide inside a screen outline: id, region {view_proj (16 numbers, object to clip space), points [[x, y]…] in −1..1, front_only?, eye?}, action (mask, unmask, hide, isolate)",
    ),
    ("sculpt_clip", "Move what lies on the normal's side of a plane onto it: id, point, normal"),
    ("sculpt_extract", "New object from the masked faces as a closed shell: id, thickness"),
    (
        "quad_remesh",
        "New object: the surface rebuilt as quads following its shape, creases, guide edges and guide splines: id, target_faces? (2000), edge_length? (used when target_faces is 0), crease_angle? (35 degrees), guides? (edges), symmetry? (across X = 0), density? {source (mask, vertex_color, weights), weights? (one a vertex, 0..1), strength? (0..1, 1), invert?, range? (1..4, 2)}, guide_splines? (spline objects)",
    ),
    (
        "transfer_attributes",
        "Give a mesh the point positions and/or normals of another, as history steps: id, source, positions?, normals?, sample? (closest, order), max_distance?",
    ),
    (
        "extrude_along_spline",
        "Extrude faces along a spline object's curve, as a history step: id, faces, spline, segments? (8), twist? (degrees), taper? (end scale, 1), caps?, individual?",
    ),
    ("transfer_uvs", "Give a mesh the UVs of another by closest-point lookup, as a history step: id, source, max_distance?, per_island?"),
    ("sculpt_project", "Move the sculpted mesh onto the surface of another object, as far as the mask allows: id, source, reach?"),
    ("sculpt_deform", "Bend, twist, taper, shear, bulge or squash the sculpted mesh, as far as the mask allows: id, deformer {kind, …}, axis?, center?"),
    (
        "sculpt_insert",
        "Insert a part on the sculpted surface: id, part (sphere, cube, cylinder, torus, ring, or {object}), place {point, normal, size, turn? (degrees), lift? (in sizes)}, symmetry?",
    ),
    (
        "sculpt_tube",
        "Lay a tube along a stroke on the sculpted surface: id, tube {points [[x,y,z]…], pressure?, radius, segments? (3 to 64), caps?}, symmetry?",
    ),
    (
        "sculpt_topo_pairs",
        "Find mirror partners from the mesh's connectivity for topological symmetry: id, edge? [a, b] (vertex ids), axis? (0 X, 1 Y, 2 Z; used without an edge); strokes then name the seed in brush.symmetry.topo {a, b, across?}",
    ),
    (
        "sculpt_detail",
        "Step up or down a detail level, keeping the sculpted detail, keep only the level shown, or reconstruct the levels under a dense quad mesh: id, op (up, down, flatten, reconstruct)",
    ),
    (
        "volume",
        "Volume modeling, op: from_mesh (id, voxel, mode? sdf/fog, band?, fill?), boolean (a, b, blend union/subtract/intersect, smooth?), smooth (id, filter? gaussian/mean, iterations?), offset (id, distance: dilate, negative erodes), noise (id, amplitude, frequency?, octaves?, seed?), to_mesh (id, iso?, adaptivity?), set (id, iso?, density?, color?, adaptivity?, voxel?, mode?)",
    ),
    (
        "live_bool",
        "Boolean parts, op: set_role (ids, role union/subtract/intersect/null), group (ids), ungroup (id), make_real (id: a new mesh of the result, the parts kept hidden)",
    ),
    ("sculpt_morph", "The morph target the Restore brush brings the surface back to: id, op (store, clear, switch)"),
    (
        "sculpt_shape",
        "Edit shape layers: id, op (add {name?}, remove {index}, merge {index}, strength {index, strength}, select {index or null}, rename {index, name})",
    ),
    ("add_mesh", "Add a mesh from raw geometry: positions [[x,y,z]…], faces [[i,j,k…]…], name?, parent?"),
    ("set_positions", "Replace the vertex positions of a stored mesh: id, positions [[x,y,z]…]"),
    ("batch", "Run several scene commands as one undo step, all or none: commands [{cmd…}…], label?"),
    ("undo", "Undo the last change"),
    ("redo", "Redo the last undone change"),
];

fn is_auto(u: &modelcraft_formats::exchange::Up) -> bool {
    *u == modelcraft_formats::exchange::Up::Auto
}

impl Command {
    /// The English label for menus and the undo history.
    pub fn label(&self) -> String {
        match self {
            Command::AddPrimitive { kind, .. } => format!("Add {kind}"),
            Command::AddGroup { .. } => "Add group".into(),
            Command::AddSmoothCage { .. } => "Add smooth cage".into(),
            Command::AddArray { kind, .. } => format!("Add {kind} array"),
            Command::AddSymmetry { .. } => "Add symmetry".into(),
            Command::AddCloner { kind, .. } => format!("Add {kind} clones"),
            Command::AddDeformer { kind, .. } => format!("Add {kind}"),
            Command::AddCloneModifier { kind, .. } => format!("Add {kind} clone modifier"),
            Command::AddField { kind, .. } => format!("Add {kind} field"),
            Command::Delete { .. } => "Delete".into(),
            Command::Duplicate { .. } => "Duplicate".into(),
            Command::Rename { .. } => "Rename".into(),
            Command::Reparent { .. } => "Move in tree".into(),
            Command::PlaceInTree { .. } => "Move in tree".into(),
            Command::SetTransform { .. } => "Transform".into(),
            Command::SetVisible { .. } => "Visibility".into(),
            Command::SetMaterial { .. } => "Material".into(),
            Command::SetPrimitive { .. } => "Primitive settings".into(),
            Command::SetCageLevels { .. } => "Smooth cage levels".into(),
            Command::SetCageRenderLevels { .. } => "Smooth cage render levels".into(),
            Command::SetDeformer { .. } => "Deformer settings".into(),
            Command::BindWrap { .. } => "Bind wrap".into(),
            Command::DeformerWeights { .. } => "Deformer weights".into(),
            Command::SetArray { .. } => "Array settings".into(),
            Command::SetSymmetry { .. } => "Symmetry settings".into(),
            Command::SetField { .. } => "Field settings".into(),
            Command::SetCloneModifier { .. } => "Clone modifier settings".into(),
            Command::SetCloner { .. } => "Clone settings".into(),
            Command::AddStep { op, .. } => op.name().into(),
            Command::BooleanFaces { cutter: None, .. } => "Boolean with selection".into(),
            Command::BooleanFaces { .. } => "Boolean with object".into(),
            Command::SetStep { op, .. } => format!("Edit {}", op.name()),
            Command::EnableStep { .. } => "Toggle step".into(),
            Command::RemoveStep { .. } => "Remove step".into(),
            Command::Collapse { .. } => "Collapse history".into(),
            Command::BakeToMesh { .. } => "Bake to mesh".into(),
            Command::SetLocked { locked: true, .. } => "Lock".into(),
            Command::SetLocked { .. } => "Unlock".into(),
            Command::SetTemplate { .. } => "Reference only".into(),
            Command::AddSelectionSet { .. } => "Add selection set".into(),
            Command::RemoveSelectionSet { .. } => "Remove selection set".into(),
            Command::AddStampPicture { .. } => "Import stamp picture".into(),
            Command::RemoveStampPicture { .. } => "Remove stamp picture".into(),
            Command::Import { .. } => "Import".into(),
            Command::BeginSculpt { .. } => "Start sculpting".into(),
            Command::EndSculpt => "Stop sculpting".into(),
            Command::SculptStroke { stroke, .. } => format!("{} stroke", stroke.brush.kind.label()),
            Command::SculptMask { .. } => "Mask".into(),
            Command::SculptDetail { op: DetailOp::Up, .. } => "Detail level up".into(),
            Command::SculptDetail { op: DetailOp::Down, .. } => "Detail level down".into(),
            Command::SculptDetail { op: DetailOp::Flatten, .. } => "Collapse to this level".into(),
            Command::SculptDetail { op: DetailOp::Reconstruct, .. } => "Reconstruct lower levels".into(),
            Command::SculptShape { op, .. } => match op {
                ShapeOp::Add { .. } => "Add shape layer",
                ShapeOp::Remove { .. } => "Remove shape layer",
                ShapeOp::Merge { .. } => "Merge shape layer",
                ShapeOp::Strength { .. } => "Shape layer strength",
                ShapeOp::Select { .. } => "Select shape layer",
                ShapeOp::Rename { .. } => "Rename shape layer",
            }
            .into(),
            Command::SculptMorph { op, .. } => match op {
                MorphOp::Store => "Store morph target",
                MorphOp::Clear => "Clear morph target",
                MorphOp::Switch => "Switch with morph target",
            }
            .into(),
            Command::SculptGroups { op, .. } => match op {
                crate::groups::GroupOp::ByNormal { .. } => "Patches by angle",
                crate::groups::GroupOp::ByUvIsland => "Patches by UV island",
                crate::groups::GroupOp::ByPart => "Patches by part",
                crate::groups::GroupOp::FromMask => "Patch from mask",
            }
            .into(),
            Command::SculptVisibility { op, .. } => match op {
                crate::groups::VisibilityOp::ShowAll => "Show all",
                crate::groups::VisibilityOp::Invert => "Invert visibility",
                crate::groups::VisibilityOp::HidePatch { .. } => "Hide patch",
                crate::groups::VisibilityOp::ShowPatch { .. } => "Show patch",
                crate::groups::VisibilityOp::Isolate { .. } => "Isolate patch",
                crate::groups::VisibilityOp::HideMasked => "Hide masked",
                crate::groups::VisibilityOp::HideUnmasked => "Hide unmasked",
            }
            .into(),
            Command::SculptRegion { action, .. } => match action {
                crate::groups::RegionAction::Mask => "Mask region",
                crate::groups::RegionAction::Unmask => "Unmask region",
                crate::groups::RegionAction::Hide => "Hide region",
                crate::groups::RegionAction::Isolate => "Isolate region",
            }
            .into(),
            Command::SculptClip { .. } => "Clip to plane".into(),
            Command::SculptExtract { .. } => "Extract shell".into(),
            Command::QuadRemesh { .. } => "Quad remesh".into(),
            Command::SculptProject { .. } => "Project detail".into(),
            Command::SculptDeform { deformer, .. } => format!("Sculpt {}", deformer.kind()),
            Command::SculptInsert { .. } => "Insert part".into(),
            Command::SculptTube { .. } => "Tube".into(),
            Command::SculptTopoPairs { .. } => "Find symmetry pairs".into(),
            Command::TransferUvs { .. } => "Transfer UVs".into(),
            Command::ExtrudeAlongSpline { .. } => "Extrude along spline".into(),
            Command::TransferAttributes { .. } => "Transfer attributes".into(),
            Command::AddMesh { .. } => "Add mesh".into(),
            Command::SetPositions { .. } => "Set positions".into(),
            Command::Batch { label, .. } => label.clone().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| "Batch".into()),
            Command::Undo => "Undo".into(),
            Command::Redo => "Redo".into(),
            Command::Anim(a) => a.label(),
            Command::Rig(r) => r.label(),
            Command::Organize(o) => o.label(),
            Command::Hair(h) => h.label(),
            Command::Sim(c) => c.label(),
            Command::Procedural(c) => c.label(),
            Command::LiveBool(c) => c.label(),
            Command::Volume(c) => c.label(),
            Command::Parts(c) => c.label(),
            Command::Retopo(c) => c.label(),
            Command::Stage(c) => c.label(),
            Command::Spline(c) => c.label(),
            Command::Variant(c) => c.label(),
            Command::TraceClones { .. } => "Trace clones".into(),
            Command::SimulateClones { .. } => "Simulate clones".into(),
            Command::AttrGraph(c) => c.label(),
            Command::Pose(c) => c.label(),
            Command::Link(c) => c.label(),
            Command::SurfaceMaterial(c) => c.label(),
            Command::TexturePaint(c) => c.label(),
        }
    }
}

/// What a command did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Objects it created (the first is the main one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<ObjectId>,
    /// Warnings worth showing (import repairs, stale steps).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Edges worth selecting afterwards (the new edges along a boolean's cut).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<u32>,
}

fn default_quad_faces() -> u32 {
    2000
}

fn default_quad_crease() -> f32 {
    35.0
}
