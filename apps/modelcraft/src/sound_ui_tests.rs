//! The soundtrack in the app: decoding, the waveform columns, the output mixer, and the Animation
//! panel's sound controls driven by the keyboard (no output device is opened in tests).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::sound_ui::{Decoded, Play, decode_bytes, peaks};

/// A 16-bit mono WAV of `seconds` of a 440 Hz tone at `rate`, written by hand.
fn wav(rate: u32, seconds: f32) -> Vec<u8> {
    let n = (rate as f32 * seconds) as u32;
    let data: Vec<u8> = (0..n).flat_map(|i| ((((i as f32 / rate as f32) * 440.0 * std::f32::consts::TAU).sin() * 16000.0) as i16).to_le_bytes()).collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[test]
fn a_wav_decodes_to_one_channel_and_one_waveform_column_per_frame() {
    let d = decode_bytes(&wav(8000, 0.5), Some("wav")).unwrap();
    assert_eq!((d.rate, d.mono.len()), (8000, 4000));
    assert!((d.seconds() - 0.5).abs() < 1e-9);
    let cols = peaks(&d, 24.0);
    assert_eq!(cols.len(), 12, "half a second at 24 frames a second");
    assert!(cols.iter().all(|[lo, hi]| *lo < -0.3 && *hi > 0.3 && *hi <= 1.0));
    assert!(peaks(&d, 0.0).is_empty() && peaks(&d, f64::NAN).is_empty());
    assert!(decode_bytes(b"not a sound", Some("wav")).is_err());
}

#[test]
fn the_mixer_plays_from_the_position_stops_at_a_stepped_frame_and_applies_the_gain() {
    let sound = std::sync::Arc::new(Decoded { rate: 4, mono: vec![0.5, 0.5, -0.5, -0.5, 0.25, 0.25, 0.25, 0.25] });
    let mut p = Play { sound: Some(sound), pos: 0.5, playing: true, stop_at: Some(1.0), gain: 2.0 };
    let mut out = vec![9.0f32; 8];
    p.fill(&mut out, 2, 4);
    // Two output frames of 0.25 s reach the stop at 1.0 s; the rest is silence.
    assert_eq!(out, vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0]);
    assert!(!p.playing);
    let mut quiet = Play::default();
    let mut out = vec![9.0f32; 4];
    quiet.fill(&mut out, 2, 48000);
    assert!(out.iter().all(|s| *s == 0.0));
}

fn harness(path: &std::path::Path) -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    app.sound.silent = true;
    app.anim.open = true;
    crate::sound_ui::link(&mut app, path);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    crate::sound_ui::finish_loading(h.state_mut());
    h.run();
    h.run();
    h
}

/// Open the Animation pane's options menu by keyboard.
fn options_menu(h: &mut Harness<'static, ModelApp>) {
    h.get_by_role_and_label(Role::Button, "Panel options: Animation").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn temp_wav(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-sound-ui-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("tone.wav");
    std::fs::write(&p, bytes).unwrap();
    p
}

#[test]
fn a_linked_sound_shows_its_waveform_and_is_muted_and_removed_by_keyboard() {
    let path = temp_wav("panel", &wav(8000, 1.0));
    let mut h = harness(&path);
    assert!(h.state().status.contains("Sound linked: tone.wav"), "{}", h.state().status);
    h.get_by_label("Sound tone.wav from frame 0, on");
    // Stepping a frame while stopped plays that frame.
    h.state_mut().doc.set_frame(5.0);
    h.run();
    {
        let p = h.state().sound.play.lock().unwrap();
        assert!(p.playing && p.stop_at.is_some(), "a stepped frame plays");
        assert!((p.pos - 5.0 / 24.0).abs() < 1e-9);
    }
    // Mute is the speaker toggle on the Animation pane's toolbar, and in its options menu.
    h.get_by_role_and_label(Role::Button, "Sound").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.sound.as_ref().unwrap().mute);
    h.get_by_label("Sound tone.wav from frame 0, muted");
    options_menu(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Mute Sound");
    h.get_by_role_and_label(Role::SpinButton, "Sound gain").set_value_accesskit(0.5);
    h.run();
    assert_eq!(h.state().doc.scene.anim.sound.as_ref().map(|s| s.gain), Some(0.5));
    h.get_by_role_and_label(Role::Button, "Remove Sound").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.sound.is_none());
    options_menu(&mut h);
    h.get_by_role_and_label(Role::Button, "Add Sound…");
    h.key_press(Key::Escape);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.sound.is_some(), "undo links it again");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn an_unreadable_file_is_reported_and_plays_nothing() {
    let path = temp_wav("bad", b"RIFF nonsense");
    let mut h = harness(&path);
    assert!(h.state().sound.error.is_some());
    assert!(h.query_by_label_contains("cannot be played").is_some());
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetTime { frame: 3.0 })));
    h.run();
    assert!(!h.state().sound.play.lock().unwrap().playing);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
