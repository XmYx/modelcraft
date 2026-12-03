//! Keyboard shortcuts through craft-keymap: the catalog comes from the action table, user
//! overrides live in the preferences, the suite's Keyboard Shortcuts dialog edits them, and one
//! dispatcher per frame runs them. Workspace-only keys use the `Model` / `Sculpt` / `Paint`
//! contexts.

use craft_keymap::{Active, Bindable, Binding, CommandRef, Keymap, Platform, Scope, Scopes};

use crate::actions::{self, Action};
use crate::app::{ModelApp, Workspace};

pub const CONTEXTS: [&str; 3] = ["Model", "Sculpt", "Paint"];

pub fn context(ws: Workspace) -> &'static str {
    match ws {
        // The workspaces that edit the scene share the Model shortcuts.
        Workspace::Model | Workspace::Uv | Workspace::Animate | Workspace::Groom => "Model",
        Workspace::Sculpt => "Sculpt",
        Workspace::Paint => "Paint",
    }
}

pub fn catalog() -> Vec<Bindable> {
    actions::all()
        .into_iter()
        .map(|a| {
            let mut b = Bindable::new(a.id().as_str(), a.label(), Scope::app()).with_path(vec![a.menu().to_string(), a.label()]);
            if let Some(Ok(binding)) = a.default_binding().map(Binding::parse) {
                b = b.with_default(binding);
            }
            b
        })
        .collect()
}

pub fn keymap(overrides: craft_keymap::Overrides) -> Keymap {
    let scopes = CONTEXTS.iter().fold(Scopes::new(), |s, c| s.with_context(c));
    Keymap::new(catalog(), scopes, Platform::current()).with_overrides(overrides)
}

pub fn action_of(cmd: &CommandRef) -> Option<Action> {
    actions::all().into_iter().find(|a| a.id() == cmd.id)
}

/// The first binding of an action, as this platform writes it ("Ctrl+S", "⌘S").
pub fn shortcut_text(app: &ModelApp, a: Action) -> String {
    let bindings = app.keymap.bindings(&CommandRef::from(a.id().as_str()));
    // Prefer a binding that works in the current workspace.
    let ctx = context(app.workspace);
    let pick = bindings
        .iter()
        .find(|b| b.to_string().starts_with(&format!("{ctx}: ")))
        .or_else(|| bindings.iter().find(|b| !CONTEXTS.iter().any(|c| b.to_string().starts_with(&format!("{c}: ")))));
    pick.map(|b| {
        let t = b.trigger.display(Platform::current());
        t.split_once(": ").map(|(_, k)| k.to_string()).unwrap_or(t)
    })
    .unwrap_or_default()
}

/// Run this frame's shortcuts.
pub fn dispatch(app: &mut ModelApp, ctx: &egui::Context) -> Vec<Action> {
    // For egui any focused widget "wants the keyboard" (`egui_wants_keyboard_input`): the
    // viewport after a click, a canvas, a ruler, a button. Treating that as typing switched off
    // Undo, Redo and Select All whenever anything but empty space had focus. Only a focused text
    // field (a DragValue being edited is one) is typing.
    let typing = ctx.text_edit_focused();
    let focused = ctx.memory(|m| m.focused());
    let on_viewport = focused.is_some_and(|f| (0..4usize).any(|i| f == egui::Id::unique(("viewport", i))));
    // A focused control that is not text (a button, a combo box, a ruler) keeps the keys it uses
    // itself: Space and Enter press it, the arrows move in it, Escape closes it, Delete clears it.
    // Chords with a command key, function keys and the letter tool keys still run.
    let control = focused.is_some() && !typing && !on_viewport;
    // A focused node editor answers its own copy, cut, paste, duplicate and select-all chords.
    let in_nodes = crate::node_editor::has_focus(ctx);
    // The workspace contexts hold the single-letter tool and brush keys ("Model: E", "Sculpt: D").
    // craft-keymap lets a binding in an active context fire even while typing, so while a text
    // field has focus no context is active: those letters go to the field.
    let contexts = [context(app.workspace)];
    let active = Active { panel: None, contexts: if typing { &[] } else { &contexts }, typing };
    let keymap = &app.keymap;
    let dispatcher = &mut app.dispatcher;
    // A plain Escape in a text field cancels the edit there; it must not also clear the selection
    // (which empties Properties under the field being edited). egui drops the focus on Escape
    // before the frame starts, so the field is the one that had it at the end of the last frame.
    let typed_before = ctx.data(|d| d.get_temp::<egui::Id>(text_focus_id())).is_some_and(|id| ctx.memory(|m| m.had_focus_last_frame(id)));
    let escape = |c: &craft_keymap::Chord| c.is_plain() && c.key == craft_keymap::Key::Escape;
    let hits = ctx.input_mut(|i| {
        dispatcher.dispatch_filtered(i, keymap, &active, |hit| {
            !(control && widget_key(&hit.trigger.chord))
                && !((typing || typed_before) && escape(&hit.trigger.chord))
                && !(in_nodes && node_editor_key(&hit.trigger.chord))
        })
    });
    hits.iter().filter_map(|h| action_of(&h.command)).collect()
}

fn text_focus_id() -> egui::Id {
    egui::Id::unique("modelcraft-text-focus")
}

/// Remember the text field that has the focus at the end of this frame (see [`dispatch`]).
pub fn end_frame(ctx: &egui::Context) {
    let focused = ctx.memory(|m| m.focused()).filter(|_| ctx.text_edit_focused());
    ctx.data_mut(|d| match focused {
        Some(id) => {
            d.insert_temp(text_focus_id(), id);
        }
        None => {
            d.remove::<egui::Id>(text_focus_id());
        }
    });
}

/// A plain press of a key that controls use themselves.
/// The chords a focused node editor keeps: Ctrl+C, X, V, D, A, Ctrl+G and Ctrl+Shift+G (group,
/// ungroup) and Shift+A.
fn node_editor_key(chord: &craft_keymap::Chord) -> bool {
    use craft_keymap::Key;
    let m = chord.mods;
    (m.cmd && !m.alt && !m.shift && matches!(chord.key, Key::C | Key::X | Key::V | Key::D | Key::A))
        || (m.cmd && !m.alt && chord.key == Key::G)
        || (m.shift && !m.cmd && !m.alt && chord.key == Key::A)
}

fn widget_key(chord: &craft_keymap::Chord) -> bool {
    use craft_keymap::Key;
    chord.is_plain()
        && matches!(
            chord.key,
            Key::Space
                | Key::Enter
                | Key::Escape
                | Key::Tab
                | Key::Delete
                | Key::Backspace
                | Key::Up
                | Key::Down
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
        )
}

/// The suite's Keyboard Shortcuts dialog; saves overrides into the preferences on OK.
pub fn dialog(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(state) = &mut app.shortcuts_state else { return };
    let text = craft_keymap::ui::I18nText { i18n: &crate::i18n::I18N, lang: crate::i18n::current() };
    let outcome = craft_keymap::ui::ShortcutsDialog::new(&mut app.keymap, &text).show(ctx, state);
    if !state.is_open() {
        app.shortcuts_state = None;
    }
    if matches!(outcome, Some(craft_keymap::ui::Outcome::Ok)) {
        let o = app.keymap.overrides().clone();
        if let Some(store) = &mut app.prefs {
            store.update(|p| p.shortcuts = o);
        }
        app.status = tl!("Shortcuts saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_parses_and_has_no_conflict() {
        for a in actions::all() {
            if let Some(t) = a.default_binding() {
                assert!(Binding::parse(t).is_ok(), "{a:?}: {t}");
            }
        }
        // Every variant with a label is in the table (menus, palette and keymap read it).
        for a in
            [Action::SaveIncremental, Action::KeyboardShortcuts, Action::SelectLoop, Action::Bridge, Action::FillHole, Action::Mirror(2), Action::ToggleSnap]
        {
            assert!(actions::all().contains(&a), "{a:?} is missing from actions::all()");
        }
        let ids: std::collections::HashSet<String> = actions::all().into_iter().map(|a| a.id()).collect();
        assert_eq!(ids.len(), actions::all().len(), "action ids are unique");
        let km = keymap(Default::default());
        let model = Active { panel: None, contexts: &["Model"], typing: false };
        let sculpt = Active { panel: None, contexts: &["Sculpt"], typing: false };
        let run = |t: &str, a: &Active| match km.lookup(&craft_keymap::Chord::parse(t).unwrap(), false, a) {
            craft_keymap::Lookup::Run(c) => action_of(&c),
            _ => None,
        };
        assert_eq!(run("W", &model), Some(Action::ToolMove));
        assert_eq!(run("D", &sculpt), Some(Action::Brush(modelcraft_engine::sculpt::BrushKind::Draw)));
        assert_eq!(run("Cmd+S", &model), Some(Action::Save));
        assert_eq!(run("Cmd+Shift+Z", &sculpt), Some(Action::Redo));
    }
}
