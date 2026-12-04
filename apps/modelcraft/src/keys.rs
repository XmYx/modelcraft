//! Keyboard shortcuts through craft-keymap: the catalog comes from the action table, user
//! overrides live in the preferences, the suite's Keyboard Shortcuts dialog (craft-menu) edits
//! them, and one [`Dispatcher`] per frame runs them with `craft_keymap::Matcher`. Workspace-only
//! keys use the `Model` / `Sculpt` / `Paint` contexts.
//!
//! The craft-ui runtime (`framework.rs`) owns Tab, F6, F10 and Escape while nothing of
//! ModelCraft's has the keyboard; everything else stays in egui's input for this dispatcher.

use craft_keymap::{Active, Binding, CommandDef, CommandRef, Hit, KeyInput, Keymap, Layout, Matcher, Mods, Platform, Press, Scope, Scopes};

use crate::actions::{self, Action};
use crate::app::{ModelApp, Workspace};

pub const CONTEXTS: [&str; 3] = ["Model", "Sculpt", "Paint"];

pub fn context(ws: Workspace) -> &'static str {
    match ws {
        // The workspaces that edit the scene share the Model shortcuts.
        Workspace::Model | Workspace::Uv | Workspace::Animate | Workspace::Groom | Workspace::Nodes => "Model",
        Workspace::Sculpt => "Sculpt",
        Workspace::Paint => "Paint",
    }
}

pub fn catalog() -> Vec<CommandDef> {
    actions::all()
        .into_iter()
        .map(|a| {
            let mut b = CommandDef::new(a.id().as_str(), a.label(), Scope::app()).with_path(vec![a.menu().to_string(), a.label()]);
            if let Some(Ok(binding)) = a.default_binding().map(Binding::parse) {
                b = b.with_default(binding);
            }
            for binding in a.extra_bindings().iter().filter_map(|t| Binding::parse(t).ok()) {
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
    // Escape with a menu or popup open closes that, and nothing else.
    let popup = egui::Popup::is_any_open(ctx);
    let hits = ctx.input_mut(|i| {
        dispatcher.dispatch_filtered(i, keymap, &active, |hit| {
            !(control && widget_key(&hit.trigger.chord))
                && !((typing || typed_before || popup) && escape(&hit.trigger.chord))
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
        // F frames the canvas's selection, not the view's.
        || (chord.is_plain() && chord.key == Key::F)
        // M mutes the focused node.
        || (chord.is_plain() && chord.key == Key::M)
        // Ctrl+F finds nodes on the canvas.
        || (m.cmd && !m.alt && !m.shift && chord.key == Key::F)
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

/// The frame's key presses as the shortcuts they run: egui's key events (and its Copy, Cut and
/// Paste events, as their plain chords) matched one at a time in press order. A press that runs a
/// command is taken out of egui's input with the text it typed; one that runs nothing, or that
/// `accept` declines, stays.
#[derive(Default)]
pub struct Dispatcher {
    matcher: Matcher,
    layout: Layout,
}

impl Dispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn dispatch_filtered(&mut self, input: &mut egui::InputState, keymap: &Keymap, active: &Active<'_>, mut accept: impl FnMut(&Hit) -> bool) -> Vec<Hit> {
        let platform = keymap.platform();
        let now = input.time;
        let held = Mods::from_egui(&input.modifiers, platform);
        if let Some(latin) = input.keyboard_layout_is_latin() {
            self.layout.set_latin(Some(latin));
        }
        let events = std::mem::take(&mut input.events);
        let mut kept = Vec::with_capacity(events.len());
        let mut hits = Vec::new();
        // A press that ran a command also drops the Text event it typed (the next event, when it
        // is text and no command key was held).
        let mut drop_text = false;
        for event in events {
            if drop_text && matches!(event, egui::Event::Text(_)) {
                drop_text = false;
                continue;
            }
            drop_text = false;
            let input_key = match &event {
                egui::Event::Key { pressed: true, .. } => KeyInput::from_egui(&event, platform).map(|mut k| {
                    if let egui::Event::Key { physical_key: Some(physical), .. } = &event {
                        k.latin = input.latin_layout_char(*physical);
                    }
                    k
                }),
                egui::Event::Copy => Some(KeyInput::new(Mods { shift: false, ..Mods::CMD }).with_typed(craft_keymap::Key::C)),
                egui::Event::Cut => Some(KeyInput::new(Mods { shift: false, ..Mods::CMD }).with_typed(craft_keymap::Key::X)),
                egui::Event::Paste(_) => Some(KeyInput::new(Mods { shift: held.shift, ..Mods::CMD }).with_typed(craft_keymap::Key::V)),
                _ => None,
            };
            if let Some(key) = input_key {
                let repeat = matches!(event, egui::Event::Key { repeat: true, .. });
                let press = Press { input: &key, repeat, now, active, outer: &[] };
                if let Some(hit) = self.matcher.press(&self.layout, keymap, &press).filter(&mut accept) {
                    drop_text = !(key.mods.cmd || key.mods.ctrl);
                    hits.push(hit);
                    continue;
                }
            }
            kept.push(event);
        }
        input.events = kept;
        hits
    }
}

/// The suite's Keyboard Shortcuts dialog (craft-menu); saves overrides into the preferences on OK.
pub fn dialog(app: &mut ModelApp, ui: &mut egui::Ui) {
    let Some(state) = &mut app.shortcuts_state else { return };
    let outcome = craft_menu::shortcuts::ShortcutsDialog::new(&mut app.keymap).show(ui, state).outcome;
    if !state.is_open() {
        app.shortcuts_state = None;
    }
    if matches!(outcome, Some(craft_menu::shortcuts::Outcome::Ok)) {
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
            for t in a.extra_bindings() {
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
        // The mode keys and the mode switch work in Model and in Paint.
        let paint = Active { panel: None, contexts: &["Paint"], typing: false };
        assert_eq!(run("4", &model), Some(Action::ModeFace));
        assert_eq!(run("4", &paint), Some(Action::ModeFace));
        assert_eq!(run("`", &model), Some(Action::ToggleComponentMode));
        assert_eq!(run("`", &paint), Some(Action::ToggleComponentMode));
        assert_eq!(run("`", &sculpt), None, "Sculpt has no modes");
    }
}
