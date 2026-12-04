//! Application state, actions, files, layout and shortcuts.

use std::collections::BTreeSet;
use std::path::PathBuf;

use glam::{Quat, Vec3};
use modelcraft_engine::scene::{ObjectId, ObjectKind, StepOp, Transform};
use modelcraft_engine::sculpt::{BrushKind, BrushSettings};
use modelcraft_engine::{Command, Document};
use modelcraft_render::{Camera, ViewPreset};

use crate::actions::Action;
use crate::args::{Cli, Demo, StartWorkspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Workspace {
    Model,
    Sculpt,
    Paint,
    Uv,
    Animate,
    Groom,
    /// The view over the three node editors, with the scene and Properties beside them.
    Nodes,
}

impl Workspace {
    pub fn label(self) -> String {
        match self {
            Workspace::Model => tl!("Model"),
            Workspace::Sculpt => tl!("Sculpt"),
            Workspace::Paint => tl!("Paint"),
            Workspace::Uv => tl!("UV"),
            Workspace::Animate => tl!("Animate"),
            Workspace::Groom => tl!("Groom"),
            Workspace::Nodes => tl!("Nodes"),
        }
    }

    /// Whether the workspace edits the scene as Model does (modes, gizmos, the Properties
    /// panel), as against Sculpt and Paint, which have their own input.
    pub fn models(self) -> bool {
        matches!(self, Workspace::Model | Workspace::Uv | Workspace::Animate | Workspace::Groom | Workspace::Nodes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMode {
    Object,
    Vertex,
    Edge,
    Face,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
    /// Move, rotate and scale handles at once on one pivot.
    Transform,
}

/// Mouse navigation presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum NavPreset {
    /// Alt + left orbits, Alt + middle pans, Alt + right zooms.
    AltMouse,
    /// Middle orbits, Shift + middle pans, wheel zooms.
    MiddleMouse,
    /// Right orbits, Shift + right pans (the left button stays free for brushes).
    RightMouse,
}

impl NavPreset {
    pub fn label(self) -> String {
        match self {
            NavPreset::AltMouse => tl!("Alt + mouse buttons"),
            NavPreset::MiddleMouse => tl!("Middle mouse button"),
            NavPreset::RightMouse => tl!("Right mouse button"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelId {
    Tree,
    Properties,
    Brushes,
    Paint,
    History,
    Simulation,
    Coordinates,
    Variants,
    Assets,
    SceneNodes,
    AttributeNodes,
    MaterialNodes,
    Animation,
    UvEditor,
    RenderView,
}

impl PanelId {
    pub const ALL: [PanelId; 15] = [
        PanelId::Tree,
        PanelId::Properties,
        PanelId::Brushes,
        PanelId::Paint,
        PanelId::History,
        PanelId::Simulation,
        PanelId::Coordinates,
        PanelId::Variants,
        PanelId::Assets,
        PanelId::SceneNodes,
        PanelId::AttributeNodes,
        PanelId::MaterialNodes,
        PanelId::Animation,
        PanelId::UvEditor,
        PanelId::RenderView,
    ];
    pub fn label(self) -> String {
        match self {
            PanelId::Tree => tl!("Scene"),
            PanelId::Properties => tl!("Properties"),
            PanelId::Brushes => tl!("Brushes"),
            PanelId::Paint => tl!("Paint"),
            PanelId::History => tl!("Undo History"),
            PanelId::Simulation => tl!("Simulation"),
            PanelId::Coordinates => tl!("Coordinates"),
            PanelId::Variants => tl!("Variants"),
            PanelId::Assets => tl!("Asset Library"),
            PanelId::SceneNodes => tl!("Scene Nodes"),
            PanelId::AttributeNodes => tl!("Attribute Nodes"),
            PanelId::MaterialNodes => tl!("Material Nodes"),
            PanelId::Animation => tl!("Animation"),
            PanelId::UvEditor => tl!("UV Editor"),
            PanelId::RenderView => tl!("Render View"),
        }
    }
}

/// One viewport of the single or four-view layout.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub camera: Camera,
    pub preset: ViewPreset,
    /// What the view's header menus changed for this view only.
    pub options: crate::view_header::ViewOptions,
    /// The adaptive grid's spacing in metres, as last drawn (the statistics show it).
    pub grid_step: f32,
    /// How many normals the view drew of how many, when it had to leave some out.
    pub normals_cut: Option<(usize, usize)>,
}

/// Parameters of the modeling operations, edited in the tool options bar.
#[derive(Clone, Copy, Debug)]
pub struct OpParams {
    pub extrude: f32,
    pub inset: f32,
    pub bevel: f32,
    pub cuts: u32,
    pub subdivide: u32,
}

impl Default for OpParams {
    fn default() -> Self {
        OpParams { extrude: 0.5, inset: 0.3, bevel: 0.1, cuts: 1, subdivide: 1 }
    }
}

/// The "Transform by Numbers" dialog: the non-drag path for gizmo transforms.
#[derive(Clone, Copy, Debug)]
pub struct NumericTransform {
    pub translate: Vec3,
    pub rotate_deg: Vec3,
    pub scale: Vec3,
}

impl NumericTransform {
    /// The transform after this move, turn and scale factor (a turn is applied on the left, as
    /// Transform by Numbers does).
    pub fn applied_to(&self, mut t: Transform) -> Transform {
        let r = self.rotate_deg * (std::f32::consts::PI / 180.0);
        t.translation += self.translate;
        t.rotation = Quat::from_euler(glam::EulerRot::XYZ, r.x, r.y, r.z) * t.rotation;
        t.scale *= self.scale;
        t
    }
}

impl Default for NumericTransform {
    fn default() -> Self {
        NumericTransform { translate: Vec3::ZERO, rotate_deg: Vec3::ZERO, scale: Vec3::ONE }
    }
}

/// An action waiting for the answer to "save changes?".
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
}

pub struct ModelApp {
    pub doc: Document,
    /// The suite theme selection and ModelCraft's own choice over it (`appearance.rs`).
    pub look: crate::appearance::Look,
    /// The theme and appearance applied now (`theme.rs`, `framework.rs`).
    pub shown: crate::theme::Shown,
    pub keymap: craft_keymap::Keymap,
    pub dispatcher: crate::keys::Dispatcher,
    pub shortcuts_state: Option<craft_menu::shortcuts::DialogState>,
    /// Preferences on disk (`None` in tests: nothing is read or written).
    pub prefs: Option<craft_settings::store::SettingsStore<crate::prefs::Prefs>>,
    pub recent: Vec<String>,
    pub snap: bool,
    pub snap_steps: (f32, f32, f32),
    pub pending: Option<Pending>,
    pub close_confirmed: bool,
    pub quit_requested: bool,
    pub workspace: Workspace,
    pub mode: SelectMode,
    pub tool: Tool,
    pub selection: Vec<ObjectId>,
    pub components: BTreeSet<u32>,
    /// The vertices of the component selection when a gizmo drag started.
    pub component_vertices_cached: Vec<u32>,
    /// The scene-tree row that takes keyboard focus when it is drawn next.
    pub tree_focus: Option<ObjectId>,
    /// Scene before a live property drag (restored before the command commits).
    pub prop_snapshot: Option<Box<modelcraft_engine::scene::Scene>>,
    pub views: [View; 4],
    pub quad: bool,
    pub active_view: usize,
    pub nav: NavPreset,
    pub brush: BrushSettings,
    /// Brush radius in screen pixels.
    pub brush_px: f32,
    /// Brush presets the user saved (shown after the built-in ones).
    pub user_presets: Vec<modelcraft_engine::sculpt::preset::BrushPreset>,
    pub ops: OpParams,
    pub layouts: crate::dock::Layouts,
    pub status: String,
    pub palette: Option<crate::panels::Palette>,
    pub numeric: Option<NumericTransform>,
    pub rename: Option<(ObjectId, String)>,
    pub about: bool,
    pub render_view: crate::render_view::RenderView,
    pub assets: crate::assets_ui::AssetsUi,
    pub live_link: crate::links_ui::LiveLink,
    /// Up axis and unit of files read and written (File ▸ Exchange Settings).
    pub exchange: modelcraft_engine::formats::exchange::Convert,
    pub script: crate::script_ui::ScriptState,
    pub mesh_tools: crate::mesh_tools::State,
    pub modeling: crate::modeling_ui::State,
    pub paint: crate::paint_ui::State,
    pub matpaint: crate::matpaint_ui::State,
    pub texpaint: crate::texture_paint_ui::State,
    pub projpaint: crate::projection_paint_ui::State,
    pub radial: Option<crate::radial::Radial>,
    /// The user's radial menu entries per ring (Preferences ▸ Radial Menus).
    pub radial_custom: crate::radial::Custom,
    pub prefs_window: crate::prefs_ui::PrefsWindow,
    /// Action ids on the shelf.
    pub shelf: Vec<String>,
    pub show_grid: bool,
    pub show_axes: bool,
    pub unit: crate::prefs_ui::Unit,
    /// Interface language code; `None` follows the system.
    pub language: Option<String>,
    pub objects: crate::object_manager::State,
    /// Snapping to geometry, gizmo orientation and the measure tool.
    pub snaps: crate::snap_ui::State,
    pub organize: crate::organize_ui::State,
    pub recovery: Option<PathBuf>,
    pub gpu: Option<crate::gpu::GpuState>,
    pub gpu_failed: bool,
    pub drag: Option<crate::viewport::Drag>,
    pub stroke: Option<crate::viewport::StrokeInput>,
    pub show_wire: bool,
    pub show_patches: bool,
    /// Subdivide Smooth Cages on the GPU in the viewport (when there is one).
    pub gpu_subdivision: bool,
    /// How the viewport draws surfaces (an object's Display tag overrides it).
    pub display_mode: modelcraft_engine::scene::DisplayMode,
    /// Patches and visibility while sculpting: the region tool, its dialogs and the patch list.
    pub sculpt_groups: crate::sculpt_groups_ui::State,
    /// Boolean parts while sculpting: the outline of the part being sculpted.
    pub sculpt_bool: crate::sculpt_bool_ui::State,
    /// The edge selected when the Sculpt workspace opened: the seed for topological symmetry.
    pub topo_edge: Option<(ObjectId, [u32; 2])>,
    pub coord: crate::coord_ui::State,
    pub variants: crate::variants_ui::State,
    /// The Scene Nodes pane ([`crate::scene_nodes_ui`]).
    pub scene_nodes: crate::scene_nodes_ui::SceneNodesUi,
    /// The Attribute Nodes pane ([`crate::attr_nodes_ui`]).
    pub attr_nodes: crate::attr_nodes_ui::AttrNodesUi,
    /// What the node panes share: the inspector ([`crate::node_panes`]).
    pub node_panes: crate::node_panes::Shared,
    /// A link field's pick in the view, in progress or just finished ([`crate::link_field`]).
    pub link_pick: crate::link_field::Picking,
    /// Where the floating windows were left (saved in the preferences, [`crate::window_places`]).
    pub window_places: std::collections::BTreeMap<String, crate::window_places::Place>,
    /// The Create fold-outs on the right are shown; off by default.
    pub icon_palettes: bool,
    /// The tool rail at the left edge ([`crate::tool_rail`]) is shown; on by default, kept in
    /// the preferences.
    pub tool_rail: bool,
    /// The mouse wheel zooms towards the point under the pointer (else the view's centre).
    pub zoom_to_pointer: bool,
    /// The component mode used last, where Switch Between Object and Component Mode goes from
    /// Object.
    pub last_component: SelectMode,
    /// Isolation of the views.
    pub view_extras: crate::view_extras::ViewExtras,
    /// The transport strip under the viewport.
    pub time_bar: crate::time_bar::TimeBar,
    /// Which pages Properties shows.
    pub props_pages: crate::properties_pages::Pages,
    /// Back, forward, lock and search of the Properties panel.
    pub props_nav: crate::properties_nav::PropNav,
    pub screenshot: Option<PathBuf>,
    pub screenshot_sent: bool,
    /// The `--screenshot-state` window to open on the first frame.
    pub start_state: Option<crate::shot_state::ShotState>,
    pub shot: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
    pub frames: u64,
    pub frame_times: std::collections::VecDeque<f32>,
    pub bench: Option<crate::viewport::Bench>,
    /// The rig tool that has the viewport's pointer (placing joints, painting weights).
    pub rig_tool: crate::rig_tools::RigTool,
    /// The deformer weight brush while it is on ([`crate::deformer_weights_ui`]).
    pub deform_brush: Option<crate::deformer_weights_ui::Brush>,
    /// The clone modifier whose clones are being picked in the viewport ([`crate::clone_pick_ui`]).
    pub clone_pick: Option<modelcraft_engine::scene::ObjectId>,
    /// The lattice whose control points are picked and dragged in the viewport
    /// ([`crate::lattice_pick_ui`]).
    pub lattice_edit: Option<crate::lattice_pick_ui::LatticeEdit>,
    /// Pick Focus is waiting for a click that focuses this camera ([`crate::focus_pick_ui`]).
    pub focus_pick: Option<ObjectId>,
    pub focus_panel: usize,
    pub last_frame: Option<std::time::Instant>,
    pub autosave_at: Option<std::time::Instant>,
    pub recovery_dir: Option<PathBuf>,
    /// The Animation panel: playback, key selection, views.
    pub anim: crate::anim_ui::AnimUi,
    pub poses: crate::pose_ui::State,
    pub characters: crate::character_ui::State,
    pub path_edit: crate::motion_path_ui::State,
    pub clips: crate::clips_ui::State,
    pub sequencer: crate::sequencer_ui::State,
    pub capture: crate::capture_ui::State,
    pub sound: crate::sound_ui::SoundUi,
    /// The Simulation panel: the bake in progress.
    pub sim: crate::sim_ui::SimUi,
    /// Lights and cameras: which camera each view looks through.
    pub stage: crate::stage_ui::StageUi,
    /// Render settings and the frame queue.
    pub render_ui: crate::render_ui::RenderUi,
    /// The Picture Viewer and its history.
    pub pictures: crate::picture_viewer::PictureViewer,
    /// Bake Maps.
    pub bake: crate::bake_ui::BakeUi,
    /// The pen tool and the selected spline points ([`crate::spline_pen`]).
    pub spline: crate::spline_pen::SplineUi,
    /// The material manager and node editor.
    pub materials: crate::matgraph_ui::MaterialUi,
    /// Hair grooming: brush, symmetry, the stroke in progress.
    pub groom: crate::hair_ui::GroomUi,
    /// The Quad Remesh window, while it is open.
    pub quad_remesh: Option<crate::quad_remesh_ui::Dialog>,
    pub agents: crate::agents::Agents,
    /// The allow-agents preference.
    pub allow_agents: bool,
    /// The UV Editor window: selection, pins, view and display settings.
    pub uv: crate::uv_ui::UvUi,
}

/// The engine's note about a restored or dropped undo history, in the interface language.
fn history_note(n: &str) -> String {
    if let Some(count) = n.strip_prefix("Restored ").and_then(|r| r.split(' ').next()) {
        return crate::tlf!("Restored {count} undo steps from the last session.", count = count);
    }
    if n.contains("left out") || n.contains("could not be read") {
        return tl!("The saved undo history could not be rebuilt; undo starts here.");
    }
    n.to_string()
}

pub fn recovery_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))?;
    Some(base.join("modelcraft").join("recovery"))
}

/// Whether this launch is a picture run (`--screenshot`, with or without `--screenshot-state`).
/// A picture run is meant to be repeatable and harmless: its settings live in memory (so the
/// picture does not depend on the user's saved layout, and an open window cannot change that
/// layout), it has no recovery folder to journal into or clean up, and it starts no user code.
#[derive(Clone, Copy)]
pub struct PictureRun(pub bool);

impl PictureRun {
    pub fn of(app: &ModelApp) -> Self {
        PictureRun(app.screenshot.is_some())
    }

    pub fn settings_location(self) -> craft_settings::paths::Location {
        if self.0 { craft_settings::paths::Location::Memory } else { craft_settings::paths::Location::Auto }
    }

    pub fn recovery_dir(self) -> Option<PathBuf> {
        if self.0 { None } else { recovery_dir() }
    }
}

impl ModelApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli: Cli) -> Self {
        if let Err(e) = crate::framework::install(&cc.egui_ctx) {
            log::warn!("{e}");
        }
        let mut app = Self::with_context(&cc.egui_ctx, cli);
        // A picture run (`--screenshot`) reads and writes none of the user's files: see `PictureRun`.
        let run = PictureRun::of(&app);
        if !run.0 {
            // The suite's theme choice, shared with the other Craft apps and watched for changes.
            let ctx = cc.egui_ctx.clone();
            let (app_choice, run_choice) = (app.look.app.clone(), app.look.run.clone());
            app.look = crate::appearance::Look::open(move || ctx.request_repaint());
            app.look.app = app_choice;
            app.look.run = run_choice;
        }
        let (store, _report) = craft_settings::store::SettingsStore::<crate::prefs::Prefs>::open(run.settings_location());
        app.apply_prefs(store.get().clone());
        app.prefs = Some(store);
        app.recovery_dir = run.recovery_dir();
        app.start_autosave();
        if app.allow_agents {
            crate::agents::start(&mut app, &cc.egui_ctx);
        }
        app.script = crate::script_ui::ScriptState::new(crate::script_ui::default_dir());
        let drafts = app.recovery_dir.as_ref().map(|d| d.join("scripts"));
        crate::script_recover::init(&mut app, drafts);
        if !run.0 {
            // A picture run starts no user code: no plugin and no startup script.
            crate::plugin_ui::init(&mut app, crate::plugin_ui::default_dir());
            crate::script_ui::startup(&mut app);
        }
        app
    }

    /// Set up on an egui context (also used by the UI tests: no GPU, no autosave).
    pub fn with_context(ctx: &egui::Context, cli: Cli) -> Self {
        crate::i18n::install_fonts(ctx);
        crate::text_ui::register_fonts();
        crate::i18n::set_language(None);
        crate::framework::install_headless(ctx);
        let mut look = crate::appearance::Look::memory();
        look.run = run_choice(&cli);
        let shown = look.shown();
        crate::theme::apply(ctx, &shown);
        let views = [
            View { camera: Camera::default(), preset: ViewPreset::Perspective, options: Default::default(), grid_step: 1.0, normals_cut: None },
            View { camera: Camera::preset(ViewPreset::Front), preset: ViewPreset::Front, options: Default::default(), grid_step: 1.0, normals_cut: None },
            View { camera: Camera::preset(ViewPreset::Right), preset: ViewPreset::Right, options: Default::default(), grid_step: 1.0, normals_cut: None },
            View { camera: Camera::preset(ViewPreset::Top), preset: ViewPreset::Top, options: Default::default(), grid_step: 1.0, normals_cut: None },
        ];
        let mut app = ModelApp {
            doc: Document::new(),
            look,
            shown,
            keymap: crate::keys::keymap(Default::default()),
            dispatcher: crate::keys::Dispatcher::new(),
            shortcuts_state: None,
            prefs: None,
            recent: Vec::new(),
            snap: false,
            snap_steps: (0.25, 15.0, 0.1),
            pending: None,
            close_confirmed: false,
            quit_requested: false,
            workspace: Workspace::Model,
            mode: SelectMode::Object,
            tool: Tool::Move,
            selection: Vec::new(),
            components: BTreeSet::new(),
            component_vertices_cached: Vec::new(),
            tree_focus: None,
            prop_snapshot: None,
            views,
            quad: cli.quad,
            active_view: 0,
            nav: NavPreset::AltMouse,
            // Live detail collapses short edges and evens out the triangles unless turned off.
            brush: BrushSettings { live_collapse: true, ..BrushSettings::new(BrushKind::Draw, 0.2) },
            brush_px: 60.0,
            user_presets: Vec::new(),
            ops: OpParams::default(),
            layouts: Default::default(),
            status: tl!("Ready"),
            palette: None,
            numeric: None,
            rename: None,
            about: false,
            render_view: Default::default(),
            assets: crate::assets_ui::AssetsUi::with_session(cli.asset_folder.clone()),
            live_link: Default::default(),
            exchange: Default::default(),
            script: Default::default(),
            mesh_tools: Default::default(),
            modeling: Default::default(),
            paint: Default::default(),
            matpaint: Default::default(),
            texpaint: Default::default(),
            projpaint: Default::default(),
            radial: None,
            radial_custom: Default::default(),
            prefs_window: Default::default(),
            shelf: Vec::new(),
            show_grid: true,
            show_axes: true,
            unit: Default::default(),
            language: None,
            objects: Default::default(),
            snaps: Default::default(),
            organize: Default::default(),
            recovery: None,
            gpu: None,
            gpu_failed: false,
            drag: None,
            stroke: None,
            show_wire: true,
            show_patches: false,
            gpu_subdivision: true,
            display_mode: Default::default(),
            sculpt_groups: Default::default(),
            sculpt_bool: Default::default(),
            topo_edge: None,
            coord: Default::default(),
            variants: Default::default(),
            scene_nodes: Default::default(),
            attr_nodes: Default::default(),
            node_panes: Default::default(),
            link_pick: Default::default(),
            window_places: Default::default(),
            icon_palettes: false,
            tool_rail: true,
            zoom_to_pointer: true,
            last_component: SelectMode::Face,
            view_extras: Default::default(),
            time_bar: Default::default(),
            props_pages: Default::default(),
            props_nav: Default::default(),
            screenshot: cli.screenshot.clone(),
            screenshot_sent: false,
            start_state: cli.screenshot_state,
            shot: Default::default(),
            frames: 0,
            frame_times: Default::default(),
            bench: None,
            rig_tool: crate::rig_tools::RigTool::default(),
            deform_brush: None,
            clone_pick: None,
            lattice_edit: None,
            focus_pick: None,
            focus_panel: 0,
            last_frame: None,
            autosave_at: None,
            recovery_dir: None,
            anim: Default::default(),
            poses: Default::default(),
            characters: Default::default(),
            path_edit: Default::default(),
            clips: Default::default(),
            sequencer: Default::default(),
            capture: Default::default(),
            sound: Default::default(),
            sim: Default::default(),
            stage: Default::default(),
            render_ui: Default::default(),
            pictures: Default::default(),
            bake: Default::default(),
            spline: Default::default(),
            materials: Default::default(),
            groom: Default::default(),
            quad_remesh: None,
            agents: Default::default(),
            allow_agents: false,
            uv: Default::default(),
        };
        if let Some(port) = cli.control {
            app.agents.port = port;
            crate::agents::start(&mut app, ctx);
        }
        if let Some(n) = cli.bench_skin {
            crate::rig_tools::start_bench(&mut app, n, cli.bench_skin_dq);
        }
        if let Some(n) = cli.bench_frames {
            let polys = cli.bench_polys.unwrap_or(1_000_000);
            let seg = ((polys as f32 / 6.0).sqrt().ceil() as u32).clamp(4, 1024);
            if let Some(id) = crate::demo::sculpt(&mut app.doc, seg) {
                app.select_only(id);
            }
            app.workspace = Workspace::Sculpt;
            app.bench = Some(crate::viewport::Bench::new(n));
        }
        match cli.demo {
            Demo::Model => {
                if let Some(id) = crate::demo::model(&mut app.doc) {
                    app.select_only(id);
                }
                app.views[0].camera.target = Vec3::new(0.0, 0.8, 0.0);
                app.views[0].camera.distance = 10.0;
            }
            Demo::Sculpt => {
                if let Some(id) = crate::demo::sculpt(&mut app.doc, 410) {
                    app.select_only(id);
                }
                app.workspace = Workspace::Sculpt;
                app.views[0].camera = Camera { target: Vec3::new(0.0, 1.15, 0.0), yaw: 0.45, pitch: 0.18, distance: 4.6, ..Camera::default() };
            }
            Demo::BooleanParts => {
                if let Some(id) = crate::demo::boolean_parts(&mut app.doc) {
                    app.select_only(id);
                }
                app.set_workspace(Workspace::Sculpt);
                app.views[0].camera = Camera { target: Vec3::new(0.2, 0.2, 0.0), yaw: 0.6, pitch: 0.3, distance: 5.2, ..Camera::default() };
            }
            Demo::None => {}
        }
        if let Some(f) = cli.file.clone() {
            app.open_path(f);
        }
        if let Some(heat) = cli.uv_editor {
            app.uv.open = true;
            app.uv.heat = heat;
            if app.selection.is_empty()
                && let Some(id) = app.doc.scene.objects().iter().find(|o| matches!(o.kind, ObjectKind::Mesh { .. })).map(|o| o.id)
            {
                app.select_only(id);
            }
        }
        if let Some(ws) = cli.workspace {
            let ws = match ws {
                StartWorkspace::Model => Workspace::Model,
                StartWorkspace::Sculpt => Workspace::Sculpt,
                StartWorkspace::Paint => Workspace::Paint,
                StartWorkspace::Uv => Workspace::Uv,
                StartWorkspace::Animate => Workspace::Animate,
                StartWorkspace::Groom => Workspace::Groom,
                StartWorkspace::Nodes => Workspace::Nodes,
            };
            app.set_workspace(ws);
        }
        app.doc.dirty = false;
        app
    }

    pub(crate) fn apply_prefs(&mut self, p: crate::prefs::Prefs) {
        self.nav = match p.navigation.as_str() {
            "middle" => NavPreset::MiddleMouse,
            "right" => NavPreset::RightMouse,
            _ => NavPreset::AltMouse,
        };
        self.recent = p.recent.clone();
        if let Some(choice) = p.appearance.clone() {
            self.look.app = choice;
        }
        self.snap = p.snap;
        let pos = |v: f32, d: f32| if v.is_finite() && v > 0.0 { v } else { d };
        self.snap_steps = (pos(p.snap_move, 0.25), pos(p.snap_rotate_deg, 15.0), pos(p.snap_scale, 0.1));
        self.brush_px = p.brush_px.clamp(4.0, 800.0);
        self.user_presets = p
            .brush_presets
            .iter()
            .take(modelcraft_engine::sculpt::preset::MAX_PRESETS)
            .map(|b| modelcraft_engine::sculpt::preset::BrushPreset::new(&b.name, &b.brush))
            .collect();
        self.doc.keep_history = p.keep_history;
        self.layouts = crate::dock::Layouts::from_saved(&p.layouts);
        self.node_panes.inspector_width = crate::node_panes::clean_width(p.node_inspector_width);
        self.window_places = crate::window_places::cleaned(&p.window_places);
        self.uv.inspector = p.uv_inspector;
        self.uv.inspector_width = crate::uv_ui::clean_width(p.uv_inspector_width);
        self.allow_agents = p.allow_agents;
        self.assets.folders = p.asset_folders.iter().take(crate::assets_ui::MAX_FOLDERS).map(std::path::PathBuf::from).collect();
        self.shelf = crate::shelf::cleaned(p.shelf.clone());
        self.radial_custom = crate::radial::cleaned(&p.radial);
        self.show_grid = p.show_grid;
        self.show_axes = p.show_axes;
        self.show_wire = p.show_wire;
        self.show_patches = p.show_patches;
        self.tool_rail = p.tool_rail;
        self.zoom_to_pointer = p.zoom_to_pointer;
        self.snaps.pivot = crate::snap_ui::PivotMode::from_key(&p.pivot);
        self.gpu_subdivision = p.gpu_subdivision;
        self.unit = p.unit;
        self.language = p.language.clone().filter(|l| !l.is_empty());
        crate::i18n::set_language(self.language.as_deref());
        self.keymap = crate::keys::keymap(p.shortcuts);
        self.time_bar.prefs = p.transport.cleaned();
    }

    /// Write changed preferences (debounced by craft-settings).
    pub fn store_prefs(&mut self) {
        let nav = match self.nav {
            NavPreset::AltMouse => "alt",
            NavPreset::MiddleMouse => "middle",
            NavPreset::RightMouse => "right",
        };
        let presets = self.user_presets.clone();
        let layouts = self.layouts.to_saved();
        let (recent, snap, brush_px, keep_history, allow_agents) = (self.recent.clone(), self.snap, self.brush_px, self.doc.keep_history, self.allow_agents);
        let (shelf, grid, axes, wire, patches, unit, language) =
            (self.shelf.clone(), self.show_grid, self.show_axes, self.show_wire, self.show_patches, self.unit, self.language.clone());
        let (snap_move, snap_rotate_deg, snap_scale) = self.snap_steps;
        let gpu_subdivision = self.gpu_subdivision;
        let transport = self.time_bar.prefs.clone();
        let (tool_rail, zoom_to_pointer) = (self.tool_rail, self.zoom_to_pointer);
        let pivot = self.snaps.pivot.key();
        let node_inspector_width = self.node_panes.inspector_width;
        let (uv_inspector, uv_inspector_width) = (self.uv.inspector, self.uv.inspector_width);
        let window_places = self.window_places.clone();
        let radial = self.radial_custom.clone();
        let appearance = Some(self.look.app.clone()).filter(|c| *c != crate::appearance::follow_suite());
        let asset_folders: Vec<String> = self.assets.folders.iter().map(|f| f.display().to_string()).collect();
        if let Some(store) = &mut self.prefs {
            store.update(|p| {
                p.appearance = appearance;
                p.transport = transport;
                p.asset_folders = asset_folders;
                p.keep_history = keep_history;
                p.layouts = layouts;
                p.allow_agents = allow_agents;
                p.shelf = shelf;
                p.radial = radial;
                p.show_grid = grid;
                p.show_axes = axes;
                p.show_wire = wire;
                p.show_patches = patches;
                p.tool_rail = tool_rail;
                p.zoom_to_pointer = zoom_to_pointer;
                p.pivot = pivot.into();
                p.gpu_subdivision = gpu_subdivision;
                p.node_inspector_width = node_inspector_width;
                p.uv_inspector = uv_inspector;
                p.uv_inspector_width = uv_inspector_width;
                p.window_places = window_places;
                p.unit = unit;
                p.language = language;
                p.snap_move = snap_move;
                p.snap_rotate_deg = snap_rotate_deg;
                p.snap_scale = snap_scale;
                p.navigation = nav.into();
                p.recent = recent;
                p.snap = snap;
                p.brush_px = brush_px;
                p.brush_presets = presets;
            });
            let _ = store.tick(std::time::Instant::now());
        }
    }

    pub fn touch_recent(&mut self, path: &std::path::Path) {
        let mut p = crate::prefs::Prefs { recent: std::mem::take(&mut self.recent), ..Default::default() };
        p.touch_recent(path);
        self.recent = p.recent;
    }

    /// Run `p` now, or ask to save first when there are unsaved changes.
    pub fn guard(&mut self, p: Pending) {
        if self.doc.dirty && !self.doc.scene.is_empty() {
            self.pending = Some(p);
        } else {
            self.run_pending(p);
        }
    }

    pub fn run_pending(&mut self, p: Pending) {
        match p {
            Pending::New => {
                let keep = self.doc.keep_history;
                self.doc = Document::new();
                self.doc.keep_history = keep;
                self.selection.clear();
                self.components.clear();
                crate::script_ui::scene_loaded(self);
                self.start_autosave();
                self.status = tl!("New scene");
            }
            Pending::Open => self.open_dialog(),
            Pending::OpenPath(path) => self.open_path(path),
            Pending::Quit => {
                self.close_confirmed = true;
                self.quit_requested = true;
            }
        }
    }

    /// Answer to the save prompt: `Some(true)` save first, `Some(false)` discard, `None` cancel.
    pub fn answer_pending(&mut self, save: Option<bool>) {
        let Some(p) = self.pending.take() else { return };
        match save {
            None => {}
            Some(true) => {
                self.save();
                if !self.doc.dirty {
                    self.run_pending(p);
                }
            }
            Some(false) => {
                self.doc.dirty = false;
                self.run_pending(p);
            }
        }
    }

    /// Save a numbered copy next to the file (`name_v002.modelcraft`) and continue in it.
    pub fn save_incremental(&mut self) {
        let Some(path) = self.doc.path.clone() else {
            self.save_as();
            return;
        };
        let next = next_increment(&path);
        match self.doc.save_as(&next) {
            Ok(()) => {
                self.touch_recent(&next);
                self.status = crate::tlf!("Saved {file}", file = next.display());
            }
            Err(e) => self.status = crate::tlf!("Save failed: {error}", error = e),
        }
    }

    // ---- selection helpers ----

    pub fn active(&self) -> Option<ObjectId> {
        self.selection.last().copied().filter(|id| self.doc.scene.get(*id).is_some())
    }

    pub fn select_only(&mut self, id: ObjectId) {
        self.selection = vec![id];
        self.components.clear();
        if self.workspace == Workspace::Sculpt {
            self.begin_sculpt();
        }
    }

    /// The selected object when it can be a generator's input (a mesh or another generator).
    fn generator_input_candidate(&self) -> Option<ObjectId> {
        self.active().filter(|id| {
            matches!(
                self.doc.scene.get(*id).map(|o| &o.kind),
                Some(
                    ObjectKind::Mesh { .. }
                        | ObjectKind::SmoothCage { .. }
                        | ObjectKind::Array { .. }
                        | ObjectKind::Symmetry { .. }
                        | ObjectKind::Generator { .. }
                        | ObjectKind::SplineGenerator { .. }
                )
            )
        })
    }

    pub fn active_mesh(&self) -> Option<ObjectId> {
        self.active().filter(|id| matches!(self.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })))
    }

    /// The object whose components are edited: the active mesh, or a smooth cage's input.
    pub fn edit_target(&self) -> Option<ObjectId> {
        let a = self.active()?;
        match &self.doc.scene.get(a)?.kind {
            ObjectKind::Mesh { .. } => Some(a),
            ObjectKind::SmoothCage { .. } | ObjectKind::Array { .. } | ObjectKind::Symmetry { .. } | ObjectKind::Cloner { .. } => {
                self.doc.scene.children(a).into_iter().find(|c| matches!(self.doc.scene.get(*c).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })))
            }
            _ => None,
        }
    }

    pub fn component_count(&mut self) -> usize {
        let Some(id) = self.edit_target() else { return 0 };
        let m = self.doc.eval.steps_output(&self.doc.scene, id, usize::MAX).mesh;
        match self.mode {
            SelectMode::Object => 0,
            SelectMode::Vertex => m.vertex_count(),
            SelectMode::Edge => m.edge_count(),
            SelectMode::Face => m.face_count(),
        }
    }

    // ---- running commands ----

    pub fn run(&mut self, cmd: Command) -> bool {
        let label = cmd.label();
        match self.doc.execute(cmd) {
            Ok(out) => {
                if let Some(first) = out.created.first() {
                    self.selection = vec![*first];
                    self.components.clear();
                }
                self.status = match out.warnings.first() {
                    Some(w) => crate::tlf!("{action}: {warning}", action = label, warning = w),
                    None => label,
                };
                self.prune_selection();
                true
            }
            Err(e) => {
                self.status = crate::tlf!("{action} failed: {error}", action = label, error = e);
                false
            }
        }
    }

    pub fn prune_selection(&mut self) {
        let scene = &self.doc.scene;
        self.selection.retain(|id| scene.get(*id).is_some());
        let n = self.component_count();
        self.components.retain(|c| (*c as usize) < n);
    }

    pub fn set_workspace(&mut self, ws: Workspace) {
        if ws == self.workspace {
            return;
        }
        if self.workspace == Workspace::Sculpt {
            let _ = self.doc.execute(Command::EndSculpt);
        }
        self.workspace = ws;
        match ws {
            // The workspaces bring their window or panel up with them.
            Workspace::Uv if !self.uv.open => {
                crate::uv_ui::toggle(self);
                // A workspace switch shows the pane but takes no focus: only the editor's own
                // command does.
                self.uv.focus_pending = false;
            }
            Workspace::Animate => self.anim.open = true,
            _ => {}
        }
        if ws == Workspace::Sculpt {
            crate::sculpt_topo_ui::remember_edge(self);
            self.mode = SelectMode::Object;
            self.components.clear();
            self.begin_sculpt();
        }
        self.status = crate::tlf!("{workspace} workspace", workspace = ws.label());
    }

    pub fn begin_sculpt(&mut self) {
        // A boolean of sculpted parts: sculpt one of its parts.
        let Some(id) = self.edit_target().or_else(|| crate::sculpt_bool_ui::sculpt_target(self)) else {
            self.status = tl!("Select a mesh to sculpt");
            return;
        };
        if self.doc.sculpt.as_ref().is_some_and(|s| s.id == id) {
            return;
        }
        if self.doc.ensure_session(id).is_err() {
            self.run(Command::BeginSculpt { id });
            self.selection = vec![id];
        }
    }

    pub fn add_step(&mut self, op: StepOp) {
        let Some(id) = self.edit_target() else {
            self.status = tl!("Select a mesh first");
            return;
        };
        if self.run(Command::AddStep { id, op }) {
            self.selection = vec![id];
            self.components.clear();
        }
    }

    fn selected_vec(&self) -> Vec<u32> {
        self.components.iter().copied().collect()
    }

    pub fn act(&mut self, ctx: &egui::Context, a: Action) {
        use Action::*;
        // An action in the middle of dragging a spline point abandons the drag first, so the
        // preview never outlives it (Undo, Delete, a tool switch and Escape all come through here).
        crate::spline_pen::cancel_drag(self);
        match a {
            New => self.guard(Pending::New),
            Open => self.guard(Pending::Open),
            SaveIncremental => self.save_incremental(),
            KeyboardShortcuts => self.shortcuts_state = Some(craft_menu::shortcuts::DialogState::new()),
            ToggleSnap => {
                self.snap = !self.snap;
                self.status = if self.snap { tl!("Snapping on") } else { tl!("Snapping off") };
            }
            SelectLoop | SelectRing | GrowSelection | ShrinkSelection => self.selection_op(a),
            Bridge => {
                let faces = self.selected_vec();
                match (self.mode, faces.as_slice()) {
                    (SelectMode::Face, [a, b]) => self.add_step(StepOp::Bridge { a: *a, b: *b }),
                    _ => self.status = tl!("Bridge needs exactly two selected faces (face mode)"),
                }
            }
            FillHole => match (self.mode, self.components.iter().next()) {
                (SelectMode::Edge, Some(&edge)) => self.add_step(StepOp::FillHole { edge }),
                _ => self.status = tl!("Fill hole needs a selected border edge (edge mode)"),
            },
            Mirror(axis) => self.add_step(StepOp::Mirror { axis: u32::from(axis), weld: 1e-4 }),
            Save => self.save(),
            SaveAs => self.save_as(),
            Import => self.import_dialog(),
            ExportGlb => self.export_dialog("glb"),
            ExportObj => self.export_dialog("obj"),
            ExportStl => self.export_dialog("stl"),
            ExportFbx => self.export_dialog("fbx"),
            Export3mf => self.export_dialog("3mf"),
            ExportUsda => self.export_dialog("usda"),
            ExportAbc => self.export_dialog("abc"),
            Undo => {
                self.drag = None;
                self.run(Command::Undo);
                // Undoing a history step made while sculpting (trim, split, decimate) ends the
                // session; carry on sculpting the same object.
                if self.workspace == crate::app::Workspace::Sculpt && self.doc.sculpt.is_none() {
                    self.begin_sculpt();
                }
                self.status = tl!("Undo");
            }
            Redo => {
                self.drag = None;
                self.run(Command::Redo);
                // Undoing a history step made while sculpting (trim, split, decimate) ends the
                // session; carry on sculpting the same object.
                if self.workspace == crate::app::Workspace::Sculpt && self.doc.sculpt.is_none() {
                    self.begin_sculpt();
                }
                self.status = tl!("Redo");
            }
            Anim(a) => crate::anim_ui::act(self, a),
            NodeEdit(c) => crate::node_panes::act(self, ctx, c),
            Rig(a) => crate::rig_ui::act(self, a),
            Sim(a) => crate::sim_ui::act(self, a),
            Nurbs(a) => crate::nurbs_ui::act(self, a),
            Stage(a) => crate::stage_ui::act(self, a),
            Render(a) => crate::render_ui::act(self, ctx, a),
            Bake(a) => crate::bake_ui::act(self, ctx, a),
            Spline(a) => crate::spline_ui::act(self, a),
            Material(a) => crate::matgraph_ui::act(self, a),
            Hair(a) => crate::hair_ui::act(self, a),
            Sculpt(a) => crate::sculpt_groups_ui::act(self, ctx, a),
            Uv(a) => crate::uv_ui::act(self, a),
            ViewExtra(a) => crate::view_extras::act(self, a),
            ViewSetting(c) => crate::view_header::run(self, c),
            Delete => {
                // Selected spline points go first; with none selected it deletes objects as before.
                if crate::spline_pen::delete_points(self) {
                    return;
                }
                if self.mode != SelectMode::Object && !self.components.is_empty() {
                    let sel = self.selected_vec();
                    let op = match self.mode {
                        SelectMode::Vertex => StepOp::DeleteVertices { verts: sel },
                        SelectMode::Edge => StepOp::DeleteEdges { edges: sel },
                        _ => StepOp::DeleteFaces { faces: sel },
                    };
                    self.add_step(op);
                } else if !self.selection.is_empty() {
                    // A refused delete (a locked object) keeps the selection.
                    let ids = self.selection.clone();
                    if self.run(Command::Delete { ids }) {
                        self.selection.clear();
                    }
                }
            }
            Duplicate => {
                if let Some(id) = self.active() {
                    self.run(Command::Duplicate { id });
                }
            }
            Rename => {
                if let Some(id) = self.active() {
                    let name = self.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
                    self.rename = Some((id, name));
                }
            }
            Frame => self.frame_selection(),
            ToggleQuad => self.quad = !self.quad,
            Workspace(ws) => self.set_workspace(ws),
            ModeObject => self.switch_mode(SelectMode::Object),
            ModeVertex => self.switch_mode(SelectMode::Vertex),
            ModeEdge => self.switch_mode(SelectMode::Edge),
            ModeFace => self.switch_mode(SelectMode::Face),
            ToggleComponentMode => self.toggle_component_mode(),
            ToolSelect => self.tool = Tool::Select,
            ToolMove => self.tool = Tool::Move,
            ToolRotate => self.tool = Tool::Rotate,
            ToolScale => self.tool = Tool::Scale,
            ToolTransform => self.tool = Tool::Transform,
            AddPrimitive(kind) => {
                self.run(Command::AddPrimitive { kind: kind.into(), name: None, parent: None });
            }
            AddCage => {
                let input = self.active_mesh();
                self.run(Command::AddSmoothCage { input, levels: 2 });
            }
            AddDeformer(kind) => match self.active_mesh() {
                Some(target) => {
                    self.run(Command::AddDeformer { kind: kind.into(), target });
                }
                None => self.status = tl!("Select a mesh to deform"),
            },
            AddArray(kind) => {
                let input = self.generator_input_candidate();
                self.run(Command::AddArray { kind: kind.into(), input });
            }
            AddGenerator(kind) => {
                // Meshes that are selected go inside (all of them for a generator that joins them,
                // the active one for the others); with none, the generator makes its own.
                let scene = &self.doc.scene;
                let takes_many = modelcraft_engine::scene::generator::Generator::default_of(kind).is_some_and(|g| g.takes_many());
                let makes = |id: &ObjectId| scene.get(*id).is_some_and(|o| o.kind.makes_geometry()) && !scene.is_cage_input(*id);
                let mut inputs: Vec<ObjectId> =
                    if takes_many { self.selection.iter().copied().filter(makes).collect() } else { self.active().filter(makes).into_iter().collect() };
                inputs.dedup();
                self.run(Command::Procedural(modelcraft_engine::ProceduralCommand::AddGenerator { kind: kind.into(), inputs }));
            }
            AddSymmetry => {
                let input = self.generator_input_candidate();
                self.run(Command::AddSymmetry { input, axis: 0 });
            }
            AddField(kind) => {
                // Into the selected deformer, or the deformer a selected field already sits in.
                let scene = &self.doc.scene;
                let target = self.active().and_then(|a| match scene.get(a).map(|o| (&o.kind, o.parent)) {
                    Some((ObjectKind::Deformer { .. } | ObjectKind::CloneModifier { .. }, _)) => Some(a),
                    Some((ObjectKind::Field { .. }, Some(p))) => Some(p),
                    _ => None,
                });
                match target {
                    Some(target) => {
                        self.run(Command::AddField { kind: kind.into(), target });
                    }
                    None => self.status = tl!("Select a deformer or a clone modifier for the falloff field"),
                }
            }
            AddCloner(kind) => {
                // The selected object that makes geometry (a mesh, smooth cage or generator) becomes
                // the source; a selected spline is the path of the Spline layout; with neither, a
                // small cube is made.
                let input = self.active().filter(|id| {
                    let scene = &self.doc.scene;
                    scene.get(*id).is_some_and(|o| o.kind.makes_geometry()) || (kind == "spline" && scene.is_spline(*id))
                });
                self.run(Command::AddCloner { kind: kind.into(), input });
            }
            AddCloneModifier(kind) => {
                // Into the selected clone generator, or the generator a selected modifier sits in.
                let scene = &self.doc.scene;
                let cloner = self.active().and_then(|a| match scene.get(a).map(|o| (&o.kind, o.parent)) {
                    Some((ObjectKind::Cloner { .. }, _)) => Some(a),
                    Some((ObjectKind::CloneModifier { .. }, Some(p))) => Some(p),
                    _ => None,
                });
                match cloner {
                    Some(cloner) => {
                        self.run(Command::AddCloneModifier { kind: kind.into(), cloner });
                    }
                    None => self.status = tl!("Select a clone generator for the modifier"),
                }
            }
            AddGroup => {
                self.run(Command::AddGroup { name: None });
            }
            Extrude => crate::modeling_ui::extrude(self),
            ExtrudeAlongSpline => crate::modeling_ui::extrude_along_spline(self, None),
            Inset => self.face_op(|f, p| StepOp::Inset { faces: f, amount: p.inset }),
            Bevel => crate::modeling_ui::bevel(self),
            LoopCut => crate::modeling_ui::loop_cut(self),
            Merge => {
                if self.mode == SelectMode::Vertex && self.components.len() > 1 {
                    self.add_step(StepOp::Merge { verts: self.selected_vec() });
                } else {
                    self.status = tl!("Merge needs two or more selected vertices");
                }
            }
            Subdivide => {
                let levels = self.ops.subdivide;
                self.add_step(StepOp::Subdivide { levels });
            }
            Triangulate => self.add_step(StepOp::Triangulate),
            Flip => {
                let faces = if self.mode == SelectMode::Face { self.selected_vec() } else { Vec::new() };
                self.add_step(StepOp::Flip { faces });
            }
            Collapse => {
                if let Some(id) = self.edit_target() {
                    self.run(Command::Collapse { id });
                    self.components.clear();
                }
            }
            BakeToMesh => match self.selection.first().copied() {
                // The engine says why when the object is not a generator or cannot be baked.
                Some(id) => {
                    self.run(Command::BakeToMesh { id });
                }
                None => self.status = tl!("Select a generator to bake it into a mesh"),
            },
            SelectAll => {
                if self.mode == SelectMode::Object {
                    self.selection = self.doc.scene.objects().iter().map(|o| o.id).collect();
                } else {
                    let n = self.component_count() as u32;
                    self.components = (0..n).collect();
                }
            }
            SelectNone => {
                if self.palette.is_some() || self.numeric.is_some() || self.rename.is_some() {
                    self.palette = None;
                    self.numeric = None;
                    self.rename = None;
                } else if !self.components.is_empty() {
                    self.components.clear();
                } else {
                    self.selection.clear();
                }
            }
            Brush(k) => {
                let keep = self.brush.clone();
                self.brush = BrushSettings::new(k, keep.radius);
                (self.brush.symmetry, self.brush.falloff, self.brush.live_detail) = (keep.symmetry, keep.falloff, keep.live_detail);
                self.brush.live_collapse = keep.live_collapse;
                (self.brush.hardness, self.brush.stroke, self.brush.spacing, self.brush.stamp) = (keep.hardness, keep.stroke, keep.spacing, keep.stamp);
                self.status = crate::tlf!("{brush} brush", brush = crate::actions::brush_label(k));
                // Choosing a brush leaves the tools that add geometry.
                if self.sculpt_groups.tool.adds() {
                    self.sculpt_groups.tool = crate::sculpt_groups_ui::RegionTool::Brush;
                    crate::sculpt_insert_ui::cancel(self);
                }
            }
            TopoSymmetry => crate::sculpt_topo_ui::toggle(self),
            FindTopoPairs => crate::sculpt_topo_ui::find_pairs(self),
            Symmetry => {
                self.brush.symmetry.x = !self.brush.symmetry.x;
                self.status = if self.brush.symmetry.x { tl!("X symmetry on") } else { tl!("X symmetry off") };
            }
            MaskClear => self.mask(modelcraft_engine::MaskOp::Clear),
            MaskInvert => self.mask(modelcraft_engine::MaskOp::Invert),
            MaskFill => self.mask(modelcraft_engine::MaskOp::Fill),
            MaskOp(op) => self.mask(op),
            Morph(op) => self.sculpt_layer_command(|id| Command::SculptMorph { id, op }),
            BrushBigger => self.brush_px = (self.brush_px * 1.15).min(800.0),
            BrushSmaller => self.brush_px = (self.brush_px / 1.15).max(4.0),
            DetailUp => self.sculpt_layer_command(|id| Command::SculptDetail { id, op: modelcraft_engine::DetailOp::Up }),
            DetailDown => self.sculpt_layer_command(|id| Command::SculptDetail { id, op: modelcraft_engine::DetailOp::Down }),
            DetailFlatten => self.sculpt_layer_command(|id| Command::SculptDetail { id, op: modelcraft_engine::DetailOp::Flatten }),
            DetailReconstruct => crate::sculpt_reconstruct_ui::reconstruct(self),
            LiveDetail => crate::sculpt_ui::toggle_live_detail(self),
            EvenRemesh => crate::sculpt_ui::even_remesh(self),
            CloseHoles => crate::sculpt_ui::close_holes(self),
            QuadRemesh => crate::quad_remesh_ui::open(self),
            ShapeAdd => self.sculpt_layer_command(|id| Command::SculptShape { id, op: modelcraft_engine::ShapeOp::Add { name: None } }),
            ViewPerspective => self.set_view(ViewPreset::Perspective),
            ViewFront => self.set_view(ViewPreset::Front),
            ViewRight => self.set_view(ViewPreset::Right),
            ViewTop => self.set_view(ViewPreset::Top),
            TransformDialog => self.numeric = Some(NumericTransform::default()),
            Palette => self.palette = Some(crate::panels::Palette::default()),
            SceneNodes => crate::scene_nodes_ui::toggle(self),
            AttributeNodes => crate::attr_nodes_ui::toggle(self),
            VariantsPanel => {
                // Show the panel (it is off by default) and put the keyboard focus in it.
                if !self.layouts.shown(self.workspace, PanelId::Variants) {
                    crate::dock::move_panel(self, PanelId::Variants, crate::dock::Move::Show);
                }
                self.layouts.raise(crate::dock::Pane::Variants);
                let idx = PanelId::ALL.iter().position(|x| *x == PanelId::Variants).unwrap_or(0);
                ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("panel-focus", idx))));
            }
            TimeBar => {
                self.time_bar.hidden = !self.time_bar.hidden;
                self.status = if self.time_bar.hidden { tl!("Time bar hidden") } else { tl!("Time bar shown") };
            }
            ReferenceImage => crate::reference_image::pick(self),
            SaveView => crate::saved_views::save(self, self.active_view.min(3)),
            StackedLayout => {
                *self.layouts.get_mut(self.workspace) = crate::dock::stacked_layout();
                self.status = tl!("Panels: the scene tree over Properties, Coordinates under them (Reset Panels goes back)");
            }
            ToolRail => {
                self.tool_rail = !self.tool_rail;
                self.status = if self.tool_rail { tl!("Tool rail shown") } else { tl!("Tool rail hidden") };
            }
            IconPalettes => {
                self.icon_palettes = !self.icon_palettes;
                self.status = if self.icon_palettes { tl!("Icon palettes shown") } else { tl!("Icon palettes hidden") };
            }
            CoordinatePanel => {
                // Show the panel (it is off by default) and put the keyboard focus in it.
                if !self.layouts.shown(self.workspace, PanelId::Coordinates) {
                    crate::dock::move_panel(self, PanelId::Coordinates, crate::dock::Move::Show);
                }
                self.layouts.raise(crate::dock::Pane::Coordinates);
                let idx = PanelId::ALL.iter().position(|x| *x == PanelId::Coordinates).unwrap_or(0);
                ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("panel-focus", idx))));
            }
            NextPanel => {
                // Next panel that is shown in this workspace.
                let shown = self.layouts.shown_panels(self.workspace);
                if !shown.is_empty() {
                    self.focus_panel = self.focus_panel.wrapping_add(1);
                    let p = shown.get(self.focus_panel % shown.len()).copied().unwrap_or(PanelId::Tree);
                    self.layouts.raise(crate::dock::Pane::of(p));
                    let idx = PanelId::ALL.iter().position(|x| *x == p).unwrap_or(0);
                    ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("panel-focus", idx))));
                }
            }
            About => self.about = true,
            RenderView => crate::render_view::toggle(self, ctx),
            ScriptWindow => crate::script_ui::toggle(self),
            ScriptRun => crate::script_ui::run_editor(self, false),
            ScriptRunSelection => crate::script_ui::run_editor(self, true),
            ScriptRecord => crate::script_macro::toggle(self),
            PluginsWindow => crate::plugin_ui::toggle(self),
            MeshTool(t) => crate::mesh_tools::run(self, t),
            RadialMenu => crate::radial::open(self, ctx),
            Preferences => crate::prefs_ui::open(self),
            Objects(op) => crate::object_manager::run(self, op),
            Snap(op) => crate::snap_ui::run(self, op),
            Organize(op) => crate::organize_ui::run(self, op),
            Cut(op) => crate::cut_ui::run(self, op),
            Parts(op) => crate::parts_ui::run(self, op),
            BoolParts(op) => crate::sculpt_bool_ui::run(self, op),
            Volume(op) => crate::volume_ui::run(self, op),
            BridgeOp(op) => crate::bridge_ui::run(self, op),
            Crease(op) => crate::crease_ui::run(self, op),
            Normals(op) => crate::normals_ui::run(self, op),
            Transfer(op) => crate::transfer_ui::run(self, op),
            BoolSelect(op) => crate::bool_select_ui::run(self, op),
            Slide(op) => crate::slide_ui::run(self, op),
            Poly(op) => crate::poly_ui::run(self, op),
            Retopo(op) => crate::retopo_ui::run(self, op),
            Soft(op) => crate::soft_ui::run(self, op),
            Assets(op) => crate::assets_ui::run(self, op, ctx),
            Link(op) => crate::links_ui::run(self, op),
            Paint(op) => crate::paint_ui::run(self, op),
            MatPaint(op) => crate::matpaint_ui::run(self, op),
            TexPaint(op) => crate::texture_paint_ui::run(self, op),
            ProjPaint(op) => crate::projection_paint_ui::run(self, op),
            Proc(op) => crate::proc_ui::run(self, op),
        }
    }

    fn selection_op(&mut self, a: Action) {
        use modelcraft_engine::ops::select;
        let Some(id) = self.edit_target() else { return };
        let m = self.doc.eval.steps_output(&self.doc.scene, id, usize::MAX).mesh;
        let kind = match self.mode {
            SelectMode::Vertex => select::Kind::Vertex,
            SelectMode::Edge => select::Kind::Edge,
            SelectMode::Face => select::Kind::Face,
            SelectMode::Object => {
                self.status = tl!("Pick a component mode first");
                return;
            }
        };
        let sel = self.selected_vec();
        let new: BTreeSet<u32> = match a {
            Action::SelectLoop | Action::SelectRing if kind != select::Kind::Edge => {
                self.status = tl!("Loops and rings work in edge mode");
                return;
            }
            Action::SelectLoop => select::loops(&m, &sel).into_iter().collect(),
            Action::SelectRing => select::rings(&m, &sel).into_iter().collect(),
            Action::GrowSelection => select::grow(&m, kind, &self.components),
            _ => select::shrink(&m, kind, &self.components),
        };
        self.components = new;
        self.status = crate::tlf!("{count} components selected", count = self.components.len());
    }

    fn sculpt_layer_command(&mut self, cmd: impl FnOnce(ObjectId) -> Command) {
        if let Some(id) = self.doc.sculpt.as_ref().map(|s| s.id) {
            self.run(cmd(id));
        } else {
            self.status = tl!("Detail levels and shape layers work in the Sculpt workspace");
        }
    }

    fn mask(&mut self, op: modelcraft_engine::MaskOp) {
        if let Some(id) = self.doc.sculpt.as_ref().map(|s| s.id) {
            self.run(Command::SculptMask { id, op });
        } else {
            self.status = tl!("Masks work in the Sculpt workspace");
        }
    }

    fn face_op(&mut self, f: impl Fn(Vec<u32>, &OpParams) -> StepOp) {
        if self.mode == SelectMode::Face && !self.components.is_empty() {
            let op = f(self.selected_vec(), &self.ops);
            self.add_step(op);
        } else {
            self.status = tl!("Select faces first (face mode)");
        }
    }

    /// Switch the selection mode. The workspaces that edit the scene and Paint (whose fills use
    /// the face selection) keep their workspace; Sculpt, which works on the whole mesh, goes to
    /// Model.
    pub fn set_mode(&mut self, m: SelectMode) {
        if !self.workspace.models() && self.workspace != Workspace::Paint {
            self.set_workspace(Workspace::Model);
        }
        if m != SelectMode::Object && self.edit_target().is_none() {
            self.status = tl!("Select a mesh to edit its components");
            return;
        }
        if m != SelectMode::Object {
            self.last_component = m;
        }
        self.mode = m;
        self.components.clear();
    }

    /// The mode commands: [`Self::set_mode`], then the new mode in the status line (a live
    /// region, so it is announced).
    fn switch_mode(&mut self, m: SelectMode) {
        self.set_mode(m);
        if self.mode == m {
            self.status = crate::tool_rail::mode_status(m);
        }
    }

    /// From Object mode to the component mode used last (Face the first time), from a component
    /// mode back to Object.
    pub fn toggle_component_mode(&mut self) {
        let to = if self.mode == SelectMode::Object { self.last_component } else { SelectMode::Object };
        self.switch_mode(to);
    }

    fn set_view(&mut self, p: ViewPreset) {
        self.set_view_of(self.active_view, p);
    }

    /// Give view `i` a preset camera, keeping what it looks at and how far away.
    pub fn set_view_of(&mut self, i: usize, p: ViewPreset) {
        let v = &mut self.views[i.min(3)];
        let (target, distance) = (v.camera.target, v.camera.distance);
        v.camera = Camera::preset(p);
        v.camera.target = target;
        v.camera.distance = distance;
        v.preset = p;
    }

    pub fn frame_selection(&mut self) {
        let ids: Vec<ObjectId> = if self.selection.is_empty() { self.doc.scene.objects().iter().map(|o| o.id).collect() } else { self.selection.clone() };
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for id in ids {
            if let Some((a, b)) = crate::spline_ui::world_bounds(self, id) {
                lo = lo.min(a);
                hi = hi.max(b);
                continue;
            }
            let m = self.doc.eval.evaluate(&self.doc.scene, id).mesh;
            if m.vertex_count() == 0 {
                continue;
            }
            let w = self.doc.scene.world_matrix(id);
            let (a, b) = m.bounds();
            for c in [a, b, Vec3::new(a.x, b.y, a.z), Vec3::new(b.x, a.y, b.z)] {
                let p = w.transform_point3(c);
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        if lo.x <= hi.x {
            let i = self.active_view.min(3);
            self.views[i].camera.frame(lo, hi);
        }
    }

    /// Apply the numeric transform: to the selected components as a history step, or to the
    /// active object's transform.
    pub fn apply_numeric(&mut self, n: NumericTransform) {
        let r = n.rotate_deg * (std::f32::consts::PI / 180.0);
        let rot = Quat::from_euler(glam::EulerRot::XYZ, r.x, r.y, r.z);
        if self.mode != SelectMode::Object && !self.components.is_empty() {
            let verts = self.component_vertices();
            let (soft, symmetry) = (self.modeling.soft.soft(), self.modeling.soft.sym());
            self.add_step(StepOp::MoveVertices { verts, translate: n.translate, rotate: rot, scale: n.scale, soft, symmetry });
        } else if let Some(id) = self.active() {
            let Some(t) = self.doc.scene.get(id).map(|o| o.transform) else { return };
            self.run(Command::SetTransform { id, transform: n.applied_to(t) });
        }
    }

    /// The vertices of the selected components.
    pub fn component_vertices(&mut self) -> Vec<u32> {
        let Some(id) = self.edit_target() else { return Vec::new() };
        let m = self.doc.eval.steps_output(&self.doc.scene, id, usize::MAX).mesh;
        let mut out = BTreeSet::new();
        for c in &self.components {
            match self.mode {
                SelectMode::Vertex => {
                    out.insert(*c);
                }
                SelectMode::Edge => {
                    let (a, b) = m.edge_vertices(*c);
                    out.insert(a);
                    out.insert(b);
                }
                SelectMode::Face => out.extend(m.face_vertices(*c)),
                SelectMode::Object => {}
            }
        }
        out.into_iter().filter(|v| (*v as usize) < m.vertex_count()).collect()
    }

    // ---- files ----

    pub fn open_path(&mut self, path: PathBuf) {
        self.touch_recent(&path);
        let is_project = path.extension().is_some_and(|e| e == modelcraft_engine::formats::project::EXTENSION);
        if is_project {
            match Document::open(&path) {
                Ok(mut doc) => {
                    let pending = doc.pending_recovery;
                    doc.keep_history = self.doc.keep_history;
                    let note = doc.history_note.take();
                    self.doc = doc;
                    self.selection.clear();
                    self.components.clear();
                    crate::script_ui::scene_loaded(self);
                    self.status = match note {
                        Some(n) => crate::tlf!("Opened {file}. {note}", file = path.display(), note = history_note(&n)),
                        None => crate::tlf!("Opened {file}", file = path.display()),
                    };
                    if pending > 0 {
                        self.recovery = Some(path);
                    }
                    crate::links_ui::opened(self);
                    self.frame_selection();
                }
                Err(e) => self.status = crate::tlf!("Could not open {file}: {error}", file = path.display(), error = e),
            }
        } else {
            self.run(Command::Import { path: path.display().to_string(), up: self.exchange.up, scale: self.exchange.scale });
            crate::script_ui::scene_loaded(self);
            self.frame_selection();
        }
    }

    pub fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("ModelCraft", &["modelcraft"])
            .add_filter(tl!("3D files"), &["glb", "gltf", "obj", "stl", "ply", "fbx", "3mf", "usda", "usd", "usdz", "usdc", "abc"])
            .pick_file()
        {
            self.open_path(p);
        }
    }

    fn import_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter(tl!("3D files"), &["glb", "gltf", "obj", "stl", "ply", "fbx", "3mf", "usda", "usd", "usdz", "usdc", "abc"])
            .pick_file()
        {
            self.run(Command::Import { path: p.display().to_string(), up: self.exchange.up, scale: self.exchange.scale });
        }
    }

    fn export_dialog(&mut self, ext: &str) {
        // USD is written as text (.usda) or as a package (.usdz).
        let exts: &[&str] = if ext == "usda" { &["usda", "usdz"] } else { &[ext] };
        if let Some(p) = rfd::FileDialog::new().add_filter(ext.to_uppercase(), exts).set_file_name(format!("model.{ext}")).save_file() {
            match self.doc.export_report(&p, modelcraft_engine::formats::exchange::Convert { up: self.exchange.up, scale: self.exchange.scale }) {
                Ok(notes) if notes.is_empty() => self.status = crate::tlf!("Exported {file}", file = p.display()),
                // What the file could not keep as it is in the scene (a reference written as a
                // copy, a rig): the user should know.
                Ok(notes) => self.status = crate::tlf!("Exported {file}; {notes}", file = p.display(), notes = notes.join("; ")),
                Err(e) => self.status = crate::tlf!("Export failed: {error}", error = e),
            }
        }
    }

    pub fn save(&mut self) {
        if self.doc.path.is_none() {
            self.save_as();
            return;
        }
        match self.doc.save() {
            Ok(()) => {
                if let Some(p) = self.doc.path.clone() {
                    self.touch_recent(&p);
                }
                self.status = tl!("Saved");
            }
            Err(e) => self.status = crate::tlf!("Save failed: {error}", error = e),
        }
    }

    pub fn save_as(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("ModelCraft", &["modelcraft"]).set_file_name("scene.modelcraft").save_file() {
            match self.doc.save_as(&p) {
                Ok(()) => {
                    self.touch_recent(&p);
                    self.status = crate::tlf!("Saved {file}", file = p.display());
                }
                Err(e) => self.status = crate::tlf!("Save failed: {error}", error = e),
            }
        }
    }

    /// Untitled documents journal into the recovery folder from the start.
    fn start_autosave(&mut self) {
        let Some(dir) = self.recovery_dir.clone() else { return };
        if self.doc.path.is_some() {
            return;
        }
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let snap = dir.join("untitled.modelcraft");
        let journal = modelcraft_engine::formats::journal::path_for(&snap);
        // An earlier session left work behind: offer it before starting over.
        if journal.is_file()
            && std::fs::metadata(&journal).map(|m| m.len() > 0).unwrap_or(false)
            && self.recovery.is_none()
            && self.screenshot.is_none()
            && self.bench.is_none()
        {
            self.recovery = Some(snap);
            return;
        }
        let _ = self.doc.checkpoint(&snap);
        self.autosave_at = Some(std::time::Instant::now());
    }

    /// Every few minutes: an untitled document is snapshotted (and its journal restarted);
    /// every document's journal is forced to disk.
    pub fn autosave_tick(&mut self) {
        let due = self.autosave_at.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(180));
        if !due || self.stroke.is_some() || self.drag.is_some() {
            return;
        }
        self.autosave_at = Some(std::time::Instant::now());
        self.doc.sync_journal();
        if self.doc.path.is_none()
            && self.doc.dirty
            && let Some(dir) = self.recovery_dir.clone()
        {
            let _ = self.doc.checkpoint(&dir.join("untitled.modelcraft"));
        }
    }

    pub fn recover(&mut self, accept: bool) {
        let Some(p) = self.recovery.take() else { return };
        let journal = modelcraft_engine::formats::journal::path_for(&p);
        if self.doc.path.as_deref() == Some(p.as_path()) {
            if accept {
                match self.doc.recover() {
                    Ok(n) => self.status = crate::tlf!("Recovered {count} changes", count = n),
                    Err(e) => self.status = crate::tlf!("Recovery failed: {error}", error = e),
                }
            } else {
                self.doc.discard_recovery();
            }
            return;
        }
        // Untitled recovery: the snapshot plus its journal.
        if accept {
            let mut doc = if p.is_file() { Document::open(&p).unwrap_or_default() } else { Document::new() };
            let n = doc.recover_from(&journal).unwrap_or(0);
            doc.path = None;
            self.doc = doc;
            self.status = crate::tlf!("Recovered {count} changes", count = n);
            self.frame_selection();
        }
        let _ = std::fs::remove_file(&journal);
        self.start_autosave();
    }

    /// Window title: file name, unsaved marker.
    pub fn title(&self) -> String {
        let name = self.doc.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tl!("Untitled"));
        format!("{}{} — ModelCraft", if self.doc.dirty { "• " } else { "" }, name)
    }
}

/// The theme and mode the command line asks for this run (`--theme`, `--mode`).
fn run_choice(cli: &Cli) -> craft_theme::AppChoice {
    let theme = cli.theme.as_deref().and_then(|id| craft_theme::ThemeId::parse(id).ok()).map(craft_theme::ThemePair::same);
    craft_theme::AppChoice::new(theme, cli.mode, None)
}

impl eframe::App for ModelApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.gpu.is_none() && !self.gpu_failed {
            match frame.wgpu_render_state() {
                Some(rs) => self.gpu = Some(crate::gpu::GpuState::new(rs.clone())),
                None => self.gpu_failed = true,
            }
        }
        self.autosave_tick();
        self.store_prefs();
        if self.quit_requested {
            self.quit_requested = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.title()));
        // Closing with unsaved changes asks first (the runtime owns the window's close request).
        self.close_path(ctx);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, _raw_input: &mut egui::RawInput) {
        self.before_input(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        crate::framework::before_ui(ui.ctx(), frame);
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        crate::script_recover::flush(self);
        self.store_prefs();
        if let Some(store) = &mut self.prefs {
            let _ = store.flush();
        }
        if let Some(dir) = &self.recovery_dir
            && !self.doc.dirty
        {
            let _ = std::fs::remove_file(modelcraft_engine::formats::journal::path_for(&dir.join("untitled.modelcraft")));
        }
    }
}

impl ModelApp {
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = std::time::Instant::now();
        if let Some(t) = self.last_frame {
            self.frame_times.push_back(now.duration_since(t).as_secs_f32());
            if self.frame_times.len() > 120 {
                self.frame_times.pop_front();
            }
        }
        self.last_frame = Some(now);
        self.frames += 1;
        if let Some(s) = self.start_state.take() {
            crate::shot_state::apply(self, &ctx, s);
        }
        self.refresh_theme(&ctx);
        crate::framework::return_window_escape(&ctx);
        crate::agents::tick(self);
        // Before the shortcuts, so Escape stops a running bake instead of clearing the selection.
        crate::sim_ui::tick(self, &ctx);
        crate::quad_remesh_ui::window(self, &ctx);
        crate::render_ui::tick(self, &ctx);
        crate::bake_ui::tick(self, &ctx);
        self.shortcuts(&ctx);
        crate::constraint_ui::tick(self);
        crate::script_ui::tick(self);
        crate::links_ui::tick(self, &ctx);
        crate::script_recover::tick(self, &ctx);
        crate::panels::menu_bar(self, ui);
        crate::panels::toolbar(self, ui);
        crate::panels::tool_options(self, ui);
        crate::script_ui::quick_strip(self, ui);
        crate::shelf::bar(self, ui);
        crate::panels::status_bar(self, ui);
        crate::anim_ui::bottom_panel(self, ui);
        crate::uv_ui::sync_pane(self);
        crate::render_view::sync_pane(self, ui.ctx());
        crate::create_menu::palettes(self, ui);
        crate::tool_rail::show(self, ui);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(crate::theme::panel())).show(ui, |ui| crate::dock::show(self, ui));
        crate::keys::dialog(self, ui);
        crate::panels::dialogs(self, &ctx);
        crate::prefs_ui::show(self, &ctx);
        crate::markers_ui::dialog(self, &ctx);
        crate::organize_ui::show(self, &ctx);
        crate::radial::show(self, &ctx);
        self.screenshot_tick(&ctx);
        crate::capture_ui::tick(self, &ctx);
        crate::keys::end_frame(&ctx);
        if self.stroke.is_some() || self.drag.is_some() || self.bench.is_some() || self.anim.playback.playing {
            ctx.request_repaint();
        }
    }

    /// Closing with unsaved changes asks first (screenshots and benchmarks close on their own):
    /// holds the window and opens the Unsaved Changes prompt.
    pub(crate) fn wants_to_hold_close(&mut self) -> bool {
        let hold = self.doc.dirty && !self.doc.scene.is_empty() && !self.close_confirmed && self.screenshot.is_none() && self.bench.is_none();
        if hold {
            self.pending = Some(Pending::Quit);
        }
        hold
    }

    /// Applies the theme again when the suite selection, ModelCraft's choice or the system's mode
    /// changed.
    pub fn refresh_theme(&mut self, ctx: &egui::Context) {
        let system = ctx.input(|i| i.raw.system_theme).map(|t| match t {
            egui::Theme::Dark => craft_theme::Mode::Dark,
            egui::Theme::Light => craft_theme::Mode::Light,
        });
        let system_changed = system != self.look.system;
        self.look.system = system;
        if self.look.changed() || system_changed {
            // Applied on the context drawn into, every time the choice changes (the first pass
            // included: the app may have been made on another context).
            let shown = self.look.shown();
            crate::theme::apply(ctx, &shown);
            self.shown = shown;
        }
    }

    /// Resolves and applies what to show now.
    pub fn set_shown(&mut self, ctx: &egui::Context) {
        let shown = self.look.shown();
        if shown != self.shown {
            crate::theme::apply(ctx, &shown);
            self.shown = shown;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if crate::link_field::escape(self, ctx)
            || crate::render_view::escape(self, ctx)
            || crate::render_ui::escape(self, ctx)
            || crate::bake_ui::escape(self, ctx)
            || crate::scene_nodes_ui::escape(self, ctx)
            || crate::attr_nodes_ui::escape(self, ctx)
            || crate::matgraph_ui::escape(self, ctx)
            || crate::picture_viewer::escape(self, ctx)
            || crate::pose_ui::escape(self, ctx)
            || crate::character_ui::escape(self, ctx)
            || crate::motion_path_ui::escape(self, ctx)
            || crate::sequencer_ui::escape(self, ctx)
            || crate::capture_ui::escape(self, ctx)
            || self.radial.is_some()
            || crate::script_ui::escape(self, ctx)
            || crate::script_ui::keys(self, ctx)
        {
            return;
        }
        if crate::uv_ui::keys(self, ctx)
            || crate::modeling_ui::escape(self, ctx)
            || crate::cut_ui::escape(self, ctx)
            || crate::cut_ui::pen_keys(self, ctx)
            || crate::retopo_ui::escape(self, ctx)
            || crate::paint_ui::escape(self, ctx)
            || crate::matpaint_ui::escape(self, ctx)
            || crate::texture_paint_ui::escape(self, ctx)
            || crate::cloth_grab_ui::escape(self, ctx)
            || crate::cloth_pins_ui::escape(self, ctx)
            || crate::focus_pick_ui::escape(self, ctx)
        {
            return;
        }
        if crate::sculpt_groups_ui::escape(self, ctx) {
            return;
        }
        if crate::spline_pen::keys(self, ctx) {
            return;
        }
        if self.palette.is_some() || self.numeric.is_some() || self.rename.is_some() || self.pending.is_some() || self.shortcuts_state.is_some() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.palette = None;
                self.numeric = None;
                // A rename in the Scene panel's row gives the focus back to the row.
                if let Some((id, _)) = self.rename.take() {
                    self.tree_focus = Some(id);
                }
                self.pending = None;
            }
            return;
        }
        // Preferences answer their own keys (Esc closes them).
        if self.prefs_window.open {
            return;
        }
        let redo_y = !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Y)));
        for a in crate::keys::dispatch(self, ctx) {
            self.act(ctx, a);
        }
        if redo_y {
            self.act(ctx, Action::Redo);
        }
    }

    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        ctx.request_repaint();
        // Let a few frames settle (GPU meshes upload, layout stabilises), then ask the
        // integration for the next rendered frame.
        if self.frames < 12 {
            return;
        }
        // A picture of the Render View waits for its first pass (a few seconds at most).
        if !self.screenshot_sent && self.render_view.open && self.render_view.image().is_none() && self.render_view.rendering() && self.frames < 1200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            return;
        }
        if !self.screenshot_sent {
            self.screenshot_sent = true;
            let slot = self.shot.clone();
            ctx.request_screenshot(move |img| {
                if let Ok(mut s) = slot.lock() {
                    *s = Some(img);
                }
            });
            return;
        }
        let img = self.shot.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = img {
            if let Err(e) = crate::viewport::save_png(&path, &img) {
                log::error!("screenshot: {e}");
            }
            self.screenshot = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// `scene.modelcraft` → `scene_v002.modelcraft`; `scene_v002` → `scene_v003` (skipping files that exist).
pub fn next_increment(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("scene");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("modelcraft");
    let (base, n) = match stem.rsplit_once("_v") {
        Some((b, d)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) => (b.to_string(), d.parse::<u32>().unwrap_or(1)),
        _ => (stem.to_string(), 1),
    };
    let dir = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let mut k = n.saturating_add(1);
    loop {
        let candidate = dir.join(format!("{base}_v{k:03}.{ext}"));
        if !candidate.exists() || k == u32::MAX {
            return candidate;
        }
        k = k.saturating_add(1);
    }
}
