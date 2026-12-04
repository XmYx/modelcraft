//! The radial menu: eight actions around the pointer, chosen for where it opens and what is being
//! done: in the view, adding objects, editing components, sculpting or (other workspaces)
//! switching; over the time bar or the Animation panel, playback and keys; in a node editor, node
//! edits (add, duplicate, copy, paste, delete, group, select all, frame). Opened with Shift+Q (a
//! rebindable action).
//!
//! Hold the keys, flick the pointer towards a slice and let go to pick it (hold and release); let
//! go without aiming at one (a tap) and it stays open for a click on a slice (click-click). Every slice is also a button with its name: press
//! its number 1–8, move with Tab and press Enter; Esc closes. The entries of every ring can be
//! changed in Preferences ▸ Radial Menus (saved by action id).

use egui::{Pos2, Vec2};

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode, Workspace};

pub struct Radial {
    pub center: Pos2,
    /// The slice the pointer points at, if it moved far enough from the centre.
    hover: Option<usize>,
    /// Focus the first slice when it opens.
    focus_first: bool,
    /// Which ring of actions it shows (chosen where it was opened).
    pub ring: Ring,
    /// Where the pointer was when it opened. Slices are aimed at from here (a flick towards a
    /// slice), so a ring moved in from the window's edge still starts with nothing aimed at.
    origin: Pos2,
    /// The keys held when it opened. Releasing them while a slice is aimed at picks it (hold and
    /// release); releasing them with none aimed at leaves the menu open for a click (click-click).
    held: Vec<egui::Key>,
}

/// Radius of the ring of slices, in points.
const RING: f32 = 110.0;
/// Most slices in a ring.
pub const SLOTS: usize = 8;

/// The rings of actions: one per place the menu opens in, and in the view one per kind of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ring {
    /// The view, adding objects.
    Objects,
    /// The view, editing points, edges or polygons.
    Components,
    /// The view while sculpting.
    Sculpt,
    /// Any other workspace.
    General,
    /// The time bar and the Animation panel.
    Timeline,
    /// A node editor (Scene, Attribute or Material Nodes).
    Nodes,
}

impl Ring {
    pub const ALL: [Ring; 6] = [Ring::Objects, Ring::Components, Ring::Sculpt, Ring::General, Ring::Timeline, Ring::Nodes];

    pub fn label(self) -> String {
        match self {
            Ring::Objects => tl!("View: objects"),
            Ring::Components => tl!("View: points, edges and polygons"),
            Ring::Sculpt => tl!("View: sculpting"),
            Ring::General => tl!("Other workspaces"),
            Ring::Timeline => tl!("Timeline"),
            Ring::Nodes => tl!("Node editors"),
        }
    }
    /// The key it is saved under in the preferences.
    pub fn key(self) -> &'static str {
        match self {
            Ring::Objects => "objects",
            Ring::Components => "components",
            Ring::Sculpt => "sculpt",
            Ring::General => "general",
            Ring::Timeline => "timeline",
            Ring::Nodes => "nodes",
        }
    }

    /// The actions a ring starts with (and goes back to when its entries are reset).
    pub fn defaults(self) -> Vec<Action> {
        use crate::anim_ui::AnimAction;
        use modelcraft_engine::sculpt::BrushKind::*;
        match self {
            Ring::Sculpt => [Draw, Clay, Smooth, Inflate, Grab, Pinch, Flatten, Crease].into_iter().map(Action::Brush).collect(),
            Ring::Objects => {
                let mut v: Vec<Action> = ["cube", "sphere", "cylinder", "torus", "plane", "cone"].into_iter().map(Action::AddPrimitive).collect();
                v.extend([Action::AddCage, Action::AddGroup]);
                v
            }
            Ring::Components => {
                vec![Action::Extrude, Action::Inset, Action::Bevel, Action::LoopCut, Action::Merge, Action::Bridge, Action::FillHole, Action::Subdivide]
            }
            Ring::General => vec![
                Action::Workspace(Workspace::Model),
                Action::Workspace(Workspace::Sculpt),
                Action::Frame,
                Action::ToggleQuad,
                Action::Undo,
                Action::Redo,
                Action::Palette,
                Action::RenderView,
            ],
            Ring::Timeline => [
                AnimAction::PlayPause,
                AnimAction::KeyTransform,
                AnimAction::NextKey,
                AnimAction::LastFrame,
                AnimAction::DeleteKeys,
                AnimAction::AutoKey,
                AnimAction::PrevKey,
                AnimAction::FirstFrame,
            ]
            .map(Action::Anim)
            .to_vec(),
            Ring::Nodes => {
                use crate::node_editor::NodeCommand as N;
                [N::AddNode, N::Duplicate, N::Copy, N::Paste, N::Delete, N::Group, N::SelectAll, N::FrameAll].map(Action::NodeEdit).to_vec()
            }
        }
    }
}

/// The node-editor edits that are actions (palette, radial slices, shortcuts).
pub const NODE_COMMANDS: [crate::node_editor::NodeCommand; 25] = {
    use crate::node_editor::{Arrange as A, NodeCommand as N};
    [
        N::AddNode,
        N::Delete,
        N::Duplicate,
        N::Copy,
        N::Cut,
        N::Paste,
        N::SelectAll,
        N::FrameAll,
        N::FrameSelection,
        N::Group,
        N::ToggleInspector,
        N::TogglePreviews,
        N::ToggleSnap,
        N::ToggleMinimap,
        N::Tidy,
        N::Find,
        N::Arrange(A::Left),
        N::Arrange(A::Right),
        N::Arrange(A::Top),
        N::Arrange(A::Bottom),
        N::Arrange(A::CentresAcross),
        N::Arrange(A::CentresDown),
        N::Arrange(A::DistributeAcross),
        N::Arrange(A::DistributeDown),
        N::Mute,
    ]
};

/// The name of a node-editor edit as an action.
pub fn node_label(c: crate::node_editor::NodeCommand) -> String {
    use crate::node_editor::NodeCommand as N;
    match c {
        N::AddNode => tl!("Add Node…"),
        N::Delete => tl!("Delete Nodes"),
        N::Duplicate => tl!("Duplicate Nodes"),
        N::Copy => tl!("Copy Nodes"),
        N::Cut => tl!("Cut Nodes"),
        N::Paste => tl!("Paste Nodes"),
        N::SelectAll => tl!("Select All Nodes"),
        N::FrameAll => tl!("Frame All Nodes"),
        N::FrameSelection => tl!("Frame Selection"),
        N::Group => tl!("Group Nodes"),
        N::ToggleInspector => tl!("Node Inspector"),
        N::TogglePreviews => tl!("Node Previews"),
        N::ToggleSnap => tl!("Snap Nodes to Grid"),
        N::ToggleMinimap => tl!("Node Overview"),
        N::Tidy => tl!("Tidy Nodes"),
        N::Find => tl!("Find Nodes…"),
        N::Mute => tl!("Mute Nodes"),
        N::Arrange(a) => {
            use crate::node_editor::Arrange as A;
            match a {
                A::Left => tl!("Align Left"),
                A::Right => tl!("Align Right"),
                A::Top => tl!("Align Top"),
                A::Bottom => tl!("Align Bottom"),
                A::CentresAcross => tl!("Align Centres Across"),
                A::CentresDown => tl!("Align Centres Down"),
                A::DistributeAcross => tl!("Distribute Across"),
                A::DistributeDown => tl!("Distribute Down"),
            }
        }
    }
}

/// The stable id of a node-editor edit.
pub fn node_id(c: crate::node_editor::NodeCommand) -> &'static str {
    use crate::node_editor::NodeCommand as N;
    match c {
        N::AddNode => "nodes.add",
        N::Delete => "nodes.delete",
        N::Duplicate => "nodes.duplicate",
        N::Copy => "nodes.copy",
        N::Cut => "nodes.cut",
        N::Paste => "nodes.paste",
        N::SelectAll => "nodes.select_all",
        N::FrameAll => "nodes.frame_all",
        N::FrameSelection => "nodes.frame_selection",
        N::Group => "nodes.group",
        N::ToggleInspector => "nodes.inspector",
        N::TogglePreviews => "nodes.previews",
        N::ToggleSnap => "nodes.snap",
        N::ToggleMinimap => "nodes.overview",
        N::Tidy => "nodes.tidy",
        N::Find => "nodes.find",
        N::Mute => "nodes.mute",
        N::Arrange(a) => {
            use crate::node_editor::Arrange as A;
            match a {
                A::Left => "nodes.align_left",
                A::Right => "nodes.align_right",
                A::Top => "nodes.align_top",
                A::Bottom => "nodes.align_bottom",
                A::CentresAcross => "nodes.align_centres_across",
                A::CentresDown => "nodes.align_centres_down",
                A::DistributeAcross => "nodes.distribute_across",
                A::DistributeDown => "nodes.distribute_down",
            }
        }
    }
}

/// The user's own entries per ring (Preferences ▸ Radial Menus), by action id; a ring without
/// entries uses its defaults.
pub type Custom = std::collections::BTreeMap<String, Vec<String>>;

/// Keep only rings that exist and ids of actions that exist, at most [`SLOTS`] per ring.
pub fn cleaned(c: &Custom) -> Custom {
    Ring::ALL
        .iter()
        .filter_map(|r| {
            let ids: Vec<String> = c.get(r.key())?.iter().filter(|id| crate::shelf::action(id).is_some()).take(SLOTS).cloned().collect();
            (!ids.is_empty()).then(|| (r.key().to_string(), ids))
        })
        .collect()
}

/// The actions of a ring: the user's entries, or the defaults.
pub fn ring_items(app: &ModelApp, ring: Ring) -> Vec<Action> {
    match app.radial_custom.get(ring.key()) {
        Some(ids) if !ids.is_empty() => ids.iter().filter_map(|id| crate::shelf::action(id)).take(SLOTS).collect(),
        _ => ring.defaults(),
    }
}

/// The ring for the view in the current workspace and mode.
pub fn view_ring(app: &ModelApp) -> Ring {
    match (app.workspace, app.mode) {
        (Workspace::Sculpt, _) => Ring::Sculpt,
        (ws, SelectMode::Object) if ws.models() => Ring::Objects,
        (ws, _) if ws.models() => Ring::Components,
        _ => Ring::General,
    }
}

/// The actions of the open menu (or, closed, of the view's ring), at most eight, clockwise from
/// the top.
pub fn items(app: &ModelApp) -> Vec<Action> {
    let ring = app.radial.as_ref().map(|r| r.ring).unwrap_or_else(|| view_ring(app));
    ring_items(app, ring)
}

/// Whether `ring` carries the four selection modes (the view's rings for objects and components).
pub fn has_modes(ring: Ring) -> bool {
    matches!(ring, Ring::Objects | Ring::Components)
}

/// The four modes as small radio buttons in a square around `center`, the current one checked;
/// the mode picked this frame, if any.
fn mode_buttons(app: &ModelApp, ui: &mut egui::Ui, center: Pos2) -> Option<Action> {
    use craft_ui::contract::{Props as _, Show as _};
    const SIDE: f32 = 26.0;
    let mut picked = None;
    for (k, (m, a, icon)) in crate::tool_rail::MODES.iter().enumerate() {
        let off = Vec2::new(if k % 2 == 0 { -0.5 } else { 0.5 }, if k < 2 { -0.5 } else { 0.5 }) * (SIDE + 4.0);
        let rect = egui::Rect::from_center_size(center + off, Vec2::splat(SIDE));
        let on = app.mode == *m;
        let name = crate::tool_rail::mode_name(*m);
        let spec = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(icon));
        let out = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                craft_ui::buttons::IconButton::new(spec)
                    .label(name.clone())
                    .tooltip(crate::tool_rail::with_key(app, a.label(), *a))
                    .selected(on)
                    .id_salt(("radial-mode", k))
                    .show(ui)
            })
            .inner;
        ui.ctx().accesskit_node_builder(out.response.id, |n| {
            n.set_role(egui::accesskit::Role::MenuItemRadio);
            n.set_label(name.clone());
            n.set_toggled(if on { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False });
        });
        if out.clicked() {
            picked = Some(*a);
        }
    }
    picked
}

/// Places other than the view that have their own ring. Each records where it is drawn every
/// frame ([`note_zone`]); the menu opens with that ring when the pointer (or the keyboard focus)
/// is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Timeline,
}

fn zone_id(z: Zone) -> egui::Id {
    egui::Id::unique(("radial-zone", z))
}

/// Record that `z` is drawn in `rect` this frame.
pub fn note_zone(ctx: &egui::Context, z: Zone, rect: egui::Rect) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let e: &mut Vec<(egui::Rect, u64)> = d.get_temp_mut_or_default(zone_id(z));
        if e.first().is_none_or(|(_, f)| *f != frame) {
            e.clear();
        }
        e.push((rect, frame));
    });
}

/// The zone at `p`, among those drawn in the last frame or this one.
fn zone_at(ctx: &egui::Context, p: Pos2) -> Option<Zone> {
    let frame = ctx.cumulative_frame_nr();
    [Zone::Timeline].into_iter().find(|z| {
        ctx.data(|d| d.get_temp::<Vec<(egui::Rect, u64)>>(zone_id(*z))).is_some_and(|v| v.iter().any(|(r, f)| frame.saturating_sub(*f) <= 1 && r.contains(p)))
    })
}

/// Where slice `i` of `n` sits, clockwise from the top.
pub fn slot(i: usize, n: usize) -> Vec2 {
    let a = std::f32::consts::TAU * i as f32 / n.max(1) as f32 - std::f32::consts::FRAC_PI_2;
    Vec2::new(a.cos(), a.sin()) * RING
}

/// The slice a pointer offset points at, when it is far enough from the centre.
pub fn sector(offset: Vec2, n: usize) -> Option<usize> {
    if n == 0 || !offset.is_finite() || offset.length() < RING * 0.3 {
        return None;
    }
    let a = offset.y.atan2(offset.x) + std::f32::consts::FRAC_PI_2;
    let a = a.rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    Some((((a + step / 2.0) / step) as usize) % n)
}

/// Open around the pointer, or the middle of the window when opened without one. The ring is
/// the timeline's over the time bar or the Animation panel (by the pointer, else by the focused
/// widget), the view's elsewhere.
pub fn open(app: &mut ModelApp, ctx: &egui::Context) {
    let pointer = ctx.pointer_latest_pos();
    let focus = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect.center());
    let center = pointer.or(focus).unwrap_or_else(|| ctx.content_rect().center());
    // A node editor wins when it has the focus, or when the pointer is over a window and the
    // editor last under the pointer is open.
    let over_window = pointer.and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| l.order != egui::Order::Background);
    let nodes = crate::node_editor::has_focus(ctx) || (over_window && crate::node_editor::active_mut(app, ctx).is_some());
    let ring = match pointer.and_then(|p| zone_at(ctx, p)).or_else(|| focus.and_then(|p| zone_at(ctx, p))) {
        _ if nodes => Ring::Nodes,
        Some(Zone::Timeline) => Ring::Timeline,
        None => view_ring(app),
    };
    let held = ctx.input(|i| i.keys_down.iter().copied().collect::<Vec<_>>());
    app.radial = Some(Radial { center, hover: None, focus_first: true, ring, origin: center, held });
    app.status = crate::tlf!("Radial menu ({ring}): release over a slice, or pick with 1–8, Tab and Enter, or a click; Esc closes", ring = ring.label());
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(r) = &app.radial else { return };
    let (center, focus_first, origin, ring) = (r.center, r.focus_first, r.origin, r.ring);
    let actions = items(app);
    let n = actions.len();
    let bounds = ctx.content_rect().shrink(RING + 60.0);
    let center = if bounds.is_positive() { center.clamp(bounds.min, bounds.max) } else { ctx.content_rect().center() };
    let mut chosen: Option<Action> = None;
    let mut close = false;
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            close = true;
        }
        for (k, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8]
            .iter()
            .enumerate()
        {
            if i.key_pressed(*key) {
                chosen = actions.get(k).copied();
            }
        }
    });
    let pointer = ctx.pointer_latest_pos();
    let hover = pointer.and_then(|p| sector(p - origin, n));
    // Hold and release: letting go of the keys that opened it picks the slice aimed at; with none
    // aimed at (a tap, or a hold without a flick) it stays open for a click or a key.
    let released = ctx.input(|i| app.radial.as_ref().is_some_and(|r| !r.held.is_empty() && r.held.iter().all(|k| !i.keys_down.contains(k))));
    if let Some(r) = &mut app.radial {
        r.hover = hover;
        r.focus_first = false;
        if released {
            r.held.clear();
            if let Some(i) = hover {
                chosen = actions.get(i).copied();
            }
        }
    }
    let area = egui::Area::new(egui::Id::unique("radial-menu")).order(egui::Order::Foreground).fixed_pos(center - Vec2::splat(RING + 70.0));
    let resp = area.show(ctx, |ui| {
        let size = Vec2::splat(2.0 * (RING + 70.0));
        let (rect, bg) = ui.allocate_exact_size(size, egui::Sense::click());
        ui.ctx().accesskit_node_builder(bg.id, |b| {
            b.set_role(egui::accesskit::Role::Menu);
            b.set_label(tl!("Radial menu"));
        });
        let painter = ui.painter();
        painter.circle_filled(rect.center(), RING + 52.0, crate::theme::panel_deep().gamma_multiply(0.9));
        painter.circle_stroke(rect.center(), 6.0, egui::Stroke::new(1.5, crate::theme::text_dim()));
        for (i, a) in actions.iter().enumerate() {
            let at = rect.center() + slot(i, n);
            let label = format!("{}  {}", i + 1, a.label());
            let b = egui::Button::new(label).selected(hover == Some(i)).min_size(egui::vec2(96.0, 26.0));
            let r = ui.put(egui::Rect::from_center_size(at, egui::vec2(132.0, 28.0)), b);
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_role(egui::accesskit::Role::MenuItem);
                node.set_label(a.label());
            });
            if focus_first && i == 0 {
                r.request_focus();
            }
            if r.clicked() {
                chosen = Some(*a);
            }
        }
        // The Objects and Components rings carry the four selection modes around the centre.
        if has_modes(ring)
            && let Some(a) = mode_buttons(app, ui, rect.center())
        {
            chosen = Some(a);
        }
        bg
    });
    // A click on the ring (not on a slice) takes the slice the pointer points at.
    if resp.inner.clicked() && chosen.is_none() {
        match hover {
            Some(i) => chosen = actions.get(i).copied(),
            None => close = true,
        }
    }
    if let Some(a) = chosen {
        app.radial = None;
        app.act(ctx, a);
    } else if close {
        app.radial = None;
        app.status = tl!("Radial menu closed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_follow_the_slots() {
        for n in [1, 4, 8] {
            for i in 0..n {
                assert_eq!(sector(slot(i, n), n), Some(i), "slice {i} of {n}");
            }
        }
        assert_eq!(sector(Vec2::new(1.0, 1.0), 8), None, "too close to the centre");
        assert_eq!(sector(Vec2::new(f32::NAN, 0.0), 8), None);
    }
}
