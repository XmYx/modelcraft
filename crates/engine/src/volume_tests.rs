//! Volume modeling through commands: mesh to volume, booleans, smoothing, noise, back to a mesh,
//! settings, undo and the limits.

use glam::{Quat, Vec3};
use modelcraft_ops::implicit::Blend;
use modelcraft_ops::primitives::Primitive;
use modelcraft_ops::sparse_volume::{Filter, GridClass};
use modelcraft_scene::volume::VolumeDetail;
use modelcraft_scene::{ObjectId, ObjectKind, PolyMesh, Transform};

use crate::{Command, Document, VolumeCommand};

fn add(d: &mut Document, primitive: Primitive, at: Vec3) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: primitive.kind().into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id, primitive }).unwrap();
    d.execute(Command::SetTransform { id, transform: Transform { translation: at, rotation: Quat::IDENTITY, scale: Vec3::ONE } }).unwrap();
    id
}

fn ball(d: &mut Document, at: Vec3) -> ObjectId {
    add(d, Primitive::Sphere { radius: 1.0, segments: 48, rings: 24 }, at)
}

fn to_volume(d: &mut Document, id: ObjectId, mode: GridClass) -> ObjectId {
    d.execute(Command::Volume(VolumeCommand::FromMesh { id, voxel: 0.1, mode, band: 3.0, fill: true })).unwrap().created[0]
}

fn closed(m: &PolyMesh) -> bool {
    m.face_count() > 0 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

fn mesh_volume(d: &mut Document, id: ObjectId) -> f64 {
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    modelcraft_ops::remesh::volume(&e.mesh)
}

#[test]
fn a_mesh_becomes_a_volume_and_back_with_one_undo_step_each() {
    let mut d = Document::new();
    let s = ball(&mut d, Vec3::new(2.0, 0.0, 0.0));
    let undo = d.undo.len();
    let v = to_volume(&mut d, s, GridClass::Sdf);
    assert_eq!(d.undo.len(), undo + 1);
    assert!(!d.scene.get(s).unwrap().visible, "the mesh is hidden");
    let o = d.scene.get(v).unwrap();
    assert_eq!(o.name, "Sphere Volume");
    assert_eq!(o.transform.translation, Vec3::new(2.0, 0.0, 0.0), "in the mesh's place");
    assert_eq!(d.scene.volume(v).unwrap().class(), GridClass::Sdf);
    // The volume shows its surface: about the sphere.
    let shown = mesh_volume(&mut d, v);
    let exact = 4.0 / 3.0 * std::f64::consts::PI;
    assert!((shown - exact).abs() / exact < 0.05, "{shown}");
    // Back to a mesh: a closed surface, the volume hidden.
    let m = d.execute(Command::Volume(VolumeCommand::ToMesh { id: v, iso: None, adaptivity: None })).unwrap().created[0];
    assert!(matches!(d.scene.get(m).unwrap().kind, ObjectKind::Mesh { .. }));
    assert!(!d.scene.get(v).unwrap().visible);
    let made = d.eval.evaluate(&d.scene, m).mesh;
    assert!(closed(&made));
    // Undo takes each step back.
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(m).is_none() && d.scene.get(v).unwrap().visible);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(v).is_none() && d.scene.get(s).unwrap().visible);
    d.execute(Command::Redo).unwrap();
    assert!(d.scene.volume(v).is_some(), "redo brings the same volume back");
}

#[test]
fn volume_booleans_join_and_cut_in_world_space() {
    let mut d = Document::new();
    let a = ball(&mut d, Vec3::ZERO);
    let b = ball(&mut d, Vec3::new(1.2, 0.0, 0.0));
    let (va, vb) = (to_volume(&mut d, a, GridClass::Sdf), to_volume(&mut d, b, GridClass::Sdf));
    let one = mesh_volume(&mut d, va);
    let u = d.execute(Command::Volume(VolumeCommand::Boolean { a: va, b: vb, blend: Blend::Union, smooth: 0.0 })).unwrap().created[0];
    assert!(!d.scene.get(va).unwrap().visible && !d.scene.get(vb).unwrap().visible);
    let e = d.eval.evaluate(&d.scene, u);
    assert!(closed(&e.mesh), "one closed surface");
    let joined = mesh_volume(&mut d, u);
    assert!(joined > one * 1.3 && joined < one * 2.0, "{joined} vs {one}");
    d.execute(Command::Undo).unwrap();
    let cut = d.execute(Command::Volume(VolumeCommand::Boolean { a: va, b: vb, blend: Blend::Subtract, smooth: 0.0 })).unwrap().created[0];
    let left = mesh_volume(&mut d, cut);
    assert!(left < one * 0.9 && left > one * 0.6, "{left} vs {one}");
    // Fog and a distance do not mix; a volume with itself is refused; a mesh is not a volume.
    let c = ball(&mut d, Vec3::new(0.0, 3.0, 0.0));
    let fog = to_volume(&mut d, c, GridClass::Fog);
    assert!(d.execute(Command::Volume(VolumeCommand::Boolean { a: va, b: fog, blend: Blend::Union, smooth: 0.0 })).is_err());
    assert!(d.execute(Command::Volume(VolumeCommand::Boolean { a: va, b: va, blend: Blend::Union, smooth: 0.0 })).is_err());
    let e = d.execute(Command::Volume(VolumeCommand::Boolean { a: va, b: c, blend: Blend::Union, smooth: 0.0 })).unwrap_err();
    assert!(e.to_string().contains("not a volume"), "{e}");
}

#[test]
fn smoothing_dilating_and_noise_edit_in_place_and_undo() {
    let mut d = Document::new();
    let cube = add(&mut d, Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }, Vec3::ZERO);
    let v = to_volume(&mut d, cube, GridClass::Sdf);
    let before = d.scene.volume(v).unwrap().grid.clone();
    let start = mesh_volume(&mut d, v);
    d.execute(Command::Volume(VolumeCommand::Smooth { id: v, filter: Filter::Gaussian, iterations: 2 })).unwrap();
    let smoothed = mesh_volume(&mut d, v);
    assert!(smoothed < start && (start - smoothed) / start < 0.08, "corners rounded off: {smoothed} vs {start}");
    d.execute(Command::Volume(VolumeCommand::Offset { id: v, distance: 0.15 })).unwrap();
    assert!(mesh_volume(&mut d, v) > smoothed, "dilated");
    d.execute(Command::Volume(VolumeCommand::Noise { id: v, amplitude: 0.05, frequency: 2.0, octaves: 3, seed: 4 })).unwrap();
    for _ in 0..3 {
        d.execute(Command::Undo).unwrap();
    }
    assert_eq!(d.scene.volume(v).unwrap().grid, before, "undo puts the voxels back");
    // Refused: no passes, past the band, noise wider than the band; nothing changes.
    let undo = d.undo.len();
    assert!(d.execute(Command::Volume(VolumeCommand::Smooth { id: v, filter: Filter::Mean, iterations: 0 })).is_err());
    assert!(d.execute(Command::Volume(VolumeCommand::Offset { id: v, distance: 5.0 })).is_err());
    assert!(d.execute(Command::Volume(VolumeCommand::Noise { id: v, amplitude: 5.0, frequency: 1.0, octaves: 1, seed: 0 })).is_err());
    assert_eq!(d.undo.len(), undo);
    assert_eq!(d.scene.volume(v).unwrap().grid, before);
}

#[test]
fn settings_resample_convert_and_refuse_bad_values() {
    let mut d = Document::new();
    let s = ball(&mut d, Vec3::ZERO);
    let v = to_volume(&mut d, s, GridClass::Sdf);
    // `Set` with only the given fields (an enum variant takes no `..base`).
    #[derive(Default)]
    struct Fields {
        iso: Option<f32>,
        density: Option<f32>,
        color: Option<[f32; 3]>,
        voxel: Option<f32>,
        mode: Option<GridClass>,
    }
    let set = |id, f: Fields| {
        Command::Volume(VolumeCommand::Set {
            id,
            iso: f.iso,
            density: f.density,
            color: f.color,
            adaptivity: None,
            voxel: f.voxel,
            mode: f.mode,
            anisotropy: None,
            detail: None,
        })
    };
    d.execute(set(v, Fields { voxel: Some(0.2), ..Fields::default() })).unwrap();
    assert!((d.scene.volume(v).unwrap().grid.voxel() - 0.2).abs() < 1e-6);
    d.execute(set(v, Fields { mode: Some(GridClass::Fog), ..Fields::default() })).unwrap();
    let fog = d.scene.volume(v).unwrap().clone();
    assert_eq!((fog.class(), fog.iso), (GridClass::Fog, 0.5));
    d.execute(set(v, Fields { density: Some(4.0), color: Some([0.9, 0.5, 0.2]), ..Fields::default() })).unwrap();
    assert_eq!(d.scene.volume(v).unwrap().density, 4.0);
    assert!(d.eval.evaluate(&d.scene, v).mesh.face_count() > 0, "fog shows its surface at half density");
    let undo = d.undo.len();
    assert!(d.execute(set(v, Fields { density: Some(-1.0), ..Fields::default() })).is_err());
    assert!(d.execute(set(v, Fields { iso: Some(f32::NAN), ..Fields::default() })).is_err());
    assert!(d.execute(set(v, Fields { voxel: Some(1e-5), ..Fields::default() })).is_err(), "too many voxels");
    assert_eq!(d.undo.len(), undo);
    // A locked volume is not edited.
    d.execute(Command::SetLocked { ids: vec![v], locked: true }).unwrap();
    assert!(d.execute(Command::Volume(VolumeCommand::Smooth { id: v, filter: Filter::Mean, iterations: 1 })).is_err());
}

#[test]
fn fog_scatters_forward_by_its_anisotropy_and_refuses_nonsense() {
    let mut d = Document::new();
    let s = ball(&mut d, Vec3::ZERO);
    let v = to_volume(&mut d, s, GridClass::Fog);
    assert_eq!(d.scene.volume(v).unwrap().anisotropy, 0.0, "new fog scatters every way alike");
    let set = |g: f32| {
        Command::Volume(VolumeCommand::Set {
            id: v,
            iso: None,
            density: None,
            color: None,
            adaptivity: None,
            voxel: None,
            mode: None,
            anisotropy: Some(g),
            detail: None,
        })
    };
    d.execute(set(0.8)).unwrap();
    assert_eq!(d.scene.volume(v).unwrap().anisotropy, 0.8);
    // Out of range is held at the strongest; not a number is refused and changes nothing.
    d.execute(set(3.0)).unwrap();
    assert_eq!(d.scene.volume(v).unwrap().anisotropy, modelcraft_scene::volume::MAX_ANISOTROPY);
    let undo = d.undo.len();
    assert!(d.execute(set(f32::NAN)).is_err());
    assert_eq!(d.undo.len(), undo);
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"volume","op":"set","id":{},"anisotropy":0.5}}"#, v.0)).unwrap();
    d.execute(c).unwrap();
    assert_eq!(d.scene.volume(v).unwrap().anisotropy, 0.5);
}

#[test]
fn oversize_and_open_meshes_are_refused_with_a_reason() {
    let mut d = Document::new();
    let s = ball(&mut d, Vec3::ZERO);
    let objects = d.scene.len();
    let e = d.execute(Command::Volume(VolumeCommand::FromMesh { id: s, voxel: 1e-4, mode: GridClass::Sdf, band: 3.0, fill: true })).unwrap_err();
    assert!(e.to_string().contains("larger voxel size"), "{e}");
    assert_eq!(d.scene.len(), objects, "nothing was added");
    assert!(d.scene.get(s).unwrap().visible);
    let plane = add(&mut d, Primitive::Plane { width: 2.0, depth: 2.0, segments: 1 }, Vec3::ZERO);
    let e = d.execute(Command::Volume(VolumeCommand::FromMesh { id: plane, voxel: 0.1, mode: GridClass::Sdf, band: 3.0, fill: true })).unwrap_err();
    assert!(e.to_string().contains("not a closed surface"), "{e}");
}

#[test]
fn volume_commands_read_and_write_as_json() {
    let c: Command = serde_json::from_str(r#"{"cmd":"volume","op":"from_mesh","id":3,"voxel":0.05}"#).unwrap();
    assert_eq!(c, Command::Volume(VolumeCommand::FromMesh { id: ObjectId(3), voxel: 0.05, mode: GridClass::Sdf, band: 3.0, fill: true }));
    let c: Command = serde_json::from_str(r#"{"cmd":"volume","op":"boolean","a":1,"b":2,"blend":"subtract"}"#).unwrap();
    assert_eq!(c, Command::Volume(VolumeCommand::Boolean { a: ObjectId(1), b: ObjectId(2), blend: Blend::Subtract, smooth: 0.0 }));
    assert_eq!(c.label(), "Volume boolean");
    assert_eq!(Command::Volume(VolumeCommand::Offset { id: ObjectId(1), distance: 0.1 }).label(), "Dilate volume");
    for (name, _) in crate::volume::COMMANDS {
        let e = serde_json::from_str::<VolumeCommand>(&format!(r#"{{"op":"{name}"}}"#)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!e.contains("unknown variant"), "{name}: {e}");
    }
    let all = [
        VolumeCommand::Smooth { id: ObjectId(1), filter: Filter::Mean, iterations: 2 },
        VolumeCommand::Offset { id: ObjectId(1), distance: -0.1 },
        VolumeCommand::Noise { id: ObjectId(1), amplitude: 0.1, frequency: 2.0, octaves: 3, seed: 9 },
        VolumeCommand::Billow { id: ObjectId(1), amplitude: 0.2, frequency: 2.0, octaves: 4, roughness: 0.6, edge: 0.05, seed: 9 },
        VolumeCommand::ToMesh { id: ObjectId(1), iso: Some(0.0), adaptivity: Some(0.5) },
    ];
    for v in all {
        let c = Command::Volume(v);
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains(r#""cmd":"volume""#), "{j}");
        assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c, "{j}");
        assert!(!c.label().is_empty());
    }
}

#[test]
fn billows_make_a_signed_distance_into_a_cloud_in_one_undo_step() {
    let mut d = Document::new();
    let b = ball(&mut d, Vec3::ZERO);
    let v = d.execute(Command::Volume(VolumeCommand::FromMesh { id: b, voxel: 0.05, mode: GridClass::Sdf, band: 10.0, fill: true })).unwrap().created[0];
    let before = d.scene.volume(v).unwrap().clone();
    let undo = d.undo.len();
    let cmd: VolumeCommand = serde_json::from_str(&format!(r#"{{"op":"billow","id":{},"amplitude":0.25,"frequency":2.0,"edge":0.1,"seed":2}}"#, v.0)).unwrap();
    assert_eq!(Command::Volume(cmd.clone()).label(), "Volume billows");
    d.execute(Command::Volume(cmd)).unwrap();
    let after = d.scene.volume(v).unwrap().clone();
    assert_eq!(after.grid.class(), GridClass::Fog);
    assert_eq!(after.iso, modelcraft_scene::volume::default_iso(GridClass::Fog));
    assert_eq!(d.undo.len(), undo + 1);
    assert!(after.grid.sample(Vec3::ZERO) > 0.99);
    d.execute(Command::Undo).unwrap();
    assert_eq!(*d.scene.volume(v).unwrap(), before, "undo brings the distance back");
    // Refused, nothing changes: too tall for the band, on fog.
    assert!(
        d.execute(Command::Volume(VolumeCommand::Billow { id: v, amplitude: 5.0, frequency: 1.0, octaves: 3, roughness: 0.5, edge: 0.0, seed: 0 })).is_err()
    );
    let other = ball(&mut d, Vec3::new(4.0, 0.0, 0.0));
    let fog = to_volume(&mut d, other, GridClass::Fog);
    assert!(
        d.execute(Command::Volume(VolumeCommand::Billow { id: fog, amplitude: 0.1, frequency: 1.0, octaves: 3, roughness: 0.5, edge: 0.0, seed: 0 })).is_err()
    );
    assert_eq!(*d.scene.volume(v).unwrap(), before);
}

#[test]
fn fog_takes_render_detail_as_one_undo_step_and_refuses_nonsense() {
    let mut d = Document::new();
    let s = ball(&mut d, Vec3::ZERO);
    let v = to_volume(&mut d, s, GridClass::Fog);
    let set = |json: &str| serde_json::from_str::<Command>(&json.replace("ID", &v.0.to_string())).unwrap();
    let undo = d.undo.len();
    // The settings left out are the defaults, and are held in range.
    d.execute(set(r#"{"cmd":"volume","op":"set","id":ID,"detail":{"amount":0.7,"size":0.4,"octaves":99}}"#)).unwrap();
    let now = d.scene.volume(v).unwrap().detail;
    assert_eq!((now.amount, now.size, now.octaves, now.stretch), (0.7, 0.4, 10, 1.0));
    assert_eq!(d.undo.len(), undo + 1);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.volume(v).unwrap().detail.amount, 0.0);
    let bad = VolumeDetail { amount: f32::NAN, ..VolumeDetail::default() };
    let c = VolumeCommand::Set { id: v, iso: None, density: None, color: None, adaptivity: None, voxel: None, mode: None, anisotropy: None, detail: Some(bad) };
    assert!(d.execute(Command::Volume(c)).is_err());
}
