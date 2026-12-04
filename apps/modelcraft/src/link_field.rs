//! Object link fields: beside the dropdown that names a field's object, **Pick in the View** (the
//! next click on an object in a view sets the field; Escape cancels) and **Clear**. Both are
//! buttons, so the whole field works from the keyboard; the pick itself is the view's click.
//!
//! A field is named by a key (`"cloner-target-12"`). Starting a pick keeps the key and the
//! field's name in [`Picking`]; the view's click (see `viewport::click`) picks the object under
//! the pointer the way a selection click does, puts it in [`Picking::picked`] and leaves the
//! selection as it was; the field takes it in its next pass and checks it is one of its choices.

use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;

/// A pick in progress, and the object a finished one chose, for the field that asked.
#[derive(Clone, Debug, Default)]
pub struct Picking {
    /// The field picking now: its key and its name (for the status line).
    pub active: Option<(String, String)>,
    /// A finished pick: the field's key and the object chosen.
    pub picked: Option<(String, ObjectId)>,
}

/// Pick in the View and Clear for the link field `key` named `label`, now holding `current`;
/// `choices` are the objects the field accepts. Returns the field's new value when one of them,
/// or a finished pick, changed it.
pub fn actions(app: &mut ModelApp, ui: &mut egui::Ui, key: &str, label: &str, current: Option<ObjectId>, choices: &[ObjectId]) -> Option<Option<ObjectId>> {
    let mut out = None;
    if let Some((k, id)) = app.link_pick.picked.clone()
        && k == key
    {
        app.link_pick.picked = None;
        if choices.contains(&id) {
            out = Some(Some(id)).filter(|v| *v != current);
        } else {
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            app.status = crate::tlf!("{object} cannot be the {field}", object = name, field = label.to_lowercase());
        }
    }
    let picking = app.link_pick.active.as_ref().is_some_and(|(k, _)| k == key);
    let name = crate::tlf!("Pick {field} in the View", field = label);
    let tip = if picking { tl!("Click an object in the view; Escape cancels") } else { name.clone() };
    let r = ui.add(egui::Button::selectable(picking, tl!("Pick"))).on_hover_text(tip);
    crate::panels::set_name(ui, &r, name);
    if r.clicked() {
        if picking {
            cancel(app);
        } else {
            app.link_pick.active = Some((key.to_string(), label.to_string()));
            app.status = crate::tlf!("Click an object in the view to set the {field}; Escape cancels", field = label.to_lowercase());
        }
    }
    let clear = ui.add_enabled(current.is_some(), egui::Button::new(tl!("Clear")));
    crate::panels::set_name(ui, &clear, crate::tlf!("Clear {field}", field = label));
    if clear.clicked() {
        out = Some(None);
    }
    out
}

/// Stops a pick in progress (Escape, or the Pick button again).
pub fn cancel(app: &mut ModelApp) {
    if app.link_pick.active.take().is_some() {
        app.status = tl!("Pick canceled");
    }
}

/// Escape while a pick is on cancels it. Called before the app's own keys; returns whether it used
/// the key.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if app.link_pick.active.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        cancel(app);
        return true;
    }
    false
}

/// The view's click while a pick is on: the object under the pointer (as a selection click finds
/// it) becomes the picked one, and the selection, mode and components stay as they were. Returns
/// whether a pick was on (the click is used either way).
pub fn view_click(app: &mut ModelApp, pick: impl FnOnce(&mut ModelApp)) -> bool {
    let Some((key, label)) = app.link_pick.active.clone() else { return false };
    let (selection, mode, components) = (app.selection.clone(), app.mode, app.components.clone());
    app.mode = crate::app::SelectMode::Object;
    app.selection.clear();
    pick(app);
    let hit = app.selection.first().copied();
    (app.selection, app.mode, app.components) = (selection, mode, components);
    match hit {
        Some(id) => {
            app.link_pick.active = None;
            app.link_pick.picked = Some((key, id));
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            app.status = crate::tlf!("{field}: {object}", field = label, object = name);
        }
        None => app.status = tl!("No object there: click an object, or press Escape to cancel"),
    }
    true
}
