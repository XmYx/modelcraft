//! Texture paint through the document: setup, layers, strokes as undo steps, exact replay from
//! the journal's commands, save and open, and hostile input.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_ops::texpaint::{Blend, Channel, TexturePaint};
use modelcraft_scene::ObjectId;

use super::*;
use crate::texture_paint::TexturePaintCommand as T;

fn cube(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0]
}

fn paint(d: &Document, id: ObjectId) -> Arc<TexturePaint> {
    d.scene.paint(id).cloned().unwrap()
}

fn stroke(id: ObjectId, layer: u64, points: Vec<Vec3>) -> Command {
    Command::TexturePaint(T::Stroke {
        id,
        channel: Channel::BaseColor,
        layer,
        points,
        normals: vec![],
        pressure: vec![],
        radius: 0.3,
        strength: 1.0,
        falloff: Default::default(),
        value: [1.0, 0.0, 0.0],
        erase: false,
    })
}

fn set_up(d: &mut Document, id: ObjectId) -> u64 {
    d.execute(Command::TexturePaint(T::Setup { id, size: Some(256) })).unwrap();
    paint(d, id).layers(Channel::BaseColor)[0].id
}

#[test]
fn a_stroke_is_one_undo_step_and_undo_redo_give_the_texels_back_exactly() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let layer = set_up(&mut d, id);
    let clean = paint(&d, id);
    assert!(clean.layers(Channel::BaseColor)[0].texels.is_empty());
    let steps = d.undo.len();
    d.execute(stroke(id, layer, vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.2, 0.1)])).unwrap();
    assert_eq!(d.undo.len(), steps + 1);
    let one = paint(&d, id);
    let painted = one.layers(Channel::BaseColor)[0].texels.painted().count();
    assert!(painted > 0 && painted < 16, "{painted} tiles");
    d.execute(stroke(id, layer, vec![Vec3::new(-1.0, 0.0, 0.0)])).unwrap();
    let two = paint(&d, id);
    // The second stroke shares the first one's tiles.
    assert!(two.changed_bytes(Some(&one)) < two.heap_bytes());
    d.execute(Command::Undo).unwrap();
    assert_eq!(*paint(&d, id), *one);
    d.execute(Command::Undo).unwrap();
    assert_eq!(*paint(&d, id), *clean);
    d.execute(Command::Redo).unwrap();
    d.execute(Command::Redo).unwrap();
    assert_eq!(*paint(&d, id), *two);
    // The object's mesh revision does not change for a stroke (no re-evaluation of the mesh).
    let rev = d.scene.get(id).unwrap().rev;
    d.execute(stroke(id, layer, vec![Vec3::new(0.0, 1.0, 0.0)])).unwrap();
    assert_eq!(d.scene.get(id).unwrap().rev, rev);
}

#[test]
fn the_journal_commands_replay_to_the_same_texels() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let mut log: Vec<String> = Vec::new();
    let mut run = |d: &mut Document, c: Command| {
        log.push(serde_json::to_string(&c).unwrap());
        d.execute(c).unwrap();
    };
    run(&mut d, Command::TexturePaint(T::Setup { id, size: Some(200) }));
    let base = paint(&d, id).layers(Channel::BaseColor)[0].id;
    run(&mut d, Command::TexturePaint(T::AddLayer { id, channel: Channel::Roughness, name: Some("Scuffs".into()) }));
    let rough = paint(&d, id).layers(Channel::Roughness)[0].id;
    let wobble: Vec<Vec3> = (0..40).map(|i| Vec3::new(1.0, -0.8 + i as f32 * 0.04, 0.3 * (i as f32 * 0.7).sin())).collect();
    let pressure: Vec<f32> = (0..40).map(|i| 0.3 + (i as f32 * 0.37).sin().abs() * 0.7).collect();
    run(
        &mut d,
        Command::TexturePaint(T::Stroke {
            id,
            channel: Channel::BaseColor,
            layer: base,
            points: wobble.clone(),
            normals: vec![Vec3::X; 40],
            pressure: pressure.clone(),
            radius: 0.17,
            strength: 0.73,
            falloff: modelcraft_sculpt::brush::Falloff::Sharp,
            value: [0.1, 0.6, 0.33],
            erase: false,
        }),
    );
    run(
        &mut d,
        Command::TexturePaint(T::Stroke {
            id,
            channel: Channel::Roughness,
            layer: rough,
            points: wobble,
            normals: vec![],
            pressure,
            radius: 0.4,
            strength: 0.5,
            falloff: Default::default(),
            value: [0.9, 0.0, 0.0],
            erase: false,
        }),
    );
    run(
        &mut d,
        Command::TexturePaint(T::SetLayer {
            id,
            channel: Channel::Roughness,
            layer: rough,
            name: None,
            opacity: Some(0.4),
            blend: Some(Blend::Overlay),
            visible: None,
        }),
    );
    let mut e = Document::new();
    let id2 = cube(&mut e);
    assert_eq!(id, id2);
    for line in &log {
        e.execute(serde_json::from_str(line).unwrap()).unwrap();
    }
    assert_eq!(*paint(&e, id), *paint(&d, id), "bit for bit");
}

#[test]
fn layers_add_delete_reorder_and_flatten_in_order() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let a = set_up(&mut d, id);
    d.execute(Command::TexturePaint(T::AddLayer { id, channel: Channel::BaseColor, name: Some("Top".into()) })).unwrap();
    let b = paint(&d, id).layers(Channel::BaseColor)[1].id;
    d.execute(Command::TexturePaint(T::Fill { id, channel: Channel::BaseColor, layer: a, value: [1.0, 0.0, 0.0] })).unwrap();
    d.execute(Command::TexturePaint(T::Fill { id, channel: Channel::BaseColor, layer: b, value: [0.0, 0.0, 1.0] })).unwrap();
    let top = |d: &Document| modelcraft_ops::texpaint::flatten::flatten(&paint(d, id), Channel::BaseColor, [0.5; 3], 4).unwrap()[0];
    assert_eq!(top(&d), [0.0, 0.0, 1.0]);
    d.execute(Command::TexturePaint(T::MoveLayer { id, channel: Channel::BaseColor, layer: b, to: 0 })).unwrap();
    assert_eq!(top(&d), [1.0, 0.0, 0.0]);
    d.execute(Command::TexturePaint(T::DeleteLayer { id, channel: Channel::BaseColor, layer: a })).unwrap();
    assert_eq!(top(&d), [0.0, 0.0, 1.0]);
    d.execute(Command::TexturePaint(T::SetLayer { id, channel: Channel::BaseColor, layer: b, name: None, opacity: None, blend: None, visible: Some(false) }))
        .unwrap();
    assert!(modelcraft_ops::texpaint::flatten::flatten(&paint(&d, id), Channel::BaseColor, [0.5; 3], 4).is_none());
    // Errors leave the scene as it was.
    let before = d.scene.clone();
    assert!(d.execute(Command::TexturePaint(T::DeleteLayer { id, channel: Channel::BaseColor, layer: 999 })).is_err());
    assert!(
        d.execute(Command::TexturePaint(T::SetLayer {
            id,
            channel: Channel::BaseColor,
            layer: b,
            name: Some("  ".into()),
            opacity: None,
            blend: None,
            visible: None
        }))
        .is_err()
    );
    assert_eq!(d.scene, before);
    d.execute(Command::TexturePaint(T::Remove { id })).unwrap();
    assert!(d.scene.paint(id).is_none());
}

#[test]
fn paint_survives_save_and_open_with_its_history() {
    let dir = std::env::temp_dir().join(format!("mc-texpaint-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("p.modelcraft");
    let mut d = Document::new();
    let id = cube(&mut d);
    let layer = set_up(&mut d, id);
    d.execute(stroke(id, layer, vec![Vec3::new(0.0, 0.0, 1.0)])).unwrap();
    d.execute(stroke(id, layer, vec![Vec3::new(0.0, 1.0, 0.0)])).unwrap();
    let saved = paint(&d, id);
    d.save_as(&p).unwrap();
    let mut r = Document::open(&p).unwrap();
    assert_eq!(*paint(&r, id), *saved);
    assert!(r.history_note.as_deref().unwrap_or("").contains("Restored"), "{:?}", r.history_note);
    // Undo reaches back past the open, to the first stroke.
    r.execute(Command::Undo).unwrap();
    let first = paint(&r, id);
    assert!(first.layers(Channel::BaseColor)[0].texels.painted().count() < saved.layers(Channel::BaseColor)[0].texels.painted().count());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hostile_paint_commands_are_refused_with_a_reason() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let msg = |r: Result<Outcome, EngineError>| r.err().map(|e| e.to_string()).unwrap_or_default();
    // Too large or too small.
    assert!(msg(d.execute(Command::TexturePaint(T::Setup { id, size: Some(100_000) }))).contains("8192"));
    assert!(d.execute(Command::TexturePaint(T::Setup { id, size: Some(0) })).is_err());
    // Painting before setting up.
    assert!(msg(d.execute(stroke(id, 1, vec![Vec3::X]))).contains("set it up"));
    let layer = set_up(&mut d, id);
    // NaN points, radius and values; empty strokes; unknown layers.
    assert!(d.execute(stroke(id, layer, vec![Vec3::new(f32::NAN, 0.0, 0.0)])).is_err());
    assert!(d.execute(stroke(id, layer, vec![])).is_err());
    assert!(d.execute(stroke(id, 77, vec![Vec3::X])).is_err());
    let mut bad = stroke(id, layer, vec![Vec3::X]);
    if let Command::TexturePaint(T::Stroke { radius, .. }) = &mut bad {
        *radius = f32::INFINITY;
    }
    assert!(d.execute(bad).is_err());
    assert!(d.execute(Command::TexturePaint(T::Fill { id, channel: Channel::BaseColor, layer, value: [f32::NAN; 3] })).is_err());
    assert!(d.execute(Command::TexturePaint(T::SetBump { id, bump: f32::INFINITY })).is_err());
    assert!(paint(&d, id).layers(Channel::BaseColor)[0].texels.is_empty(), "nothing was painted");
    // A mesh without UVs: the message says to unwrap it.
    let plain = d
        .execute(Command::AddMesh { positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], faces: vec![vec![0, 1, 2]], name: None, parent: None })
        .unwrap()
        .created[0];
    assert!(msg(d.execute(Command::TexturePaint(T::Setup { id: plain, size: None }))).contains("Unwrap"));
    // Not a mesh, locked.
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(d.execute(Command::TexturePaint(T::Setup { id: group, size: None })).is_err());
    d.execute(Command::SetLocked { ids: vec![id], locked: true }).unwrap();
    assert!(msg(d.execute(stroke(id, layer, vec![Vec3::X]))).contains("locked"));
    // Garbage JSON does not deserialize into a command.
    assert!(serde_json::from_str::<Command>(r#"{"cmd":"texture_paint","op":"stroke","id":1}"#).is_err());
}

#[test]
fn a_glb_export_carries_the_painted_maps() {
    let dir = std::env::temp_dir().join(format!("mc-texpaint-glb-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut d = Document::new();
    let id = cube(&mut d);
    let layer = set_up(&mut d, id);
    d.execute(stroke(id, layer, vec![Vec3::new(1.0, 0.0, 0.0)])).unwrap();
    d.execute(Command::TexturePaint(T::AddLayer { id, channel: Channel::Height, name: None })).unwrap();
    let h = paint(&d, id).layers(Channel::Height)[0].id;
    d.execute(Command::TexturePaint(T::Fill { id, channel: Channel::Height, layer: h, value: [0.8, 0.0, 0.0] })).unwrap();
    let p = dir.join("painted.glb");
    d.export(&p).unwrap();
    let bytes = std::fs::read(&p).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("baseColorTexture") && text.contains("normalTexture") && text.contains("image/png"), "maps in the glTF material");
    // Without paint the export has no images.
    d.execute(Command::TexturePaint(T::Remove { id })).unwrap();
    d.export(&p).unwrap();
    assert!(!String::from_utf8_lossy(&std::fs::read(&p).unwrap()).contains("image/png"));
    let _ = std::fs::remove_dir_all(dir);
}
