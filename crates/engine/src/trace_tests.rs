//! Tracing a clone generator's clones into splines.

use super::*;
use crate::trace::{MAX_FRAMES, TraceMode, frames};
use glam::Vec3;
use modelcraft_scene::splines::SplineSource;
use modelcraft_scene::{ObjectId, ObjectKind};

fn linear_clones(d: &mut Document) -> ObjectId {
    d.execute(Command::AddCloner { kind: "linear".into(), input: None }).unwrap().created[0]
}

/// The knots of a spline object's first segment.
fn knots(d: &Document, id: ObjectId) -> Vec<Vec3> {
    match &d.scene.get(id).unwrap().kind {
        ObjectKind::Spline { source: SplineSource::Curve { spline }, .. } => spline.segments[0].knots.iter().map(|k| k.pos).collect(),
        k => panic!("not an edited spline: {k:?}"),
    }
}

#[test]
fn connect_makes_one_spline_through_the_clones_in_world_space() {
    let mut d = Document::new();
    let g = linear_clones(&mut d);
    d.execute(Command::SetTransform { id: g, transform: modelcraft_scene::Transform { translation: Vec3::new(0.0, 0.0, 3.0), ..Default::default() } }).unwrap();
    let steps = d.undo.len();
    let out = d.execute(Command::TraceClones { cloner: g, mode: TraceMode::Connect { closed: false } }).unwrap();
    assert_eq!(d.undo.len(), steps + 1, "one undo step");
    let s = out.created[0];
    let k = knots(&d, s);
    // The default linear layout: five clones one unit apart along X, here moved to z = 3.
    assert_eq!(k.len(), 5);
    for (i, p) in k.iter().enumerate() {
        assert!((*p - Vec3::new(i as f32, 0.0, 3.0)).length() < 1e-4, "{i}: {p}");
    }
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(s).is_none());
    // Not a clone generator.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(d.execute(Command::TraceClones { cloner: cube, mode: TraceMode::Connect { closed: false } }).is_err());
}

#[test]
fn paths_follow_each_clone_over_time_and_put_the_frame_back() {
    let mut d = Document::new();
    let g = linear_clones(&mut d);
    // A delay modifier lifts each clone over time, one after another.
    let m = d.execute(Command::AddCloneModifier { kind: "delay".into(), cloner: g }).unwrap().created[0];
    let mut delay = modelcraft_scene::Modifier::default_of("delay").unwrap();
    delay.position = Vec3::new(0.0, 2.0, 0.0);
    d.execute(Command::SetCloneModifier { id: m, modifier: delay, target: None }).unwrap();
    d.set_frame(7.0);
    let fps = d.scene.anim.time.fps;
    let end = (fps * 6.0).round();
    let out = d.execute(Command::TraceClones { cloner: g, mode: TraceMode::Paths { start: 0.0, end, step: 2.0 } }).unwrap();
    assert_eq!(d.scene.anim.frame, 7.0, "the frame is put back");
    let group = out.created[0];
    let paths = d.scene.children(group);
    assert_eq!(paths.len(), 5, "one spline per clone");
    let expected = frames(0.0, end, 2.0).unwrap().len();
    for (i, p) in paths.iter().enumerate() {
        let k = knots(&d, *p);
        assert_eq!(k.len(), expected);
        // Each path starts on the ground and ends lifted, staying above its own clone.
        assert!(k[0].y.abs() < 1e-4, "{i}: {:?}", k[0]);
        assert!((k[k.len() - 1].y - 2.0).abs() < 1e-3, "{i}: {:?}", k[k.len() - 1]);
        assert!(k.iter().all(|q| (q.x - i as f32).abs() < 1e-4));
    }
    // One undo step takes the whole group away.
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(group).is_none());
    assert!(paths.iter().all(|p| d.scene.get(*p).is_none()));
}

#[test]
fn a_trace_is_bounded_before_any_work() {
    assert_eq!(frames(0.0, 10.0, 1.0).unwrap().len(), 11);
    assert_eq!(frames(0.0, 10.0, 4.0).unwrap(), vec![0.0, 4.0, 8.0]);
    assert!(frames(0.0, 1e12, 1.0).is_err(), "more than {MAX_FRAMES} frames");
    assert!(frames(5.0, 1.0, 1.0).is_err());
    assert!(frames(0.0, 10.0, 0.0).is_err());
    assert!(frames(f64::NAN, 10.0, 1.0).is_err());
    let mut d = Document::new();
    let g = linear_clones(&mut d);
    let steps = d.undo.len();
    assert!(d.execute(Command::TraceClones { cloner: g, mode: TraceMode::Paths { start: 0.0, end: 1e9, step: 1.0 } }).is_err());
    assert!(d.execute(Command::TraceClones { cloner: ObjectId(9999), mode: TraceMode::Connect { closed: true } }).is_err());
    assert_eq!(d.undo.len(), steps, "a refused trace leaves no step");
    // The JSON reads.
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"trace_clones","cloner":{},"mode":"paths","start":0,"end":4}}"#, g.0)).unwrap();
    let out = d.execute(c).unwrap();
    assert_eq!(d.scene.children(out.created[0]).len(), 5);
}
