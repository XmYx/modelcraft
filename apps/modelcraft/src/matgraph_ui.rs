//! The material manager and node editor.
//!
//! The pane has a **material strip** (every surface of the scene, with its colour; click one to
//! work on it, or copy the active one to the selection), and below it the **node editor** for the
//! active object's material graph ([`modelcraft_matgraph`]), shown one of two ways:
//! - **Canvas** (the default): the nodes on the shared node canvas ([`crate::node_editor`]),
//!   joined by wires, linked by dragging or from the keyboard, added from the searchable node
//!   browser (Shift+A); the selected node's card is in the inspector beside the canvas. Where a node sits is saved
//!   in the graph and never changes what it makes.
//! - **Cards**: a breadcrumb, a node picker with search, and one card per node with a thumbnail of
//!   what it makes, its settings, and for each input a list to choose which node feeds it.
//!   Linking is by those lists, so it needs no dragging.
//!
//! Every edit is a `SetMaterial` command carrying the new graph, so it is undoable and saved with
//! the project; the render engine reads the graph as maps ([`modelcraft_render::trace`]).

use std::sync::Arc;

use egui::{Key, RichText};
use modelcraft_engine::Command;
use modelcraft_engine::scene::matgraph::{Blend, Graph, GraphError, MAP_SIZES, MAX_NODES, MathOp, NodeId, NodeKind};
use modelcraft_engine::scene::{Material, MaterialPreset, ObjectId, ObjectKind};
use modelcraft_render::trace::FileImages;

use crate::app::ModelApp;
use crate::node_editor::{Category, Edit as NodeEdit, Entry, GraphSource, GroupInfo, Limits, Link, NodeInfo, NoteInfo, Part, PortType};
use crate::panels::set_name;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatAction {
    /// Show the Material Nodes pane.
    Window,
    /// Give the selected object a material graph that starts from its material.
    AddGraph,
    /// Take the graph off the selected object (its flat material stays).
    RemoveGraph,
    /// Copy the active object's material, graph included, onto the other selected objects.
    CopyToSelection,
    /// Give every selected object a ready-made material, in one undo step.
    Preset(MaterialPreset),
    /// Save the active object's material into the first Asset Library folder, to use in any
    /// project.
    SaveToLibrary,
}

impl MatAction {
    pub const ALL: [MatAction; 12] = [
        MatAction::Window,
        MatAction::AddGraph,
        MatAction::RemoveGraph,
        MatAction::CopyToSelection,
        MatAction::SaveToLibrary,
        MatAction::Preset(MaterialPreset::Water),
        MatAction::Preset(MaterialPreset::SeaWater),
        MatAction::Preset(MaterialPreset::ClearGlass),
        MatAction::Preset(MaterialPreset::Skin),
        MatAction::Preset(MaterialPreset::Marble),
        MatAction::Preset(MaterialPreset::Milk),
        MatAction::Preset(MaterialPreset::JadeWax),
    ];

    pub fn label(self) -> String {
        match self {
            MatAction::Window => tl!("Material Nodes…"),
            MatAction::AddGraph => tl!("Add Material Graph"),
            MatAction::RemoveGraph => tl!("Remove Material Graph"),
            MatAction::CopyToSelection => tl!("Copy Material to Selection"),
            MatAction::SaveToLibrary => tl!("Save Material to Library"),
            MatAction::Preset(p) => crate::tlf!("Material Preset: {name}", name = preset_name(p)),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            MatAction::Window => "render.material_nodes",
            MatAction::AddGraph => "render.add_material_graph",
            MatAction::RemoveGraph => "render.remove_material_graph",
            MatAction::CopyToSelection => "render.copy_material",
            MatAction::SaveToLibrary => "render.save_material_library",
            MatAction::Preset(MaterialPreset::Water) => "render.preset_water",
            MatAction::Preset(MaterialPreset::SeaWater) => "render.preset_sea_water",
            MatAction::Preset(MaterialPreset::ClearGlass) => "render.preset_clear_glass",
            MatAction::Preset(MaterialPreset::Skin) => "render.preset_skin",
            MatAction::Preset(MaterialPreset::Marble) => "render.preset_marble",
            MatAction::Preset(MaterialPreset::Milk) => "render.preset_milk",
            MatAction::Preset(MaterialPreset::JadeWax) => "render.preset_jade_wax",
        }
    }
}

pub fn act(app: &mut ModelApp, a: MatAction) {
    match a {
        MatAction::Window => {
            crate::node_panes::show_pane(app, crate::node_panes::Host::Material);
            app.materials.focus_pending = app.materials.open;
            // Read pictures afresh each time the pane is shown.
            app.materials.images = None;
            app.materials.thumbs = None;
        }
        MatAction::AddGraph => add_graph(app),
        MatAction::RemoveGraph => match app.active() {
            Some(id) => set_graph(app, id, None),
            None => app.status = tl!("Select an object first"),
        },
        MatAction::CopyToSelection => copy_to_selection(app),
        MatAction::SaveToLibrary => save_to_library(app),
        MatAction::Preset(p) => apply_preset(app, p),
    }
}

/// A preset's name in the interface language.
pub fn preset_name(p: MaterialPreset) -> String {
    match p {
        MaterialPreset::Water => tl!("Water"),
        MaterialPreset::SeaWater => tl!("Sea water"),
        MaterialPreset::ClearGlass => tl!("Clear glass"),
        MaterialPreset::Skin => tl!("Skin"),
        MaterialPreset::Marble => tl!("Marble"),
        MaterialPreset::Milk => tl!("Milk"),
        MaterialPreset::JadeWax => tl!("Jade wax"),
    }
}

fn apply_preset(app: &mut ModelApp, preset: MaterialPreset) {
    let targets: Vec<ObjectId> = app.selection.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect();
    if targets.is_empty() {
        app.status = tl!("Select an object first");
        return;
    }
    let material = preset.material();
    let commands: Vec<Command> = targets.into_iter().map(|id| Command::SetMaterial { id, material: material.clone() }).collect();
    app.run(Command::Batch { label: Some(format!("Material preset: {}", preset.name())), commands });
}

/// The pane's state.
#[derive(Default)]
pub struct MaterialUi {
    /// Whether the pane is in the workspace's arrangement (kept by `crate::node_panes::sync`).
    pub open: bool,
    pub focus_pending: bool,
    had_focus: bool,
    /// The node whose card is shown selected (and named last in the breadcrumb).
    pub selected: Option<NodeId>,
    /// Whether the node picker is open, and what it is searching for.
    pub picker: bool,
    /// The search box takes the focus once, when the picker opens.
    picker_focus: bool,
    pub query: String,
    thumbs: Option<Thumbs>,
    /// Picture paths being typed, per image node; one is applied when its box loses the focus.
    pub(crate) drafts: std::collections::HashMap<NodeId, String>,
    /// Pictures read for thumbnails, kept while the pane is shown.
    images: Option<FileImages>,
    /// How the graph is shown: on the node canvas (the default) or as a column of cards.
    pub view: MatView,
    /// The node canvas's view state (pan, zoom, focus, a link being made).
    pub canvas: crate::node_editor::NodeEditor,
    /// Why the last change was refused, shown until the next change.
    message: String,
    /// Nodes copied on the canvas, to paste into this or another material's graph.
    pub clip: Vec<modelcraft_engine::scene::matgraph::Node>,
    /// The Channels view's state (the chosen channel, the preview ball).
    pub editor: crate::material_editor::EditorState,
}

/// How the Material Nodes window shows the graph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatView {
    /// Nodes on a canvas joined by wires ([`crate::node_editor`]), the selected node's card above.
    #[default]
    Canvas,
    /// One card per node, inputs chosen from lists.
    Cards,
    /// The material as a list of channels beside a rendered preview ([`crate::material_editor`]).
    Channels,
}

/// The thumbnails of one graph, kept while the graph does not change.
struct Thumbs {
    object: ObjectId,
    graph: Graph,
    images: Vec<(NodeId, egui::TextureHandle)>,
    /// When they were made (egui time, seconds).
    made: f64,
}

/// While a value is being dragged, thumbnails are refreshed at most this often (seconds).
const DRAG_REFRESH: f64 = 0.15;

const THUMB: u32 = 40;

fn mesh_objects(app: &ModelApp) -> Vec<ObjectId> {
    app.doc.scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Mesh { .. } | ObjectKind::SmoothCage { .. })).map(|o| o.id).collect()
}

fn set_graph(app: &mut ModelApp, id: ObjectId, graph: Option<Graph>) {
    let Some(o) = app.doc.scene.get(id) else { return };
    let material = Material { graph: graph.map(Arc::new), ..o.material.clone() };
    app.run(Command::SetMaterial { id, material });
}

fn add_graph(app: &mut ModelApp) {
    let Some(id) = app.active().filter(|id| app.doc.scene.get(*id).is_some_and(|o| matches!(o.kind, ObjectKind::Mesh { .. } | ObjectKind::SmoothCage { .. })))
    else {
        app.status = tl!("Select a mesh first");
        return;
    };
    let Some(o) = app.doc.scene.get(id) else { return };
    if o.material.graph.is_some() {
        app.status = tl!("That material already has a graph");
        return;
    }
    let m = &o.material;
    let mut g = Graph::new();
    let kind = NodeKind::Surface {
        base_color: [m.base_color[0], m.base_color[1], m.base_color[2]],
        metallic: m.metallic,
        roughness: m.roughness,
        emission: m.emission.map(|c| c * m.emission_strength),
    };
    if g.add(kind).is_ok() {
        set_graph(app, id, Some(g));
    }
}

/// Write the active object's material, named after the object, into the first library folder
/// (a number is added when the name is taken), then rescan the library so it shows up.
fn save_to_library(app: &mut ModelApp) {
    let Some(obj) = app.active().and_then(|id| app.doc.scene.get(id)).cloned() else {
        app.status = tl!("Select an object whose material to save");
        return;
    };
    // The first kept folder, or this session's (`--asset-folder`).
    let Some(folder) = app.assets.folders.first().cloned().or_else(|| app.assets.session.clone()) else {
        app.status = tl!("Add a folder to the Asset Library first (File ▸ Asset Library)");
        return;
    };
    use modelcraft_engine::formats::material_file;
    let base = material_file::file_name(&obj.name);
    let stem = base.trim_end_matches(&format!(".{}", material_file::EXTENSION)).to_string();
    let path = (1..=999).map(|k| if k == 1 { folder.join(&base) } else { folder.join(material_file::file_name(&format!("{stem} {k}"))) }).find(|p| !p.exists());
    let Some(path) = path else {
        app.status = tl!("Too many materials of that name in the library folder");
        return;
    };
    match material_file::save(&obj.material, &path) {
        Ok(()) => {
            app.assets.rescan();
            app.status = crate::tlf!("Saved {file} to the Asset Library", file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        }
        Err(e) => app.status = crate::tlf!("Not saved: {error}", error = e),
    }
}

fn copy_to_selection(app: &mut ModelApp) {
    let Some(from) = app.active() else {
        app.status = tl!("Select an object first");
        return;
    };
    let Some(material) = app.doc.scene.get(from).map(|o| o.material.clone()) else { return };
    let targets: Vec<ObjectId> = app.selection.iter().copied().filter(|t| *t != from).collect();
    if targets.is_empty() {
        app.status = tl!("Select the objects to copy onto, with the one to copy from last");
        return;
    }
    let commands: Vec<Command> = targets.into_iter().map(|id| Command::SetMaterial { id, material: material.clone() }).collect();
    app.run(Command::Batch { label: Some("Copy material".into()), commands });
}

/// The link choices for one input: every other node whose output would not loop back.
fn sources(g: &Graph, node: NodeId, port: usize) -> Vec<(NodeId, String)> {
    g.nodes
        .iter()
        .filter(|n| !matches!(n.kind, NodeKind::Surface { .. }) && g.can_link(node, port, n.id))
        .map(|n| (n.id, format!("{} {}", n.name, n.id)))
        .collect()
}

fn kind_title(k: &NodeKind) -> String {
    tl!(k.title())
}

fn input_title(name: &str) -> String {
    match name {
        "fac" => tl!("Factor"),
        "a" => tl!("First"),
        "b" => tl!("Second"),
        "colour" => tl!("Colour"),
        "base_color" => tl!("Base colour"),
        "metallic" => tl!("Metallic"),
        "roughness" => tl!("Roughness"),
        "emission" => tl!("Emission"),
        "normal" => tl!("Normal"),
        other => other.to_string(),
    }
}

fn blend_title(b: Blend) -> String {
    match b {
        Blend::Mix => tl!("Mix"),
        Blend::Add => tl!("Add"),
        Blend::Multiply => tl!("Multiply"),
        Blend::Screen => tl!("Screen"),
        Blend::Difference => tl!("Difference"),
    }
}

fn op_title(o: MathOp) -> String {
    match o {
        MathOp::Add => tl!("Add"),
        MathOp::Subtract => tl!("Subtract"),
        MathOp::Multiply => tl!("Multiply"),
        MathOp::Divide => tl!("Divide"),
        MathOp::Power => tl!("Power"),
        MathOp::Minimum => tl!("Smallest"),
        MathOp::Maximum => tl!("Largest"),
        MathOp::Absolute => tl!("Absolute value"),
        MathOp::Invert => tl!("Invert"),
    }
}

/// A drag value with an accessible name; true when it changed.
fn number(ui: &mut egui::Ui, v: &mut f32, name: String, range: std::ops::RangeInclusive<f32>, speed: f32, drags: &mut Vec<egui::Response>) {
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(v).speed(speed).range(range).max_decimals(3));
        set_name(ui, &r, name);
        drags.push(r);
    });
}

fn colour(ui: &mut egui::Ui, c: &mut [f32; 3], name: String, drags: &mut Vec<egui::Response>) {
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let r = ui.color_edit_button_rgb(c);
        set_name(ui, &r, name);
        drags.push(r);
    });
}

/// What the user did to a node's settings.
struct Edit {
    /// The node's kind as changed, if it changed.
    kind: Option<NodeKind>,
    /// The change is a whole step (a choice from a list, a picture chosen), not part of a drag.
    discrete: bool,
}

/// The settings of one node.
fn settings(ui: &mut egui::Ui, nid: NodeId, kind: &NodeKind, drags: &mut Vec<egui::Response>, drafts: &mut std::collections::HashMap<NodeId, String>) -> Edit {
    let mut k = kind.clone();
    let mut discrete = false;
    match &mut k {
        NodeKind::Value { value } => number(ui, value, tl!("Number"), -1e6..=1e6, 0.01, drags),
        NodeKind::Colour { color } => colour(ui, color, tl!("Colour"), drags),
        NodeKind::Noise { scale, detail, roughness, seed } => {
            number(ui, scale, tl!("Scale"), 1.0..=4096.0, 0.1, drags);
            let mut d = *detail as f32;
            number(ui, &mut d, tl!("Detail"), 1.0..=12.0, 0.05, drags);
            *detail = d.round() as u32;
            number(ui, roughness, tl!("Roughness"), 0.0..=1.0, 0.01, drags);
            let mut s = *seed as f32;
            number(ui, &mut s, tl!("Seed"), 0.0..=1e6, 1.0, drags);
            *seed = s.round() as u32;
        }
        NodeKind::Ramp { stops } => {
            for (i, (p, c)) in stops.iter_mut().enumerate() {
                number(ui, p, crate::tlf!("Stop {n} position", n = i + 1), 0.0..=1.0, 0.01, drags);
                colour(ui, c, crate::tlf!("Stop {n} colour", n = i + 1), drags);
            }
        }
        NodeKind::Mix { blend } => {
            let before = *blend;
            let r = egui::ComboBox::from_id_salt(("mat-blend", nid)).selected_text(blend_title(*blend)).show_ui(ui, |ui| {
                for b in [Blend::Mix, Blend::Add, Blend::Multiply, Blend::Screen, Blend::Difference] {
                    ui.selectable_value(blend, b, blend_title(b));
                }
            });
            set_name(ui, &r.response, tl!("Blend"));
            if *blend != before {
                discrete = true;
                r.response.request_focus();
            }
        }
        NodeKind::Math { op } => {
            let before = *op;
            let r = egui::ComboBox::from_id_salt(("mat-op", nid)).selected_text(op_title(*op)).show_ui(ui, |ui| {
                for o in [
                    MathOp::Add,
                    MathOp::Subtract,
                    MathOp::Multiply,
                    MathOp::Divide,
                    MathOp::Power,
                    MathOp::Minimum,
                    MathOp::Maximum,
                    MathOp::Absolute,
                    MathOp::Invert,
                ] {
                    ui.selectable_value(op, o, op_title(o));
                }
            });
            set_name(ui, &r.response, tl!("Operation"));
            if *op != before {
                discrete = true;
                r.response.request_focus();
            }
        }
        NodeKind::Image { path } => {
            ui.horizontal(|ui| {
                ui.label(tl!("Picture"));
                // Typing goes into a draft; the path is applied, as one undo step, when the box
                // loses the focus (Enter or Tab), so a half-typed name is never read as a file.
                let mut text = drafts.get(&nid).cloned().unwrap_or_else(|| path.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(150.0));
                set_name(ui, &r, tl!("Picture file"));
                if r.changed() {
                    drafts.insert(nid, text);
                }
                if r.lost_focus()
                    && let Some(t) = drafts.remove(&nid)
                    && t != *path
                {
                    *path = t;
                    discrete = true;
                }
                let choose = ui.button(tl!("Choose…"));
                set_name(ui, &choose, tl!("Choose picture file"));
                if choose.clicked()
                    && let Some(p) = rfd::FileDialog::new().add_filter(tl!("Pictures"), &["png", "jpg", "jpeg", "tga", "bmp"]).pick_file()
                {
                    *path = p.display().to_string();
                    drafts.remove(&nid);
                    discrete = true;
                }
            });
        }
        NodeKind::NormalMap { strength } => number(ui, strength, tl!("Strength"), 0.0..=64.0, 0.05, drags),
        NodeKind::Surface { base_color, metallic, roughness, emission } => {
            colour(ui, base_color, tl!("Base colour"), drags);
            number(ui, metallic, tl!("Metallic"), 0.0..=1.0, 0.01, drags);
            number(ui, roughness, tl!("Roughness"), 0.0..=1.0, 0.01, drags);
            colour(ui, emission, tl!("Emission"), drags);
        }
    }
    let kind = (k != *kind).then_some(k);
    Edit { discrete: discrete && kind.is_some(), kind }
}

fn thumbnails(app: &mut ModelApp, ctx: &egui::Context, id: ObjectId, graph: &Graph) {
    let now = ctx.input(|i| i.time);
    let dragging = ctx.input(|i| i.pointer.any_down());
    let fresh = app.materials.thumbs.as_ref().is_some_and(|t| t.object == id && (t.graph.same_output(graph) || (dragging && now - t.made < DRAG_REFRESH)));
    if fresh {
        if dragging {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(DRAG_REFRESH));
        }
        return;
    }
    let images = app.materials.images.get_or_insert_with(FileImages::default);
    // One evaluation for every card: each node once per texel.
    let mut pictures = graph.thumbnails(THUMB, images);
    let list = graph
        .nodes
        .iter()
        .map(|n| {
            let rgb = pictures.remove(&n.id).unwrap_or_else(|| vec![[0.5; 3]; (THUMB * THUMB) as usize]);
            let px: Vec<u8> = rgb
                .iter()
                .flat_map(|p| {
                    let e = |v: f32| (modelcraft_render::pathtrace::render::linear_to_srgb(v) * 255.0 + 0.5) as u8;
                    [e(p[0]), e(p[1]), e(p[2]), 255]
                })
                .collect();
            let img = egui::ColorImage::from_rgba_unmultiplied([THUMB as usize, THUMB as usize], &px);
            (n.id, ctx.load_texture(format!("mat-thumb-{}-{}", id.0, n.id), img, egui::TextureOptions::LINEAR))
        })
        .collect();
    app.materials.thumbs = Some(Thumbs { object: id, graph: graph.clone(), images: list, made: now });
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let m = &mut app.materials;
    // Esc cancels a link being made or closes the node browser first.
    if !m.open || (m.view == MatView::Canvas && m.canvas.wants_escape()) {
        return false;
    }
    // Then it closes the card view's node picker; otherwise it stops in the pane, which stays.
    if m.picker && m.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        m.picker = false;
        return true;
    }
    crate::node_panes::escape(&mut m.had_focus, false, ctx)
}

/// The pane's body: the material strip, then the graph in the chosen view.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    let area = ui.max_rect();
    let ctx = ui.ctx().clone();
    header(app, ui);
    editor(app, ui, &ctx);
    app.materials.had_focus = crate::node_panes::focus_within(ui, area);
}

/// The pane's header, one row: the object picker (its material's swatch and name; the menu lists
/// every mesh, as the material strip did) and the view tabs.
fn header(app: &mut ModelApp, ui: &mut egui::Ui) {
    let swatch_of = |o: &modelcraft_engine::scene::Object| {
        let c = o.material.base_color;
        let e = |v: f32| (modelcraft_render::pathtrace::render::linear_to_srgb(v) * 255.0) as u8;
        egui::Color32::from_rgb(e(c[0]), e(c[1]), e(c[2]))
    };
    let label_of =
        |o: &modelcraft_engine::scene::Object| if o.material.graph.is_some() { crate::tlf!("{name} (graph)", name = o.name) } else { o.name.clone() };
    ui.horizontal(|ui| {
        let current = app.active().and_then(|id| app.doc.scene.get(id)).map(|o| (swatch_of(o), label_of(o)));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        if let Some((c, _)) = &current {
            ui.painter().rect_filled(rect, 2.0, *c);
        }
        let shown = current.as_ref().map_or_else(|| tl!("No object"), |(_, l)| l.clone());
        let objects: Vec<(ObjectId, egui::Color32, String)> =
            mesh_objects(app).into_iter().filter_map(|id| app.doc.scene.get(id).map(|o| (id, swatch_of(o), label_of(o)))).collect();
        let active = app.active();
        let r = ui.menu_button(shown.clone(), |ui| {
            for (id, c, label) in &objects {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 2.0, *c);
                    let r = ui.selectable_label(active == Some(*id), label.clone());
                    set_name(ui, &r, crate::tlf!("Material of {name}", name = label));
                    if r.clicked() {
                        app.select_only(*id);
                        ui.close();
                    }
                });
            }
        });
        set_name(ui, &r.response, crate::tlf!("Material object: {name}", name = shown));
        r.response.on_hover_text(tl!("The object whose material is shown"));
        ui.separator();
        let view = app.materials.view;
        for (v, label) in [(MatView::Channels, tl!("Channels")), (MatView::Canvas, tl!("Canvas")), (MatView::Cards, tl!("Cards"))] {
            let r = ui.selectable_label(view == v, label.clone());
            set_name(ui, &r, crate::tlf!("Show the material as {view}", view = label));
            if r.clicked() {
                app.materials.view = v;
            }
        }
        ui.separator();
        actions_menu(app, ui);
    });
}

/// The header's Material actions menu: copy the material to the selection, take the graph off
/// (both also in the Rendering menu and the palette).
fn actions_menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    let r = ui.menu_button(tl!("Material actions"), |ui| {
        for a in [MatAction::CopyToSelection, MatAction::RemoveGraph] {
            crate::panels::action_button(app, ui, crate::actions::Action::Material(a));
        }
        let current = app.active().and_then(|id| app.doc.scene.get(id).and_then(|o| o.material.graph.clone()).map(|g| (id, g)));
        if let Some((id, graph)) = current {
            ui.separator();
            // Large surfaces seen up close show the texels of a small map.
            for side in MAP_SIZES {
                let r = ui.radio(graph.map_side() == side, crate::tlf!("Render maps: {side} texels", side = side));
                if r.clicked() && graph.map_side() != side {
                    let mut next = (*graph).clone();
                    next.map_size = side;
                    set_graph(app, id, Some(next));
                }
            }
        }
    });
    set_name(ui, &r.response, tl!("Material actions"));
}

fn breadcrumb(app: &mut ModelApp, ui: &mut egui::Ui, object: &str, graph: &Graph) {
    ui.horizontal(|ui| {
        let r = ui.link(tl!("Scene"));
        set_name(ui, &r, tl!("Breadcrumb: Scene"));
        ui.label("›");
        let r = ui.link(object.to_string());
        set_name(ui, &r, crate::tlf!("Breadcrumb: {name}", name = object));
        ui.label("›");
        let r = ui.link(tl!("Material graph"));
        set_name(ui, &r, tl!("Breadcrumb: Material graph"));
        if r.clicked() {
            app.materials.selected = None;
        }
        if let Some(n) = app.materials.selected.and_then(|n| graph.get(n)) {
            ui.label("›");
            ui.label(RichText::new(&n.name).strong());
        }
    });
}

fn editor(app: &mut ModelApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let Some(id) = app.active() else {
        ui.label(RichText::new(tl!("Select a mesh to edit its material.")).color(theme::text_dim()));
        return;
    };
    let Some(obj) = app.doc.scene.get(id).cloned() else { return };
    let view = app.materials.view;
    if view == MatView::Channels {
        crate::material_editor::show(app, ui, ctx, id, &obj);
        return;
    }
    let Some(graph) = obj.material.graph.clone() else {
        ui.label(RichText::new(crate::tlf!("{name} has a plain material.", name = obj.name)).color(theme::text_dim()));
        let r = ui.button(tl!("Add Material Graph"));
        if std::mem::take(&mut app.materials.focus_pending) {
            r.request_focus();
        }
        if r.clicked() {
            act(app, MatAction::AddGraph);
        }
        return;
    };
    thumbnails(app, ctx, id, &graph);
    let mut g = (*graph).clone();
    let mut error: Option<GraphError> = None;
    // The card view keeps its breadcrumb and buttons; the canvas has them on its toolbar.
    if view == MatView::Cards {
        breadcrumb(app, ui, &obj.name, &graph);
    }
    if view == MatView::Cards {
        ui.horizontal(|ui| {
            let r = ui.button(tl!("Add Node…"));
            if std::mem::take(&mut app.materials.focus_pending) {
                r.request_focus();
            }
            if r.clicked() {
                app.materials.picker = !app.materials.picker;
                app.materials.picker_focus = app.materials.picker;
                app.materials.query.clear();
            }
            if ui.button(tl!("Remove Material Graph")).clicked() {
                act(app, MatAction::RemoveGraph);
            }
        });
    }
    if view == MatView::Cards && app.materials.picker {
        picker(app, ui, &mut g, &mut error);
    }
    let mut drags: Vec<egui::Response> = Vec::new();
    // Adding a node from the picker is a whole change, not a drag.
    let mut discrete = g != *graph;
    let mut remove = None;
    match view {
        // Shown above, before the graph.
        MatView::Channels => {}
        MatView::Cards => {
            let ids: Vec<NodeId> = g.nodes.iter().map(|n| n.id).collect();
            egui::ScrollArea::both().id_salt("material-cards").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for nid in ids {
                        let Some(node) = g.get(nid).cloned() else { continue };
                        card(app, ui, &mut g, nid, &node, &mut Pending { discrete: &mut discrete, error: &mut error, drags: &mut drags, remove: &mut remove });
                    }
                });
            });
        }
        MatView::Canvas => {
            if std::mem::take(&mut app.materials.focus_pending) {
                app.materials.canvas.focus(Part::Canvas);
            }
            let can_paste = !app.materials.clip.is_empty();
            // With Previews on, each node shows its thumbnail.
            let previews: Vec<(NodeId, egui::TextureId)> = match (&app.materials.thumbs, app.node_panes.previews) {
                (Some(t), true) => t.images.iter().map(|(n, tex)| (*n, tex.id())).collect(),
                _ => Vec::new(),
            };
            let (shown_nodes, shown_links) = {
                let src = MatSource { graph: &g, can_paste, previews: &previews };
                (src.nodes(), src.links().len())
            };
            crate::node_panes::toolbar(app, ui, crate::node_panes::Host::Material, shown_nodes.len(), shown_links);
            app.materials.canvas.selected = app.materials.selected.map(u64::from);
            let chosen = app.materials.canvas.chosen();
            // The inspector beside the canvas: the selected node's card (its settings and input
            // lists), what several selected nodes share, or the graph's own facts.
            crate::node_panes::inspector(app, ui, crate::node_panes::Host::Material, |app, ui| {
                if chosen.len() > 1 {
                    crate::node_panes::shared_facts(ui, &shown_nodes, &chosen);
                    return;
                }
                match app.materials.selected.and_then(|n| g.get(n).cloned()) {
                    Some(node) => {
                        card(
                            app,
                            ui,
                            &mut g,
                            node.id,
                            &node,
                            &mut Pending { discrete: &mut discrete, error: &mut error, drags: &mut drags, remove: &mut remove },
                        );
                        let (colour, collapsed) = crate::node_panes::look_row(ui, node.colour, node.collapsed);
                        if (colour.is_some() || collapsed.is_some()) && g.set_look(node.id, colour, collapsed).is_ok() {
                            discrete = true;
                        }
                    }
                    None => crate::node_panes::graph_facts(ui, g.nodes.len(), shown_links, g.groups.len()),
                }
            });
            let edits = app.materials.canvas.show(
                ui,
                "material-canvas",
                &MatSource { graph: &g, can_paste, previews: &previews },
                Limits { max_nodes: MAX_NODES, max_links: MAX_NODES * 5 },
            );
            app.materials.selected = app.materials.canvas.selected.and_then(|n| NodeId::try_from(n).ok());
            for e in edits {
                if let Err(e) = apply_canvas_edit(app, &mut g, e) {
                    error = Some(e);
                }
                discrete = true;
            }
        }
    }
    if let Some(nid) = remove
        && g.remove(nid).is_ok()
    {
        discrete = true;
        if app.materials.selected == Some(nid) {
            app.materials.selected = None;
        }
    }
    let changed = g != *graph;
    if changed {
        let material = Material { graph: Some(Arc::new(g)), ..obj.material.clone() };
        if discrete || drags.is_empty() {
            app.run(Command::SetMaterial { id, material });
        } else if let Some(r) = drags.iter().find(|r| r.changed() || r.drag_stopped()) {
            crate::panels::commit_edit(app, r, |o| o.material = material.clone(), || Command::SetMaterial { id, material: material.clone() }, id);
        }
    }
    // A refusal stays until the next change, so it can be read.
    match error {
        Some(e) => app.materials.message = crate::tlf!("Not changed: {error}", error = e),
        None if changed => app.materials.message.clear(),
        None => {}
    }
    let r = ui.label(RichText::new(app.materials.message.clone()).color(theme::text()));
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

/// The material graph as the node canvas sees it.
struct MatSource<'a> {
    graph: &'a Graph,
    can_paste: bool,
    /// Each node's thumbnail, when Previews is on.
    previews: &'a [(NodeId, egui::TextureId)],
}

/// A node kind's category (as the node browser groups it) and its header's theme data colour.
fn category(id: &str) -> (String, usize) {
    match id {
        "value" | "colour" => (tl!("Values"), 1),
        "noise" | "ramp" | "image" => (tl!("Patterns"), 5),
        "mix" | "math" => (tl!("Combine"), 3),
        _ => (tl!("Surface"), 2),
    }
}

/// What an input of a material node carries.
fn input_type(name: &str) -> PortType {
    match name {
        "fac" | "metallic" | "roughness" => PortType::Number,
        "normal" => PortType::Vector,
        _ => PortType::Colour,
    }
}

/// A colour as text: its sRGB hex code.
fn colour_text(c: [f32; 3]) -> String {
    let e = |v: f32| (modelcraft_render::pathtrace::render::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8;
    format!("#{:02X}{:02X}{:02X}", e(c[0]), e(c[1]), e(c[2]))
}

/// The value each input of a node takes while nothing is linked into it, and its body's value.
fn values_of(kind: &NodeKind) -> (Vec<Option<String>>, Option<String>) {
    let t = |v: f32| Some(crate::node_editor::number_text(f64::from(v)));
    match kind {
        NodeKind::Surface { base_color, metallic, roughness, emission } => {
            (vec![Some(colour_text(*base_color)), t(*metallic), t(*roughness), Some(colour_text(*emission)), None], None)
        }
        NodeKind::Value { value } => (Vec::new(), t(*value)),
        NodeKind::Colour { color } => (Vec::new(), Some(colour_text(*color))),
        _ => (Vec::new(), None),
    }
}

fn node_id(id: u64) -> Option<NodeId> {
    NodeId::try_from(id).ok()
}

fn group_id(id: u64) -> Result<u32, GraphError> {
    u32::try_from(id).map_err(|_| GraphError::Invalid(format!("no group {id}")))
}

impl GraphSource for MatSource<'_> {
    fn nodes(&self) -> Vec<NodeInfo> {
        self.graph
            .nodes
            .iter()
            .map(|n| {
                let (category, colour) = category(n.kind.id());
                let (values, body) = values_of(&n.kind);
                let surface = matches!(n.kind, NodeKind::Surface { .. });
                let out = match n.kind {
                    NodeKind::Value { .. } | NodeKind::Math { .. } => PortType::Number,
                    NodeKind::NormalMap { .. } => PortType::Vector,
                    _ => PortType::Colour,
                };
                NodeInfo {
                    id: u64::from(n.id),
                    title: n.name.clone(),
                    kind: kind_title(&n.kind),
                    inputs: n.kind.inputs().iter().map(|i| input_title(i)).collect(),
                    // The surface is where the graph ends; every other node makes one colour.
                    outputs: if surface { Vec::new() } else { vec![tl!("Out")] },
                    pos: n.pos,
                    category: Some(Category { name: category, colour }),
                    input_types: n.kind.inputs().iter().map(|i| input_type(i)).collect(),
                    output_types: if surface { Vec::new() } else { vec![out] },
                    values,
                    body,
                    warning: None,
                    preview: self.previews.iter().find(|(id, _)| *id == n.id).map(|(_, t)| *t),
                    colour: n.colour,
                    collapsed: n.collapsed,
                    muted: n.muted,
                }
            })
            .collect()
    }

    fn links(&self) -> Vec<Link> {
        self.graph
            .nodes
            .iter()
            .flat_map(|n| {
                n.inputs.iter().enumerate().filter_map(move |(k, f)| f.map(|f| Link { from: u64::from(f), output: 0, to: u64::from(n.id), input: k }))
            })
            .collect()
    }

    fn can_link(&self, l: &Link) -> bool {
        match (node_id(l.from), node_id(l.to)) {
            (Some(f), Some(t)) => l.output == 0 && self.graph.can_link(t, l.input, f),
            _ => false,
        }
    }

    fn can_paste(&self) -> bool {
        self.can_paste
    }

    fn groups(&self) -> Vec<GroupInfo> {
        self.graph
            .groups
            .iter()
            .map(|g| GroupInfo { id: u64::from(g.id), title: g.title.clone(), nodes: g.nodes.iter().map(|n| u64::from(*n)).collect(), collapsed: g.collapsed })
            .collect()
    }

    fn layout_tools(&self) -> bool {
        true
    }

    fn can_mute(&self, node: u64) -> bool {
        node_id(node).and_then(|n| self.graph.get(n)).is_some_and(|n| !matches!(n.kind, NodeKind::Surface { .. }))
    }

    fn notes(&self) -> Vec<NoteInfo> {
        self.graph
            .notes
            .iter()
            .map(|n| NoteInfo { id: n.id, title: n.title.clone(), text: n.text.clone(), colour: n.colour, pos: n.pos, size: n.size })
            .collect()
    }

    fn reroute(&self, l: &Link) -> Vec<[f32; 2]> {
        node_id(l.to).map(|t| self.graph.reroute(t, l.input).to_vec()).unwrap_or_default()
    }

    fn ports_of(&self, kind: &str) -> (usize, usize) {
        NodeKind::default_of(kind).map_or((0, 0), |k| (k.inputs().len(), usize::from(!matches!(k, NodeKind::Surface { .. }))))
    }

    fn can_copy(&self, node: u64) -> bool {
        node_id(node).and_then(|n| self.graph.get(n)).is_some_and(|n| !matches!(n.kind, NodeKind::Surface { .. }))
    }

    fn catalog(&self) -> Vec<Entry> {
        NodeKind::IDS
            .iter()
            .filter(|id| **id != "surface")
            .filter_map(|id| {
                let kind = NodeKind::default_of(id)?;
                Some(Entry { id: (*id).to_string(), title: kind_title(&kind), category: category(id).0 })
            })
            .collect()
    }
}

/// Apply one canvas edit to `g`; the caller saves `g` as one undo step.
fn apply_canvas_edit(app: &mut ModelApp, g: &mut Graph, e: NodeEdit) -> Result<(), GraphError> {
    let id = |n: u64| node_id(n).ok_or(GraphError::NoNode(NodeId::MAX));
    match e {
        NodeEdit::Add { kind, pos } => {
            let k = NodeKind::default_of(&kind).ok_or_else(|| GraphError::Invalid(format!("no node kind {kind}")))?;
            let new = g.add(k)?;
            g.place(new, Some(pos))?;
            app.materials.selected = Some(new);
        }
        NodeEdit::AddLinked { kind, pos, from, into } => {
            // All or nothing: a link that is refused leaves no node behind.
            let k = NodeKind::default_of(&kind).ok_or_else(|| GraphError::Invalid(format!("no node kind {kind}")))?;
            let mut next = g.clone();
            let new = next.add(k)?;
            next.place(new, Some(pos))?;
            if let Some((f, _)) = from {
                next.link(new, 0, Some(id(f)?))?;
            }
            if let Some((t, i)) = into {
                next.link(id(t)?, i, Some(new))?;
            }
            *g = next;
            app.materials.selected = Some(new);
        }
        NodeEdit::Remove(n) => {
            let n = id(n)?;
            if g.get(n).is_some_and(|x| matches!(x.kind, NodeKind::Surface { .. })) {
                return Err(GraphError::Invalid(tl!("the surface node stays")));
            }
            g.remove(n)?;
            if app.materials.selected == Some(n) {
                app.materials.selected = None;
            }
        }
        NodeEdit::Link(l) => g.link(id(l.to)?, l.input, Some(id(l.from)?))?,
        NodeEdit::Unlink { to, input } => g.link(id(to)?, input, None)?,
        NodeEdit::Move { node, pos } => g.place(id(node)?, Some(pos))?,
        NodeEdit::Copy(ids) => {
            let ids: Vec<NodeId> = ids.into_iter().filter_map(node_id).collect();
            app.materials.clip = g.copy(&ids);
        }
        NodeEdit::Paste { pos } => select_new(app, g.paste(&app.materials.clip, Some(pos))?),
        NodeEdit::Group(ids) => {
            let ids: Vec<NodeId> = ids.into_iter().filter_map(node_id).collect();
            let title = crate::tlf!("Group {n}", n = g.groups.len() + 1);
            g.group(&ids, &title)?;
        }
        NodeEdit::Ungroup(group) => g.ungroup(group_id(group)?)?,
        NodeEdit::Look { node, colour, collapsed } => g.set_look(id(node)?, colour, collapsed)?,
        NodeEdit::Note(n) => {
            g.set_note(modelcraft_engine::scene::matgraph::layout::Note {
                id: n.id,
                title: n.title,
                text: n.text,
                colour: n.colour,
                pos: n.pos,
                size: n.size,
            })?;
        }
        NodeEdit::RemoveNote(n) => g.remove_note(n)?,
        NodeEdit::Mute { node, muted } => g.set_mute(id(node)?, muted)?,
        NodeEdit::Reroute { link, points } => g.set_reroute(id(link.to)?, link.input, points)?,
        NodeEdit::Collapse { group, collapsed } => g.set_group(group_id(group)?, Some(collapsed), None)?,
        NodeEdit::RenameGroup { group, title } => g.set_group(group_id(group)?, None, Some(&title))?,
        NodeEdit::Duplicate(ids) => {
            let ids: Vec<NodeId> = ids.into_iter().filter_map(node_id).collect();
            let clip = g.copy(&ids);
            select_new(app, g.paste(&clip, None)?);
        }
    }
    Ok(())
}

/// Select the nodes a paste or duplicate added.
fn select_new(app: &mut ModelApp, ids: Vec<NodeId>) {
    app.materials.selected = ids.first().copied();
    app.materials.canvas.selection = ids.iter().skip(1).map(|n| u64::from(*n)).collect();
}

/// What a card's edits leave for the caller to apply.
struct Pending<'a> {
    discrete: &'a mut bool,
    error: &'a mut Option<GraphError>,
    drags: &'a mut Vec<egui::Response>,
    remove: &'a mut Option<NodeId>,
}

/// One node's card: its thumbnail and name, a list per input choosing the node that feeds it,
/// its settings and a Remove button. Edits go into `g`.
fn card(app: &mut ModelApp, ui: &mut egui::Ui, g: &mut Graph, nid: NodeId, node: &modelcraft_engine::scene::matgraph::Node, p: &mut Pending) {
    let selected = app.materials.selected == Some(nid);
    egui::Frame::group(ui.style())
        .stroke(egui::Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { theme::accent() } else { theme::text_dim() }))
        .show(ui, |ui| {
            ui.set_width(210.0);
            ui.horizontal(|ui| {
                if let Some(t) = &app.materials.thumbs
                    && let Some((_, tex)) = t.images.iter().find(|(i, _)| *i == nid)
                {
                    let r = ui.add(egui::Image::new(egui::load::SizedTexture::new(tex.id(), egui::vec2(THUMB as f32, THUMB as f32))));
                    ui.ctx().accesskit_node_builder(r.id, |n| {
                        n.set_role(egui::accesskit::Role::Image);
                        n.set_label(crate::tlf!("Preview of {name}", name = node.name));
                    });
                }
                ui.vertical(|ui| {
                    let r = ui.selectable_label(selected, RichText::new(&node.name).strong());
                    set_name(ui, &r, crate::tlf!("Node {name}, {kind}", name = node.name, kind = kind_title(&node.kind)));
                    if r.clicked() {
                        app.materials.selected = Some(nid);
                    }
                    ui.label(RichText::new(kind_title(&node.kind)).color(theme::text_dim()).small());
                });
            });
            // Where each input comes from, chosen from a list.
            for (port, input) in node.kind.inputs().iter().enumerate() {
                let title = input_title(input);
                let current = node.inputs.get(port).copied().flatten();
                let shown = current.and_then(|c| g.get(c)).map_or_else(|| tl!("none"), |n| format!("{} {}", n.name, n.id));
                ui.horizontal(|ui| {
                    ui.label(title.clone());
                    let r = egui::ComboBox::from_id_salt(("mat-link", nid, port)).selected_text(shown).show_ui(ui, |ui| {
                        if ui.selectable_label(current.is_none(), tl!("none")).clicked() && current.is_some() {
                            let _ = g.link(nid, port, None);
                            *p.discrete = true;
                        }
                        for (src, name) in sources(g, nid, port) {
                            if ui.selectable_label(current == Some(src), name).clicked() && current != Some(src) {
                                match g.link(nid, port, Some(src)) {
                                    Ok(()) => *p.discrete = true,
                                    Err(e) => *p.error = Some(e),
                                }
                            }
                        }
                    });
                    set_name(ui, &r.response, crate::tlf!("{input} of {name}", input = title, name = node.name));
                });
            }
            let edit = settings(ui, nid, &node.kind, p.drags, &mut app.materials.drafts);
            if let Some(k) = edit.kind {
                match g.set(nid, k) {
                    Ok(()) => *p.discrete |= edit.discrete,
                    Err(e) => *p.error = Some(e),
                }
            }
            if !matches!(node.kind, NodeKind::Surface { .. }) {
                let r = ui.button(tl!("Remove"));
                set_name(ui, &r, crate::tlf!("Remove {name}", name = node.name));
                if r.clicked() {
                    *p.remove = Some(nid);
                }
            }
        });
}

fn picker(app: &mut ModelApp, ui: &mut egui::Ui, g: &mut Graph, error: &mut Option<GraphError>) {
    ui.group(|ui| {
        let mut searched: Option<egui::Response> = None;
        ui.horizontal(|ui| {
            ui.label(tl!("Search nodes"));
            let r = ui.add(egui::TextEdit::singleline(&mut app.materials.query).desired_width(160.0));
            set_name(ui, &r, tl!("Search nodes"));
            if std::mem::take(&mut app.materials.picker_focus) {
                r.request_focus();
            }
            searched = Some(r);
        });
        let Some(searched) = searched else { return };
        let q = app.materials.query.trim().to_lowercase();
        let matches: Vec<&'static str> = NodeKind::IDS
            .iter()
            .copied()
            .filter(|id| *id != "surface")
            .filter(|id| {
                NodeKind::default_of(id).is_some_and(|k| q.is_empty() || tl!(k.title()).to_lowercase().contains(&q) || k.title().to_lowercase().contains(&q))
            })
            .collect();
        // Enter in the search box adds the first match (the key that opened the picker does not).
        let enter = searched.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        for (n, id) in matches.iter().enumerate() {
            let Some(kind) = NodeKind::default_of(id) else { continue };
            let r = ui.button(crate::tlf!("Add {kind}", kind = kind_title(&kind)));
            if r.clicked() || (enter && n == 0) {
                match g.add(kind) {
                    Ok(new) => {
                        app.materials.selected = Some(new);
                        app.materials.picker = false;
                    }
                    Err(e) => *error = Some(e),
                }
            }
        }
        if matches.is_empty() {
            ui.label(RichText::new(tl!("No node matches.")).color(theme::text_dim()));
        }
    });
}
