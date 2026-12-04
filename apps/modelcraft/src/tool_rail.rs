//! The selection modes and transform tools as toolbar items, shared by the main toolbar and the
//! tool rail, and the tool rail itself: a column at the window's left edge (View ▸ Tool Rail, on
//! by default, kept in the preferences) with the four modes, the transform tools and the
//! workspace's own tools.
//!
//! The modes are drawn in every workspace. Where a workspace cannot use them (Sculpt works on the
//! whole mesh) they are disabled with the reason, never hidden. The rail is a vertical
//! [`crate::toolbar::column`]: craft-ui's `ToolRail` runs commands of the craft-ui command
//! registry, which ModelCraft's actions are not in (see `toolbar.rs`).

use craft_ui::primitives::IconSpec;

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode, Tool, Workspace};
use crate::toolbar::Item;

/// The rail's width in points.
pub const WIDTH: f32 = 36.0;

/// The four selection modes, in order, with their commands and suite icons.
pub const MODES: [(SelectMode, Action, &str); 4] = [
    (SelectMode::Object, Action::ModeObject, "square"),
    (SelectMode::Vertex, Action::ModeVertex, "circle_filled"),
    (SelectMode::Edge, Action::ModeEdge, "slash"),
    (SelectMode::Face, Action::ModeFace, "triangle"),
];

/// The transform tools, in order, with their commands and suite icons (`""` draws the
/// Transform tool's own glyph).
pub const TOOLS: [(Tool, Action, &str); 5] = [
    (Tool::Select, Action::ToolSelect, "mouse_pointer_2"),
    (Tool::Move, Action::ToolMove, "move"),
    (Tool::Rotate, Action::ToolRotate, "rotate_cw"),
    (Tool::Scale, Action::ToolScale, "scaling"),
    (Tool::Transform, Action::ToolTransform, ""),
];

fn tool_icon(icon: &'static str) -> IconSpec<'static> {
    if icon.is_empty() { crate::glyphs::spec(crate::glyphs::Glyph::Transform) } else { svg(icon) }
}

fn svg(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new(name))
}

/// The short name of a mode ("Face"), as the toolbar names it.
pub fn mode_name(m: SelectMode) -> String {
    match m {
        SelectMode::Object => tl!("Object"),
        SelectMode::Vertex => tl!("Vertex"),
        SelectMode::Edge => tl!("Edge"),
        SelectMode::Face => tl!("Face"),
    }
}

/// The mode as the status bar and announcements say it ("Face mode").
pub fn mode_status(m: SelectMode) -> String {
    match m {
        SelectMode::Object => tl!("Object mode"),
        SelectMode::Vertex => tl!("Vertex mode"),
        SelectMode::Edge => tl!("Edge mode"),
        SelectMode::Face => tl!("Face mode"),
    }
}

/// Why the selection modes cannot be used in `ws`, if they cannot.
pub fn mode_reason(ws: Workspace) -> Option<String> {
    (ws == Workspace::Sculpt).then(|| tl!("Sculpting works on the whole mesh"))
}

/// Why the transform tools cannot be used in `ws`, if they cannot.
pub fn tool_reason(ws: Workspace) -> Option<String> {
    (ws == Workspace::Sculpt).then(|| tl!("Sculpting uses brushes; the transform tools work in the other workspaces"))
}

/// "Name (key)", or the name alone when the command has no key.
pub fn with_key(app: &ModelApp, name: String, a: Action) -> String {
    let key = a.shortcut_text(app);
    if key.is_empty() { name } else { format!("{name} ({key})") }
}

/// The four modes as items of `section`. `short` names them "Face" (the toolbar) rather than
/// by their command, "Face Mode" (the rail), so the two places never share a name.
pub fn mode_items<'a>(app: &ModelApp, section: u16, short: bool) -> Vec<Item<'a>> {
    let reason = mode_reason(app.workspace);
    MODES
        .iter()
        .map(|(m, a, icon)| {
            let name = if short { mode_name(*m) } else { a.label() };
            Item::tool(*a, svg(*icon), name, with_key(app, a.label(), *a), app.mode == *m).section(section).disabled(reason.clone())
        })
        .collect()
}

/// The transform tools as items of `section`, named as [`mode_items`] names the modes.
pub fn tool_items<'a>(app: &ModelApp, section: u16, short: bool) -> Vec<Item<'a>> {
    let reason = tool_reason(app.workspace);
    TOOLS
        .iter()
        .map(|(t, a, icon)| {
            let name = if short { short_tool_name(*t) } else { a.label() };
            let tip = format!("{}\n{}", with_key(app, a.label(), *a), crate::tool_hints::tool_hint(app, *t));
            Item::tool(*a, tool_icon(*icon), name, tip, app.tool == *t).section(section).disabled(reason.clone())
        })
        .collect()
}

fn short_tool_name(t: Tool) -> String {
    match t {
        Tool::Select => tl!("Select"),
        Tool::Move => tl!("Move"),
        Tool::Rotate => tl!("Rotate"),
        Tool::Scale => tl!("Scale"),
        Tool::Transform => tl!("Transform"),
    }
}

/// The workspace's own tools on the rail, after the modes and transform tools. Their names say
/// they are on the rail: the tool options bar has buttons of the same commands.
fn workspace_items<'a>(app: &ModelApp, section: u16) -> Vec<Item<'a>> {
    use crate::cut_ui::Op as Cut;
    let tool = |a: Action, icon: IconSpec<'static>, on: bool| -> Item<'a> {
        let tip = format!("{}\n{}", with_key(app, a.label(), a), tl!("On the tool rail (View ▸ Tool Rail)"));
        Item::tool(a, icon, rail_name(a), tip, on).section(section)
    };
    match app.workspace {
        Workspace::Model | Workspace::Uv | Workspace::Animate | Workspace::Groom => {
            let cut = &app.modeling.cut.tool;
            vec![
                tool(Action::Extrude, crate::glyphs::spec(crate::glyphs::Glyph::Extrude), false),
                tool(Action::Bevel, svg("stroke_join_bevel"), false),
                tool(Action::LoopCut, svg("split_horizontal"), false),
                tool(Action::Cut(Cut::Knife), svg("slice_knife"), matches!(cut, crate::cut_ui::Tool::Knife { .. })),
                tool(Action::Cut(Cut::Slice), svg("scissors"), false),
                tool(Action::Cut(Cut::Pen), svg("pen_tool"), matches!(cut, crate::cut_ui::Tool::Pen { strip: false, .. })),
                tool(Action::Snap(crate::snap_ui::Op::Measure), svg("ruler"), app.snaps.measuring),
            ]
        }
        Workspace::Sculpt => Vec::new(),
        Workspace::Paint => vec![
            tool(Action::Paint(crate::paint_ui::Op::Brush), svg("brush"), app.paint.brush),
            tool(Action::MatPaint(crate::matpaint_ui::Op::Brush), svg("palette"), app.matpaint.tool == crate::matpaint_ui::Tool::Brush),
            tool(Action::MatPaint(crate::matpaint_ui::Op::Pick), svg("eyedropper"), false),
        ],
    }
}

/// The accessible name of a workspace tool on the rail ("Extrude, on the tool rail").
pub fn rail_name(a: Action) -> String {
    crate::tlf!("{name}, on the tool rail", name = a.label())
}

/// Draw the rail when it is on.
pub fn show(app: &mut ModelApp, ui: &mut egui::Ui) {
    if !app.tool_rail {
        return;
    }
    let mut items = mode_items(app, 0, false);
    items.extend(tool_items(app, 1, false));
    items.extend(workspace_items(app, 2));
    let frame = egui::Frame::NONE.fill(crate::theme::panel_deep()).inner_margin(egui::Margin::symmetric(4, 6));
    egui::Panel::left("tool-rail").resizable(false).exact_size(WIDTH).frame(frame).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            crate::toolbar::column(app, ui, "tool-rail", items);
        });
    });
}
