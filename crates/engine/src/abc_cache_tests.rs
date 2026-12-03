//! Point caches written as Alembic: the archive reads back with one sample per baked frame,
//! the same points, the mesh's polygons and the scene's timing.

use glam::Vec3;

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

#[test]
fn a_baked_point_cache_reads_back_from_alembic() {
    let mut d = Document::new();
    let id = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Box".into()), parent: None }).unwrap().created[0];
    for (f, v) in [(0.0, 0.0), (10.0, 5.0)] {
        d.execute(Command::Anim(A::SetKey { id, path: "translate.x".into(), frame: Some(f), value: Some(v) })).unwrap();
    }
    let baked = d.bake_points(id, 0.0, 10.0, 2.0, true).unwrap();
    let bytes = d.bake_points_abc(id, 0.0, 10.0, 2.0, true).unwrap();
    let archive = craft_abc::read(&bytes, &craft_abc::Limits::default()).unwrap();
    assert_eq!(archive.objects[0].name, "Box");
    let craft_abc::Node::Mesh(mesh) = &archive.objects[0].children[0].node else { panic!("a mesh under the transform") };
    assert_eq!(mesh.positions.len(), 6, "frames 0, 2 … 10");
    assert_eq!(mesh.face_counts.len(), 6, "the cube's faces");
    for (i, sample) in mesh.positions.iter().enumerate() {
        let want = baked.frame(i).unwrap();
        assert!(sample.iter().zip(want).all(|(a, b)| (Vec3::from_array(*a) - *b).length() < 1e-5));
    }
    // World space: the last sample has moved 5 along X from the first.
    let shift = Vec3::from_array(mesh.positions[5][0]) - Vec3::from_array(mesh.positions[0][0]);
    assert!((shift - Vec3::X * 5.0).length() < 1e-4, "{shift:?}");
    let fps = d.scene.anim.time.fps;
    assert!((archive.fps - fps / 2.0).abs() < 1e-9 && archive.start.abs() < 1e-9);
    // Bad ranges are refused like the .mcpc bake.
    assert!(d.bake_points_abc(id, 10.0, 0.0, 1.0, false).is_err());
}
