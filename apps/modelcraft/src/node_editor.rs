//! A reusable node-graph editor: nodes with input and output ports on a canvas, joined by links.
//!
//! The editor knows nothing about what the nodes mean. A host describes its graph through
//! [`GraphSource`] (the nodes, the links, which links are allowed, and a catalogue of node kinds
//! to add), and [`NodeEditor::show`] returns the [`Edit`]s the user asked for. The host applies
//! them as its own commands, so every edit is undoable and journaled the way the host's other
//! edits are; the editor itself keeps only the view (pan, zoom, focus, a link being made).
//!
//! **Accessibility.** The canvas, every node and every port are focusable nodes in the AccessKit
//! tree with a role, a name that starts with the visible label, and their state (a node's
//! selection, an input's source). Changes are announced through a live region.
//!
//! **Keyboard** (every mouse action has one):
//! - Tab and Shift+Tab walk the nodes and their ports in order.
//! - On the canvas: arrow keys pan, `+` and `-` zoom, `0` resets the view.
//! - On a node: arrow keys move it, Delete removes it, Enter selects it.
//! - On an output port: Enter starts a link from it; then on an input port, Enter ends the link
//!   there. Esc cancels a link being made.
//! - On an input port: Delete removes its link.
//! - Shift+A (on the canvas or a node) or the Add Node button opens the node browser: type to
//!   search, Up and Down to choose, Enter to add, Esc to close. The node goes at the pointer, or
//!   with a node focused to its right; with a link being made it takes that wire, and with a wire
//!   selected it goes on the wire.
//! - Tab reaches the wires after the ports: a focused wire is selected, Delete removes it, the
//!   Menu key opens its menu (Remove Link, Insert Node…, Frame Selection).
//! - F frames the selection (or the selected wire's two nodes).
//! - Shift+Enter on a node adds it to the selection or takes it out; Ctrl+A selects every node.
//!   Delete, the arrow keys, Ctrl+C (copy), Ctrl+X (cut), Ctrl+D (duplicate) act on the whole
//!   selection when the focused node is in it; Ctrl+V pastes at the pointer or the view's middle.
//! - Shift+F10 or the Menu key opens the context menu of the focused node, port or canvas: Up
//!   and Down choose, Enter runs, Esc closes and gives the focus back.
//!
//! **Mouse:** drag a node to move it (with the rest of the selection; let go over a wire to put
//! it in between), Ctrl- or Shift-click to add to the selection, Shift-drag the background to
//! select by a box, Alt-drag it to cut the wires the line crosses, drag from an output port to an
//! input port to link them (let go on empty canvas to choose a node that takes the wire), click
//! within 5 points of a wire to select it, drag the background (or scroll) to pan, Ctrl+scroll to
//! zoom, right-click a node, port, wire or the background for its context menu.
//!
//! **One action, one step.** The edits one call of [`NodeEditor::show`] returns are one user
//! action (deleting a selection gives a `Remove` per node); a host applies them as one undo step.
//! Copying and pasting go through the host: the editor says which nodes to copy and where to
//! paste, and the host keeps the copied nodes in its own form.
//!
//! **Limits.** The editor refuses an add past [`Limits::max_nodes`] or a new link past
//! [`Limits::max_links`] before it emits the edit, so a host never allocates past them.

use std::collections::HashMap;
use std::hash::Hash;

use egui::accesskit::{Live, Role};
use egui::{Align2, Color32, CornerRadius, EventFilter, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// What a port carries. The socket shows it by a shape as well as a colour (a disc for a number,
/// a diamond for a vector, a square for a colour, a ring for an object), so it never rests on
/// colour alone, and the port's accessible description names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortType {
    Number,
    Vector,
    Colour,
    Object,
    #[default]
    Any,
}

impl PortType {
    pub fn label(self) -> String {
        match self {
            PortType::Number => tl!("Number"),
            PortType::Vector => tl!("Vector"),
            PortType::Colour => tl!("Colour"),
            PortType::Object => tl!("Object"),
            PortType::Any => tl!("Any value"),
        }
    }

    /// The theme data colour of the socket (`crate::theme::data`).
    fn colour(self) -> Option<usize> {
        match self {
            PortType::Number => Some(1),
            PortType::Vector => Some(5),
            PortType::Colour => Some(2),
            PortType::Object => Some(3),
            PortType::Any => None,
        }
    }
}

/// The kind of node a node is, as its header colour and accessible description show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Category {
    pub name: String,
    /// Which theme data colour its header takes (`crate::theme::data`).
    pub colour: usize,
}

/// A node as the editor shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeInfo {
    /// The host's key for the node.
    pub id: u64,
    /// The node's name, shown in its header.
    pub title: String,
    /// What kind of node it is, shown under the title.
    pub kind: String,
    /// The names of its inputs, top to bottom.
    pub inputs: Vec<String>,
    /// The names of its outputs, top to bottom.
    pub outputs: Vec<String>,
    /// Where it sits on the canvas, in canvas units; `None` lets the editor place it.
    pub pos: Option<[f32; 2]>,
    /// Its kind of node: the header's colour.
    pub category: Option<Category>,
    /// What each input and output carries (missing ones are `Any`).
    pub input_types: Vec<PortType>,
    pub output_types: Vec<PortType>,
    /// The value an input takes while nothing is linked into it, shown beside its name.
    pub values: Vec<Option<String>>,
    /// A value shown in the node's body (a number node's number).
    pub body: Option<String>,
    /// A problem the host reports for the node: a badge in its header.
    pub warning: Option<String>,
    /// A picture of what the node makes (a material node's thumbnail, with Previews on).
    pub preview: Option<egui::TextureId>,
    /// The header colour the user gave it: 0 for none, 1 to 8 for a swatch.
    pub colour: u8,
    /// Shrunk to its header, its ports along the sides.
    pub collapsed: bool,
    /// Muted: it passes its input through (drawn dimmed, its title struck through).
    pub muted: bool,
}

/// A note on the canvas: a text box that changes nothing the graph computes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteInfo {
    /// The host's key for it; 0 for a new note.
    pub id: u32,
    pub title: String,
    pub text: String,
    /// 0 for none, 1 to 8 for a swatch.
    pub colour: u8,
    /// Its top left and size, in canvas units.
    pub pos: [f32; 2],
    pub size: [f32; 2],
}

/// Most notes on a canvas, and characters in one; the hosts' graphs hold the same caps.
pub const MAX_NOTES: usize = 64;
pub const MAX_NOTE_TEXT: usize = 2000;
/// Most reroute points on one wire.
pub const MAX_REROUTE_POINTS: usize = 16;
/// The grid nodes land on with Snap to Grid, in canvas units.
pub const GRID: f32 = 16.0;

/// How Arrange lines the selected nodes up or spaces them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    Left,
    Right,
    Top,
    Bottom,
    /// Their middles on one row.
    CentresAcross,
    /// Their middles in one column.
    CentresDown,
    DistributeAcross,
    DistributeDown,
}

impl Arrange {
    pub const ALL: [Arrange; 8] = [
        Arrange::Left,
        Arrange::Right,
        Arrange::Top,
        Arrange::Bottom,
        Arrange::CentresAcross,
        Arrange::CentresDown,
        Arrange::DistributeAcross,
        Arrange::DistributeDown,
    ];
}

/// A link from an output port to an input port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Link {
    pub from: u64,
    pub output: usize,
    pub to: u64,
    pub input: usize,
}

/// A group of nodes as the editor shows it: a labelled frame around its members, or, collapsed,
/// one box standing for all of them.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupInfo {
    /// The host's key for the group.
    pub id: u64,
    pub title: String,
    pub nodes: Vec<u64>,
    pub collapsed: bool,
}

/// A kind of node the browser can add.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The host's id for the kind.
    pub id: String,
    pub title: String,
    pub category: String,
}

/// What the editor asks of the graph it shows.
pub trait GraphSource {
    fn nodes(&self) -> Vec<NodeInfo>;
    fn links(&self) -> Vec<Link>;
    /// Whether `link` may be made (for example, it would not make a loop).
    fn can_link(&self, link: &Link) -> bool;
    /// The kinds of node the browser offers.
    fn catalog(&self) -> Vec<Entry>;
    /// Whether the host has copied nodes to paste.
    fn can_paste(&self) -> bool {
        false
    }
    /// Whether the node may be copied, cut or duplicated (a graph's one output node may not).
    fn can_copy(&self, _node: u64) -> bool {
        true
    }
    /// Whether a cut can be pasted back later (not where copies refer to what was cut).
    fn can_cut(&self) -> bool {
        true
    }
    /// The groups of nodes, each node in at most one.
    fn groups(&self) -> Vec<GroupInfo> {
        Vec::new()
    }
    /// Why `link` may not be made, said while a wire is held over the input (a tooltip and the
    /// announcer); `None` when it may.
    fn why_not(&self, link: &Link) -> Option<String> {
        (!self.can_link(link)).then(|| tl!("This input cannot take that wire: it would make a loop"))
    }
    /// Whether the node can be muted (Scene Nodes and a material's surface cannot).
    fn can_mute(&self, _node: u64) -> bool {
        false
    }
    /// Whether the host keeps layout in its graph: node colours, collapsed nodes, notes and
    /// reroute points (Scene Nodes does not).
    fn layout_tools(&self) -> bool {
        false
    }
    /// The notes on the canvas.
    fn notes(&self) -> Vec<NoteInfo> {
        Vec::new()
    }
    /// The points the wire `link` passes through, in canvas units.
    fn reroute(&self, _link: &Link) -> Vec<[f32; 2]> {
        Vec::new()
    }
    /// How many inputs and outputs a node of the catalogue entry `kind` has, so the browser
    /// offers only nodes that can take a dropped wire or sit on a wire.
    fn ports_of(&self, _kind: &str) -> (usize, usize) {
        (1, 1)
    }
}

/// An edit the user asked for; the host applies it as one undoable step.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Add a node of the catalogue entry `kind` at `pos` (canvas units).
    Add {
        kind: String,
        pos: [f32; 2],
    },
    /// Add a node of `kind` at `pos` and, in the same step, link the output `from` (node, output)
    /// into its first input and its first output into the input `into` (node, input). A wire
    /// dropped on the canvas gives `from` only; a node put on a wire gives both.
    AddLinked {
        kind: String,
        pos: [f32; 2],
        from: Option<(u64, usize)>,
        into: Option<(u64, usize)>,
    },
    Remove(u64),
    /// Make the link; it replaces any link into the same input.
    Link(Link),
    /// Take away the link into `input` of `to`.
    Unlink {
        to: u64,
        input: usize,
    },
    /// Put a node at `pos` (canvas units).
    Move {
        node: u64,
        pos: [f32; 2],
    },
    /// Keep copies of these nodes (and the links among them) for a later paste.
    Copy(Vec<u64>),
    /// Add copies of the kept nodes with the top left of their layout at `pos` (canvas units).
    Paste {
        pos: [f32; 2],
    },
    /// Add copies of these nodes (and the links among them) beside them.
    Duplicate(Vec<u64>),
    /// Put these nodes in a new group (taking them out of any group they are in).
    Group(Vec<u64>),
    /// Dissolve the group; its nodes stay.
    Ungroup(u64),
    /// Collapse the group to one box, or open it.
    Collapse {
        group: u64,
        collapsed: bool,
    },
    /// Give the group a new title.
    RenameGroup {
        group: u64,
        title: String,
    },
    /// A node's header colour (0 for none) or collapsed state.
    Look {
        node: u64,
        colour: Option<u8>,
        collapsed: Option<bool>,
    },
    /// Add a note (`id` 0) or change one.
    Note(NoteInfo),
    RemoveNote(u32),
    /// The points the wire passes through (empty for none).
    Reroute {
        link: Link,
        points: Vec<[f32; 2]>,
    },
    /// Mute a node or turn it back on.
    Mute {
        node: u64,
        muted: bool,
    },
}

/// The most a host lets the graph hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_nodes: usize,
    pub max_links: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_nodes: 256, max_links: 1024 }
    }
}

/// Smallest and largest zoom.
pub const ZOOM_RANGE: (f32, f32) = (0.25, 2.5);
/// How far a node moves for one arrow key, in canvas units.
pub const NUDGE: f32 = 20.0;
const PAN_STEP: f32 = 40.0;
const NODE_WIDTH: f32 = 170.0;
const HEADER: f32 = 34.0;
const ROW: f32 = 20.0;
/// The full-strength stripe of a node's colour along its header's top edge, in points.
const STRIPE: f32 = 2.0;
const PORT_RADIUS: f32 = 5.0;
/// Room around a group's members, and the height of its title bar, in canvas units.
const GROUP_PAD: f32 = 12.0;
const GROUP_BAR: f32 = 22.0;
/// Most nodes the automatic layout walks (a host's own cap is lower in practice).
const LAYOUT_CAP: usize = 4096;

/// A part of the editor that can hold the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Canvas,
    Node(u64),
    Input(u64, usize),
    Output(u64, usize),
    Search,
    /// The `k`th entry of the open context menu.
    MenuItem(usize),
    /// A group's title bar (or, collapsed, its box).
    Group(u64),
    /// The box where a group's new title is typed.
    Rename,
    /// A wire (a link): selected, removed and given a menu like a node.
    Wire(Link),
    /// A note on the canvas.
    Note(u32),
    /// The box where a note's title and text are typed.
    NoteText,
    /// The `k`th point a wire passes through.
    Reroute(Link, usize),
    /// The Find field.
    Find,
}

/// A node-editor action asked for from outside the editor (a radial menu, a menu bar), run by
/// [`NodeEditor::command`] on the next frame as if its shortcut had been pressed.
// Allowed: the radial menus (mc4-ui's `radial.rs`) send most of these; until they land only
// Add Node and Frame All are sent from here.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeCommand {
    /// Open the searchable node browser.
    AddNode,
    Delete,
    Duplicate,
    Copy,
    Cut,
    Paste,
    SelectAll,
    /// Pan and zoom so every node is in view.
    FrameAll,
    /// Pan and zoom so the selected nodes (or the selected wire) are in view.
    FrameSelection,
    /// Put the selection in a new group.
    Group,
    /// Show or hide the inspector beside the canvas (the pane's, not the canvas's: the host runs
    /// it, `crate::node_panes::act`).
    ToggleInspector,
    /// Show or hide the pictures on material nodes (the pane's, like the inspector).
    TogglePreviews,
    /// Snap dragged nodes to the grid (the pane's).
    ToggleSnap,
    /// Show or hide the overview in the canvas's corner (the pane's).
    ToggleMinimap,
    /// Lay the selection (or every node) out in columns by link depth.
    Tidy,
    /// Open the Find field.
    Find,
    /// Line the selected nodes up or space them.
    Arrange(Arrange),
    /// Mute the selected nodes, or turn them back on.
    Mute,
}

/// What a context-menu entry does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuAct {
    Copy,
    Cut,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
    AddNode,
    ResetView,
    FrameAll,
    FrameSelection,
    /// Take away this wire.
    RemoveWire(Link),
    /// Open the node browser to put a new node on this wire.
    InsertOnWire(Link),
    Tidy,
    Find,
    Arrange(Arrange),
    /// Show the colour entries in the menu.
    ColourMenu,
    /// Give the menu's node (and the selection with it) or note this colour.
    SetColour(u8),
    /// Collapse the menu's node (and the selection with it), or open it.
    CollapseNode(bool),
    /// A note at the menu's place.
    AddNote,
    EditNote(u32),
    RemoveNote(u32),
    /// A reroute point on the wire, at the menu's place.
    AddReroute(Link),
    RemoveReroute(Link, usize),
    /// Mute the menu's node (and the selection with it), or turn them back on.
    Mute,
    /// Take away the link into this input.
    Unlink(u64, usize),
    /// Start a link from this output.
    StartLink(u64, usize),
    /// Take away every link from this output.
    UnlinkOutput(u64, usize),
    Group,
    Ungroup(u64),
    Collapse(u64, bool),
    SelectMembers(u64),
    Rename(u64),
}

/// The context menu while it is open.
#[derive(Clone, Copy, Debug)]
struct Menu {
    /// What it was opened on.
    target: Part,
    /// Where it shows (screen).
    at: Pos2,
    /// The entry that has the focus.
    cursor: usize,
    /// Give the first entry the focus (opened from the keyboard).
    focus_first: bool,
    /// Shown for the first time this frame (the press that opened it does not close it).
    new: bool,
    /// Showing the colour entries.
    colours: bool,
}

/// The node browser while it is open.
#[derive(Clone, Debug, Default)]
struct Browser {
    query: String,
    cursor: usize,
    /// Where an added node goes, in canvas units.
    at: [f32; 2],
    /// An output whose wire the new node takes (a wire dropped on the canvas, or a node put on a
    /// wire).
    from: Option<(u64, usize)>,
    /// An input the new node feeds (a node put on a wire).
    into: Option<(u64, usize)>,
}

/// The editor's view state; the graph itself stays with the host.
#[derive(Clone, Debug)]
pub struct NodeEditor {
    /// The canvas point at the top left of the view.
    pub pan: Vec2,
    pub zoom: f32,
    /// The node shown selected: the one the host shows the settings of.
    pub selected: Option<u64>,
    /// Other nodes selected with it (Shift- or Ctrl-click, Shift+Enter, a box, Ctrl+A).
    pub selection: std::collections::BTreeSet<u64>,
    /// An output port a link is being made from.
    pub pending: Option<(u64, usize)>,
    browser: Option<Browser>,
    /// A group whose new title is being typed, and the text so far.
    renaming: Option<(u64, String)>,
    /// A node being dragged, and how far.
    moving: Option<(u64, Vec2)>,
    /// What gets the focus next frame.
    focus: Option<Part>,
    /// Where a box selection started (screen), while Shift-dragging the background.
    boxing: Option<Pos2>,
    /// Where a cut started (screen), while Alt-dragging the background: wires it crosses go.
    cutting: Option<Pos2>,
    /// The selected wire: drawn in the accent colour, removed by Delete.
    pub wire: Option<Link>,
    /// The input a held wire was last refused at (said once, not every frame).
    refused: Option<(u64, usize)>,
    /// Dragged nodes land on the grid (set by the host from its toggle).
    pub snap: bool,
    /// The overview in the canvas's corner shows (set by the host).
    pub minimap: bool,
    /// The Find field while it is open: what is typed, and the last match gone to.
    find: Option<(String, usize)>,
    /// A note whose title and text are being typed.
    note_edit: Option<NoteInfo>,
    /// A note being dragged (moved, or resized from its corner), and how far.
    note_drag: Option<(u32, Vec2, bool)>,
    /// A reroute point being dragged, and how far.
    reroute_drag: Option<(Link, usize, Vec2)>,
    /// Frames a focus waits for its part to appear (a reroute point the host adds this frame).
    focus_wait: u8,
    menu: Option<Menu>,
    /// Actions asked for from outside, run on the next frame.
    queued: Vec<NodeCommand>,
    /// The last announcement, read by screen readers from a live region.
    pub announcement: String,
}

impl Default for NodeEditor {
    fn default() -> NodeEditor {
        NodeEditor {
            pan: Vec2::ZERO,
            zoom: 1.0,
            selected: None,
            selection: Default::default(),
            pending: None,
            browser: None,
            renaming: None,
            moving: None,
            focus: None,
            boxing: None,
            cutting: None,
            wire: None,
            refused: None,
            snap: false,
            minimap: true,
            find: None,
            note_edit: None,
            note_drag: None,
            reroute_drag: None,
            focus_wait: 0,
            menu: None,
            queued: Vec::new(),
            announcement: String::new(),
        }
    }
}

/// Where each node goes: its own position, or for one without, a column by the longest chain of
/// links into it.
pub fn layout(nodes: &[NodeInfo], links: &[Link]) -> HashMap<u64, [f32; 2]> {
    let nodes = &nodes[..nodes.len().min(LAYOUT_CAP)];
    let index: HashMap<u64, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    // Relax the columns at most once per node, so a loop cannot run on.
    let mut column = vec![0usize; nodes.len()];
    for _ in 0..nodes.len() {
        let mut changed = false;
        for l in links {
            if let (Some(&f), Some(&t)) = (index.get(&l.from), index.get(&l.to))
                && column[t] < column[f] + 1
                && column[f] < nodes.len()
            {
                column[t] = column[f] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut rows: HashMap<usize, f32> = HashMap::new();
    let mut out = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        let pos = n.pos.unwrap_or_else(|| {
            let y = rows.entry(column[i]).or_insert(0.0);
            let p = [20.0 + column[i] as f32 * (NODE_WIDTH + 60.0), 20.0 + *y];
            *y += node_height(n) + 30.0;
            p
        });
        out.insert(n.id, pos);
    }
    out
}

fn node_height(n: &NodeInfo) -> f32 {
    if n.collapsed {
        return HEADER;
    }
    let body = if n.body.is_some() { ROW } else { 0.0 };
    let preview = if n.preview.is_some() { PREVIEW + 6.0 } else { 0.0 };
    HEADER + ROW * n.inputs.len().max(n.outputs.len()) as f32 + 6.0 + body + preview
}

/// How far down its node the `k`th of `count` ports sits: one row each, or spread along the
/// header's height when the node is collapsed.
fn port_y(n: &NodeInfo, k: usize, count: usize) -> f32 {
    if n.collapsed { HEADER * (k as f32 + 1.0) / (count as f32 + 1.0) } else { HEADER + ROW * (k as f32 + 0.5) }
}

/// `p` on the grid.
pub fn snap_point(p: [f32; 2]) -> [f32; 2] {
    [(p[0] / GRID).round() * GRID, (p[1] / GRID).round() * GRID]
}

/// The display colour of swatch `c` (1 to 8; 0 is none).
pub fn swatch(c: u8) -> Option<Color32> {
    let i = usize::from(c).checked_sub(1)?;
    let rgb = crate::properties_pages::SWATCHES.get(i)?;
    let e = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Color32::from_rgb(e(rgb[0]), e(rgb[1]), e(rgb[2])))
}

/// The colour that marks a node's kind: the one the user gave it, else its category's.
fn mark(n: &NodeInfo) -> Option<Color32> {
    swatch(n.colour).or_else(|| n.category.as_ref().map(|c| crate::theme::data(c.colour)))
}

/// A header (and overview box) fill for `mark`: softened, a third of it on the node surface, its
/// title and kind text still at 4.5:1.
fn head_fill(visuals: &egui::Visuals, mark: Color32) -> Color32 {
    crate::theme::header_fill(
        visuals.widgets.noninteractive.bg_fill,
        crate::theme::soften(mark, crate::theme::text_dim()),
        &[visuals.strong_text_color(), crate::theme::text_dim()],
    )
}

/// A number as a node shows it: at most three decimals, no trailing zeros.
pub fn number_text(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let t = format!("{v:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.to_string() }
}

/// The side of a preview picture in a node, in canvas units.
pub const PREVIEW: f32 = 40.0;

/// Draw a socket of type `t` at `c`: its shape says the type.
fn socket(painter: &egui::Painter, c: Pos2, r: f32, t: PortType, fill: Color32, stroke: Stroke) {
    match t {
        PortType::Number | PortType::Any => {
            painter.circle(c, r, fill, stroke);
        }
        PortType::Vector => {
            let pts = vec![c + Vec2::new(0.0, -r * 1.25), c + Vec2::new(r * 1.25, 0.0), c + Vec2::new(0.0, r * 1.25), c + Vec2::new(-r * 1.25, 0.0)];
            painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
        }
        PortType::Colour => {
            painter.rect(Rect::from_center_size(c, Vec2::splat(r * 2.0)), CornerRadius::ZERO, fill, stroke, StrokeKind::Middle);
        }
        PortType::Object => {
            painter.circle_stroke(c, r, Stroke::new(stroke.width.max(1.0) + 1.5, fill));
            painter.circle_stroke(c, r + 1.0, stroke);
        }
    }
}

fn name(ui: &egui::Ui, id: Id, role: Role, label: String, f: impl FnOnce(&mut egui::accesskit::Node)) {
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_role(role);
        n.set_label(label);
        f(n);
    });
}

/// The view's mapping between canvas units and the screen.
#[derive(Clone, Copy)]
struct View {
    rect: Rect,
    pan: Vec2,
    zoom: f32,
}

impl View {
    fn screen(self, p: [f32; 2]) -> Pos2 {
        self.rect.min + (Vec2::new(p[0], p[1]) - self.pan) * self.zoom
    }

    fn canvas(self, p: Pos2) -> Vec2 {
        (p - self.rect.min) / self.zoom + self.pan
    }

    fn input(self, n: &NodeInfo, pos: [f32; 2], k: usize) -> Pos2 {
        self.screen([pos[0], pos[1] + port_y(n, k, n.inputs.len())])
    }

    fn output(self, n: &NodeInfo, pos: [f32; 2], k: usize) -> Pos2 {
        self.screen([pos[0] + NODE_WIDTH, pos[1] + port_y(n, k, n.outputs.len())])
    }
}

/// Whether the key was pressed with no modifier, taking it so nothing else acts on it.
fn key(ui: &egui::Ui, k: Key) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, k))
}

impl NodeEditor {
    /// Move the keyboard focus to `part` next frame.
    pub fn focus(&mut self, part: Part) {
        self.focus = Some(part);
    }

    /// Whether Esc belongs to the editor (a link being made, the browser or a menu open).
    pub fn wants_escape(&self) -> bool {
        self.pending.is_some() || self.browser.is_some() || self.menu.is_some() || self.renaming.is_some() || self.find.is_some() || self.note_edit.is_some()
    }

    /// Run `c` on the next frame, as its shortcut would (the selection, the view's middle for
    /// a paste). For radial menus and other callers outside the editor.
    pub fn command(&mut self, c: NodeCommand) {
        if self.queued.len() < 16 {
            self.queued.push(c);
        }
    }

    /// Every selected node: the shown one first, then the others in id order.
    pub fn chosen(&self) -> Vec<u64> {
        let mut out: Vec<u64> = self.selected.into_iter().collect();
        out.extend(self.selection.iter().copied().filter(|n| Some(*n) != self.selected));
        out
    }

    fn is_chosen(&self, n: u64) -> bool {
        self.selected == Some(n) || self.selection.contains(&n)
    }

    /// Select only `n`.
    fn select_only(&mut self, n: u64) {
        self.selected = Some(n);
        self.selection.clear();
        self.wire = None;
    }

    /// Add `n` to the selection, or take it out.
    fn toggle(&mut self, n: u64, title: &str) {
        if self.is_chosen(n) {
            self.selection.remove(&n);
            if self.selected == Some(n) {
                self.selected = self.selection.iter().next().copied();
                if let Some(s) = self.selected {
                    self.selection.remove(&s);
                }
            }
            self.say(crate::tlf!("{title} taken out of the selection, {n} selected", title = title, n = self.chosen().len()));
        } else {
            if let Some(s) = self.selected.replace(n) {
                self.selection.insert(s);
            }
            self.say(crate::tlf!("{title} added to the selection, {n} selected", title = title, n = self.chosen().len()));
        }
    }

    /// The nodes a command on `focused` acts on: the selection when it holds `focused`, else
    /// `focused` alone (or the selection, with no node focused).
    fn targets(&self, focused: Option<u64>) -> Vec<u64> {
        match focused {
            Some(n) if !self.is_chosen(n) => vec![n],
            _ => self.chosen(),
        }
    }

    /// The id egui gives `part` of an editor shown with `salt`.
    pub fn part_id(salt: impl Hash + std::fmt::Debug, part: Part) -> Id {
        Id::unique((salt, "node-editor", part))
    }

    fn view(&self, rect: Rect) -> View {
        View { rect, pan: self.pan, zoom: self.zoom }
    }

    /// Open the node browser; the chosen node goes at `at` (canvas units, its top left) and takes
    /// the wire `from` and feeds `into`, when given.
    fn open_browser_at(&mut self, at: [f32; 2], from: Option<(u64, usize)>, into: Option<(u64, usize)>) {
        self.browser = Some(Browser { query: String::new(), cursor: 0, at, from, into });
        self.focus = Some(Part::Search);
    }

    /// Pan and zoom so `nodes` (with their places) fill the view.
    fn frame(&mut self, rect: Rect, nodes: &[&NodeInfo], placed: &HashMap<u64, [f32; 2]>) -> bool {
        let mut b: Option<Rect> = None;
        for n in nodes {
            let p = placed.get(&n.id).copied().unwrap_or([0.0, 0.0]);
            let r = Rect::from_min_size(Pos2::new(p[0], p[1]), Vec2::new(NODE_WIDTH, node_height(n)));
            b = Some(b.map_or(r, |b| b.union(r)));
        }
        let Some(b) = b.filter(|b| b.is_finite()) else { return false };
        let b = b.expand(30.0);
        self.zoom = (rect.width() / b.width()).min(rect.height() / b.height()).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        // The middle of the nodes at the middle of the view.
        self.pan = b.center().to_vec2() - rect.size() / (2.0 * self.zoom);
        true
    }

    fn say(&mut self, text: String) {
        self.announcement = text;
    }

    fn zoom_at(&mut self, rect: Rect, at: Pos2, factor: f32) {
        let before = self.view(rect).canvas(at);
        self.zoom = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        let after = self.view(rect).canvas(at);
        self.pan += before - after;
    }

    /// Draw the editor in the rest of `ui` and return what the user asked for.
    pub fn show(&mut self, ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug + Copy, graph: &dyn GraphSource, limits: Limits) -> Vec<Edit> {
        let mut edits = Vec::new();
        let nodes = graph.nodes();
        let links = graph.links();
        let positions = layout(&nodes, &links);
        let titles: HashMap<u64, String> = nodes.iter().map(|n| (n.id, n.title.clone())).collect();
        let id = |part: Part| NodeEditor::part_id(salt, part);

        // The host draws the toolbar above (`crate::node_panes::toolbar`); its buttons reach the
        // editor through `command`.
        let size = ui.available_size();
        let (rect, canvas) = ui.allocate_exact_size(Vec2::new(size.x.max(200.0), (size.y - 24.0).max(140.0)), Sense::click_and_drag());
        let canvas_id = canvas.id;
        name(ui, canvas_id, Role::Canvas, crate::tlf!("Node graph, {n} nodes and {l} links", n = nodes.len(), l = links.len()), |_| {});
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals().clone();
        painter.rect_filled(rect, CornerRadius::ZERO, visuals.extreme_bg_color);
        self.grid(&painter, rect, visuals.weak_text_color().gamma_multiply(0.4));

        // Forget selected nodes that are gone.
        let live: std::collections::HashSet<u64> = nodes.iter().map(|n| n.id).collect();
        self.selection.retain(|n| live.contains(n));
        if self.selected.is_some_and(|n| !live.contains(&n)) {
            self.selected = None;
        }
        if self.wire.is_some_and(|w| !links.contains(&w)) {
            self.wire = None;
        }
        // The canvas: drag or scroll to pan, Shift-drag to select by a box, Alt-drag to cut wires,
        // Ctrl+scroll to zoom, keys while it has the focus. Clicks are read below, once the wires
        // are known (a click near one selects it).
        if canvas.drag_started() {
            let m = ui.input(|i| i.modifiers);
            if m.shift {
                self.boxing = canvas.interact_pointer_pos();
            } else if m.alt {
                self.cutting = canvas.interact_pointer_pos();
            }
        }
        if canvas.dragged() && self.moving.is_none() && self.boxing.is_none() && self.cutting.is_none() {
            self.pan -= canvas.drag_delta() / self.zoom;
        }
        if ui.rect_contains_pointer(rect) {
            let (scroll, zoom, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                self.zoom_at(rect, pointer.unwrap_or(rect.center()), zoom);
            } else if scroll != Vec2::ZERO {
                self.pan -= scroll / self.zoom;
            }
        }
        if canvas.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(canvas_id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
            let d = arrows(ui) * PAN_STEP;
            self.pan += d / self.zoom;
            if key(ui, Key::Plus) || key(ui, Key::Equals) {
                self.zoom_at(rect, rect.center(), 1.25);
            }
            if key(ui, Key::Minus) {
                self.zoom_at(rect, rect.center(), 0.8);
            }
            if key(ui, Key::Num0) {
                (self.pan, self.zoom) = (Vec2::ZERO, 1.0);
            }
        }

        let view = self.view(rect);
        let moving = self.moving;
        let chosen_now: std::collections::HashSet<u64> = self.chosen().into_iter().collect();
        // A dragged node takes the rest of the selection with it.
        let moves_with = |m: u64, n: u64| m == n || (chosen_now.contains(&m) && chosen_now.contains(&n));
        let place = |n: u64| -> [f32; 2] {
            let p = positions.get(&n).copied().unwrap_or([0.0, 0.0]);
            match moving {
                Some((m, d)) if moves_with(m, n) => [p[0] + d.x, p[1] + d.y],
                _ => p,
            }
        };
        let by_id: HashMap<u64, &NodeInfo> = nodes.iter().map(|n| (n.id, n)).collect();
        let wire = Stroke::new(2.0 * view.zoom.max(0.5), visuals.widgets.active.fg_stroke.color.gamma_multiply(0.8));
        let curve = |a: Pos2, b: Pos2, stroke: Stroke| {
            let dx = ((b.x - a.x).abs() * 0.5).max(30.0 * view.zoom);
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [a, a + Vec2::new(dx, 0.0), b - Vec2::new(dx, 0.0), b],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        };
        // Groups: an open one is a frame drawn behind its members; a collapsed one is one box in
        // their place, and links to its members end on the box's edges.
        let groups: Vec<GroupInfo> = graph.groups().into_iter().filter(|g| g.nodes.iter().any(|n| by_id.contains_key(n))).collect();
        let group_of: HashMap<u64, u64> = groups.iter().flat_map(|g| g.nodes.iter().map(move |n| (*n, g.id))).collect();
        let hidden: std::collections::HashSet<u64> = groups.iter().filter(|g| g.collapsed).flat_map(|g| g.nodes.iter().copied()).collect();
        let node_rect_at = |n: &NodeInfo| Rect::from_min_size(view.screen(place(n.id)), Vec2::new(NODE_WIDTH, node_height(n)) * view.zoom);
        let group_rects: HashMap<u64, Rect> = groups
            .iter()
            .filter_map(|g| {
                let members: Vec<Rect> = g.nodes.iter().filter_map(|n| by_id.get(n)).map(|n| node_rect_at(n)).collect();
                let first = *members.first()?;
                let union = members.iter().fold(first, |a, b| a.union(*b));
                Some((
                    g.id,
                    if g.collapsed {
                        Rect::from_min_size(union.min, Vec2::new(NODE_WIDTH, HEADER + ROW) * view.zoom)
                    } else {
                        union.expand(GROUP_PAD * view.zoom).with_min_y(union.min.y - (GROUP_PAD + GROUP_BAR) * view.zoom)
                    },
                ))
            })
            .collect();
        let box_of = |n: u64| group_of.get(&n).filter(|_| hidden.contains(&n)).and_then(|g| group_rects.get(g));
        for g in groups.iter().filter(|g| !g.collapsed) {
            if let Some(r) = group_rects.get(&g.id) {
                painter.rect_filled(*r, CornerRadius::same(6), visuals.selection.bg_fill.gamma_multiply(0.08));
                painter.rect_stroke(*r, CornerRadius::same(6), Stroke::new(1.0, visuals.weak_text_color()), StrokeKind::Inside);
            }
        }
        // Notes: text boxes behind the wires and nodes; a title bar to drag, a corner to resize.
        let notes = if graph.layout_tools() { graph.notes() } else { Vec::new() };
        let note_drag = self.note_drag;
        let note_rect = |n: &NoteInfo| {
            let (mut pos, mut size) = (Vec2::from(n.pos), Vec2::from(n.size));
            if let Some((id, d, resize)) = note_drag
                && id == n.id
            {
                if resize {
                    size += d;
                } else {
                    pos += d;
                }
            }
            Rect::from_min_size(view.screen([pos.x, pos.y]), size.max(Vec2::new(80.0, 40.0)) * view.zoom)
        };
        let note_font = FontId::proportional(12.0 * view.zoom.clamp(0.6, 1.6));
        for note in &notes {
            let r = note_rect(note);
            let nid = id(Part::Note(note.id));
            let tint = swatch(note.colour).unwrap_or(visuals.widgets.noninteractive.bg_fill);
            painter.rect_filled(r, CornerRadius::same(4), tint.gamma_multiply(0.3));
            let bar = Rect::from_min_size(r.min, Vec2::new(r.width(), 20.0 * view.zoom));
            let resp = ui.interact(bar.intersect(rect), nid, Sense::click_and_drag());
            let edge = if resp.has_focus() { Stroke::new(2.5, visuals.selection.stroke.color) } else { Stroke::new(1.0, visuals.weak_text_color()) };
            painter.rect_stroke(r, CornerRadius::same(4), edge, StrokeKind::Inside);
            let title = if note.title.trim().is_empty() { tl!("Note") } else { note.title.clone() };
            painter.text(bar.left_center() + Vec2::new(6.0, 0.0) * view.zoom, Align2::LEFT_CENTER, &title, note_font.clone(), visuals.strong_text_color());
            let galley = painter.layout(note.text.clone(), note_font.clone(), visuals.text_color(), (r.width() - 12.0 * view.zoom).max(10.0));
            painter.with_clip_rect(r.intersect(rect)).galley(r.min + Vec2::new(6.0, 24.0) * view.zoom, galley, visuals.text_color());
            let corner = Rect::from_center_size(r.max - Vec2::splat(6.0 * view.zoom), Vec2::splat(12.0 * view.zoom));
            painter.line_segment([corner.left_bottom(), corner.right_top()], Stroke::new(1.0, visuals.weak_text_color()));
            let grip = ui.interact(corner.intersect(rect), nid.with("size"), Sense::drag());
            name(ui, nid, Role::Group, crate::tlf!("{title}, note", title = title), |a| a.set_description(note.text.clone()));
            if resp.drag_started() {
                self.note_drag = Some((note.id, Vec2::ZERO, false));
            }
            if grip.drag_started() {
                self.note_drag = Some((note.id, Vec2::ZERO, true));
            }
            if (resp.dragged() || grip.dragged())
                && let Some((i, d, _)) = &mut self.note_drag
                && *i == note.id
            {
                *d += (resp.drag_delta() + grip.drag_delta()) / view.zoom;
            }
            if (resp.drag_stopped() || grip.drag_stopped())
                && let Some((i, d, resize)) = self.note_drag.take()
                && i == note.id
                && d != Vec2::ZERO
            {
                let mut moved = note.clone();
                if resize {
                    moved.size = [note.size[0] + d.x, note.size[1] + d.y];
                } else {
                    moved.pos = self.landing([note.pos[0] + d.x, note.pos[1] + d.y]);
                }
                edits.push(Edit::Note(moved));
            }
            if resp.clicked() && ui.input(|i| i.pointer.any_click()) {
                resp.request_focus();
            }
            if resp.double_clicked() {
                self.note_edit = Some(note.clone());
                self.focus = Some(Part::NoteText);
            }
            if resp.secondary_clicked() {
                resp.request_focus();
                self.open_menu(Part::Note(note.id), resp.interact_pointer_pos().unwrap_or(bar.center()), false);
            }
            if resp.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(nid, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                let d = arrows(ui) * if self.snap { GRID } else { NUDGE };
                if d != Vec2::ZERO {
                    let mut moved = note.clone();
                    moved.pos = [note.pos[0] + d.x, note.pos[1] + d.y];
                    edits.push(Edit::Note(moved));
                }
                if key(ui, Key::Enter) || key(ui, Key::F2) {
                    self.note_edit = Some(note.clone());
                    self.focus = Some(Part::NoteText);
                }
                if key(ui, Key::Delete) || key(ui, Key::Backspace) {
                    edits.push(Edit::RemoveNote(note.id));
                    self.focus = Some(Part::Canvas);
                    self.say(crate::tlf!("{title} removed", title = title));
                }
            }
        }
        // Each wire as curves (four points each, screen) through its reroute points.
        let reroute_drag = self.reroute_drag;
        let via = |l: &Link| -> Vec<[f32; 2]> {
            let mut pts = graph.reroute(l);
            if let Some((dl, k, d)) = reroute_drag
                && dl == *l
                && let Some(p) = pts.get_mut(k)
            {
                *p = [p[0] + d.x, p[1] + d.y];
            }
            pts
        };
        let mut paths: Vec<(Link, Vec<[Pos2; 4]>)> = Vec::new();
        for l in &links {
            if by_id.contains_key(&l.from) && by_id.contains_key(&l.to) {
                let (Some(fnode), Some(tnode)) = (by_id.get(&l.from), by_id.get(&l.to)) else { continue };
                let a = box_of(l.from).map_or_else(|| view.output(fnode, place(l.from), l.output), |r| r.right_center());
                let b = box_of(l.to).map_or_else(|| view.input(tnode, place(l.to), l.input), |r| r.left_center());
                // A link inside one collapsed group is not drawn.
                if box_of(l.from).is_some() && box_of(l.from) == box_of(l.to) {
                    continue;
                }
                let through: Vec<Pos2> = via(l).iter().map(|p| view.screen(*p)).collect();
                paths.push((*l, wire_segments(a, b, &through, view.zoom)));
            }
        }
        // One node dragged over a wire that is not its own lights the wire: let go, and the node
        // goes in there.
        let drop_on: Option<Link> = moving.filter(|(m, d)| *d != Vec2::ZERO && !(chosen_now.len() > 1 && chosen_now.contains(m))).and_then(|(m, _)| {
            let n = by_id.get(&m)?;
            if n.inputs.is_empty() || n.outputs.is_empty() || hidden.contains(&m) {
                return None;
            }
            let r = node_rect_at(n);
            paths.iter().find(|(l, segs)| l.from != m && l.to != m && segs.iter().any(|s| samples(s).any(|p| r.contains(p)))).map(|(l, _)| *l)
        });
        let accent = visuals.selection.stroke.color;
        // The selection's wires in the accent colour and thicker; the rest dim a little.
        let any_chosen = !chosen_now.is_empty();
        for (l, pts) in &paths {
            let hot = self.wire == Some(*l) || drop_on == Some(*l);
            let touches = chosen_now.contains(&l.from) || chosen_now.contains(&l.to);
            let stroke = if hot {
                Stroke::new(3.5 * view.zoom.max(0.5), accent)
            } else if touches {
                Stroke::new(2.75 * view.zoom.max(0.5), accent)
            } else if any_chosen {
                Stroke::new(wire.width, wire.color.gamma_multiply(0.55))
            } else {
                wire
            };
            for seg in pts {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(*seg, false, Color32::TRANSPARENT, stroke));
            }
        }
        let wire_name = |l: &Link| -> String {
            let port = |n: u64, k: usize, outputs: bool| {
                by_id.get(&n).and_then(|x| if outputs { x.outputs.get(k) } else { x.inputs.get(k) }).cloned().unwrap_or_default()
            };
            crate::tlf!(
                "Link from {from}, {output} to {to}, {input}",
                from = titles.get(&l.from).cloned().unwrap_or_default(),
                output = port(l.from, l.output, true),
                to = titles.get(&l.to).cloned().unwrap_or_default(),
                input = port(l.to, l.input, false)
            )
        };
        // A click near a wire selects it; elsewhere on the background it clears the selection.
        let hit_wire = |at: Pos2| {
            paths
                .iter()
                .map(|(l, segs)| (*l, segs.iter().map(|s| wire_distance(s, at)).fold(f32::INFINITY, f32::min)))
                .filter(|(_, d)| *d <= WIRE_HIT)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(l, _)| l)
        };
        if canvas.clicked() {
            match canvas.interact_pointer_pos().and_then(hit_wire) {
                Some(l) => {
                    self.selected = None;
                    self.selection.clear();
                    self.wire = Some(l);
                    self.focus = Some(Part::Wire(l));
                    self.say(crate::tlf!("{link} selected", link = wire_name(&l)));
                }
                None => {
                    self.selected = None;
                    self.selection.clear();
                    self.wire = None;
                    canvas.request_focus();
                }
            }
        }
        if canvas.secondary_clicked() {
            let at = canvas.interact_pointer_pos().unwrap_or(rect.center());
            match hit_wire(at) {
                Some(l) => {
                    self.wire = Some(l);
                    self.focus = Some(Part::Wire(l));
                    self.open_menu(Part::Wire(l), at, false);
                }
                None => {
                    canvas.request_focus();
                    self.open_menu(Part::Canvas, at, false);
                }
            }
        }
        let font_g = FontId::proportional(13.0 * view.zoom.clamp(0.6, 1.6));
        for g in &groups {
            let Some(gr) = group_rects.get(&g.id).copied() else { continue };
            let bar = if g.collapsed { gr } else { Rect::from_min_size(gr.min, Vec2::new(gr.width(), GROUP_BAR * view.zoom)) };
            let gid = id(Part::Group(g.id));
            let r = ui.interact(bar.intersect(rect), gid, Sense::click_and_drag());
            let state = if g.collapsed { tl!("collapsed") } else { tl!("open") };
            name(ui, gid, Role::Group, crate::tlf!("{title}, group of {n} nodes, {state}", title = g.title, n = g.nodes.len(), state = state), |a| {
                a.set_expanded(!g.collapsed)
            });
            if g.collapsed {
                painter.rect_filled(gr, CornerRadius::same(6), visuals.widgets.noninteractive.bg_fill);
                painter.rect_stroke(
                    gr,
                    CornerRadius::same(6),
                    Stroke::new(if r.has_focus() { 2.5 } else { 1.5 }, visuals.selection.stroke.color),
                    StrokeKind::Inside,
                );
                painter.text(gr.min + Vec2::new(8.0, 4.0) * view.zoom, Align2::LEFT_TOP, &g.title, font_g.clone(), visuals.strong_text_color());
                painter.text(
                    gr.min + Vec2::new(8.0, 19.0) * view.zoom,
                    Align2::LEFT_TOP,
                    crate::tlf!("{n} nodes", n = g.nodes.len()),
                    FontId::proportional(11.0 * view.zoom.clamp(0.6, 1.6)),
                    visuals.weak_text_color(),
                );
            } else {
                if r.has_focus() {
                    painter.rect_stroke(gr, CornerRadius::same(6), Stroke::new(2.5, visuals.selection.stroke.color), StrokeKind::Inside);
                }
                painter.text(bar.left_center() + Vec2::new(8.0, 0.0) * view.zoom, Align2::LEFT_CENTER, &g.title, font_g.clone(), visuals.text_color());
            }
            let members: Vec<u64> = g.nodes.iter().copied().filter(|n| by_id.contains_key(n)).collect();
            if r.clicked() && ui.input(|i| i.pointer.any_click()) {
                self.selected = members.first().copied();
                self.selection = members.iter().skip(1).copied().collect();
                r.request_focus();
            }
            if r.secondary_clicked() {
                r.request_focus();
                self.open_menu(Part::Group(g.id), r.interact_pointer_pos().unwrap_or(bar.center()), false);
            }
            // Dragging the bar moves the whole group: it selects the members and drags the first.
            if r.drag_started()
                && let Some(first) = members.first()
            {
                self.selected = Some(*first);
                self.selection = members.iter().skip(1).copied().collect();
                self.moving = Some((*first, Vec2::ZERO));
            }
            if r.dragged()
                && let Some((m, d)) = &mut self.moving
                && members.first() == Some(m)
            {
                *d += r.drag_delta() / view.zoom;
            }
            if r.drag_stopped()
                && let Some((m, d)) = self.moving.take()
                && d != Vec2::ZERO
                && members.first() == Some(&m)
            {
                for t in &members {
                    let b = positions.get(t).copied().unwrap_or([0.0, 0.0]);
                    edits.push(Edit::Move { node: *t, pos: self.landing([b[0] + d.x, b[1] + d.y]) });
                }
            }
            if r.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(gid, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                let d = arrows(ui) * if self.snap { GRID } else { NUDGE };
                if d != Vec2::ZERO {
                    for t in &members {
                        let b = positions.get(t).copied().unwrap_or([0.0, 0.0]);
                        edits.push(Edit::Move { node: *t, pos: self.landing([b[0] + d.x, b[1] + d.y]) });
                    }
                }
                if key(ui, Key::Enter) {
                    edits.push(Edit::Collapse { group: g.id, collapsed: !g.collapsed });
                    self.say(if g.collapsed { crate::tlf!("{title} opened", title = g.title) } else { crate::tlf!("{title} collapsed", title = g.title) });
                }
                if key(ui, Key::F2) {
                    self.renaming = Some((g.id, g.title.clone()));
                    self.focus = Some(Part::Rename);
                }
                if key(ui, Key::Delete) || ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)) {
                    edits.push(Edit::Ungroup(g.id));
                    self.focus = Some(Part::Canvas);
                    self.say(crate::tlf!("{title} ungrouped", title = g.title));
                }
            }
        }

        let mut hovered_input: Option<(u64, usize)> = None;
        let mut released_drag: Option<(u64, usize)> = None;
        let font = FontId::proportional(13.0 * view.zoom.clamp(0.6, 1.6));
        let small = FontId::proportional(11.0 * view.zoom.clamp(0.6, 1.6));
        let pointer = ui.input(|i| i.pointer.interact_pos());
        for n in &nodes {
            if hidden.contains(&n.id) {
                continue;
            }
            let p = place(n.id);
            let node_rect = Rect::from_min_size(view.screen(p), Vec2::new(NODE_WIDTH, node_height(n)) * view.zoom);
            let nid = id(Part::Node(n.id));
            let r = ui.interact(node_rect.intersect(rect), nid, Sense::click_and_drag());
            let selected = self.is_chosen(n.id);
            // The description: its category and any problem the host reports.
            let mut about: Vec<String> = n.category.iter().map(|c| c.name.clone()).collect();
            if let Some(b) = &n.body {
                about.push(b.clone());
            }
            if n.collapsed {
                about.push(tl!("collapsed"));
            }
            if n.muted {
                about.push(tl!("muted: passes its input through"));
            }
            if let Some(w) = &n.warning {
                about.push(crate::tlf!("Warning: {problem}", problem = w));
            }
            name(ui, nid, Role::Group, crate::tlf!("{title}, {kind} node", title = n.title, kind = n.kind), |a| {
                a.set_selected(selected);
                if !about.is_empty() {
                    a.set_description(about.join("; "));
                }
            });
            let fill = if selected { visuals.selection.bg_fill.gamma_multiply(0.35) } else { visuals.widgets.noninteractive.bg_fill };
            let edge = if r.has_focus() || selected { visuals.selection.stroke.color } else { visuals.widgets.noninteractive.bg_stroke.color };
            painter.rect_filled(node_rect, CornerRadius::same(4), fill);
            // The header in its kind's colour (the user's own colour, else its category's): the node
            // surface with a third of it, the full colour only as a thin stripe along the top.
            if let Some(mark) = mark(n) {
                let head = Rect::from_min_size(node_rect.min, Vec2::new(node_rect.width(), HEADER * view.zoom));
                let top = CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
                painter.rect_filled(head, top, head_fill(&visuals, mark));
                painter.rect_filled(Rect::from_min_size(head.min, Vec2::new(head.width(), STRIPE * view.zoom.max(0.5))), top, mark);
            }
            painter.rect_stroke(node_rect, CornerRadius::same(4), Stroke::new(if r.has_focus() { 2.5 } else { 1.0 }, edge), StrokeKind::Inside);
            // A muted node: its title struck through, the node dimmed below.
            let title_ink = if n.muted { visuals.weak_text_color() } else { visuals.strong_text_color() };
            let t = painter.text(node_rect.min + Vec2::new(8.0, 4.0) * view.zoom, Align2::LEFT_TOP, &n.title, font.clone(), title_ink);
            if n.muted {
                painter.line_segment([t.left_center(), t.right_center()], Stroke::new(1.5, title_ink));
                painter.rect_filled(node_rect, CornerRadius::same(4), visuals.extreme_bg_color.gamma_multiply(0.45));
            }
            painter.text(node_rect.min + Vec2::new(8.0, 19.0) * view.zoom, Align2::LEFT_TOP, &n.kind, small.clone(), crate::theme::text_dim());
            // The warning badge: a triangle at the header's end, its text in the tooltip.
            if let Some(w) = &n.warning {
                let c = node_rect.right_top() + Vec2::new(-14.0, 12.0) * view.zoom;
                let s = 7.0 * view.zoom.max(0.6);
                let tri = vec![c + Vec2::new(0.0, -s), c + Vec2::new(s, s * 0.8), c + Vec2::new(-s, s * 0.8)];
                painter.add(egui::Shape::convex_polygon(tri, crate::theme::warn(), Stroke::new(1.0, visuals.extreme_bg_color)));
                painter.text(c + Vec2::new(0.0, s * 0.2), Align2::CENTER_CENTER, "!", FontId::proportional(s * 1.3), visuals.extreme_bg_color);
                let badge = Rect::from_center_size(c, Vec2::splat(s * 2.2)).intersect(rect);
                ui.interact(badge, nid.with("warning"), Sense::hover()).on_hover_text(w.clone());
            }
            // The body: a value, then a preview, under the ports.
            let rows = n.inputs.len().max(n.outputs.len()) as f32;
            let mut below = HEADER + ROW * rows + 3.0;
            if let Some(b) = n.body.as_ref().filter(|_| !n.collapsed) {
                painter.text(node_rect.min + Vec2::new(8.0, below + ROW * 0.5) * view.zoom, Align2::LEFT_CENTER, b, font.clone(), visuals.strong_text_color());
                below += ROW;
            }
            if let Some(tex) = n.preview.filter(|_| !n.collapsed) {
                let pic = Rect::from_min_size(node_rect.min + Vec2::new(8.0, below + 3.0) * view.zoom, Vec2::splat(PREVIEW * view.zoom));
                painter.image(tex, pic, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            // Only a pointer click: egui also reports Enter on the focused node as a click, and
            // Enter and Shift+Enter are handled with the keys below.
            if r.clicked() && ui.input(|i| i.pointer.any_click()) {
                if ui.input(|i| i.modifiers.shift || i.modifiers.command) {
                    self.toggle(n.id, &n.title);
                } else {
                    self.select_only(n.id);
                }
                r.request_focus();
            }
            if r.secondary_clicked() {
                if !self.is_chosen(n.id) {
                    self.select_only(n.id);
                }
                r.request_focus();
                self.open_menu(Part::Node(n.id), r.interact_pointer_pos().unwrap_or(node_rect.center()), false);
            }
            if r.drag_started() {
                self.moving = Some((n.id, Vec2::ZERO));
            }
            if r.dragged()
                && let Some((m, d)) = &mut self.moving
                && *m == n.id
            {
                *d += r.drag_delta() / view.zoom;
            }
            if r.drag_stopped()
                && let Some((m, d)) = self.moving.take()
                && m == n.id
                && d != Vec2::ZERO
            {
                for t in nodes.iter().map(|x| x.id).filter(|x| moves_with(m, *x)) {
                    let b = positions.get(&t).copied().unwrap_or([0.0, 0.0]);
                    edits.push(Edit::Move { node: t, pos: self.landing([b[0] + d.x, b[1] + d.y]) });
                }
                // Let go over a wire: the node goes in between, in the same step.
                if let Some(l) = drop_on {
                    self.splice(l, n, graph, &links, limits, &mut edits);
                }
            }
            if r.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(nid, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                let d = arrows(ui) * if self.snap { GRID } else { NUDGE };
                if d != Vec2::ZERO {
                    for t in self.targets(Some(n.id)) {
                        let b = positions.get(&t).copied().unwrap_or([0.0, 0.0]);
                        edits.push(Edit::Move { node: t, pos: self.landing([b[0] + d.x, b[1] + d.y]) });
                    }
                }
                if ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter)) {
                    self.toggle(n.id, &n.title);
                } else if key(ui, Key::Enter) {
                    self.select_only(n.id);
                    self.say(crate::tlf!("{title} selected", title = n.title));
                }
                if key(ui, Key::Delete) || key(ui, Key::Backspace) {
                    let gone = self.targets(Some(n.id));
                    self.remove(&gone, &titles, &mut edits);
                }
            }
            // Inputs on the left edge, outputs on the right.
            for (k, input) in n.inputs.iter().enumerate() {
                let c = view.input(n, p, k);
                let pid = id(Part::Input(n.id, k));
                let hit = Rect::from_min_size(c - Vec2::new(PORT_RADIUS * 2.0, ROW * 0.5) * view.zoom, Vec2::new(NODE_WIDTH * 0.5, ROW) * view.zoom);
                let pr = ui.interact(hit.intersect(rect), pid, Sense::click());
                let source = links.iter().find(|l| l.to == n.id && l.input == k).copied();
                let from = source.and_then(|l| titles.get(&l.from).cloned());
                let label = match &from {
                    Some(f) => crate::tlf!("{input} input of {title}, linked from {from}", input = input, title = n.title, from = f),
                    None => crate::tlf!("{input} input of {title}, not linked", input = input, title = n.title),
                };
                let kind = n.input_types.get(k).copied().unwrap_or_default();
                // Unlinked, the input shows the value it takes (read only; the inspector edits it).
                let value = n.values.get(k).cloned().flatten().filter(|_| source.is_none());
                name(ui, pid, Role::Button, label, |a| {
                    a.set_description(kind.label());
                    if let Some(v) = &value {
                        a.set_value(v.clone());
                    }
                });
                // While a wire is held, inputs that can take it brighten and the others dim.
                let held = self.pending.filter(|(f, _)| *f != n.id).map(|(f, o)| Link { from: f, output: o, to: n.id, input: k });
                let refusal = held.and_then(|l| graph.why_not(&l));
                let base = kind
                    .colour()
                    .map_or(visuals.widgets.inactive.bg_fill, |i| crate::theme::socket(crate::theme::data(i), visuals.widgets.noninteractive.bg_fill));
                // Linked or not, the socket keeps 3:1 on the node; the wire and the value beside it tell which.
                let mut fill = base;
                let mut ring = Stroke::new(if pr.has_focus() { 2.5 } else { 1.0 }, visuals.text_color());
                let mut radius = PORT_RADIUS * view.zoom;
                match (held, &refusal) {
                    (Some(_), None) => {
                        fill = base;
                        ring = Stroke::new(2.5, accent);
                        radius *= 1.3;
                    }
                    (Some(_), Some(_)) => {
                        fill = fill.gamma_multiply(0.35);
                        ring.color = ring.color.gamma_multiply(0.35);
                    }
                    _ => {}
                }
                socket(&painter, c, radius, kind, fill, ring);
                let text = match &value {
                    Some(v) => format!("{input}  {v}"),
                    None => input.clone(),
                };
                let ink = if refusal.is_some() { visuals.weak_text_color() } else { visuals.text_color() };
                if !n.collapsed {
                    painter.text(c + Vec2::new(10.0, 0.0) * view.zoom, Align2::LEFT_CENTER, text, small.clone(), ink);
                }
                if pointer.is_some_and(|h| hit.contains(h)) {
                    hovered_input = Some((n.id, k));
                }
                // A held wire over an input that refuses it: say why, in a tooltip and once aloud.
                if let Some(why) = &refusal {
                    let over = pointer.is_some_and(|h| hit.contains(h));
                    if over || pr.has_focus() {
                        if over {
                            egui::Tooltip::for_widget(&pr).show(|ui| ui.label(why.clone()));
                        }
                        if self.refused != Some((n.id, k)) {
                            self.refused = Some((n.id, k));
                            self.say(why.clone());
                        }
                    }
                }
                if pr.secondary_clicked() {
                    pr.request_focus();
                    self.open_menu(Part::Input(n.id, k), pr.interact_pointer_pos().unwrap_or(c), false);
                }
                let unlink = pr.has_focus() && (key(ui, Key::Delete) || key(ui, Key::Backspace)) && source.is_some();
                if unlink {
                    edits.push(Edit::Unlink { to: n.id, input: k });
                    self.say(crate::tlf!("{input} of {title} unlinked", input = input, title = n.title));
                }
                if pr.clicked() || (pr.has_focus() && (key(ui, Key::Enter) || key(ui, Key::Space))) {
                    pr.request_focus();
                    match self.pending {
                        Some((f, o)) => self.finish_link(Link { from: f, output: o, to: n.id, input: k }, graph, &links, limits, &titles, input, &mut edits),
                        None => self.say(match &from {
                            Some(f) => crate::tlf!("{input} is linked from {from}; Delete removes the link", input = input, from = f),
                            None => crate::tlf!("{input} is not linked: start a link at an output, then press Enter here", input = input),
                        }),
                    }
                }
                if pr.has_focus() && self.pending.is_some() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(pid, EventFilter { escape: true, ..Default::default() }));
                }
            }
            for (k, output) in n.outputs.iter().enumerate() {
                let c = view.output(n, p, k);
                let pid = id(Part::Output(n.id, k));
                let hit = Rect::from_min_size(
                    c - Vec2::new(NODE_WIDTH * 0.5 - PORT_RADIUS * 2.0, ROW * 0.5) * view.zoom,
                    Vec2::new(NODE_WIDTH * 0.5, ROW) * view.zoom,
                );
                let pr = ui.interact(hit.intersect(rect), pid, Sense::click_and_drag());
                let pending = self.pending == Some((n.id, k));
                let uses = links.iter().filter(|l| l.from == n.id && l.output == k).count();
                name(ui, pid, Role::Button, crate::tlf!("{output} output of {title}, {count} links", output = output, title = n.title, count = uses), |a| {
                    a.set_selected(pending)
                });
                let kind = n.output_types.get(k).copied().unwrap_or_default();
                ui.ctx().accesskit_node_builder(pid, |a| a.set_description(kind.label()));
                let fill = if pending {
                    visuals.selection.stroke.color
                } else {
                    kind.colour()
                        .map_or(visuals.widgets.inactive.bg_fill, |i| crate::theme::socket(crate::theme::data(i), visuals.widgets.noninteractive.bg_fill))
                };
                socket(&painter, c, PORT_RADIUS * view.zoom, kind, fill, Stroke::new(if pr.has_focus() { 2.5 } else { 1.0 }, visuals.text_color()));
                if !n.collapsed {
                    painter.text(c - Vec2::new(10.0, 0.0) * view.zoom, Align2::RIGHT_CENTER, output, small.clone(), visuals.text_color());
                }
                if pr.clicked() || (pr.has_focus() && (key(ui, Key::Enter) || key(ui, Key::Space))) {
                    pr.request_focus();
                    self.pending = Some((n.id, k));
                    self.say(crate::tlf!(
                        "Linking from {output} of {title}: go to an input and press Enter, or Esc to cancel",
                        output = output,
                        title = n.title
                    ));
                }
                if pr.secondary_clicked() {
                    pr.request_focus();
                    self.open_menu(Part::Output(n.id, k), pr.interact_pointer_pos().unwrap_or(c), false);
                }
                if pr.drag_started() {
                    self.pending = Some((n.id, k));
                }
                if pr.dragged()
                    && let Some(h) = pointer
                {
                    curve(c, h, wire);
                }
                if pr.drag_stopped() {
                    released_drag = Some((n.id, k));
                }
                if pr.has_focus() && self.pending.is_some() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(pid, EventFilter { escape: true, ..Default::default() }));
                }
            }
        }
        // The wires, after the ports in the Tab order: each a node of the tree with its own menu.
        for (l, pts) in &paths {
            let wid = id(Part::Wire(*l));
            let mid = path_mid(pts);
            let r = ui.interact(Rect::from_center_size(mid, Vec2::splat(8.0)).intersect(rect), wid, Sense::focusable_noninteractive());
            let selected = self.wire == Some(*l);
            name(ui, wid, Role::Button, wire_name(l), |a| a.set_selected(selected));
            // A wire with the keyboard focus is the selected one.
            if r.has_focus() && self.wire != Some(*l) {
                self.wire = Some(*l);
                self.selected = None;
                self.selection.clear();
            }
            if r.has_focus() {
                painter.circle_stroke(mid, 6.0, Stroke::new(2.5, accent));
                if key(ui, Key::Delete) || key(ui, Key::Backspace) {
                    edits.push(Edit::Unlink { to: l.to, input: l.input });
                    self.wire = None;
                    self.focus = Some(Part::Canvas);
                    self.say(crate::tlf!("{link} removed", link = wire_name(l)));
                }
            }
        }
        // A drag from an output let go over an input links them; let go on empty canvas, it
        // opens the node browser with only the nodes that can take the wire.
        if let Some((f, o)) = released_drag {
            match hovered_input {
                Some((t, k)) => {
                    let input = by_id.get(&t).and_then(|n| n.inputs.get(k)).cloned().unwrap_or_default();
                    self.finish_link(Link { from: f, output: o, to: t, input: k }, graph, &links, limits, &titles, &input, &mut edits);
                }
                None => {
                    self.pending = None;
                    if let Some(at) = pointer.filter(|p| rect.contains(*p))
                        && !nodes.iter().any(|n| !hidden.contains(&n.id) && node_rect_at(n).contains(at))
                    {
                        let c = view.canvas(at);
                        self.open_browser_at([c.x, c.y - HEADER], Some((f, o)), None);
                    }
                }
            }
        }
        // An Alt-drag across the background: every wire its line crosses goes, in one step.
        if let Some(start) = self.cutting {
            let end = pointer.unwrap_or(start);
            painter.line_segment([start, end], Stroke::new(1.5, accent));
            if canvas.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                self.cutting = None;
                let cut: Vec<Link> = paths.iter().filter(|(_, segs)| segs.iter().any(|p| crosses(p, start, end))).map(|(l, _)| *l).collect();
                for l in &cut {
                    edits.push(Edit::Unlink { to: l.to, input: l.input });
                }
                if self.wire.is_some_and(|w| cut.contains(&w)) {
                    self.wire = None;
                }
                if !cut.is_empty() {
                    self.say(crate::tlf!("{n} links cut", n = cut.len()));
                }
            }
        }
        if self.pending.is_none() {
            self.refused = None;
        }
        if self.pending.is_some() && self.browser.is_none() && key(ui, Key::Escape) {
            self.pending = None;
            self.say(tl!("Link cancelled"));
        }
        // A box selection let go selects the nodes it touches.
        if let Some(start) = self.boxing {
            let end = ui.input(|i| i.pointer.interact_pos()).unwrap_or(start);
            let b = Rect::from_two_pos(start, end);
            painter.rect(
                b,
                CornerRadius::ZERO,
                visuals.selection.bg_fill.gamma_multiply(0.15),
                Stroke::new(1.0, visuals.selection.stroke.color),
                StrokeKind::Inside,
            );
            if canvas.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                self.boxing = None;
                let hit: Vec<u64> = nodes
                    .iter()
                    .filter(|n| Rect::from_min_size(view.screen(place(n.id)), Vec2::new(NODE_WIDTH, node_height(n)) * view.zoom).intersects(b))
                    .map(|n| n.id)
                    .collect();
                self.selected = hit.first().copied();
                self.selection = hit.iter().skip(1).copied().collect();
                self.say(crate::tlf!("{n} nodes selected", n = hit.len()));
            }
        }
        // Reroute points: handles on their wires, dragged, nudged with the arrows, or deleted.
        let mut reroute_parts: Vec<(Link, usize)> = Vec::new();
        for (l, _) in &paths {
            let pts = via(l);
            for (k, p) in pts.iter().enumerate() {
                reroute_parts.push((*l, k));
                let c = view.screen(*p);
                let rid = id(Part::Reroute(*l, k));
                let r = ui.interact(Rect::from_center_size(c, Vec2::splat(12.0)).intersect(rect), rid, Sense::click_and_drag());
                name(ui, rid, Role::Button, crate::tlf!("Reroute point {k} of {link}", k = k + 1, link = wire_name(l)), |_| {});
                let fill = if r.has_focus() || self.wire == Some(*l) { accent } else { wire.color };
                painter.circle(c, 4.5 * view.zoom.max(0.6), fill, Stroke::new(if r.has_focus() { 2.0 } else { 1.0 }, visuals.text_color()));
                let original = graph.reroute(l);
                let moved = |d: Vec2| -> Vec<[f32; 2]> {
                    let mut out = original.clone();
                    if let Some(q) = out.get_mut(k) {
                        *q = [q[0] + d.x, q[1] + d.y];
                    }
                    out
                };
                if r.drag_started() {
                    self.reroute_drag = Some((*l, k, Vec2::ZERO));
                }
                if r.dragged()
                    && let Some((dl, dk, d)) = &mut self.reroute_drag
                    && *dl == *l
                    && *dk == k
                {
                    *d += r.drag_delta() / view.zoom;
                }
                if r.drag_stopped()
                    && let Some((dl, dk, d)) = self.reroute_drag.take()
                    && dl == *l
                    && dk == k
                    && d != Vec2::ZERO
                {
                    edits.push(Edit::Reroute { link: *l, points: moved(d) });
                }
                if r.clicked() {
                    r.request_focus();
                    self.wire = Some(*l);
                }
                if r.secondary_clicked() {
                    r.request_focus();
                    self.open_menu(Part::Reroute(*l, k), r.interact_pointer_pos().unwrap_or(c), false);
                }
                if r.has_focus() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(rid, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                    let d = arrows(ui) * if self.snap { GRID } else { NUDGE };
                    if d != Vec2::ZERO {
                        edits.push(Edit::Reroute { link: *l, points: moved(d) });
                    }
                    if key(ui, Key::Delete) || key(ui, Key::Backspace) {
                        let mut rest = original.clone();
                        if k < rest.len() {
                            rest.remove(k);
                        }
                        edits.push(Edit::Reroute { link: *l, points: rest });
                        self.focus = Some(Part::Wire(*l));
                        self.say(tl!("Reroute point removed"));
                    }
                }
            }
        }
        // The overview in the corner: every node as a box, the part in view as a frame; a click
        // or a drag there moves the view. With the focus on it, the arrows pan.
        if self.minimap && !nodes.is_empty() && rect.width() > 360.0 && rect.height() > 240.0 {
            let mini = Rect::from_min_size(rect.right_bottom() - Vec2::new(170.0, 110.0), Vec2::new(160.0, 100.0));
            let visible = Rect::from_min_max(view.canvas(rect.min).to_pos2(), view.canvas(rect.max).to_pos2());
            let mut b = visible;
            for n in &nodes {
                let p = place(n.id);
                b = b.union(Rect::from_min_size(Pos2::new(p[0], p[1]), Vec2::new(NODE_WIDTH, node_height(n))));
            }
            let scale = (mini.width() / b.width().max(1.0)).min(mini.height() / b.height().max(1.0));
            let to_mini = |p: Pos2| mini.min + (p - b.min) * scale;
            painter.rect_filled(mini, CornerRadius::same(4), visuals.extreme_bg_color);
            for n in &nodes {
                let p = place(n.id);
                let box_ = Rect::from_min_max(to_mini(Pos2::new(p[0], p[1])), to_mini(Pos2::new(p[0] + NODE_WIDTH, p[1] + node_height(n))));
                let c = mark(n).map_or(visuals.widgets.noninteractive.bg_fill, |m| head_fill(&visuals, m));
                painter.rect_filled(box_, CornerRadius::ZERO, c);
                painter.rect_stroke(box_, CornerRadius::ZERO, Stroke::new(1.0, visuals.weak_text_color()), StrokeKind::Inside);
            }
            painter.rect_stroke(
                Rect::from_min_max(to_mini(visible.min), to_mini(visible.max)),
                CornerRadius::ZERO,
                Stroke::new(1.5, accent),
                StrokeKind::Middle,
            );
            painter.rect_stroke(mini, CornerRadius::same(4), Stroke::new(1.0, visuals.weak_text_color()), StrokeKind::Inside);
            let mid = Id::unique((salt, "node-minimap"));
            let r = ui.interact(mini, mid, Sense::click_and_drag());
            name(ui, mid, Role::Image, crate::tlf!("Overview of the graph: {n} nodes; the frame is the part in view", n = nodes.len()), |_| {});
            if (r.clicked() || r.dragged())
                && let Some(p) = r.interact_pointer_pos()
            {
                let c = b.min + (p - mini.min) / scale;
                self.pan = c.to_vec2() - rect.size() / (2.0 * self.zoom);
            }
            if r.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(mid, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                self.pan += arrows(ui) * PAN_STEP / self.zoom;
            }
        }
        // Which part has the focus, for the keys below.
        let focused = ui.memory(|m| m.focused());
        let focused_part = focused.and_then(|f| {
            if f == canvas_id {
                return Some(Part::Canvas);
            }
            if let Some(g) = groups.iter().find(|g| f == id(Part::Group(g.id))) {
                return Some(Part::Group(g.id));
            }
            if let Some((l, _)) = paths.iter().find(|(l, _)| f == id(Part::Wire(*l))) {
                return Some(Part::Wire(*l));
            }
            if let Some(n) = notes.iter().find(|n| f == id(Part::Note(n.id))) {
                return Some(Part::Note(n.id));
            }
            if let Some((l, k)) = reroute_parts.iter().find(|(l, k)| f == id(Part::Reroute(*l, *k))) {
                return Some(Part::Reroute(*l, *k));
            }
            nodes.iter().find_map(|n| {
                if f == id(Part::Node(n.id)) {
                    return Some(Part::Node(n.id));
                }
                (0..n.inputs.len()).map(|k| Part::Input(n.id, k)).chain((0..n.outputs.len()).map(|k| Part::Output(n.id, k))).find(|p| f == id(*p))
            })
        });
        let on_node = match focused_part {
            Some(Part::Node(n)) => Some(n),
            _ => None,
        };
        // Shift+A adds a node: at the pointer, or with a node focused to its right; with a link
        // being made it takes that wire, and with a wire selected the new node goes on it.
        let pending_out = matches!(focused_part, Some(Part::Output(..))) && self.pending.is_some();
        if (pending_out || matches!(focused_part, Some(Part::Canvas | Part::Node(_) | Part::Wire(_))))
            && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::A))
        {
            let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
            let mut at = hover.map_or_else(|| view.canvas(rect.center()), |p| view.canvas(p));
            if let Some(Part::Node(n)) = focused_part {
                let p = place(n);
                at = Vec2::new(p[0] + NODE_WIDTH + 40.0, p[1]);
            }
            let wire = match focused_part {
                Some(Part::Wire(l)) => Some(l),
                Some(Part::Canvas) => self.wire,
                _ => None,
            };
            let taken = if pending_out { self.pending.take() } else { None };
            if let Some((f, o)) = taken {
                let p = place(f);
                self.open_browser_at([p[0] + NODE_WIDTH + 60.0, p[1]], Some((f, o)), None);
            } else if let Some(l) = wire {
                self.run(MenuAct::InsertOnWire(l), None, rect.center(), rect, graph, &nodes, &links, &titles, limits, &mut edits);
            } else {
                self.open_browser_at([at.x, at.y], None, None);
            }
        }
        // Ctrl+F finds nodes by title.
        if matches!(focused_part, Some(Part::Canvas | Part::Node(_) | Part::Wire(_))) && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.run(MenuAct::Find, None, rect.center(), rect, graph, &nodes, &links, &titles, limits, &mut edits);
        }
        // M mutes the focused node (with the selection), or turns it back on.
        if matches!(focused_part, Some(Part::Node(_))) && key(ui, Key::M) {
            self.run(MenuAct::Mute, on_node, rect.center(), rect, graph, &nodes, &links, &titles, limits, &mut edits);
        }
        // F frames the selection (or the selected wire's two nodes).
        if matches!(focused_part, Some(Part::Canvas | Part::Node(_) | Part::Wire(_))) && key(ui, Key::F) {
            self.run(MenuAct::FrameSelection, None, rect.center(), rect, graph, &nodes, &links, &titles, limits, &mut edits);
        }
        if matches!(focused_part, Some(Part::Canvas | Part::Node(_))) {
            let pointer_at = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p)).unwrap_or(rect.center());
            for (k, act) in
                [(Key::C, MenuAct::Copy), (Key::X, MenuAct::Cut), (Key::V, MenuAct::Paste), (Key::D, MenuAct::Duplicate), (Key::A, MenuAct::SelectAll)]
            {
                if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, k)) {
                    self.run(act, on_node, pointer_at, rect, graph, &nodes, &links, &titles, limits, &mut edits);
                }
            }
            // Ctrl+Shift+G takes the focused node's group apart; Ctrl+G groups the selection.
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)) {
                if let Some(g) = on_node.and_then(|n| group_of.get(&n)) {
                    self.run(MenuAct::Ungroup(*g), on_node, pointer_at, rect, graph, &nodes, &links, &titles, limits, &mut edits);
                }
            } else if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G)) {
                self.run(MenuAct::Group, on_node, pointer_at, rect, graph, &nodes, &links, &titles, limits, &mut edits);
            }
        }
        if let Some(part) = focused_part
            && (ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10)) || key(ui, Key::Menu))
        {
            let at = match part {
                Part::Node(n) => view.screen(place(n)) + Vec2::new(20.0, HEADER) * view.zoom,
                Part::Input(n, k) => by_id.get(&n).map_or(rect.center(), |x| view.input(x, place(n), k)),
                Part::Output(n, k) => by_id.get(&n).map_or(rect.center(), |x| view.output(x, place(n), k)),
                Part::Group(g) => group_rects.get(&g).map_or(rect.center(), |r| r.left_top() + Vec2::new(20.0, GROUP_BAR) * view.zoom),
                Part::Wire(l) => paths.iter().find(|(x, _)| *x == l).map_or(rect.center(), |(_, p)| path_mid(p)),
                Part::Note(n) => notes.iter().find(|x| x.id == n).map_or(rect.center(), |x| note_rect(x).left_top() + Vec2::new(20.0, 20.0)),
                Part::Reroute(l, k) => graph.reroute(&l).get(k).map_or(rect.center(), |p| view.screen(*p)),
                _ => rect.center(),
            };
            self.open_menu(part, at, true);
        }
        // Actions asked for from outside (a radial menu).
        for c in std::mem::take(&mut self.queued) {
            let act = match c {
                NodeCommand::AddNode => MenuAct::AddNode,
                NodeCommand::Delete => MenuAct::Delete,
                NodeCommand::Duplicate => MenuAct::Duplicate,
                NodeCommand::Copy => MenuAct::Copy,
                NodeCommand::Cut => MenuAct::Cut,
                NodeCommand::Paste => MenuAct::Paste,
                NodeCommand::SelectAll => MenuAct::SelectAll,
                NodeCommand::FrameAll => MenuAct::FrameAll,
                NodeCommand::FrameSelection => MenuAct::FrameSelection,
                NodeCommand::Group => MenuAct::Group,
                // The pane's own: never queued on a canvas.
                NodeCommand::ToggleInspector | NodeCommand::TogglePreviews | NodeCommand::ToggleSnap | NodeCommand::ToggleMinimap => continue,
                NodeCommand::Tidy => MenuAct::Tidy,
                NodeCommand::Find => MenuAct::Find,
                NodeCommand::Arrange(a) => MenuAct::Arrange(a),
                NodeCommand::Mute => MenuAct::Mute,
            };
            self.run(act, on_node.or(self.selected), rect.center(), rect, graph, &nodes, &links, &titles, limits, &mut edits);
        }
        // The editor last focused or under the pointer is the one outside callers act on.
        if focused_part.is_some() || ui.rect_contains_pointer(rect) {
            ui.ctx().data_mut(|d| d.insert_temp(active_key(), format!("{salt:?}")));
        }
        self.menu_ui(ui, salt, rect, graph, &nodes, &links, &titles, limits, &mut edits);
        self.browser_ui(ui, salt, rect, graph, nodes.len(), limits, &mut edits);
        self.rename_ui(ui, salt, &group_rects, &mut edits);
        self.find_ui(ui, salt, rect, &nodes, &positions);
        self.note_ui(ui, salt, rect, &mut edits);
        // Tell the app's shortcuts which widget is ours, so its chords stay with the editor.
        if let Some(f) = focused.filter(|_| focused_part.is_some()) {
            ui.ctx().data_mut(|d| d.insert_temp(focus_key(), f));
        }

        if let Some(part) = self.focus.take() {
            let mut continue_focus = true;
            let fid = match part {
                Part::Canvas => canvas_id,
                Part::MenuItem(_) | Part::Rename => id(part),
                Part::Group(g) if !group_rects.contains_key(&g) => canvas_id,
                Part::Wire(l) if !paths.iter().any(|(x, _)| *x == l) => canvas_id,
                Part::Note(n) if !notes.iter().any(|x| x.id == n) => canvas_id,
                // A point the host adds with this frame's edits appears next frame: wait for it.
                Part::Reroute(l, k) if !reroute_parts.contains(&(l, k)) && self.focus_wait < 3 => {
                    self.focus_wait += 1;
                    self.focus = Some(part);
                    continue_focus = false;
                    ui.ctx().request_repaint();
                    canvas_id
                }
                Part::Reroute(l, k) if !reroute_parts.contains(&(l, k)) => paths.iter().find(|(x, _)| *x == l).map_or(canvas_id, |_| id(Part::Wire(l))),
                Part::Node(n) | Part::Input(n, _) | Part::Output(n, _) if hidden.contains(&n) => group_of.get(&n).map_or(canvas_id, |g| id(Part::Group(*g))),
                Part::Node(n) | Part::Input(n, _) | Part::Output(n, _) if !by_id.contains_key(&n) => canvas_id,
                p => id(p),
            };
            if continue_focus {
                self.focus_wait = 0;
                ui.memory_mut(|m| m.request_focus(fid));
            }
        }
        let r = ui.label(egui::RichText::new(self.announcement.clone()).small());
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_live(Live::Polite));
        edits
    }

    /// Where a moved node lands: on the grid with Snap to Grid.
    fn landing(&self, p: [f32; 2]) -> [f32; 2] {
        if self.snap { snap_point(p) } else { p }
    }

    fn grid(&self, painter: &egui::Painter, rect: Rect, dot: Color32) {
        // With Snap to Grid the dots show the grid nodes land on.
        let step = if self.snap { GRID * 2.0 } else { 40.0 } * self.zoom;
        if step < 8.0 {
            return;
        }
        let start = rect.min - Vec2::new((self.pan.x * self.zoom).rem_euclid(step), (self.pan.y * self.zoom).rem_euclid(step));
        let cols = ((rect.width() / step) as usize + 2).min(400);
        let rows = ((rect.height() / step) as usize + 2).min(400);
        for i in 0..cols {
            for j in 0..rows {
                painter.circle_filled(start + Vec2::new(i as f32, j as f32) * step, 1.0, dot);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_link(
        &mut self,
        link: Link,
        graph: &dyn GraphSource,
        links: &[Link],
        limits: Limits,
        titles: &HashMap<u64, String>,
        input: &str,
        edits: &mut Vec<Edit>,
    ) {
        self.pending = None;
        let replaces = links.iter().any(|l| l.to == link.to && l.input == link.input);
        let to = titles.get(&link.to).cloned().unwrap_or_default();
        let from = titles.get(&link.from).cloned().unwrap_or_default();
        if !replaces && links.len() >= limits.max_links {
            self.say(crate::tlf!("Not linked: a graph holds at most {n} links", n = limits.max_links));
        } else if !graph.can_link(&link) {
            self.say(crate::tlf!("Not linked: {from} cannot feed {input} of {to}", from = from, input = input, to = to));
        } else {
            edits.push(Edit::Link(link));
            self.say(crate::tlf!("{input} of {to} linked from {from}", input = input, to = to, from = from));
        }
    }

    /// Put the node `n` on the wire `l`: the wire's source into the first input of `n` that takes
    /// it, and the first output of `n` that fits into the wire's input (which replaces the wire).
    fn splice(&mut self, l: Link, n: &NodeInfo, graph: &dyn GraphSource, links: &[Link], limits: Limits, edits: &mut Vec<Edit>) {
        let into = (0..n.inputs.len()).map(|k| Link { from: l.from, output: l.output, to: n.id, input: k }).find(|x| graph.can_link(x));
        let out = (0..n.outputs.len()).map(|k| Link { from: n.id, output: k, to: l.to, input: l.input }).find(|x| graph.can_link(x));
        let replaces = into.is_some_and(|a| links.iter().any(|x| x.to == a.to && x.input == a.input));
        match (into, out) {
            _ if !replaces && links.len() >= limits.max_links => {
                self.say(crate::tlf!("Not linked: a graph holds at most {n} links", n = limits.max_links));
            }
            (Some(a), Some(b)) => {
                edits.push(Edit::Link(a));
                edits.push(Edit::Link(b));
                self.wire = None;
                self.say(crate::tlf!("{title} put on the link", title = n.title));
            }
            _ => self.say(crate::tlf!("{title} does not fit on that link", title = n.title)),
        }
    }

    /// The Find field over the canvas: typing narrows the match, Enter goes to the next match
    /// (selects and frames it), Esc closes and gives the focus back to the canvas.
    fn find_ui(&mut self, ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug + Copy, rect: Rect, nodes: &[NodeInfo], placed: &HashMap<u64, [f32; 2]>) {
        let Some((mut query, mut at)) = self.find.take() else { return };
        let fid = NodeEditor::part_id(salt, Part::Find);
        let q = query.trim().to_lowercase();
        let matches: Vec<&NodeInfo> = if q.is_empty() { Vec::new() } else { nodes.iter().filter(|n| n.title.to_lowercase().contains(&q)).collect() };
        let (mut close, mut go) = (false, false);
        egui::Area::new(Id::unique((salt, "node-find"))).order(egui::Order::Foreground).fixed_pos(rect.min + Vec2::new(12.0, 12.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut query).id(fid).hint_text(tl!("Find a node")).desired_width(200.0).char_limit(64));
                    crate::panels::set_name(ui, &r, tl!("Find nodes"));
                    if r.has_focus() {
                        ui.memory_mut(|m| m.set_focus_lock_filter(fid, EventFilter { escape: true, ..Default::default() }));
                        close |= key(ui, Key::Escape);
                    }
                    go |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let count = match (matches.len(), at) {
                        (0, _) if !q.is_empty() => tl!("No node matches"),
                        (0, _) => String::new(),
                        (n, k) if k < n => crate::tlf!("{k} of {n}", k = k + 1, n = n),
                        (n, _) => crate::tlf!("{n} matches", n = n),
                    };
                    ui.label(egui::RichText::new(count).small());
                });
            });
        });
        if go {
            if let Some(len) = Some(matches.len()).filter(|l| *l > 0) {
                at = at.wrapping_add(1) % len;
                if let Some(m) = matches.get(at) {
                    let (id, title) = (m.id, m.title.clone());
                    self.select_only(id);
                    self.frame(rect, &[*m], placed);
                    self.say(crate::tlf!("{title}, match {k} of {n}", title = title, k = at + 1, n = len));
                }
            } else {
                self.say(tl!("No node matches"));
            }
            self.focus = Some(Part::Find);
        }
        if close {
            self.focus = Some(Part::Canvas);
        } else {
            self.find = Some((query, at));
        }
    }

    /// The box where a note's title and text are typed: Enter in the title or Save Note keeps
    /// them, Esc leaves the note as it was.
    fn note_ui(&mut self, ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug + Copy, rect: Rect, edits: &mut Vec<Edit>) {
        let Some(mut note) = self.note_edit.take() else { return };
        let tid = NodeEditor::part_id(salt, Part::NoteText);
        let mut done: Option<bool> = None;
        let at = self.view(rect).screen(note.pos).clamp(rect.min, rect.max - Vec2::new(260.0, 160.0).min(rect.size()));
        egui::Area::new(Id::unique((salt, "node-note-edit"))).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(260.0);
                let r = ui.add(egui::TextEdit::singleline(&mut note.title).id(tid).desired_width(240.0).char_limit(64));
                crate::panels::set_name(ui, &r, tl!("Note title"));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    done = Some(true);
                }
                let t = ui.add(egui::TextEdit::multiline(&mut note.text).desired_width(240.0).desired_rows(4).char_limit(MAX_NOTE_TEXT));
                crate::panels::set_name(ui, &t, tl!("Note text"));
                for w in [&r, &t] {
                    if w.has_focus() {
                        ui.memory_mut(|m| m.set_focus_lock_filter(w.id, EventFilter { escape: true, tab: true, ..Default::default() }));
                        if key(ui, Key::Escape) {
                            done = Some(false);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button(tl!("Save Note")).clicked() {
                        done = Some(true);
                    }
                    if ui.button(tl!("Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
        });
        match done {
            Some(keep) => {
                if keep {
                    let id = note.id;
                    edits.push(Edit::Note(note));
                    self.say(tl!("Note saved"));
                    self.focus = Some(if id == 0 { Part::Canvas } else { Part::Note(id) });
                } else {
                    self.focus = Some(if note.id == 0 { Part::Canvas } else { Part::Note(note.id) });
                }
            }
            None => self.note_edit = Some(note),
        }
    }

    /// The box where a group's new title is typed: Enter keeps it, Esc leaves the old one.
    fn rename_ui(&mut self, ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug + Copy, group_rects: &HashMap<u64, Rect>, edits: &mut Vec<Edit>) {
        let Some((g, mut text)) = self.renaming.take() else { return };
        let Some(at) = group_rects.get(&g).map(|r| r.left_top()) else { return };
        let tid = NodeEditor::part_id(salt, Part::Rename);
        let mut done: Option<bool> = None;
        egui::Area::new(Id::unique((salt, "node-rename"))).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut text).id(tid).desired_width(200.0).char_limit(64));
                crate::panels::set_name(ui, &r, tl!("Group title"));
                if r.has_focus() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(tid, EventFilter { escape: true, ..Default::default() }));
                    if key(ui, Key::Escape) {
                        done = Some(false);
                    }
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    done = Some(true);
                }
            });
        });
        match done {
            Some(keep) => {
                let title = text.trim().to_string();
                if keep && !title.is_empty() {
                    edits.push(Edit::RenameGroup { group: g, title: title.clone() });
                    self.say(crate::tlf!("Group renamed {title}", title = title));
                }
                self.focus = Some(Part::Group(g));
            }
            None => self.renaming = Some((g, text)),
        }
    }

    fn open_menu(&mut self, target: Part, at: Pos2, from_keyboard: bool) {
        self.menu = Some(Menu { target, at, cursor: 0, focus_first: from_keyboard, new: true, colours: false });
        self.browser = None;
    }

    /// Remove `ids` (one edit each, one action for the host) and say so.
    fn remove(&mut self, ids: &[u64], titles: &HashMap<u64, String>, edits: &mut Vec<Edit>) {
        for n in ids {
            edits.push(Edit::Remove(*n));
        }
        self.selected = None;
        self.selection.clear();
        self.focus = Some(Part::Canvas);
        match ids {
            [one] => self.say(crate::tlf!("{title} removed", title = titles.get(one).cloned().unwrap_or_default())),
            _ => self.say(crate::tlf!("{n} nodes removed", n = ids.len())),
        }
    }

    /// The entries of the context menu on `target`: only what applies there.
    fn menu_entries(
        &self,
        target: Part,
        colours: bool,
        graph: &dyn GraphSource,
        nodes: &[NodeInfo],
        links: &[Link],
    ) -> Vec<(String, Option<egui::KeyboardShortcut>, MenuAct)> {
        use egui::KeyboardShortcut as K;
        let cmd = |k: Key| Some(K::new(Modifiers::COMMAND, k));
        let mut out = Vec::new();
        // The colour entries, in place of the menu's own.
        if colours {
            out.push((tl!("No Colour"), None, MenuAct::SetColour(0)));
            for i in 0..crate::properties_pages::SWATCHES.len() {
                out.push((crate::properties_pages::swatch_name(i), None, MenuAct::SetColour(u8::try_from(i + 1).unwrap_or(0))));
            }
            return out;
        }
        let layout = graph.layout_tools();
        match target {
            Part::Node(n) => {
                let copyable = self.targets(Some(n)).into_iter().any(|t| graph.can_copy(t));
                if copyable {
                    out.push((tl!("Copy"), cmd(Key::C), MenuAct::Copy));
                    if graph.can_cut() {
                        out.push((tl!("Cut"), cmd(Key::X), MenuAct::Cut));
                    }
                    out.push((tl!("Duplicate"), cmd(Key::D), MenuAct::Duplicate));
                }
                if graph.can_paste() {
                    out.push((tl!("Paste"), cmd(Key::V), MenuAct::Paste));
                }
                out.push((tl!("Delete"), Some(K::new(Modifiers::NONE, Key::Delete)), MenuAct::Delete));
                out.push((tl!("Group Selected"), cmd(Key::G), MenuAct::Group));
                if let Some(g) = graph.groups().into_iter().find(|g| g.nodes.contains(&n)) {
                    out.push((tl!("Ungroup"), Some(K::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)), MenuAct::Ungroup(g.id)));
                }
                out.push((tl!("Select All"), cmd(Key::A), MenuAct::SelectAll));
                out.push((tl!("Frame Selection"), Some(K::new(Modifiers::NONE, Key::F)), MenuAct::FrameSelection));
                if layout {
                    out.push((tl!("Node Colour…"), None, MenuAct::ColourMenu));
                    if nodes.iter().any(|x| x.id == n && x.collapsed) {
                        out.push((tl!("Expand Node"), None, MenuAct::CollapseNode(false)));
                    } else {
                        out.push((tl!("Collapse Node"), None, MenuAct::CollapseNode(true)));
                    }
                }
                if graph.can_mute(n) {
                    let muted = nodes.iter().any(|x| x.id == n && x.muted);
                    out.push((if muted { tl!("Unmute") } else { tl!("Mute") }, Some(K::new(Modifiers::NONE, Key::M)), MenuAct::Mute));
                }
                if self.chosen().len() > 1 {
                    out.push((tl!("Tidy"), None, MenuAct::Tidy));
                }
            }
            Part::Canvas => {
                out.push((tl!("Add Node…"), Some(K::new(Modifiers::SHIFT, Key::A)), MenuAct::AddNode));
                if graph.can_paste() {
                    out.push((tl!("Paste"), cmd(Key::V), MenuAct::Paste));
                }
                if !nodes.is_empty() {
                    out.push((tl!("Select All"), cmd(Key::A), MenuAct::SelectAll));
                }
                if !nodes.is_empty() {
                    out.push((tl!("Frame All"), None, MenuAct::FrameAll));
                }
                if self.selected.is_some() || self.wire.is_some() {
                    out.push((tl!("Frame Selection"), Some(K::new(Modifiers::NONE, Key::F)), MenuAct::FrameSelection));
                }
                out.push((tl!("Reset View"), Some(K::new(Modifiers::NONE, Key::Num0)), MenuAct::ResetView));
                if !nodes.is_empty() {
                    out.push((tl!("Find…"), cmd(Key::F), MenuAct::Find));
                    out.push((tl!("Tidy"), None, MenuAct::Tidy));
                }
                if layout {
                    out.push((tl!("Add Note"), None, MenuAct::AddNote));
                }
            }
            Part::Input(n, k) => {
                if links.iter().any(|l| l.to == n && l.input == k) {
                    out.push((tl!("Remove Link"), Some(K::new(Modifiers::NONE, Key::Delete)), MenuAct::Unlink(n, k)));
                }
            }
            Part::Output(n, k) => {
                out.push((tl!("Start Link"), Some(K::new(Modifiers::NONE, Key::Enter)), MenuAct::StartLink(n, k)));
                if links.iter().any(|l| l.from == n && l.output == k) {
                    out.push((tl!("Remove Links"), None, MenuAct::UnlinkOutput(n, k)));
                }
            }
            Part::Group(g) => {
                if let Some(info) = graph.groups().into_iter().find(|x| x.id == g) {
                    let enter = Some(K::new(Modifiers::NONE, Key::Enter));
                    if info.collapsed {
                        out.push((tl!("Open Group"), enter, MenuAct::Collapse(g, false)));
                    } else {
                        out.push((tl!("Collapse Group"), enter, MenuAct::Collapse(g, true)));
                    }
                    out.push((tl!("Select Members"), None, MenuAct::SelectMembers(g)));
                    out.push((tl!("Rename Group…"), Some(K::new(Modifiers::NONE, Key::F2)), MenuAct::Rename(g)));
                    out.push((tl!("Ungroup"), Some(K::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)), MenuAct::Ungroup(g)));
                }
            }
            Part::Wire(l) => {
                out.push((tl!("Remove Link"), Some(K::new(Modifiers::NONE, Key::Delete)), MenuAct::RemoveWire(l)));
                out.push((tl!("Insert Node…"), Some(K::new(Modifiers::SHIFT, Key::A)), MenuAct::InsertOnWire(l)));
                if layout {
                    out.push((tl!("Add Reroute Point"), None, MenuAct::AddReroute(l)));
                }
                out.push((tl!("Frame Selection"), Some(K::new(Modifiers::NONE, Key::F)), MenuAct::FrameSelection));
            }
            Part::Note(id) => {
                out.push((tl!("Edit Note…"), Some(K::new(Modifiers::NONE, Key::Enter)), MenuAct::EditNote(id)));
                out.push((tl!("Note Colour…"), None, MenuAct::ColourMenu));
                out.push((tl!("Remove Note"), Some(K::new(Modifiers::NONE, Key::Delete)), MenuAct::RemoveNote(id)));
            }
            Part::Reroute(l, k) => {
                out.push((tl!("Remove Reroute Point"), Some(K::new(Modifiers::NONE, Key::Delete)), MenuAct::RemoveReroute(l, k)));
            }
            Part::Search | Part::MenuItem(_) | Part::Rename | Part::NoteText | Part::Find => {}
        }
        out
    }

    /// Run a menu entry or its shortcut. `on_node` is the focused node, `at` where a paste goes
    /// (screen).
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        act: MenuAct,
        on_node: Option<u64>,
        at: Pos2,
        rect: Rect,
        graph: &dyn GraphSource,
        nodes: &[NodeInfo],
        links: &[Link],
        titles: &HashMap<u64, String>,
        limits: Limits,
        edits: &mut Vec<Edit>,
    ) {
        let copyable = || -> Vec<u64> { self.targets(on_node).into_iter().filter(|t| graph.can_copy(*t)).collect() };
        match act {
            MenuAct::Cut if !graph.can_cut() => self.say(tl!("Cut is not available here: copy, then delete")),
            MenuAct::Copy | MenuAct::Cut => {
                let ids = copyable();
                if ids.is_empty() {
                    self.say(tl!("Nothing to copy: select nodes first"));
                    return;
                }
                edits.push(Edit::Copy(ids.clone()));
                if act == MenuAct::Cut {
                    self.remove(&ids, titles, edits);
                    self.say(crate::tlf!("{n} nodes cut", n = ids.len()));
                } else {
                    self.say(crate::tlf!("{n} nodes copied", n = ids.len()));
                }
            }
            MenuAct::Paste => {
                if !graph.can_paste() {
                    self.say(tl!("Nothing to paste: copy nodes first"));
                } else if nodes.len() >= limits.max_nodes {
                    self.say(crate::tlf!("Not pasted: a graph holds at most {n} nodes", n = limits.max_nodes));
                } else {
                    let c = self.view(rect).canvas(at);
                    edits.push(Edit::Paste { pos: [c.x, c.y] });
                    self.say(tl!("Pasted"));
                }
            }
            MenuAct::Duplicate => {
                let ids = copyable();
                if ids.is_empty() {
                    self.say(tl!("Nothing to duplicate: select nodes first"));
                } else if nodes.len() + ids.len() > limits.max_nodes {
                    self.say(crate::tlf!("Not duplicated: a graph holds at most {n} nodes", n = limits.max_nodes));
                } else {
                    edits.push(Edit::Duplicate(ids.clone()));
                    self.say(crate::tlf!("{n} nodes duplicated", n = ids.len()));
                }
            }
            MenuAct::Delete => {
                let ids = self.targets(on_node);
                if !ids.is_empty() {
                    self.remove(&ids, titles, edits);
                }
            }
            MenuAct::SelectAll => {
                self.selected = nodes.first().map(|n| n.id);
                self.selection = nodes.iter().skip(1).map(|n| n.id).collect();
                self.say(crate::tlf!("{n} nodes selected", n = nodes.len()));
            }
            // The new node goes where the menu was opened (the pointer), or the view's middle.
            MenuAct::AddNode => {
                let c = self.view(rect).canvas(at);
                self.open_browser_at([c.x, c.y], None, None);
            }
            MenuAct::ResetView => (self.pan, self.zoom) = (Vec2::ZERO, 1.0),
            MenuAct::FrameAll => {
                let placed = layout(nodes, links);
                let all: Vec<&NodeInfo> = nodes.iter().collect();
                self.frame(rect, &all, &placed);
                self.say(tl!("Every node in view"));
            }
            MenuAct::FrameSelection => {
                let placed = layout(nodes, links);
                let mut ids = self.chosen();
                if ids.is_empty()
                    && let Some(w) = self.wire
                {
                    ids = vec![w.from, w.to];
                }
                let picked: Vec<&NodeInfo> = nodes.iter().filter(|n| ids.contains(&n.id)).collect();
                if self.frame(rect, &picked, &placed) {
                    self.say(crate::tlf!("{n} selected nodes in view", n = picked.len()));
                } else {
                    self.say(tl!("Nothing selected to frame"));
                }
            }
            MenuAct::RemoveWire(l) => {
                edits.push(Edit::Unlink { to: l.to, input: l.input });
                self.wire = None;
                self.focus = Some(Part::Canvas);
                self.say(tl!("Link removed"));
            }
            MenuAct::Tidy => {
                let mut ids = self.chosen();
                if ids.len() < 2 {
                    ids = nodes.iter().map(|n| n.id).collect();
                }
                let placed = layout(nodes, links);
                // The chosen nodes laid out afresh in columns by link depth, their block's top
                // left where it was.
                let fresh: Vec<NodeInfo> = nodes
                    .iter()
                    .map(|n| NodeInfo { pos: if ids.contains(&n.id) { None } else { n.pos.or(placed.get(&n.id).copied()) }, ..n.clone() })
                    .collect();
                let tidy = layout(&fresh, links);
                let corner = |m: &HashMap<u64, [f32; 2]>| {
                    ids.iter().filter_map(|i| m.get(i)).fold(None, |c: Option<[f32; 2]>, p| Some(c.map_or(*p, |c| [c[0].min(p[0]), c[1].min(p[1])])))
                };
                if let (Some(was), Some(now)) = (corner(&placed), corner(&tidy)) {
                    for i in &ids {
                        if let Some(p) = tidy.get(i) {
                            edits.push(Edit::Move { node: *i, pos: self.landing([p[0] - now[0] + was[0], p[1] - now[1] + was[1]]) });
                        }
                    }
                    self.say(crate::tlf!("{n} nodes tidied", n = ids.len()));
                }
            }
            MenuAct::Find => {
                self.find = Some((String::new(), usize::MAX));
                self.focus = Some(Part::Find);
            }
            MenuAct::Arrange(a) => {
                let ids = self.chosen();
                if ids.len() < 2 {
                    self.say(tl!("Select two or more nodes to arrange"));
                    return;
                }
                let placed = layout(nodes, links);
                let boxes: Vec<(u64, Rect)> = ids
                    .iter()
                    .filter_map(|i| {
                        let n = nodes.iter().find(|n| n.id == *i)?;
                        let p = placed.get(i)?;
                        Some((*i, Rect::from_min_size(Pos2::new(p[0], p[1]), Vec2::new(NODE_WIDTH, node_height(n)))))
                    })
                    .collect();
                for (i, p) in arrange(a, &boxes) {
                    edits.push(Edit::Move { node: i, pos: p });
                }
                self.say(crate::tlf!("{n} nodes arranged", n = boxes.len()));
            }
            MenuAct::ColourMenu | MenuAct::SetColour(_) => {}
            MenuAct::Mute => {
                let ids: Vec<u64> = self.targets(on_node).into_iter().filter(|t| graph.can_mute(*t)).collect();
                if ids.is_empty() {
                    self.say(tl!("Nothing here can be muted"));
                    return;
                }
                // The node the key was pressed on decides: muted ones are turned back on.
                let lead = on_node.or(self.selected).unwrap_or(ids[0]);
                let mute = !nodes.iter().any(|x| x.id == lead && x.muted);
                for t in &ids {
                    edits.push(Edit::Mute { node: *t, muted: mute });
                }
                self.say(if mute { crate::tlf!("{n} nodes muted", n = ids.len()) } else { crate::tlf!("{n} nodes on again", n = ids.len()) });
            }
            MenuAct::CollapseNode(c) => {
                for t in self.targets(on_node) {
                    edits.push(Edit::Look { node: t, colour: None, collapsed: Some(c) });
                }
                self.say(if c { tl!("Collapsed") } else { tl!("Expanded") });
            }
            MenuAct::AddNote => {
                if graph.notes().len() >= MAX_NOTES {
                    self.say(crate::tlf!("Not added: a graph holds at most {n} notes", n = MAX_NOTES));
                } else {
                    let c = self.view(rect).canvas(at);
                    self.note_edit = Some(NoteInfo { id: 0, title: tl!("Note"), text: String::new(), colour: 0, pos: [c.x, c.y], size: [220.0, 120.0] });
                    self.focus = Some(Part::NoteText);
                }
            }
            MenuAct::EditNote(id) => {
                if let Some(n) = graph.notes().into_iter().find(|n| n.id == id) {
                    self.note_edit = Some(n);
                    self.focus = Some(Part::NoteText);
                }
            }
            MenuAct::RemoveNote(id) => {
                edits.push(Edit::RemoveNote(id));
                self.focus = Some(Part::Canvas);
                self.say(tl!("Note removed"));
            }
            MenuAct::AddReroute(l) => {
                let mut pts = graph.reroute(&l);
                if pts.len() >= MAX_REROUTE_POINTS {
                    self.say(crate::tlf!("A wire passes through at most {n} points", n = MAX_REROUTE_POINTS));
                } else {
                    let c = self.view(rect).canvas(at);
                    // In order along the wire, which runs left to right.
                    let k = pts.iter().position(|p| p[0] > c.x).unwrap_or(pts.len());
                    pts.insert(k, [c.x, c.y]);
                    edits.push(Edit::Reroute { link: l, points: pts });
                    self.focus = Some(Part::Reroute(l, k));
                    self.say(tl!("Reroute point added: drag it, or move it with the arrow keys"));
                }
            }
            MenuAct::RemoveReroute(l, k) => {
                let mut pts = graph.reroute(&l);
                if k < pts.len() {
                    pts.remove(k);
                }
                edits.push(Edit::Reroute { link: l, points: pts });
                self.focus = Some(Part::Wire(l));
                self.say(tl!("Reroute point removed"));
            }
            MenuAct::InsertOnWire(l) => {
                let placed = layout(nodes, links);
                let (a, b) = (placed.get(&l.from).copied().unwrap_or([0.0, 0.0]), placed.get(&l.to).copied().unwrap_or([0.0, 0.0]));
                let mid = [(a[0] + NODE_WIDTH + b[0]) * 0.5 - NODE_WIDTH * 0.5, (a[1] + b[1]) * 0.5];
                self.open_browser_at(mid, Some((l.from, l.output)), Some((l.to, l.input)));
            }
            MenuAct::Unlink(to, input) => {
                edits.push(Edit::Unlink { to, input });
                self.say(tl!("Link removed"));
            }
            MenuAct::StartLink(n, k) => {
                self.pending = Some((n, k));
                self.focus = Some(Part::Output(n, k));
                self.say(tl!("Linking: go to an input and press Enter, or Esc to cancel"));
            }
            MenuAct::Group => {
                let ids = self.targets(on_node);
                if ids.is_empty() {
                    self.say(tl!("Nothing to group: select nodes first"));
                } else {
                    edits.push(Edit::Group(ids.clone()));
                    self.say(crate::tlf!("{n} nodes grouped", n = ids.len()));
                }
            }
            MenuAct::Ungroup(g) => {
                edits.push(Edit::Ungroup(g));
                self.focus = Some(Part::Canvas);
                self.say(tl!("Group taken apart"));
            }
            MenuAct::Collapse(g, c) => {
                edits.push(Edit::Collapse { group: g, collapsed: c });
                self.say(if c { tl!("Group collapsed") } else { tl!("Group opened") });
            }
            MenuAct::SelectMembers(g) => {
                let members: Vec<u64> = graph.groups().into_iter().find(|x| x.id == g).map(|x| x.nodes).unwrap_or_default();
                self.selected = members.first().copied();
                self.selection = members.iter().skip(1).copied().collect();
                self.say(crate::tlf!("{n} nodes selected", n = members.len()));
            }
            MenuAct::Rename(g) => {
                let title = graph.groups().into_iter().find(|x| x.id == g).map(|x| x.title).unwrap_or_default();
                self.renaming = Some((g, title));
                self.focus = Some(Part::Rename);
            }
            MenuAct::UnlinkOutput(n, k) => {
                let gone: Vec<&Link> = links.iter().filter(|l| l.from == n && l.output == k).collect();
                for l in &gone {
                    edits.push(Edit::Unlink { to: l.to, input: l.input });
                }
                self.say(crate::tlf!("{n} links removed", n = gone.len()));
            }
        }
    }

    /// The context menu, while it is open: a popup of buttons named in the tree as menu items.
    #[allow(clippy::too_many_arguments)]
    fn menu_ui(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl Hash + std::fmt::Debug + Copy,
        rect: Rect,
        graph: &dyn GraphSource,
        nodes: &[NodeInfo],
        links: &[Link],
        titles: &HashMap<u64, String>,
        limits: Limits,
        edits: &mut Vec<Edit>,
    ) {
        let Some(mut m) = self.menu.take() else { return };
        let entries = self.menu_entries(m.target, m.colours, graph, nodes, links);
        if entries.is_empty() {
            self.say(tl!("No actions here"));
            self.focus = Some(m.target);
            return;
        }
        m.cursor = m.cursor.min(entries.len() - 1);
        let item = |k: usize| NodeEditor::part_id(salt, Part::MenuItem(k));
        let mut chosen: Option<MenuAct> = None;
        let mut close = false;
        let fresh = std::mem::take(&mut m.focus_first);
        let new = std::mem::take(&mut m.new);
        let shown = egui::Area::new(Id::unique((salt, "node-menu"))).order(egui::Order::Foreground).fixed_pos(m.at).show(ui.ctx(), |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_min_width(170.0);
                for (k, (label, shortcut, act)) in entries.iter().enumerate() {
                    let mut b = egui::Button::new(label.clone());
                    let text = shortcut.map(|s| ui.ctx().format_shortcut(&s));
                    if let Some(t) = &text {
                        b = b.shortcut_text(t.clone());
                    }
                    let r = ui.push_id(k, |ui| ui.add_sized([ui.available_width(), 0.0], b)).inner;
                    // Our own id, so the keyboard can move between the entries.
                    let r = ui.interact(r.rect, item(k), Sense::click()).union(r);
                    ui.ctx().accesskit_node_builder(item(k), |n| {
                        n.set_role(Role::MenuItem);
                        n.set_label(label.clone());
                        if let Some(t) = &text {
                            n.set_keyboard_shortcut(t.clone());
                        }
                    });
                    if r.clicked() || (ui.memory(|mem| mem.has_focus(item(k))) && (key(ui, Key::Enter) || key(ui, Key::Space))) {
                        chosen = Some(*act);
                    }
                }
            });
        });
        ui.ctx().accesskit_node_builder(shown.response.id, |n| {
            n.set_role(Role::Menu);
            n.set_label(tl!("Node editor menu"));
        });
        let focus_in = (0..entries.len()).find(|k| ui.memory(|mem| mem.has_focus(item(*k))));
        if fresh {
            ui.memory_mut(|mem| mem.request_focus(item(0)));
        } else if let Some(k) = focus_in {
            ui.memory_mut(|mem| mem.set_focus_lock_filter(item(k), EventFilter { vertical_arrows: true, escape: true, ..Default::default() }));
            let next = if key(ui, Key::ArrowDown) {
                Some((k + 1) % entries.len())
            } else if key(ui, Key::ArrowUp) {
                Some((k + entries.len() - 1) % entries.len())
            } else {
                None
            };
            if let Some(n) = next {
                m.cursor = n;
                ui.memory_mut(|mem| mem.request_focus(item(n)));
                self.say(entries[n].0.clone());
            }
        }
        if key(ui, Key::Escape) {
            close = true;
            self.focus = Some(m.target);
        }
        // A press anywhere else closes the menu.
        if !new && ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !shown.response.rect.contains(p))) {
            close = true;
        }
        // Node Colour… shows the colours in the same menu, the first one focused.
        if chosen == Some(MenuAct::ColourMenu) {
            m.colours = true;
            m.focus_first = true;
            m.new = true;
            m.cursor = 0;
            self.menu = Some(m);
            return;
        }
        if let Some(MenuAct::SetColour(c)) = chosen {
            match m.target {
                Part::Note(id) => {
                    if let Some(mut note) = graph.notes().into_iter().find(|n| n.id == id) {
                        note.colour = c;
                        edits.push(Edit::Note(note));
                    }
                }
                Part::Node(n) => {
                    for t in self.targets(Some(n)) {
                        edits.push(Edit::Look { node: t, colour: Some(c), collapsed: None });
                    }
                }
                _ => {}
            }
            self.say(if c == 0 {
                tl!("Colour taken off")
            } else {
                crate::tlf!("Coloured {name}", name = crate::properties_pages::swatch_name(usize::from(c) - 1))
            });
            self.focus = Some(m.target);
            return;
        }
        if let Some(act) = chosen {
            close = true;
            self.focus = Some(m.target);
            let on_node = match m.target {
                Part::Node(n) => Some(n),
                _ => None,
            };
            self.run(act, on_node, m.at, rect, graph, nodes, links, titles, limits, edits);
        }
        if !close {
            self.menu = Some(m);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn browser_ui(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl Hash + std::fmt::Debug + Copy,
        rect: Rect,
        graph: &dyn GraphSource,
        count: usize,
        limits: Limits,
        edits: &mut Vec<Edit>,
    ) {
        let Some(mut b) = self.browser.take() else { return };
        let catalog = graph.catalog();
        let q = b.query.trim().to_lowercase();
        // A browser that carries a wire offers only nodes that can take it (an input), and, on a
        // wire, feed it on (an output too).
        let fits = |e: &Entry| {
            let (ins, outs) = graph.ports_of(&e.id);
            (b.from.is_none() || ins > 0) && (b.into.is_none() || outs > 0)
        };
        let matches: Vec<&Entry> =
            catalog.iter().filter(|e| fits(e) && (q.is_empty() || e.title.to_lowercase().contains(&q) || e.category.to_lowercase().contains(&q))).collect();
        b.cursor = b.cursor.min(matches.len().saturating_sub(1));
        let mut close = false;
        let mut add: Option<String> = None;
        let mut said: Option<String> = None;
        let search_id = NodeEditor::part_id(salt, Part::Search);
        egui::Area::new(Id::unique((salt, "node-browser"))).order(egui::Order::Foreground).fixed_pos(rect.min + Vec2::new(12.0, 12.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(250.0);
                let heading = match (b.from, b.into) {
                    (Some(_), Some(_)) => tl!("Add a node on the link"),
                    (Some(_), None) => tl!("Add a node to the wire"),
                    _ => tl!("Add a node"),
                };
                ui.label(egui::RichText::new(heading).strong());
                let r = ui.add(egui::TextEdit::singleline(&mut b.query).id(search_id).hint_text(tl!("Search")).desired_width(230.0));
                crate::panels::set_name(ui, &r, tl!("Search nodes"));
                if r.has_focus() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(search_id, EventFilter { vertical_arrows: true, escape: true, ..Default::default() }));
                    let (down, up, esc) = (key(ui, Key::ArrowDown), key(ui, Key::ArrowUp), key(ui, Key::Escape));
                    if down {
                        b.cursor = (b.cursor + 1).min(matches.len().saturating_sub(1));
                    }
                    if up {
                        b.cursor = b.cursor.saturating_sub(1);
                    }
                    close |= esc;
                    if (down || up)
                        && let Some(e) = matches.get(b.cursor)
                    {
                        said = Some(crate::tlf!("{title}, {category}", title = e.title, category = e.category));
                    }
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    add = matches.get(b.cursor).map(|e| e.id.clone());
                }
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (i, e) in matches.iter().enumerate() {
                        let r = ui.selectable_label(i == b.cursor, format!("{}  ·  {}", e.title, e.category));
                        ui.ctx().accesskit_node_builder(r.id, |n| {
                            n.set_role(Role::ListBoxOption);
                            n.set_label(crate::tlf!("{title}, {category}", title = e.title, category = e.category));
                            n.set_selected(i == b.cursor);
                        });
                        if r.clicked() {
                            add = Some(e.id.clone());
                        }
                    }
                    if matches.is_empty() {
                        ui.label(tl!("No node matches."));
                    }
                });
            });
        });
        if let Some(s) = said {
            self.say(s);
        }
        let added = add.is_some();
        if let Some(kind) = add {
            if count >= limits.max_nodes {
                self.say(crate::tlf!("Not added: a graph holds at most {n} nodes", n = limits.max_nodes));
            } else {
                let title = catalog.iter().find(|e| e.id == kind).map(|e| e.title.clone()).unwrap_or_default();
                if b.from.is_some() || b.into.is_some() {
                    edits.push(Edit::AddLinked { kind, pos: b.at, from: b.from, into: b.into });
                    self.wire = None;
                    self.say(crate::tlf!("{title} added and linked", title = title));
                } else {
                    edits.push(Edit::Add { kind, pos: b.at });
                    self.say(crate::tlf!("{title} added", title = title));
                }
            }
            close = true;
        }
        if close {
            if b.from.is_some() && !added {
                self.say(tl!("Wire dropped"));
            }
            self.focus = Some(Part::Canvas);
        } else {
            self.browser = Some(b);
        }
    }
}

fn active_key() -> Id {
    Id::unique("node-editor-active")
}

/// The node editor that was last focused or under the pointer, for actions from outside it (a
/// radial menu): Scene, Attribute or Material Nodes, if its window is open.
// Allowed: called by the radial menus (mc4-ui's `radial.rs`), which land after this.
#[allow(dead_code)]
pub fn active_mut<'a>(app: &'a mut crate::app::ModelApp, ctx: &egui::Context) -> Option<&'a mut NodeEditor> {
    let salt = ctx.data(|d| d.get_temp::<String>(active_key()))?;
    match salt.trim_matches('"') {
        "scene-nodes" if app.scene_nodes.open => Some(&mut app.scene_nodes.editor),
        "attr-nodes" if app.attr_nodes.open => Some(&mut app.attr_nodes.editor),
        "material-canvas" if app.materials.open => Some(&mut app.materials.canvas),
        _ => None,
    }
}

/// Make the editor shown with `salt` the one outside callers act on (a pane whose toolbar or
/// inspector is under the pointer).
pub fn set_active(ctx: &egui::Context, salt: &str) {
    ctx.data_mut(|d| d.insert_temp(active_key(), format!("{salt:?}")));
}

fn focus_key() -> Id {
    Id::unique("node-editor-focus")
}

/// Whether a node editor's canvas, node or port has the keyboard focus: then the editor answers
/// copy, cut, paste, duplicate, select all and Shift+A itself, and the app's shortcuts leave
/// them alone.
pub fn has_focus(ctx: &egui::Context) -> bool {
    let ours = ctx.data(|d| d.get_temp::<Id>(focus_key()));
    ours.is_some_and(|o| ctx.memory(|m| m.focused() == Some(o)))
}

/// The arrow keys pressed this frame, with no modifier, as a direction.
fn arrows(ui: &egui::Ui) -> Vec2 {
    let mut d = Vec2::ZERO;
    if key(ui, Key::ArrowLeft) {
        d.x -= 1.0;
    }
    if key(ui, Key::ArrowRight) {
        d.x += 1.0;
    }
    if key(ui, Key::ArrowUp) {
        d.y -= 1.0;
    }
    if key(ui, Key::ArrowDown) {
        d.y += 1.0;
    }
    d
}

/// How near (screen points) a click must be to a wire to pick it.
const WIRE_HIT: f32 = 5.0;
/// Straight pieces a wire is measured in.
const WIRE_STEPS: usize = 24;

/// The point of the cubic curve `p` at `t` in 0..=1.
fn bezier(p: &[Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    Pos2::new(p.iter().zip(w).map(|(q, k)| q.x * k).sum(), p.iter().zip(w).map(|(q, k)| q.y * k).sum())
}

/// Points along a wire, its two ends included.
fn samples(p: &[Pos2; 4]) -> impl Iterator<Item = Pos2> + '_ {
    (0..=WIRE_STEPS).map(move |i| bezier(p, i as f32 / WIRE_STEPS as f32))
}

/// How far `at` is from the wire `p` (screen points).
pub(crate) fn wire_distance(p: &[Pos2; 4], at: Pos2) -> f32 {
    let pts: Vec<Pos2> = samples(p).collect();
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let t = if ab.length_sq() > 0.0 { ((at - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
            (a + ab * t).distance(at)
        })
        .fold(f32::INFINITY, f32::min)
}

/// Whether the segments `a`–`b` and `c`–`d` cross.
pub(crate) fn segments_cross(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    let side = |p: Pos2, q: Pos2, r: Pos2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

/// Whether the wire `p` crosses the cut from `a` to `b`.
pub(crate) fn crosses(p: &[Pos2; 4], a: Pos2, b: Pos2) -> bool {
    let pts: Vec<Pos2> = samples(p).collect();
    pts.windows(2).any(|w| segments_cross(w[0], w[1], a, b))
}

/// A wire from `a` to `b` through `via` (screen), as one curve per stretch, each leaving and
/// arriving level.
fn wire_segments(a: Pos2, b: Pos2, via: &[Pos2], zoom: f32) -> Vec<[Pos2; 4]> {
    let mut pts = Vec::with_capacity(via.len() + 2);
    pts.push(a);
    pts.extend_from_slice(via);
    pts.push(b);
    pts.windows(2)
        .map(|w| {
            let (p, q) = (w[0], w[1]);
            let dx = ((q.x - p.x).abs() * 0.5).max(30.0 * zoom);
            [p, p + Vec2::new(dx, 0.0), q - Vec2::new(dx, 0.0), q]
        })
        .collect()
}

/// The middle of a wire's middle stretch.
fn path_mid(segs: &[[Pos2; 4]]) -> Pos2 {
    segs.get(segs.len() / 2).map_or(Pos2::ZERO, |s| bezier(s, 0.5))
}

/// Where Arrange puts each of `boxes` (id and canvas rectangle): lined up on the edge or middle
/// the selection shares, or spread so the gaps between middles are even (the two outermost stay).
pub(crate) fn arrange(a: Arrange, boxes: &[(u64, Rect)]) -> Vec<(u64, [f32; 2])> {
    if boxes.is_empty() {
        return Vec::new();
    }
    let n = boxes.len() as f32;
    let left = boxes.iter().map(|b| b.1.min.x).fold(f32::INFINITY, f32::min);
    let right = boxes.iter().map(|b| b.1.max.x).fold(f32::NEG_INFINITY, f32::max);
    let top = boxes.iter().map(|b| b.1.min.y).fold(f32::INFINITY, f32::min);
    let bottom = boxes.iter().map(|b| b.1.max.y).fold(f32::NEG_INFINITY, f32::max);
    let mid_x = boxes.iter().map(|b| b.1.center().x).sum::<f32>() / n;
    let mid_y = boxes.iter().map(|b| b.1.center().y).sum::<f32>() / n;
    let spread = |key: fn(&Rect) -> f32| -> Vec<(u64, f32)> {
        let mut sorted: Vec<&(u64, Rect)> = boxes.iter().collect();
        sorted.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
        let (first, last) = (sorted.first().map_or(0.0, |b| key(&b.1)), sorted.last().map_or(0.0, |b| key(&b.1)));
        let step = if sorted.len() > 1 { (last - first) / (sorted.len() - 1) as f32 } else { 0.0 };
        sorted.iter().enumerate().map(|(i, b)| (b.0, first + step * i as f32)).collect()
    };
    match a {
        Arrange::Left => boxes.iter().map(|(i, r)| (*i, [left, r.min.y])).collect(),
        Arrange::Right => boxes.iter().map(|(i, r)| (*i, [right - r.width(), r.min.y])).collect(),
        Arrange::Top => boxes.iter().map(|(i, r)| (*i, [r.min.x, top])).collect(),
        Arrange::Bottom => boxes.iter().map(|(i, r)| (*i, [r.min.x, bottom - r.height()])).collect(),
        Arrange::CentresAcross => boxes.iter().map(|(i, r)| (*i, [r.min.x, mid_y - r.height() * 0.5])).collect(),
        Arrange::CentresDown => boxes.iter().map(|(i, r)| (*i, [mid_x - r.width() * 0.5, r.min.y])).collect(),
        Arrange::DistributeAcross => spread(|r| r.center().x)
            .into_iter()
            .filter_map(|(i, c)| boxes.iter().find(|b| b.0 == i).map(|(_, r)| (i, [c - r.width() * 0.5, r.min.y])))
            .collect(),
        Arrange::DistributeDown => spread(|r| r.center().y)
            .into_iter()
            .filter_map(|(i, c)| boxes.iter().find(|b| b.0 == i).map(|(_, r)| (i, [r.min.x, c - r.height() * 0.5])))
            .collect(),
    }
}
