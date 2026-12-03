//! Viewport preview capture: cropping, file names, colour conversion, a movie read back by the
//! MP4 demuxer, and the Capture Preview window driven by the keyboard with pictures handed in
//! the way the integration hands in screenshots.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Color32, ColorImage, Key, Modifiers, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::capture::{Movie, Sink, crop, frame_path, to_yuv420};

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-capture-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A picture whose pixel (x, y) has red x and green y.
fn ramp(w: usize, h: usize) -> ColorImage {
    ColorImage::new([w, h], (0..h).flat_map(|y| (0..w).map(move |x| Color32::from_rgb(x as u8, y as u8, 0))).collect())
}

#[test]
fn crop_cuts_the_view_at_the_pixel_scale_and_to_even_sides() {
    let img = ramp(100, 80);
    let c = crop(&img, Rect::from_min_max(pos2(5.0, 10.0), pos2(20.5, 30.0)), 2.0, false).unwrap();
    assert_eq!(c.size, [31, 40]);
    assert_eq!(c.pixels[0], Color32::from_rgb(10, 20, 0), "the corner is at (5, 10) points = (10, 20) pixels");
    let even = crop(&img, Rect::from_min_max(pos2(5.0, 10.0), pos2(20.5, 30.0)), 2.0, true).unwrap();
    assert_eq!(even.size, [30, 40]);
    // Partly off the picture: clipped; wholly off or broken: nothing.
    assert_eq!(crop(&img, Rect::from_min_max(pos2(90.0, 70.0), pos2(500.0, 500.0)), 1.0, false).unwrap().size, [10, 10]);
    assert!(crop(&img, Rect::from_min_max(pos2(200.0, 0.0), pos2(300.0, 10.0)), 1.0, false).is_none());
    assert!(crop(&img, Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(f32::NAN, 10.0)), 1.0, false).is_none());
}

#[test]
fn pictures_are_numbered_after_the_chosen_name() {
    let base = std::path::Path::new("/x/shot.png");
    assert_eq!(frame_path(base, 12), std::path::Path::new("/x/shot_0012.png"));
    assert_eq!(frame_path(base, 12345), std::path::Path::new("/x/shot_12345.png"));
    assert_eq!(frame_path(base, -3), std::path::Path::new("/x/shot_-0003.png"));
}

#[test]
fn colours_convert_to_limited_range_planes() {
    let grey = ColorImage::new([4, 2], vec![Color32::from_gray(128); 8]);
    let (y, u, v) = to_yuv420(&grey);
    assert_eq!((y.len(), u.len(), v.len()), (8, 2, 2));
    assert!(y.iter().all(|s| (i32::from(*s) - 126).abs() <= 1), "{y:?}");
    assert!(u.iter().chain(&v).all(|s| *s == 128));
    let (y, _, _) = to_yuv420(&ColorImage::new([2, 2], vec![Color32::WHITE; 4]));
    assert_eq!(y, vec![235; 4]);
    let (_, _, v) = to_yuv420(&ColorImage::new([2, 2], vec![Color32::RED; 4]));
    assert_eq!(v, vec![240]);
}

#[test]
fn a_movie_holds_one_sample_per_picture_and_appears_only_when_finished() {
    let dir = temp("movie");
    let path = dir.join("clip.mp4");
    let mut m = Movie::create(&path, [64, 48], 24).unwrap();
    for i in 0..5u8 {
        let img = ColorImage::new([64, 48], vec![Color32::from_rgb(i * 40, 90, 200 - i * 30); 64 * 48]);
        m.add(&img).unwrap();
    }
    assert!(m.add(&ramp(32, 32)).is_err(), "a picture of another size");
    assert!(!path.exists(), "nothing under the name until it is finished");
    assert_eq!(m.finish().unwrap(), path);
    let bytes = std::fs::read(&path).unwrap();
    let file = craft_media::isobmff::open(&bytes[..]).unwrap();
    assert_eq!(file.tracks.len(), 1);
    assert_eq!(file.tracks[0].samples.len(), 5);
    assert!(!dir.join("clip.mp4.part").exists());
    // Sizes the encoder cannot take are refused before a file is made.
    assert!(Movie::create(&dir.join("odd.mp4"), [63, 48], 24).is_err());
    assert!(Movie::create(&dir.join("tiny.mp4"), [8, 8], 24).is_err());
    assert!(!dir.join("odd.mp4.part").exists());
    // An abandoned movie leaves nothing.
    let mut m = Movie::create(&dir.join("gone.mp4"), [32, 32], 24).unwrap();
    m.add(&ramp(32, 32)).unwrap();
    m.abandon();
    assert!(!dir.join("gone.mp4").exists() && !dir.join("gone.mp4.part").exists());
    assert!(Sink::for_path(&dir.join("x.MP4"), 30.0).even());
    assert!(!Sink::for_path(&dir.join("x.png"), 30.0).even());
    let _ = std::fs::remove_dir_all(&dir);
}

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    app.capture.hand_in = true;
    app.doc.execute(Command::Anim(AnimCommand::SetTimeRange { start: Some(10.0), end: Some(12.0), fps: None })).unwrap();
    app.doc.execute(Command::Anim(AnimCommand::SetTime { frame: 5.0 })).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Capture Preview".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h
}

/// Hand in a window-sized screenshot, as the integration does after `request_screenshot`.
fn screenshot(h: &mut Harness<'static, ModelApp>) {
    let img = Arc::new(ramp(1500, 950));
    crate::capture_ui::deliver(h.state_mut(), img, 1.0);
    h.run();
}

#[test]
fn the_window_opens_on_the_playback_range_and_captures_numbered_pictures() {
    let mut h = harness();
    assert!(h.state().capture.open);
    assert!(h.get_by_role_and_label(Role::SpinButton, "First frame").is_focused(), "the first field takes focus");
    assert_eq!((h.state().capture.start, h.state().capture.end), (10.0, 12.0));
    assert!(h.state().capture.view_rect.is_some(), "the viewport tells where the view is");
    h.get_by_role_and_label(Role::Button, "Capture to File…");
    let dir = temp("pictures");
    crate::capture_ui::start_to(h.state_mut(), &dir.join("walk.png"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Stop Capture");
    for frame in [10.0, 11.0, 12.0] {
        assert_eq!(h.state().doc.scene.anim.frame, frame, "the capture is on frame {frame}");
        screenshot(&mut h);
    }
    assert!(!h.state().capture.busy());
    assert!(h.state().status.contains("Captured 3 frames"), "{}", h.state().status);
    for n in 10..=12 {
        assert!(dir.join(format!("walk_{n:04}.png")).exists(), "picture {n}");
    }
    assert_eq!(h.state().doc.scene.anim.frame, 5.0, "back on the frame it was on");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn esc_stops_a_movie_capture_and_leaves_no_movie_behind() {
    let mut h = harness();
    let dir = temp("stopped");
    let path = dir.join("take.mp4");
    crate::capture_ui::start_to(h.state_mut(), &path);
    h.run();
    screenshot(&mut h);
    assert!(h.state().capture.busy());
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(!h.state().capture.busy());
    assert!(h.state().status.contains("Capture stopped after 1 frames"), "{}", h.state().status);
    assert!(!path.exists() && !dir.join("take.mp4.part").exists());
    assert_eq!(h.state().doc.scene.anim.frame, 5.0);
    // A whole movie capture leaves a movie.
    crate::capture_ui::start_to(h.state_mut(), &path);
    for _ in 0..3 {
        screenshot(&mut h);
    }
    assert!(path.exists(), "{}", h.state().status);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_range_is_refused_and_esc_closes_the_idle_window() {
    let mut h = harness();
    h.state_mut().capture.start = 20.0;
    crate::capture_ui::start_to(h.state_mut(), std::path::Path::new("never.png"));
    assert!(!h.state().capture.busy());
    assert!(h.state().status.contains("first frame before the last"), "{}", h.state().status);
    h.state_mut().capture.start = -1e12;
    crate::capture_ui::start_to(h.state_mut(), std::path::Path::new("never.png"));
    assert!(!h.state().capture.busy());
    h.get_by_role_and_label(Role::SpinButton, "Last frame").focus();
    h.run();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(!h.state().capture.open);
}
