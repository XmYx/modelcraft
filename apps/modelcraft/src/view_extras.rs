//! What a view shows beyond the scene: isolation, hiding, and the safe frames of the render
//! camera.
//!
//! - **Isolate Selection** shows only the selected objects and what is under them in every view
//!   until it is turned off; the scene itself is not changed (nothing to undo), and objects that
//!   are deleted meanwhile simply drop out.
//! - **Hide Selected**, **Hide Unselected** and **Unhide All** change objects' visibility, as one
//!   undo step each.
//! - **Safe Frames** draws the frame a render makes over a view, with the 90 % and 80 % inner
//!   frames, and dims what falls outside. A view shows it while it looks through a camera, unless
//!   its Options menu says otherwise.

use std::collections::HashSet;

use egui::{Color32, Rect, Stroke, Ui};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewAction {
    Isolate,
    HideSelected,
    HideUnselected,
    ShowAll,
}

impl ViewAction {
    pub const ALL: [ViewAction; 4] = [ViewAction::Isolate, ViewAction::HideSelected, ViewAction::HideUnselected, ViewAction::ShowAll];

    pub fn label(self) -> String {
        match self {
            ViewAction::Isolate => tl!("Isolate Selection"),
            ViewAction::HideSelected => tl!("Hide Selected"),
            ViewAction::HideUnselected => tl!("Hide Unselected"),
            ViewAction::ShowAll => tl!("Unhide All"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            ViewAction::Isolate => "view.isolate",
            ViewAction::HideSelected => "view.hide_selected",
            ViewAction::HideUnselected => "view.hide_unselected",
            ViewAction::ShowAll => "view.show_all",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        Some(match self {
            ViewAction::Isolate => "Model: Alt+I",
            ViewAction::HideSelected => "Model: H",
            ViewAction::HideUnselected => "Model: Shift+H",
            ViewAction::ShowAll => "Model: Cmd+Shift+H",
        })
    }
}

/// The isolated objects, when isolation is on.
#[derive(Default)]
pub struct ViewExtras {
    pub isolated: Option<HashSet<ObjectId>>,
}

/// Whether views draw object `id` (isolation only; visibility is the scene's).
pub fn shown(app: &ModelApp, id: ObjectId) -> bool {
    app.view_extras.isolated.as_ref().is_none_or(|s| s.contains(&id))
}

/// `ids` and everything under them.
fn with_descendants(app: &ModelApp, ids: &[ObjectId]) -> HashSet<ObjectId> {
    let mut keep: HashSet<ObjectId> = ids.iter().copied().collect();
    // Parents come before their children in tree order, so one pass suffices.
    for (id, _) in app.doc.scene.tree_order() {
        if app.doc.scene.get(id).and_then(|o| o.parent).is_some_and(|p| keep.contains(&p)) {
            keep.insert(id);
        }
    }
    keep
}

/// Everything above `ids` (bounded by the scene's depth limit).
fn ancestors(app: &ModelApp, ids: &[ObjectId]) -> HashSet<ObjectId> {
    let mut out = HashSet::new();
    for id in ids {
        let mut cur = app.doc.scene.get(*id).and_then(|o| o.parent);
        for _ in 0..256 {
            let Some(c) = cur else { break };
            if !out.insert(c) {
                break;
            }
            cur = app.doc.scene.get(c).and_then(|o| o.parent);
        }
    }
    out
}

pub fn act(app: &mut ModelApp, a: ViewAction) {
    match a {
        ViewAction::Isolate => {
            if app.view_extras.isolated.take().is_some() {
                app.status = tl!("Isolation off: every object is shown");
            } else if app.selection.is_empty() {
                app.status = tl!("Select the objects to isolate first");
            } else {
                let set = with_descendants(app, &app.selection.clone());
                app.status = crate::tlf!("Isolated {count} objects", count = set.len());
                app.view_extras.isolated = Some(set);
            }
        }
        ViewAction::HideSelected | ViewAction::HideUnselected | ViewAction::ShowAll => {
            if a != ViewAction::ShowAll && app.selection.is_empty() {
                app.status = tl!("Select objects first");
                return;
            }
            let sel = app.selection.clone();
            let keep = match a {
                ViewAction::HideUnselected => {
                    let mut k = with_descendants(app, &sel);
                    k.extend(ancestors(app, &sel));
                    k
                }
                _ => HashSet::new(),
            };
            let scene = &app.doc.scene;
            let changes: Vec<(ObjectId, bool)> = scene
                .tree_order()
                .into_iter()
                .filter_map(|(id, _)| {
                    let o = scene.get(id)?;
                    let want = match a {
                        ViewAction::HideSelected => o.visible && !sel.contains(&id),
                        ViewAction::HideUnselected => keep.contains(&id),
                        _ => true,
                    };
                    (want != o.visible).then_some((id, want))
                })
                .collect();
            if changes.is_empty() {
                app.status = tl!("Nothing to change");
                return;
            }
            let commands = changes.into_iter().map(|(id, visible)| Command::SetVisible { id, visible }).collect();
            app.run(Command::Batch { label: Some(a.label()), commands });
        }
    }
}

/// The View menu's entries.
pub fn menu(app: &mut ModelApp, ui: &mut Ui) {
    for a in ViewAction::ALL {
        let action = crate::actions::Action::ViewExtra(a);
        let on = a == ViewAction::Isolate && app.view_extras.isolated.is_some();
        let b = egui::Button::selectable(on, action.label()).shortcut_text(action.shortcut_text(app));
        if ui.add(b).clicked() {
            act(app, a);
            ui.close();
        }
    }
}

/// Whether view `i` draws safe frames.
pub fn safe_frames_of(app: &ModelApp, i: usize) -> bool {
    app.views.get(i).and_then(|v| v.options.safe_frames).unwrap_or_else(|| app.stage.looking_through(i).is_some())
}

/// The render frame inside a view of `rect`: the full height, as wide as the render's aspect
/// (the view's vertical angle is the camera's, so this is where the picture's edges fall).
pub fn gate(rect: Rect, aspect: f32) -> Rect {
    let aspect = if aspect.is_finite() { aspect.clamp(0.05, 20.0) } else { 1.0 };
    Rect::from_center_size(rect.center(), egui::vec2(rect.height() * aspect, rect.height()))
}

/// Draw view `i`'s safe frames over `rect`.
pub fn overlay(app: &ModelApp, ui: &Ui, i: usize, rect: Rect) {
    if !safe_frames_of(app, i) {
        return;
    }
    let aspect = app.render_view.width.max(1) as f32 / app.render_view.height.max(1) as f32;
    let g = gate(rect, aspect);
    let p = ui.painter().with_clip_rect(rect);
    let shade = Color32::from_black_alpha(120);
    // Dim the parts of the view a render leaves out.
    if g.left() > rect.left() {
        p.rect_filled(Rect::from_min_max(rect.min, egui::pos2(g.left(), rect.bottom())), 0.0, shade);
        p.rect_filled(Rect::from_min_max(egui::pos2(g.right(), rect.top()), rect.max), 0.0, shade);
    }
    p.rect_stroke(g, 0.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
    for f in [0.9, 0.8] {
        let inner = Rect::from_center_size(g.center(), g.size() * f);
        p.rect_stroke(inner, 0.0, Stroke::new(1.0, Color32::from_white_alpha(90)), egui::StrokeKind::Inside);
    }
}
