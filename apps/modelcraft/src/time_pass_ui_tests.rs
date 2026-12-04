//! kittest tests of the UI pass's transport (`transport.rs`): one row of playback controls under
//! the view, every button and field driven by keyboard, its on states in the accessibility tree,
//! the button editor, the More menu of a narrow bar, and the bar staying while the Animation
//! panel is open.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::animation::LoopMode;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::{ModelApp, Workspace};
use crate::args::Cli;
use crate::ui_tests::palette;

/// A window wide enough for the whole time bar (the view about 1450 points wide); the narrow
/// tests make their own.
fn wide() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(2000.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

/// A cube keyed at frames 0 and 10, selected, frame 5.
fn keyed_cube() -> Harness<'static, ModelApp> {
    let mut h = wide();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for frame in [0.0, 10.0] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(frame) })));
    }
    h.state_mut().doc.set_frame(5.0);
    // The first curve opens the Animation panel on the next frame; start with it closed.
    h.run();
    h.state_mut().anim.open = false;
    h.run();
    h
}

/// Focus the control and press `key`. It steps frames rather than running to rest, since a
/// playing timeline never rests.
fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.step();
    h.key_press(key);
    h.step();
    h.step();
}

/// Makes the bar's control named `name` reachable: on a bar too narrow for it, it is in the
/// More menu, which this opens by keyboard. Returns whether it opened the menu.
pub(crate) fn reveal(h: &mut Harness<'static, ModelApp>, name: &str) -> bool {
    if h.query_all_by_label(name).next().is_some() {
        return false;
    }
    h.get_by_role_and_label(Role::Button, "More time controls").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    true
}

fn frame(h: &Harness<'static, ModelApp>) -> f64 {
    h.state().doc.scene.anim.frame
}

/// Whether the button named `name` is in its on state.
fn on(h: &Harness<'static, ModelApp>, name: &str) -> bool {
    let node = h.get_by_role_and_label(Role::Button, name);
    let node = node.accesskit_node();
    node.toggled() == Some(Toggled::True) || node.is_selected() == Some(true)
}

#[test]
fn every_transport_button_moves_the_frame_by_keyboard() {
    let mut h = keyed_cube();
    let (start, end) = (h.state().doc.scene.anim.time.start, h.state().doc.scene.anim.time.end);
    press(&mut h, Role::Button, "Next Frame", Key::Enter);
    assert_eq!(frame(&h), 6.0);
    press(&mut h, Role::Button, "Previous Frame", Key::Space);
    assert_eq!(frame(&h), 5.0);
    press(&mut h, Role::Button, "Next Key", Key::Enter);
    assert_eq!(frame(&h), 10.0);
    press(&mut h, Role::Button, "Previous Key", Key::Enter);
    assert_eq!(frame(&h), 0.0);
    press(&mut h, Role::Button, "Go to End", Key::Enter);
    assert_eq!(frame(&h), end);
    press(&mut h, Role::Button, "Go to Start", Key::Enter);
    assert_eq!(frame(&h), start);
    // Play turns into Pause, shown on; Pause stops.
    assert!(!on(&h, "Play"));
    press(&mut h, Role::Button, "Play", Key::Enter);
    assert!(h.state().anim.playback.playing);
    assert!(on(&h, "Pause"), "the playing button reads as on");
    assert!(h.query_by_label("Play").is_none(), "one play button, now named Pause");
    press(&mut h, Role::Button, "Pause", Key::Enter);
    assert!(!h.state().anim.playback.playing);
}

#[test]
fn loop_and_the_playback_mode_are_switched_by_keyboard() {
    let mut h = keyed_cube();
    assert_eq!(h.state().anim.playback.mode, LoopMode::Loop);
    assert!(on(&h, "Loop Playback"), "Loop is on while the mode is not Play Once");
    press(&mut h, Role::Button, "Loop Playback", Key::Enter);
    assert_eq!(h.state().anim.playback.mode, LoopMode::Once);
    assert!(!on(&h, "Loop Playback"));
    // The mode button names the mode and cycles it.
    for (name, next) in [("Play Once, playback mode", LoopMode::Loop), ("Loop, playback mode", LoopMode::PingPong)] {
        reveal(&mut h, name);
        press(&mut h, Role::Button, name, Key::Enter);
        assert_eq!(h.state().anim.playback.mode, next);
    }
    h.key_press(Key::Escape);
    h.run();
    reveal(&mut h, "Back and Forth, playback mode");
    h.get_by_role_and_label(Role::Button, "Back and Forth, playback mode");
    assert!(on(&h, "Loop Playback"));
    // The same commands are in the palette.
    palette(&mut h, "Cycle Playback Mode");
    assert_eq!(h.state().anim.playback.mode, LoopMode::Once);
}

#[test]
fn auto_key_reads_as_a_record_toggle_and_key_transform_keys() {
    let mut h = keyed_cube();
    assert!(!on(&h, "Auto-Key"));
    press(&mut h, Role::Button, "Auto-Key", Key::Enter);
    assert!(h.state().doc.scene.anim.auto_key);
    assert!(on(&h, "Auto-Key"), "recording reads as on, not only as red");
    press(&mut h, Role::Button, "Auto-Key", Key::Space);
    assert!(!h.state().doc.scene.anim.auto_key);
    let id = h.state().selection[0];
    h.state_mut().doc.set_frame(20.0);
    h.run();
    press(&mut h, Role::Button, "Key Transform", Key::Enter);
    assert!(h.state().doc.scene.anim.curve(id, "translate.x").is_some_and(|c| c.key_at(20.0).is_some()));
}

#[test]
fn the_range_and_rate_fields_are_one_undo_step_each() {
    let mut h = keyed_cube();
    let undo = h.state().doc.undo.len();
    for (name, value) in [("Range end", 48.0), ("Range start", 2.0), ("Frames per second", 30.0)] {
        reveal(&mut h, name);
        h.get_by_role_and_label(Role::SpinButton, name).set_value_accesskit(value);
        h.run();
    }
    h.key_press(Key::Escape);
    h.run();
    let t = h.state().doc.scene.anim.time;
    assert_eq!((t.start, t.end, t.fps), (2.0, 48.0, 30.0));
    assert_eq!(h.state().doc.undo.len(), undo + 3);
    h.get_by_role_and_label(Role::SpinButton, "Current frame").set_value_accesskit(12.0);
    h.run();
    assert_eq!(frame(&h), 12.0);
    assert_eq!(h.state().doc.undo.len(), undo + 3, "going to a frame is not an undo step");
}

#[test]
fn the_bar_stays_while_the_animation_panel_is_open_and_is_the_only_transport() {
    let mut h = keyed_cube();
    assert!(!on(&h, "Animation Panel"));
    press(&mut h, Role::Button, "Animation Panel", Key::Enter);
    assert!(h.state().anim.open);
    assert!(on(&h, "Animation Panel"));
    // One of each: the panel has no transport of its own.
    for name in ["Play", "Go to Start", "Next Key", "Loop Playback", "Auto-Key", "Key Transform"] {
        h.get_by_role_and_label(Role::Button, name);
    }
    h.get_by_role_and_label(Role::Slider, "Frame slider");
    h.get_by_role_and_label(Role::SpinButton, "Current frame");
    assert!(h.query_by_role_and_label(Role::SpinButton, "Frame").is_none(), "the panel's own frame field is gone");
    // The Animate workspace's strip keeps the tools, not a second transport.
    palette(&mut h, "Animate Workspace");
    assert_eq!(h.state().workspace, Workspace::Animate);
    h.get_by_label("Show Motion Paths");
    h.get_by_label("Pose Library");
    assert!(h.query_by_label("Play / Pause").is_none());
    h.get_by_role_and_label(Role::Button, "Play");
}

#[test]
fn the_button_editor_hides_a_button_by_keyboard_and_keeps_the_choice() {
    let mut h = keyed_cube();
    press(&mut h, Role::Button, "Transport buttons", Key::Enter);
    assert!(egui::Popup::is_any_open(&h.ctx), "Enter opened the button editor");
    press(&mut h, Role::CheckBox, "Next Key", Key::Space);
    assert!(h.state().time_bar.prefs.hidden.iter().any(|id| id == "anim.next_key"));
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(h.query_by_label("Next Key").is_none(), "the hidden button left the row");
    // The others stay, and the choice survives a round trip through the preferences.
    h.get_by_role_and_label(Role::Button, "Previous Key");
    let saved = crate::prefs::Prefs { transport: h.state().time_bar.prefs.clone(), ..Default::default() };
    let back: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    assert!(!back.transport.cleaned().shows(crate::transport::Button::NextKey));
    // Show All Buttons brings it back.
    press(&mut h, Role::Button, "Transport buttons", Key::Enter);
    press(&mut h, Role::Button, "Show All Buttons", Key::Enter);
    h.key_press(Key::Escape);
    h.run();
    h.run();
    h.get_by_role_and_label(Role::Button, "Next Key");
}

#[test]
fn a_narrow_bar_moves_the_range_into_more_and_keeps_the_transport() {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(760.0, 700.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    for _ in 0..4 {
        h.run();
    }
    // The transport, the current frame and Auto-Key stay on the bar.
    for name in ["Play", "Go to End", "Auto-Key"] {
        h.get_by_role_and_label(Role::Button, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Current frame");
    assert!(h.query_by_label("Frames per second").is_none(), "the rate moved into More");
    assert!(h.query_by_label("Range end").is_none(), "the range moved into More");
    press(&mut h, Role::Button, "More time controls", Key::Enter);
    h.get_by_role_and_label(Role::SpinButton, "Frames per second").set_value_accesskit(25.0);
    h.run();
    assert_eq!(h.state().doc.scene.anim.time.fps, 25.0);
}

#[test]
fn the_play_shortcut_and_the_bar_agree() {
    let mut h = keyed_cube();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.step();
    h.step();
    assert!(h.state().anim.playback.playing);
    h.get_by_role_and_label(Role::Button, "Pause");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.step();
    h.run();
    h.get_by_role_and_label(Role::Button, "Play");
}

#[test]
fn play_backwards_and_stop_return_to_where_playback_started() {
    let mut h = keyed_cube();
    assert!(!on(&h, "Play Backwards"));
    press(&mut h, Role::Button, "Play Backwards", Key::Enter);
    let p = h.state().anim.playback;
    assert!(p.playing && p.backwards());
    assert!(on(&h, "Play Backwards"), "playing backwards reads as on");
    assert!(!on(&h, "Play"), "Play stays off and would play forwards");
    // Wherever the playhead went, Stop goes back to frame 5; Pause would leave it.
    h.state_mut().doc.set_frame(2.0);
    press(&mut h, Role::Button, "Stop Playback", Key::Enter);
    assert!(!h.state().anim.playback.playing);
    assert_eq!(frame(&h), 5.0);
    press(&mut h, Role::Button, "Play", Key::Enter);
    assert!(!h.state().anim.playback.backwards(), "Play always plays forwards");
    h.state_mut().doc.set_frame(9.0);
    press(&mut h, Role::Button, "Pause", Key::Enter);
    // Playback may have moved on a frame or two before the press; Pause keeps it there.
    let paused = frame(&h);
    assert!(paused >= 9.0, "Pause does not go back to where playback started: {paused}");
    h.step();
    h.step();
    assert_eq!(frame(&h), paused, "Pause leaves the playhead where it is");
    // The palette reaches the same commands (stepping: a playing timeline never rests).
    for (text, playing) in [("Play Backwards", true), ("Stop Playback", false)] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        h.step();
        h.event(egui::Event::Text(text.to_string()));
        h.step();
        h.key_press(Key::Enter);
        h.step();
        h.step();
        assert_eq!(h.state().anim.playback.playing, playing, "{text}");
    }
    assert!(h.state().anim.playback.backwards());
    assert_eq!(frame(&h), paused, "Stop returns to where this playback started");
}

#[test]
fn speed_and_every_frame_are_set_by_keyboard() {
    let mut h = keyed_cube();
    assert_eq!(h.state().anim.playback.speed(), 1.0);
    let opened = reveal(&mut h, "1×, playback speed");
    press(&mut h, Role::Button, "1×, playback speed", Key::Enter);
    press(&mut h, Role::RadioButton, "2×", Key::Space);
    assert_eq!(h.state().anim.playback.speed(), 2.0);
    h.key_press(Key::Escape);
    h.run();
    if opened {
        h.key_press(Key::Escape);
        h.run();
    }
    palette(&mut h, "Play Slower");
    palette(&mut h, "Play Slower");
    assert_eq!(h.state().anim.playback.speed(), 0.5);
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::Period);
    h.run();
    assert_eq!(h.state().anim.playback.speed(), 1.0, "Alt+Shift+Period plays faster");
    // Every Frame is a toggle with its state in the tree.
    let opened = reveal(&mut h, "Every Frame");
    press(&mut h, Role::Button, "Every Frame", Key::Enter);
    assert!(h.state().anim.playback.every_frame);
    if !opened {
        assert!(on(&h, "Every Frame"));
    }
}

#[test]
fn the_time_reads_as_frames_seconds_or_timecode_and_keeps_its_name() {
    let mut h = keyed_cube();
    use crate::transport::TimeDisplay;
    assert_eq!(h.state().time_bar.prefs.time_display, TimeDisplay::Frames);
    press(&mut h, Role::Button, "Frames, time display", Key::Enter);
    assert_eq!(h.state().time_bar.prefs.time_display, TimeDisplay::Seconds);
    h.get_by_role_and_label(Role::Button, "Seconds, time display");
    palette(&mut h, "Switch Time Display");
    assert_eq!(h.state().time_bar.prefs.time_display, TimeDisplay::Timecode);
    // Whatever it shows, the field is the current frame and takes a frame.
    h.get_by_role_and_label(Role::SpinButton, "Current frame").set_value_accesskit(36.0);
    h.run();
    assert_eq!(frame(&h), 36.0);
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::T);
    h.run();
    assert_eq!(h.state().time_bar.prefs.time_display, TimeDisplay::Frames);
}

/// The marker flag on the slider whose name starts with `prefix`.
fn flag_named(h: &Harness<'static, ModelApp>, prefix: &str) -> String {
    let n = h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(prefix)));
    n.accesskit_node().label().unwrap_or_default()
}

#[test]
fn markers_are_added_moved_edited_and_removed_by_keyboard() {
    let mut h = keyed_cube();
    press(&mut h, Role::Button, "Add Marker", Key::Enter);
    let m = h.state().doc.scene.anim.markers.all()[0].clone();
    assert_eq!(m.frame, 5.0, "at the playhead");
    // The flag is a named node, moved by the arrow keys one undo step at a time.
    let name = flag_named(&h, "Marker Marker 1 at 5 F");
    assert!(name.ends_with("Red"), "its colour is said, not only shown: {name}");
    let undo = h.state().doc.undo.len();
    press(&mut h, Role::Button, &name, Key::ArrowRight);
    assert_eq!(h.state().doc.scene.anim.markers.get(m.id).map(|x| x.frame), Some(6.0));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Enter edits it: name and colour by keyboard, Enter in the name applies.
    let name = flag_named(&h, "Marker Marker 1 at 6 F");
    press(&mut h, Role::Button, &name, Key::Enter);
    assert!(h.state().time_bar.marker_edit.is_some(), "Enter opened Edit Marker");
    h.run();
    press(&mut h, Role::RadioButton, "Green", Key::Space);
    h.get_by_role_and_label(Role::TextInput, "Marker name").focus();
    h.run();
    h.event(egui::Event::Text("Hit".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let edited = h.state().doc.scene.anim.markers.get(m.id).cloned().unwrap();
    assert!(edited.name.contains("Hit"), "{}", edited.name);
    assert_eq!(edited.color, 3, "Green");
    assert!(h.state().time_bar.marker_edit.is_none());
    // Next and Previous Marker move the playhead; Delete on the flag removes it.
    h.state_mut().doc.set_frame(0.0);
    h.run();
    palette(&mut h, "Next Marker");
    assert_eq!(frame(&h), 6.0);
    palette(&mut h, "Previous Marker");
    assert_eq!(frame(&h), 6.0, "no marker before frame 6");
    let name = flag_named(&h, "Marker ");
    press(&mut h, Role::Button, &name, Key::Delete);
    assert!(h.state().doc.scene.anim.markers.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.anim.markers.len(), 1, "one undo brings it back");
}

#[test]
fn the_preview_range_keeps_playback_and_the_ends_within_in_and_out() {
    let mut h = keyed_cube();
    h.state_mut().doc.set_frame(10.0);
    h.run();
    press(&mut h, Role::Button, "Set Range Start Here", Key::Enter);
    h.state_mut().doc.set_frame(30.0);
    h.run();
    press(&mut h, Role::Button, "Set Range End Here", Key::Enter);
    assert_eq!(h.state().doc.scene.anim.preview.map(|p| (p.start, p.end)), Some((10.0, 30.0)));
    let time = h.state().doc.scene.anim.time;
    assert_eq!((time.start, time.end), (0.0, 120.0), "the scene's range is unchanged");
    press(&mut h, Role::Button, "Go to Start", Key::Enter);
    assert_eq!(frame(&h), 10.0);
    press(&mut h, Role::Button, "Go to End", Key::Enter);
    assert_eq!(frame(&h), 30.0);
    // Playback wraps inside the range.
    h.state_mut().anim.playback.play();
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(60));
        h.step();
    }
    assert!((10.0..=30.0).contains(&frame(&h)), "{}", frame(&h));
    h.state_mut().anim.playback.stop();
    // The band's ends are handles that move by keyboard.
    press(&mut h, Role::Button, "Preview range start, frame 10", Key::ArrowRight);
    assert_eq!(h.state().doc.scene.anim.preview.map(|p| p.start), Some(11.0));
    // The switch reads on and turns the range off.
    let opened = reveal(&mut h, "Preview Range");
    assert!(opened || on(&h, "Preview Range"));
    press(&mut h, Role::Button, "Preview Range", Key::Enter);
    assert!(h.state().doc.scene.anim.preview.is_none());
    h.key_press(Key::Escape);
    h.run();
    palette(&mut h, "Go to End");
    assert_eq!(frame(&h), 120.0);
}

#[test]
fn the_animation_panel_is_a_dock_pane_that_follows_its_toggle() {
    use crate::app::PanelId;
    let mut h = keyed_cube();
    let ws = h.state().workspace;
    assert!(!h.state().layouts.shown(ws, PanelId::Animation));
    press(&mut h, Role::Button, "Animation Panel", Key::Enter);
    h.run();
    assert!(h.state().layouts.shown(ws, PanelId::Animation), "docked under the view");
    h.get_by_role_and_label(Role::Button, "Panel options: Animation");
    // Hiding the pane from its options menu turns the toggle off.
    press(&mut h, Role::Button, "Panel options: Animation", Key::Enter);
    press(&mut h, Role::Button, "Hide", Key::Enter);
    h.run();
    assert!(!h.state().layouts.shown(ws, PanelId::Animation));
    assert!(!h.state().anim.open);
    assert!(!on(&h, "Animation Panel"));
    // The Animate workspace docks it under the view by default.
    palette(&mut h, "Animate Workspace");
    h.run();
    assert!(h.state().layouts.shown(Workspace::Animate, PanelId::Animation));
    assert!(h.state().anim.open);
}

#[test]
fn the_key_sheet_toolbar_shapes_snaps_and_frames_keys_by_keyboard() {
    use modelcraft_engine::KeyRef;
    use modelcraft_engine::animation::{Interp, Tangent};
    // A window wide enough for the Curve Editor's whole toolbar (narrower, the rest is in More).
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(2400.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for frame in [0.0, 10.0] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(frame) })));
    }
    h.run();
    h.state_mut().anim.open = true;
    h.run();
    h.run();
    // Select the key at frame 10 and make it stepped from the toolbar.
    h.state_mut().anim.selected = vec![KeyRef { id, path: "translate.x".into(), frame: 10.0 }];
    h.run();
    let interp = |h: &Harness<'static, ModelApp>| {
        let c = h.state().doc.scene.anim.curve(id, "translate.x").unwrap();
        c.keys.get(c.key_at(10.0).unwrap()).unwrap().interp
    };
    assert!(!on(&h, "Stepped Keys"));
    press(&mut h, Role::Button, "Stepped Keys", Key::Enter);
    assert_eq!(interp(&h), Interp::Stepped);
    assert!(on(&h, "Stepped Keys"), "the selected key's interpolation reads as on");
    press(&mut h, Role::Button, "Linear Keys", Key::Space);
    assert_eq!(interp(&h), Interp::Linear);
    // Frame All Keys fits the view to the keys; the layers strip and All Objects are toggles.
    press(&mut h, Role::Button, "Frame All Keys", Key::Enter);
    let (a, b) = h.state().anim.zoom.unwrap();
    assert!(a <= 0.0 && (10.0..30.0).contains(&b), "{a} {b}");
    assert!(on(&h, "Animation Layers"));
    press(&mut h, Role::Button, "Animation Layers", Key::Enter);
    assert!(!h.state().anim.layers_open);
    assert!(h.query_by_label("Add Layer").is_none(), "the strip folded away");
    press(&mut h, Role::Button, "Animation Layers", Key::Enter);
    h.get_by_role_and_label(Role::Button, "Add Layer");
    // In the Curve Editor the tangents are toggles too.
    palette(&mut h, "Flat Tangents");
    let c = h.state().doc.scene.anim.curve(id, "translate.x").unwrap().clone();
    assert_eq!(c.keys.get(c.key_at(10.0).unwrap()).unwrap().tangent, Tangent::Flat);
    press(&mut h, Role::Button, "Curve Editor", Key::Enter);
    assert!(on(&h, "Flat Tangents"));
    // Snap Keys to Whole Frames moves an in-between key.
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.y".into(), frame: Some(3.4), value: Some(1.0) })));
    h.state_mut().anim.selected = vec![KeyRef { id, path: "translate.y".into(), frame: 3.4 }];
    h.run();
    palette(&mut h, "Snap Keys to Whole Frames");
    assert!(h.state().doc.scene.anim.curve(id, "translate.y").unwrap().key_at(3.0).is_some());
}

#[test]
fn a_narrow_view_keeps_the_transport_the_time_and_auto_key_inside_it() {
    // About 900 points of view between the docked panels: the marker buttons, the editor and the
    // unit word may leave for More, but nothing always shown is cut off at the view's edge.
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    for _ in 0..4 {
        h.run();
    }
    let edge = h.get_by_role_and_label(Role::Button, "Panel options: Properties").rect().left();
    for name in ["Go to Start", "Play", "Loop Playback", "Auto-Key", "Key Transform", "Animation Panel"] {
        let r = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(r.right() <= edge + 1.0, "{name} ends at {} past the view's edge {edge}", r.right());
    }
    h.get_by_role_and_label(Role::SpinButton, "Current frame");
    // Whatever left the bar is in More, by keyboard.
    if h.query_by_label("Add Marker").is_none() {
        press(&mut h, Role::Button, "More time controls", Key::Enter);
        // A menu row's name carries its shortcut.
        h.get_by_label_contains("Add Marker");
    }
}

#[test]
fn the_buttons_are_big_enough_and_the_slider_gets_the_room() {
    // A 2000-point window leaves the view room for the whole bar.
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(2000.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    for _ in 0..4 {
        h.run();
    }
    for name in ["Go to Start", "Play Backwards", "Play", "Stop Playback", "Next Frame", "Go to End", "Loop Playback"] {
        let r = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(r.width() >= 24.0 && r.height() >= 22.0, "{name} is {} by {}", r.width(), r.height());
    }
    // The range sits at the slider's ends, and the slider takes the rest of the row.
    let slider = h.get_by_role_and_label(Role::Slider, "Frame slider").rect();
    assert!(slider.width() >= 300.0, "the slider is {} wide", slider.width());
    let start = h.get_by_role_and_label(Role::SpinButton, "Range start").rect();
    let end = h.get_by_role_and_label(Role::SpinButton, "Range end").rect();
    assert!(start.right() <= slider.left() + 1.0 && end.left() >= slider.right() - 1.0, "{start:?} {slider:?} {end:?}");
    // Preview Range is an icon toggle named by its command.
    assert!(!on(&h, "Preview Range"));
    press(&mut h, Role::Button, "Preview Range", Key::Enter);
    assert!(h.state().doc.scene.anim.preview.is_some());
    assert!(on(&h, "Preview Range"));
}

#[test]
fn the_rulers_label_has_its_own_column() {
    let mut h = keyed_cube();
    press(&mut h, Role::Button, "Animation Panel", Key::Enter);
    h.run();
    // The ruler slider starts right of its label; the label is left of the first tick.
    let ruler = h.get_by_role_and_label(Role::Slider, "Current frame").rect();
    let layers = h.get_by_role_and_label(Role::Button, "Add Layer").rect();
    assert!(ruler.left() >= layers.right() + 150.0, "the ruler at {} leaves a label column after the layers strip ending at {}", ruler.left(), layers.right());
}

/// The app in a window of `w` by `h` points, after a few passes.
fn window(w: f32, h: f32) -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(w, h))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    for _ in 0..4 {
        h.run();
    }
    h
}

#[test]
fn the_scene_range_is_on_the_bar_at_a_common_window_and_in_more_when_narrow() {
    // 1600 points: the range at the slider's ends, the slider at least 240 points.
    let h = window(1600.0, 1000.0);
    let slider = h.get_by_role_and_label(Role::Slider, "Frame slider").rect();
    let start = h.get_by_role_and_label(Role::SpinButton, "Range start").rect();
    let end = h.get_by_role_and_label(Role::SpinButton, "Range end").rect();
    assert!(start.right() <= slider.left() + 1.0 && end.left() >= slider.right() - 1.0, "{start:?} {slider:?} {end:?}");
    assert!(slider.width() >= 235.0, "the slider is {} wide", slider.width());
    // Stop keeps its name and role whatever it looks like.
    h.get_by_role_and_label(Role::Button, "Stop Playback");
    // 1000 points: the range is in More, reached by keyboard.
    let mut h = window(1000.0, 760.0);
    assert!(h.query_by_label("Range start").is_none(), "the range left a narrow bar");
    press(&mut h, Role::Button, "More time controls", Key::Enter);
    h.get_by_role_and_label(Role::SpinButton, "Range start");
    h.get_by_role_and_label(Role::SpinButton, "Range end");
}
