//! The docked workspace, on the suite's dock (`craft_behavior::dock::Workspace` shown by
//! `craft_ui::patterns::dock::DockArea`): the viewport in the middle as the window's canvas, the
//! panels around it in tab groups and splits that can be dragged, tabbed together, floated and
//! closed. Each workspace (Model, Sculpt, Paint ...) keeps its own arrangement, saved in the
//! preferences. Every move has a keyboard path: the panel's options menu (Dock Left, Dock Right,
//! Tab With …, Float, Hide), the group menu the dock draws, and View ▸ Panels.

use std::sync::Arc;

use craft_behavior::dock::{Action, DockPlacement, DockSide, Layout, Node, Permissions, SplitSize};
use craft_behavior::flow::Axis;
use craft_ui::contract::{Bind, BodyCx, PlainData, SizeLimits, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, GroupAt, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use serde::{Deserialize, Serialize};

use crate::app::{ModelApp, PanelId, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pane {
    Viewport,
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

impl Pane {
    pub fn panel(self) -> Option<PanelId> {
        Some(match self {
            Pane::Viewport => return None,
            Pane::Tree => PanelId::Tree,
            Pane::Properties => PanelId::Properties,
            Pane::Brushes => PanelId::Brushes,
            Pane::Paint => PanelId::Paint,
            Pane::History => PanelId::History,
            Pane::Simulation => PanelId::Simulation,
            Pane::Coordinates => PanelId::Coordinates,
            Pane::Variants => PanelId::Variants,
            Pane::Assets => PanelId::Assets,
            Pane::SceneNodes => PanelId::SceneNodes,
            Pane::AttributeNodes => PanelId::AttributeNodes,
            Pane::MaterialNodes => PanelId::MaterialNodes,
            Pane::Animation => PanelId::Animation,
            Pane::UvEditor => PanelId::UvEditor,
            Pane::RenderView => PanelId::RenderView,
        })
    }
    pub fn of(p: PanelId) -> Pane {
        match p {
            PanelId::Tree => Pane::Tree,
            PanelId::Properties => Pane::Properties,
            PanelId::Brushes => Pane::Brushes,
            PanelId::Paint => Pane::Paint,
            PanelId::History => Pane::History,
            PanelId::Simulation => Pane::Simulation,
            PanelId::Coordinates => Pane::Coordinates,
            PanelId::Variants => Pane::Variants,
            PanelId::Assets => Pane::Assets,
            PanelId::SceneNodes => Pane::SceneNodes,
            PanelId::AttributeNodes => Pane::AttributeNodes,
            PanelId::MaterialNodes => Pane::MaterialNodes,
            PanelId::Animation => Pane::Animation,
            PanelId::UvEditor => Pane::UvEditor,
            PanelId::RenderView => Pane::RenderView,
        }
    }
    pub fn label(self) -> String {
        match self.panel() {
            Some(p) => p.label(),
            None => tl!("Viewport"),
        }
    }
    fn permissions(self) -> Permissions {
        match self {
            // The viewport stays put and is never closed; panels may split it.
            Pane::Viewport => Permissions::PROTECTED.accepts_splits(true),
            _ => Permissions::ALL,
        }
    }
    pub const ALL: [Pane; 16] = [
        Pane::Viewport,
        Pane::Tree,
        Pane::Properties,
        Pane::Brushes,
        Pane::Paint,
        Pane::History,
        Pane::Simulation,
        Pane::Coordinates,
        Pane::Variants,
        Pane::Assets,
        Pane::SceneNodes,
        Pane::AttributeNodes,
        Pane::MaterialNodes,
        Pane::Animation,
        Pane::UvEditor,
        Pane::RenderView,
    ];
}

fn tabs(panels: &[Pane]) -> Node<Pane> {
    Node::tabs(panels.to_vec(), 0)
}

fn split(axis: Axis, size: SplitSize, first: Node<Pane>, second: Node<Pane>) -> Node<Pane> {
    Node::split(axis, size, first, second)
}

/// The stacked arrangement (View ▸ Panels ▸ Tree over Properties Layout, any workspace): the view
/// on the left; on the right the scene tree (the undo history as its tab) over Properties, with
/// Coordinates under them. A preset beside the defaults, which stay as they are.
pub fn stacked_layout() -> Arrangement {
    let attrs = split(Axis::Y, SplitSize::FixedSecond(205.0), tabs(&[Pane::Properties]), tabs(&[Pane::Coordinates]));
    let side = split(Axis::Y, SplitSize::FixedFirst(230.0), tabs(&[Pane::Tree, Pane::History]), attrs);
    Arrangement::new(Layout::new(Some(split(Axis::X, SplitSize::FixedSecond(320.0), tabs(&[Pane::Viewport]), side)), Vec::new()))
}

/// The arrangement a workspace starts with (and View ▸ Reset Panels restores).
pub fn default_layout(ws: Workspace) -> crate::dock::Arrangement {
    crate::dock::Arrangement::new(default_tree(ws))
}

pub type Arrangement = craft_behavior::dock::Workspace<Pane>;

fn default_tree(ws: Workspace) -> Layout<Pane> {
    let viewport = tabs(&[Pane::Viewport]);
    let h = Axis::X;
    let root = match ws {
        Workspace::Model => {
            let left = split(Axis::Y, SplitSize::Ratio(0.62), tabs(&[Pane::Tree]), tabs(&[Pane::History]));
            split(h, SplitSize::FixedFirst(250.0), left, split(h, SplitSize::FixedSecond(300.0), viewport, tabs(&[Pane::Properties])))
        }
        Workspace::Sculpt => {
            // The scene tabbed behind Brushes, so objects can be picked without leaving Sculpt.
            split(
                h,
                SplitSize::FixedFirst(250.0),
                tabs(&[Pane::Brushes, Pane::Tree]),
                split(h, SplitSize::FixedSecond(300.0), viewport, tabs(&[Pane::Properties])),
            )
        }
        Workspace::Paint => {
            // Properties tabbed behind Paint.
            split(
                h,
                SplitSize::FixedFirst(250.0),
                tabs(&[Pane::Tree]),
                split(h, SplitSize::FixedSecond(300.0), viewport, tabs(&[Pane::Paint, Pane::Properties])),
            )
        }
        // UV: the view and the UV Editor side by side, half each, with the scene and Properties
        // tabbed at the far right.
        Workspace::Uv => {
            let middle = split(h, SplitSize::Ratio(0.5), viewport, tabs(&[Pane::UvEditor]));
            split(h, SplitSize::FixedSecond(300.0), middle, tabs(&[Pane::Tree, Pane::Properties]))
        }
        // Animate: Properties (with the key markers) beside the viewport, the scene tabbed with the
        // undo history, and the Animation pane docked under the view.
        Workspace::Animate => split(
            h,
            SplitSize::FixedFirst(250.0),
            tabs(&[Pane::Tree, Pane::History]),
            split(
                h,
                SplitSize::FixedSecond(300.0),
                split(Axis::Y, SplitSize::FixedSecond(280.0), viewport, tabs(&[Pane::Animation])),
                tabs(&[Pane::Properties]),
            ),
        ),
        // Groom: the hair tools live in Properties, so it is wider; the scene on the left.
        Workspace::Groom => {
            split(h, SplitSize::FixedFirst(250.0), tabs(&[Pane::Tree]), split(h, SplitSize::FixedSecond(340.0), viewport, tabs(&[Pane::Properties])))
        }
        // Nodes: the view over the three node editors (tabbed, about half the height), the scene
        // on the left and Properties on the right.
        Workspace::Nodes => {
            let nodes = tabs(&[Pane::SceneNodes, Pane::AttributeNodes, Pane::MaterialNodes]);
            let middle = split(Axis::Y, SplitSize::Ratio(0.5), viewport, nodes);
            split(h, SplitSize::FixedFirst(250.0), tabs(&[Pane::Tree]), split(h, SplitSize::FixedSecond(300.0), middle, tabs(&[Pane::Properties])))
        }
    };
    Layout::new(Some(root), Vec::new())
}

pub const WORKSPACES: [Workspace; 7] =
    [Workspace::Model, Workspace::Sculpt, Workspace::Paint, Workspace::Uv, Workspace::Animate, Workspace::Groom, Workspace::Nodes];

pub(crate) fn key(ws: Workspace) -> &'static str {
    match ws {
        Workspace::Model => "model",
        Workspace::Sculpt => "sculpt",
        Workspace::Paint => "paint",
        Workspace::Uv => "uv",
        Workspace::Animate => "animate",
        Workspace::Groom => "groom",
        Workspace::Nodes => "nodes",
    }
}

/// The arrangements of every workspace, and what the dock area keeps between passes.
#[derive(Clone, Debug)]
pub struct Layouts {
    pub per: [Arrangement; 7],
    raise: Option<Pane>,
    /// The `Arc` the dock shows: kept while the arrangement is the same, so an idle pass reads no
    /// spec.
    shown: Option<(usize, Arc<Arrangement>)>,
}

impl Default for Layouts {
    fn default() -> Self {
        Layouts { per: WORKSPACES.map(default_layout), raise: None, shown: None }
    }
}

fn index(ws: Workspace) -> usize {
    WORKSPACES.iter().position(|w| *w == ws).unwrap_or(0)
}

/// An arrangement read back from the preferences is used only when it is valid, of a version
/// this build reads, and still holds the viewport; anything else (an arrangement saved by the
/// earlier dock, a damaged or hostile one) falls back to the default.
fn usable(w: Arrangement) -> Option<Arrangement> {
    (w.version() <= Arrangement::VERSION && w.validate().is_ok() && w.layout().contains(&Pane::Viewport)).then_some(w)
}

impl Layouts {
    pub fn get(&self, ws: Workspace) -> &Arrangement {
        &self.per[index(ws)]
    }
    pub fn get_mut(&mut self, ws: Workspace) -> &mut Arrangement {
        &mut self.per[index(ws)]
    }
    pub fn shown(&self, ws: Workspace, p: PanelId) -> bool {
        self.get(ws).layout().contains(&Pane::of(p))
    }
    /// The panels shown in a workspace, in [`PanelId::ALL`] order.
    pub fn shown_panels(&self, ws: Workspace) -> Vec<PanelId> {
        PanelId::ALL.iter().copied().filter(|p| self.shown(ws, *p)).collect()
    }
    /// Apply a move; a refused one leaves the layout as it was and says why.
    pub fn apply(&mut self, ws: Workspace, a: Action<Pane>) -> Result<(), String> {
        let mut next = self.get(ws).clone();
        next.apply(a, false, |p| p.permissions()).map_err(|e| format!("{e:?}"))?;
        // Never leave an arrangement without the viewport, whatever the move.
        if !next.layout().contains(&Pane::Viewport) {
            return Err("the viewport stays".into());
        }
        *self.get_mut(ws) = next;
        Ok(())
    }

    /// The `Arc` the dock shows for `ws`: the last one while the arrangement is unchanged.
    fn arc(&mut self, ws: Workspace) -> Arc<Arrangement> {
        let i = index(ws);
        if let Some((at, a)) = &self.shown
            && *at == i
            && **a == self.per[i]
        {
            return Arc::clone(a);
        }
        let a = Arc::new(self.per[i].clone());
        self.shown = Some((i, Arc::clone(&a)));
        a
    }
    pub fn reset(&mut self, ws: Workspace) {
        self.per[index(ws)] = default_layout(ws);
    }
    /// Bring a panel's tab to the front next frame.
    pub fn raise(&mut self, p: Pane) {
        self.raise = Some(p);
    }

    /// For the preferences: one JSON text per workspace.
    pub fn to_saved(&self) -> std::collections::BTreeMap<String, String> {
        WORKSPACES.iter().filter_map(|ws| Some((key(*ws).to_string(), serde_json::to_string(self.get(*ws)).ok()?))).collect()
    }
    pub fn from_saved(saved: &std::collections::BTreeMap<String, String>) -> Layouts {
        let mut l = Layouts::default();
        for ws in WORKSPACES {
            if let Some(text) = saved.get(key(ws)).filter(|t| t.len() < 256 * 1024)
                && let Some(layout) = serde_json::from_str::<Arrangement>(text).ok().and_then(usable)
            {
                l.per[index(ws)] = layout;
            }
        }
        l
    }
}

/// Where a panel options menu can put a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Below,
    TabWith(PanelId),
    Float,
    Hide,
    Show,
}

/// Move a panel by a menu choice (the keyboard alternative to dragging).
pub fn move_panel(app: &mut ModelApp, p: PanelId, m: Move) {
    let ws = app.workspace;
    let pane = Pane::of(p);
    let shown = app.layouts.shown(ws, p);
    let action = match m {
        Move::Left | Move::Right | Move::Below => {
            let side = match m {
                Move::Left => DockSide::Start,
                Move::Right => DockSide::End,
                _ => DockSide::Bottom,
            };
            if shown {
                Action::move_beside(pane, Pane::Viewport, DockPlacement::Split(side))
            } else {
                Action::open_at(pane, Pane::Viewport, DockPlacement::Split(side))
            }
        }
        Move::TabWith(other) => {
            let anchor = Pane::of(other);
            if !app.layouts.shown(ws, other) || other == p {
                app.status = crate::tlf!("{panel} is not shown", panel = other.label());
                return;
            }
            if shown { Action::move_beside(pane, anchor, DockPlacement::tab(None)) } else { Action::open(pane, Some(anchor)) }
        }
        Move::Float => {
            if !shown && let Err(e) = app.layouts.apply(ws, Action::open_at(pane, Pane::Viewport, DockPlacement::Split(DockSide::End))) {
                app.status = e;
                return;
            }
            Action::float(pane, egui::Rect::from_min_size(egui::pos2(320.0, 160.0), egui::vec2(300.0, 420.0)))
        }
        Move::Hide if shown => Action::close(pane),
        Move::Show if !shown => Action::open_at(pane, Pane::Viewport, DockPlacement::Split(DockSide::End)),
        Move::Hide | Move::Show => return,
    };
    match app.layouts.apply(ws, action) {
        Ok(()) => {
            app.layouts.raise(pane);
            app.status = match m {
                Move::Hide => crate::tlf!("{panel} hidden", panel = p.label()),
                _ => crate::tlf!("{panel} moved", panel = p.label()),
            };
        }
        Err(e) => app.status = crate::tlf!("{panel} cannot move there: {error}", panel = p.label(), error = e),
    }
}

/// What the dock reads of the panels: their tab names, in [`Pane::ALL`] order.
#[derive(Clone, Debug, Default, PartialEq, PlainData)]
struct Specs {
    labels: Vec<String>,
}

impl PanelSpecs<Pane> for Specs {
    fn spec(&self, panel: &Pane) -> PanelSpec {
        let label = Pane::ALL.iter().position(|p| p == panel).and_then(|i| self.labels.get(i)).cloned().unwrap_or_default();
        // Every body is ModelCraft's own egui code: the dock runs it with the window's style.
        let min = if *panel == Pane::Viewport { egui::vec2(200.0, 150.0) } else { egui::vec2(160.0, 60.0) };
        let spec = PanelSpec::new(label).limits(SizeLimits::at_least(min)).float_size(egui::vec2(300.0, 420.0)).host_body();
        if *panel == Pane::Viewport { spec.canvas() } else { spec }
    }

    fn permissions(&self, panel: &Pane) -> Permissions {
        panel.permissions()
    }
}

thread_local! {
    /// The specs the dock area reads, kept between passes so their revision moves only when a
    /// label changes (a language switch).
    static SPECS: std::cell::RefCell<Tracked<Specs>> = std::cell::RefCell::new(Tracked::default());
}

struct Panes<'a> {
    app: &'a mut ModelApp,
}

impl DockPanels<Pane> for Panes<'_> {
    fn body(&mut self, panel: &Pane, ui: &mut egui::Ui, _: &mut BodyCx<'_>) {
        let Some(p) = panel.panel() else { return };
        // A node editor, the UV Editor or the Render View fills its pane: the canvas or the picture
        // fits itself, so no scroll area.
        if matches!(p, PanelId::SceneNodes | PanelId::AttributeNodes | PanelId::MaterialNodes | PanelId::UvEditor | PanelId::RenderView) {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                crate::panels::panel_body(self.app, ui, p);
            });
            return;
        }
        // The Animation pane lays out its own rows and scrolls them itself.
        if p == PanelId::Animation {
            crate::anim_ui::pane(self.app, ui);
            return;
        }
        egui::ScrollArea::vertical().id_salt(("panel-scroll", p as u8)).auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| crate::panels::dock_panel(self.app, ui, p));
        });
    }

    /// The shown panel's focus target and options menu, in the group's tab row.
    fn group_header(&mut self, panels: &[Pane], active: usize, ui: &mut egui::Ui, _: &mut BodyCx<'_>) {
        if let Some(p) = panels.get(active).and_then(|p| p.panel()) {
            crate::panels::panel_header(self.app, ui, p);
        }
    }

    /// The viewport, edge to edge in its group, with the time bar over it.
    fn group_view(&mut self, panels: &[Pane], _: usize, ui: &mut egui::Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        let GroupAt::Show(rect) = at else { return None };
        if !panels.contains(&Pane::Viewport) {
            return None;
        }
        // Where a floating window with no saved place opens (`window_places`).
        crate::window_places::note_view(ui.ctx(), rect);
        crate::time_bar::show(self.app, ui);
        egui::Frame::NONE.fill(crate::theme::panel_deep()).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            crate::viewport::show(self.app, ui)
        });
        Some(rect.height())
    }
}

/// Draw the docked workspace into the space left by the bars.
pub fn show(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ws = app.workspace;
    let shown = app.layouts.arc(ws);
    let raise = app.layouts.raise.take();
    let labels: Vec<String> = Pane::ALL.iter().map(|p| p.label()).collect();
    let specs = SPECS.with(|s| {
        let mut s = s.borrow_mut();
        if s.labels != labels {
            s.labels = labels;
        }
        std::mem::take(&mut *s)
    });
    let config = DockConfig::default();
    let output = {
        let mut panes = Panes { app: &mut *app };
        let mut area = DockArea::new("modelcraft-dock", Bind::given(Arc::clone(&shown)), &specs, &mut panes, config);
        if let Some(p) = raise {
            area = area.raise(p);
        }
        area.show(ui)
    };
    SPECS.with(|s| *s.borrow_mut() = specs);
    if let Some(e) = &output.error {
        log::warn!("panel layout: {:?}; restoring the default layout", e.error);
        app.layouts.reset(ws);
        return;
    }
    // A panel body that changed the arrangement this pass wins over the dock's gestures.
    if *app.layouts.get(ws) != *shown {
        return;
    }
    for action in output.actions.into_iter().chain(output.requested) {
        if let Err(e) = app.layouts.apply(ws, action) {
            log::warn!("panel move refused: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layouts_are_valid_and_survive_the_preferences() {
        let l = Layouts::default();
        for ws in WORKSPACES {
            assert!(l.get(ws).validate().is_ok());
            assert!(l.get(ws).layout().contains(&Pane::Viewport));
        }
        assert_eq!(l.shown_panels(Workspace::Model), vec![PanelId::Tree, PanelId::Properties, PanelId::History]);
        let mut changed = l.clone();
        changed.apply(Workspace::Model, Action::move_beside(Pane::History, Pane::Properties, DockPlacement::tab(None))).unwrap();
        let back = Layouts::from_saved(&changed.to_saved());
        assert_eq!(back.get(Workspace::Model), changed.get(Workspace::Model));
        // Hostile or stale saved text falls back to the default.
        let mut bad = std::collections::BTreeMap::new();
        bad.insert("model".to_string(), serde_json::to_string(&Arrangement::new(Layout::new(None, Vec::new()))).unwrap());
        bad.insert("sculpt".to_string(), "not json".to_string());
        let back = Layouts::from_saved(&bad);
        assert_eq!(back.get(Workspace::Model), &default_layout(Workspace::Model), "a layout without the viewport is refused");
        assert_eq!(back.get(Workspace::Sculpt), &default_layout(Workspace::Sculpt));
        // The viewport never closes.
        let mut l = Layouts::default();
        assert!(l.apply(Workspace::Model, Action::close(Pane::Viewport)).is_err());
        // An arrangement saved by the earlier dock (another format) falls back too.
        let mut old = std::collections::BTreeMap::new();
        old.insert("model".to_string(), r#"{"root":{"Tabs":{"panels":["viewport"],"active":0}},"floating":[]}"#.to_string());
        assert_eq!(Layouts::from_saved(&old).get(Workspace::Model), &default_layout(Workspace::Model));
    }
}
