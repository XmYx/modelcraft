//! The three node editors (Scene, Attribute and Material Nodes) as dock panes, and the frame they
//! share around the node canvas ([`crate::node_editor`]).
//!
//! Each editor is a pane of the dock ([`crate::dock::Pane`]): it tabs, splits, floats and is saved
//! with the workspace's arrangement. Its Window-menu entry and action id show the pane (below the
//! viewport, or tabbed with a node pane already shown), bring it to the front and put the keyboard
//! focus on its canvas. The Nodes workspace lays the three out under the view.
//!
//! **The frame.** Above the canvas, a toolbar of icon buttons (named in the tree, their shortcut in
//! the tooltip) and a readout of the graph's size and the zoom; on the right of the canvas, the
//! **inspector**: the selected node's settings, what several selected nodes share, or with none the
//! graph's own facts and a hint. Its width is saved in the preferences, and the toolbar's Inspector
//! toggle hides it. Scene Nodes has no inspector: Properties shows the selected object.

use craft_behavior::dock::{Action as DockAction, DockPlacement, DockSide};
use egui::{Key, KeyboardShortcut, Modifiers};

use crate::app::{ModelApp, PanelId};
use crate::dock::Pane;
use crate::node_editor::{NodeCommand, NodeEditor, NodeInfo, Part};

/// The inspector's width when nothing is saved, and the narrowest and widest it may be dragged.
pub const INSPECTOR_WIDTH: f32 = 260.0;
pub const INSPECTOR_RANGE: (f32, f32) = (180.0, 520.0);

/// One of the three node editors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    Scene,
    Attribute,
    Material,
}

impl Host {
    pub const ALL: [Host; 3] = [Host::Scene, Host::Attribute, Host::Material];

    pub fn panel(self) -> PanelId {
        match self {
            Host::Scene => PanelId::SceneNodes,
            Host::Attribute => PanelId::AttributeNodes,
            Host::Material => PanelId::MaterialNodes,
        }
    }

    /// The salt the host shows its canvas with (the editor's ids hang on it).
    pub fn salt(self) -> &'static str {
        match self {
            Host::Scene => "scene-nodes",
            Host::Attribute => "attr-nodes",
            Host::Material => "material-canvas",
        }
    }

    fn toolbar_salt(self) -> &'static str {
        match self {
            Host::Scene => "node-toolbar-scene",
            Host::Attribute => "node-toolbar-attr",
            Host::Material => "node-toolbar-material",
        }
    }

    /// Whether the pane has an inspector (Scene Nodes leaves the object to Properties).
    pub fn has_inspector(self) -> bool {
        self != Host::Scene
    }
}

/// What the three panes share.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    /// Whether the inspector shows beside the canvas.
    pub inspector: bool,
    /// Its width in points (saved in the preferences).
    pub inspector_width: f32,
    /// Whether material nodes show their pictures.
    pub previews: bool,
    /// Dragged nodes land on the grid.
    pub snap: bool,
    /// The overview shows in the canvas's corner.
    pub minimap: bool,
}

impl Default for Shared {
    fn default() -> Self {
        Shared { inspector: true, inspector_width: INSPECTOR_WIDTH, previews: false, snap: false, minimap: true }
    }
}

/// A saved inspector width, held to the range (a damaged preference falls back to the default).
pub fn clean_width(w: f32) -> f32 {
    if w.is_finite() { w.clamp(INSPECTOR_RANGE.0, INSPECTOR_RANGE.1) } else { INSPECTOR_WIDTH }
}

/// The host's canvas state.
pub fn editor(app: &mut ModelApp, host: Host) -> &mut NodeEditor {
    match host {
        Host::Scene => &mut app.scene_nodes.editor,
        Host::Attribute => &mut app.attr_nodes.editor,
        Host::Material => &mut app.materials.canvas,
    }
}

fn open_flag(app: &mut ModelApp, host: Host) -> &mut bool {
    match host {
        Host::Scene => &mut app.scene_nodes.open,
        Host::Attribute => &mut app.attr_nodes.open,
        Host::Material => &mut app.materials.open,
    }
}

/// Show the host's pane in the current workspace, bring it to the front and put the keyboard focus
/// on its canvas. A pane not shown yet goes below the viewport, or into the tabs of a node pane
/// that is shown.
pub fn show_pane(app: &mut ModelApp, host: Host) {
    let ws = app.workspace;
    let p = host.panel();
    if !app.layouts.shown(ws, p) {
        let pane = Pane::of(p);
        let beside = Host::ALL.into_iter().map(Host::panel).find(|o| app.layouts.shown(ws, *o));
        let action = match beside {
            Some(o) => DockAction::open(pane, Some(Pane::of(o))),
            None => DockAction::open_at(pane, Pane::Viewport, DockPlacement::Split(DockSide::Bottom)),
        };
        if let Err(e) = app.layouts.apply(ws, action) {
            app.status = crate::tlf!("{panel} cannot open: {error}", panel = p.label(), error = e);
            return;
        }
    }
    // The pane's tab in front, in the arrangement itself (a raise alone waits for the dock's
    // next pass and is lost when the pane is shown before the first one).
    let _ = app.layouts.apply(ws, DockAction::activate(Pane::of(p)));
    app.layouts.raise(Pane::of(p));
    *open_flag(app, host) = true;
    editor(app, host).focus(Part::Canvas);
}

/// A screenshot state (`--screenshot-state scene-nodes` and its siblings): the Nodes workspace
/// with the host's pane in front and its first node selected, so the inspector shows settings.
/// Only the view changes: the document stays as it was.
pub fn shot(app: &mut ModelApp, host: Host) {
    app.set_workspace(crate::app::Workspace::Nodes);
    if host == Host::Material && app.selection.is_empty() {
        let with_graph = app.doc.scene.objects().iter().find(|o| o.material.graph.is_some()).map(|o| o.id);
        if let Some(id) = with_graph {
            app.select_only(id);
        }
    }
    show_pane(app, host);
    let first = match host {
        Host::Scene => app.doc.scene.objects().first().map(|o| o.id.0),
        Host::Attribute => app.doc.scene.attr_graph.nodes.first().map(|n| n.id),
        Host::Material => {
            let node = app.active().and_then(|id| app.doc.scene.get(id)).and_then(|o| o.material.graph.as_ref()).and_then(|g| g.nodes.last().map(|n| n.id));
            app.materials.selected = node;
            node.map(u64::from)
        }
    };
    editor(app, host).selected = first;
}

/// Each frame: a node editor is open while its pane is in the workspace's arrangement.
pub fn sync(app: &mut ModelApp) {
    let ws = app.workspace;
    for host in Host::ALL {
        let shown = app.layouts.shown(ws, host.panel());
        *open_flag(app, host) = shown;
    }
}

/// Run a node-editor action from the palette, a menu or a radial slice: the pane's own (the
/// inspector) here, the canvas's on the editor last focused or under the pointer.
pub fn act(app: &mut ModelApp, ctx: &egui::Context, c: NodeCommand) {
    match c {
        NodeCommand::ToggleInspector => toggle_inspector(app),
        NodeCommand::TogglePreviews => toggle_previews(app),
        NodeCommand::ToggleSnap => toggle_snap(app),
        NodeCommand::ToggleMinimap => toggle_minimap(app),
        c => match crate::node_editor::active_mut(app, ctx) {
            Some(editor) => editor.command(c),
            None => app.status = tl!("Open a node editor first (Scene, Attribute or Material Nodes)"),
        },
    }
}

fn toggle_snap(app: &mut ModelApp) {
    app.node_panes.snap = !app.node_panes.snap;
    app.status = if app.node_panes.snap { tl!("Nodes snap to the grid") } else { tl!("Nodes move freely") };
}

fn toggle_minimap(app: &mut ModelApp) {
    app.node_panes.minimap = !app.node_panes.minimap;
    app.status = if app.node_panes.minimap { tl!("Node overview shown") } else { tl!("Node overview hidden") };
}

fn toggle_previews(app: &mut ModelApp) {
    app.node_panes.previews = !app.node_panes.previews;
    app.status = if app.node_panes.previews { tl!("Node previews shown") } else { tl!("Node previews hidden") };
}

fn toggle_inspector(app: &mut ModelApp) {
    app.node_panes.inspector = !app.node_panes.inspector;
    app.status = if app.node_panes.inspector { tl!("Inspector shown") } else { tl!("Inspector hidden") };
}

/// The canvas's own key for a command, as the toolbar's tooltip shows it.
fn shortcut(c: NodeCommand) -> Option<KeyboardShortcut> {
    match c {
        NodeCommand::AddNode => Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::A)),
        NodeCommand::FrameSelection => Some(KeyboardShortcut::new(Modifiers::NONE, Key::F)),
        NodeCommand::Find => Some(KeyboardShortcut::new(Modifiers::COMMAND, Key::F)),
        NodeCommand::Mute => Some(KeyboardShortcut::new(Modifiers::NONE, Key::M)),
        _ => None,
    }
}

fn icon(c: NodeCommand) -> &'static str {
    match c {
        NodeCommand::AddNode => "plus",
        NodeCommand::Delete => "trash",
        NodeCommand::Duplicate | NodeCommand::Copy => "copy",
        NodeCommand::Cut => "scissors",
        NodeCommand::Paste => "insert_clip",
        NodeCommand::SelectAll => "marquee_rect",
        NodeCommand::FrameAll => "maximize_2",
        NodeCommand::FrameSelection => "zoom_in",
        NodeCommand::Group => "folder",
        NodeCommand::ToggleInspector => "panel_right",
        NodeCommand::TogglePreviews => "image",
        NodeCommand::ToggleSnap => "snap",
        NodeCommand::ToggleMinimap => "navigation",
        NodeCommand::Tidy => "layout_grid",
        NodeCommand::Find => "search",
        NodeCommand::Arrange(a) => arrange_icon(a),
        NodeCommand::Mute => "track_mute",
    }
}

fn arrange_icon(a: crate::node_editor::Arrange) -> &'static str {
    use crate::node_editor::Arrange as A;
    match a {
        A::Left => "align_edge_left",
        A::Right => "align_edge_right",
        A::Top => "align_edge_top",
        A::Bottom => "align_edge_bottom",
        A::CentresAcross => "align_edge_vcenter",
        A::CentresDown => "align_edge_hcenter",
        A::DistributeAcross => "distribute_horizontal",
        A::DistributeDown => "distribute_vertical",
    }
}

/// An icon button of the toolbar: the command's name is its accessible name, the tooltip adds the
/// shortcut.
fn icon_button(ui: &mut egui::Ui, host: Host, c: NodeCommand, selected: Option<bool>) -> bool {
    use craft_ui::contract::{Props as _, Show as _};
    let label = crate::radial::node_label(c);
    let tip = match shortcut(c) {
        Some(k) => format!("{label} ({})", ui.ctx().format_shortcut(&k)),
        None => label.clone(),
    };
    let spec = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(icon(c)));
    let mut b = craft_ui::buttons::IconButton::new(spec).label(label).tooltip(tip).id_salt(("node-toolbar", host.salt(), crate::radial::node_id(c)));
    if let Some(on) = selected {
        b = b.selected(on);
    }
    b.show(ui).clicked()
}

/// A toolbar item that runs `c` on this pane's canvas.
fn command<'a>(host: Host, c: NodeCommand) -> crate::toolbar::Item<'a> {
    crate::toolbar::Item::custom(crate::radial::node_id(c), 30.0, move |app, ui| {
        if icon_button(ui, host, c, None) {
            editor(app, host).command(c);
        }
    })
}

/// A toolbar toggle of the panes' own state, with its selected look.
fn toggle<'a>(host: Host, c: NodeCommand) -> crate::toolbar::Item<'a> {
    crate::toolbar::Item::custom(crate::radial::node_id(c), 30.0, move |app, ui| {
        let on = match c {
            NodeCommand::ToggleSnap => app.node_panes.snap,
            NodeCommand::ToggleMinimap => app.node_panes.minimap,
            _ => false,
        };
        if icon_button(ui, host, c, Some(on)) {
            match c {
                NodeCommand::ToggleSnap => toggle_snap(app),
                _ => toggle_minimap(app),
            }
        }
    })
}

/// The look of one node in the inspector: its header colour (a row of swatch toggles, None
/// first) and whether it is collapsed. Returns what changed.
pub fn look_row(ui: &mut egui::Ui, colour: u8, collapsed: bool) -> (Option<u8>, Option<bool>) {
    ui.add_space(6.0);
    ui.label(tl!("Node colour"));
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        let none = ui.selectable_label(colour == 0, tl!("None"));
        crate::panels::set_name(ui, &none, tl!("No colour"));
        if none.clicked() && colour != 0 {
            picked = Some(0);
        }
        for i in 0..crate::properties_pages::SWATCHES.len() {
            let c = u8::try_from(i + 1).unwrap_or(0);
            let fill = crate::node_editor::swatch(c).unwrap_or(egui::Color32::GRAY);
            let (rect, r) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
            ui.painter().rect_filled(rect.shrink(2.0), 2.0, fill);
            if colour == c || r.has_focus() {
                ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(2.0, crate::theme::accent()), egui::StrokeKind::Inside);
            }
            let name = crate::properties_pages::swatch_name(i);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, colour == c, name.clone()));
            let r = r.on_hover_text(name);
            if r.clicked() && colour != c {
                picked = Some(c);
            }
        }
    });
    let mut c = collapsed;
    let flip = ui.checkbox(&mut c, tl!("Collapsed")).changed().then_some(c);
    (picked, flip)
}

/// The toolbar above a pane's canvas, and its readout ("5 nodes, 2 links, 100 %").
pub fn toolbar(app: &mut ModelApp, ui: &mut egui::Ui, host: Host, nodes: usize, links: usize) {
    use crate::toolbar::Item;
    // The canvas reads the pane's toggles.
    let (snap, minimap) = (app.node_panes.snap, app.node_panes.minimap);
    let e = editor(app, host);
    e.snap = snap;
    e.minimap = minimap;
    let mut items = vec![
        command(host, NodeCommand::AddNode),
        command(host, NodeCommand::Find),
        command(host, NodeCommand::FrameAll).section(1),
        command(host, NodeCommand::FrameSelection).section(1),
        command(host, NodeCommand::Tidy).section(1),
        Item::custom("nodes.arrange", 80.0, move |app, ui| {
            let r = ui.menu_button(tl!("Arrange"), |ui| {
                for a in crate::node_editor::Arrange::ALL {
                    let c = NodeCommand::Arrange(a);
                    if ui.button(crate::radial::node_label(c)).clicked() {
                        editor(app, host).command(c);
                        ui.close();
                    }
                }
            });
            crate::panels::set_name(ui, &r.response, tl!("Arrange"));
        })
        .section(1),
        toggle(host, NodeCommand::ToggleSnap).section(4),
        toggle(host, NodeCommand::ToggleMinimap).section(4),
    ];
    items.push(
        Item::custom("node-readout", 150.0, move |app, ui| {
            let zoom = (editor(app, host).zoom * 100.0).round();
            let text = crate::tlf!("{n} nodes, {l} links, {z} %", n = nodes, l = links, z = zoom);
            let r = ui.label(egui::RichText::new(text.clone()).small());
            crate::panels::set_name(ui, &r, text);
        })
        .section(2),
    );
    if host == Host::Material {
        items.push(
            Item::custom("nodes.previews", 30.0, move |app, ui| {
                if icon_button(ui, host, NodeCommand::TogglePreviews, Some(app.node_panes.previews)) {
                    toggle_previews(app);
                }
            })
            .section(3),
        );
    }
    if host.has_inspector() {
        items.push(
            Item::custom("nodes.inspector", 30.0, move |app, ui| {
                if icon_button(ui, host, NodeCommand::ToggleInspector, Some(app.node_panes.inspector)) {
                    toggle_inspector(app);
                }
            })
            .section(3),
        );
    }
    ui.horizontal(|ui| crate::toolbar::strip(app, ui, host.toolbar_salt(), items));
}

/// The inspector on the right of the pane, when the host has one and it is shown: a resizable
/// column whose width is saved. `contents` draws the host's part.
pub fn inspector(app: &mut ModelApp, ui: &mut egui::Ui, host: Host, contents: impl FnOnce(&mut ModelApp, &mut egui::Ui)) {
    if !host.has_inspector() || !app.node_panes.inspector {
        return;
    }
    let width = clean_width(app.node_panes.inspector_width);
    let shown =
        egui::Panel::right(("node-inspector", host.salt())).resizable(true).default_size(width).min_size(INSPECTOR_RANGE.0).max_size(INSPECTOR_RANGE.1).show(
            ui,
            |ui| {
                let r = ui.label(egui::RichText::new(tl!("Inspector")).strong());
                ui.ctx().accesskit_node_builder(r.id, |n| {
                    n.set_role(egui::accesskit::Role::Heading);
                    n.set_label(tl!("Inspector"));
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("node-inspector-scroll", host.salt())).auto_shrink([false, false]).show(ui, |ui| contents(app, ui));
            },
        );
    let w = shown.response.rect.width();
    if (w - app.node_panes.inspector_width).abs() > 0.5 && w >= INSPECTOR_RANGE.0 - 1.0 {
        app.node_panes.inspector_width = clean_width(w);
    }
}

/// The inspector with several nodes selected: how many, and what they share.
pub fn shared_facts(ui: &mut egui::Ui, nodes: &[NodeInfo], chosen: &[u64]) {
    let picked: Vec<&NodeInfo> = chosen.iter().filter_map(|c| nodes.iter().find(|n| n.id == *c)).collect();
    ui.label(egui::RichText::new(crate::tlf!("{n} nodes selected", n = picked.len())).strong());
    let mut kinds: Vec<&str> = picked.iter().map(|n| n.kind.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    match kinds.as_slice() {
        [one] => ui.label(crate::tlf!("All of them: {kind}", kind = one)),
        _ => ui.label(crate::tlf!("{n} kinds of node", n = kinds.len())),
    };
    for n in picked.iter().take(12) {
        ui.label(egui::RichText::new(n.title.clone()).small());
    }
    if picked.len() > 12 {
        ui.label(egui::RichText::new(crate::tlf!("and {n} more", n = picked.len() - 12)).small());
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new(tl!("Arrow keys move them together; Delete removes them.")).color(crate::theme::text_dim()).small());
}

/// The inspector with no node selected: the graph's own facts and how to start.
pub fn graph_facts(ui: &mut egui::Ui, nodes: usize, links: usize, groups: usize) {
    ui.label(crate::tlf!("{n} nodes, {l} links, {g} groups", n = nodes, l = links, g = groups));
    ui.add_space(6.0);
    let dim = crate::theme::text_dim();
    ui.label(egui::RichText::new(tl!("Select a node to change its settings.")).color(dim).small());
    ui.label(egui::RichText::new(tl!("Shift+A adds a node; Tab walks the nodes and their ports.")).color(dim).small());
}

/// Whether the focused widget lies in `rect` on the pane's layer (for Esc).
pub fn focus_within(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let layer = ui.layer_id();
    ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer && rect.intersects(r.rect))
}

/// A pane's body: the host's editor in the whole of `ui`; outside callers act on it while the
/// pointer is over it.
pub fn body(app: &mut ModelApp, ui: &mut egui::Ui, host: Host) {
    if ui.rect_contains_pointer(ui.max_rect()) {
        crate::node_editor::set_active(ui.ctx(), host.salt());
    }
    match host {
        Host::Scene => crate::scene_nodes_ui::pane(app, ui),
        Host::Attribute => crate::attr_nodes_ui::pane(app, ui),
        Host::Material => crate::matgraph_ui::pane(app, ui),
    }
}

/// Esc in a node pane, when the canvas does not want it (no link being made, no menu or browser):
/// the focus leaves the pane's control (a port that held a link keeps an Esc filter egui would
/// otherwise honour), and the key stops here, so it does not also clear the scene's selection.
/// The pane stays.
pub fn escape(had_focus: &mut bool, wants: bool, ctx: &egui::Context) -> bool {
    // An open menu or popup in the pane (the material picker) takes Esc itself.
    if wants || !*had_focus || egui::Popup::is_any_open(ctx) {
        return false;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
        *had_focus = false;
        return true;
    }
    false
}
