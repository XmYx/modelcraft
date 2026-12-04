//! Controls and character sets in the app: Add Control to Joint, Make Character Set from
//! Selection, Key Character Set (Rig menu, palette) and the Character Sets window, which lists
//! the sets with Select, Key and Remove for each.
//!
//! Every button runs a `rig` command, so each is one undo step, saved, scriptable and journaled.
//! The window takes focus when it opens and Esc closes it.

use egui::{Key, RichText};
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, RigCommand};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::rig_ui::RigAction;
use crate::theme;

/// Most sets listed (the rest stay reachable through the command).
const MAX_ROWS: usize = 256;

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// The name "Make Character Set" uses.
    pub name: String,
    pub focus_pending: bool,
    pub had_focus: bool,
}

pub fn toggle(app: &mut ModelApp) {
    let s = &mut app.characters;
    s.open = !s.open;
    s.focus_pending = s.open;
    app.status = if s.open { tl!("Character Sets shown") } else { tl!("Character Sets hidden") };
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.characters;
    if s.open && s.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        s.open = false;
        s.had_focus = false;
        app.status = tl!("Character Sets hidden");
        return true;
    }
    false
}

fn is_joint(app: &ModelApp, id: ObjectId) -> bool {
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Joint { .. }))
}

/// The sets that hold one of the selected objects, by index.
pub(crate) fn sets_of_selection(app: &ModelApp) -> Vec<usize> {
    app.doc.scene.character_sets.iter().enumerate().filter(|(_, s)| s.objects().any(|o| app.selection.contains(&o))).map(|(i, _)| i).collect()
}

/// Make a set from the selection under the typed name, or "Character N".
fn make(app: &mut ModelApp) {
    if app.selection.is_empty() {
        app.status = tl!("Select the controls or objects to key together first");
        return;
    }
    let typed = app.characters.name.trim().to_string();
    let name = if typed.is_empty() {
        (1..=modelcraft_engine::scene::character::MAX_CHARACTER_SETS + 1)
            .map(|i| crate::tlf!("Character {number}", number = i))
            .find(|n| !app.doc.scene.character_sets.iter().any(|s| &s.name == n))
            .unwrap_or_default()
    } else {
        typed
    };
    let objects = app.selection.clone();
    if app.run(Command::Rig(RigCommand::AddCharacterSet { name: name.clone(), objects, paths: Vec::new() })) {
        app.characters.name.clear();
        app.status = crate::tlf!("Character set {name} made from the selection: {summary}", name = name, summary = app.status.clone());
    }
}

fn key(app: &mut ModelApp, index: usize) {
    let name = app.doc.scene.character_sets.get(index).map(|s| s.name.clone()).unwrap_or_default();
    if app.run(Command::Rig(RigCommand::KeyCharacterSet { index, frame: None })) {
        app.status = crate::tlf!("Character set {name} keyed: {summary}", name = name, summary = app.status.clone());
    }
}

pub fn act(app: &mut ModelApp, a: RigAction) {
    match a {
        RigAction::AddControl => {
            let joints: Vec<ObjectId> = app.selection.iter().copied().filter(|id| is_joint(app, *id)).collect();
            if joints.is_empty() {
                app.status = tl!("Select the joints to add controls for");
                return;
            }
            let mut made = Vec::new();
            for joint in joints {
                let before = app.doc.scene.clone();
                // The top joint of a chain also moves; the others only turn.
                let mode = if app.doc.scene.get(joint).and_then(|o| o.parent).is_some_and(|p| is_joint(app, p)) { "rotate" } else { "parent" };
                let cmd = RigCommand::AddControl { joint, shape: "circle".into(), size: None, mode: mode.into(), name: None };
                if !app.run(Command::Rig(cmd)) {
                    break;
                }
                made.extend(app.doc.scene.objects().iter().map(|o| o.id).filter(|id| before.get(*id).is_none()));
            }
            if !made.is_empty() {
                let n = made.len();
                app.selection = made;
                app.status = crate::tlf!("{count} controls added: turn or move them to pose the joints", count = n);
            }
        }
        RigAction::MakeCharacterSet => make(app),
        RigAction::KeyCharacterSet => {
            let sets = sets_of_selection(app);
            if sets.is_empty() {
                app.status = tl!("Select an object of a character set to key the set");
                return;
            }
            for i in sets {
                key(app, i);
            }
        }
        RigAction::CharacterSets => toggle(app),
        _ => {}
    }
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.characters.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "character-sets",
        egui::Window::new(tl!("Character Sets")).id(egui::Id::unique("character-sets")).open(&mut open).default_width(340.0),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "character-sets", egui::Id::unique("character-sets"));
        body(app, ui);
        let layer = ui.layer_id();
        app.characters.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.characters.open = false;
        app.characters.had_focus = false;
    }
}

fn body(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tl!("A character set keys the attributes of several objects together, whatever is selected.")).color(theme::text_dim()).small());
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.characters.name).hint_text(tl!("Set name")).desired_width(170.0));
        set_name(ui, &r, tl!("Set name"));
        if std::mem::take(&mut app.characters.focus_pending) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.button(tl!("Make from Selection")).clicked() || enter {
            make(app);
        }
    });
    ui.separator();
    let rows: Vec<(String, usize, usize)> =
        app.doc.scene.character_sets.iter().take(MAX_ROWS).map(|s| (s.name.clone(), s.members.len(), s.attribute_count())).collect();
    if rows.is_empty() {
        ui.label(RichText::new(tl!("No character sets yet. Select the controls of a character and make one.")).color(theme::text_dim()));
    }
    let mut pick: Option<(usize, u8)> = None;
    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        for (i, (name, objects, attrs)) in rows.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(name.clone());
                ui.label(
                    RichText::new(crate::tlf!("{objects} objects, {count} attributes", objects = *objects, count = *attrs)).color(theme::text_dim()).small(),
                );
                for (n, label) in [
                    (0u8, crate::tlf!("Select {name}", name = name)),
                    (1, crate::tlf!("Key {name}", name = name)),
                    (2, crate::tlf!("Remove {name}", name = name)),
                ] {
                    let short = match n {
                        0 => tl!("Select"),
                        1 => tl!("Key"),
                        _ => tl!("Remove"),
                    };
                    let b = ui.small_button(short);
                    set_name(ui, &b, label);
                    if b.clicked() {
                        pick = Some((i, n));
                    }
                }
            });
        }
    });
    match pick {
        Some((i, 0)) => {
            if let Some(s) = app.doc.scene.character_sets.get(i) {
                app.selection = s.objects().collect();
                app.status = crate::tlf!("{count} objects of {name} selected", count = app.selection.len(), name = s.name.clone());
            }
        }
        Some((i, 1)) => key(app, i),
        Some((i, _)) => {
            let name = app.doc.scene.character_sets.get(i).map(|s| s.name.clone()).unwrap_or_default();
            if app.run(Command::Rig(RigCommand::RemoveCharacterSet { index: i })) {
                app.status = crate::tlf!("Character set {name} removed", name = name);
            }
        }
        None => {}
    }
}
