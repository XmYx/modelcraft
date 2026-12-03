use proptest::prelude::*;

use crate::*;

fn translate(x: f64, y: f64, z: f64) -> [f64; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0]
}

/// A quad and a triangle sharing an edge, counter-clockwise seen from +Z.
fn shape(lift: f32) -> Mesh {
    Mesh {
        face_counts: vec![4, 3],
        face_indices: vec![0, 1, 2, 3, 1, 4, 2],
        positions: vec![vec![[0.0, 0.0, lift], [1.0, 0.0, lift], [1.0, 1.0, lift], [0.0, 1.0, lift], [2.0, 0.5, lift]]],
        uvs: Some(vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0], [0.5, 1.0], [0.9, 0.5], [0.5, 0.0]]),
        normals: Some(vec![[0.0, 0.0, 1.0]; 7]),
    }
}

fn still() -> Archive {
    let mesh = Object { name: "ShapeShape".into(), node: Node::Mesh(shape(0.0)), children: vec![] };
    let xf = Object { name: "Shape".into(), node: Node::Xform(Xform { matrices: vec![translate(1.0, 2.0, 3.0)], inherits: true }), children: vec![mesh] };
    Archive { application: "Test".into(), objects: vec![xf], ..Archive::default() }
}

#[test]
fn a_still_archive_reads_back_the_same() {
    let a = still();
    let bytes = write(&a, &Limits::default()).unwrap();
    assert!(bytes.starts_with(b"Ogawa\xff\x00\x01"), "magic, frozen, version 1");
    let back = read(&bytes, &Limits::default()).unwrap();
    assert_eq!(back.application, "Test");
    assert_eq!(back.objects, a.objects);
}

#[test]
fn an_animated_cache_keeps_every_sample_and_its_timing() {
    let mut a = still();
    let frames = 5;
    let Node::Xform(x) = &mut a.objects[0].node else { panic!() };
    x.matrices = (0..frames).map(|f| translate(f64::from(f), 0.0, 0.0)).collect();
    let Node::Mesh(m) = &mut a.objects[0].children[0].node else { panic!() };
    m.positions = (0..frames).map(|f| shape(f as f32 * 0.5).positions[0].clone()).collect();
    a.fps = 30.0;
    a.start = 1.0 / 30.0;
    let bytes = write(&a, &Limits::default()).unwrap();
    let back = read(&bytes, &Limits::default()).unwrap();
    assert_eq!(back.objects, a.objects);
    assert!((back.fps - 30.0).abs() < 1e-9 && (back.start - 1.0 / 30.0).abs() < 1e-12, "{} {}", back.fps, back.start);
    // A still value beside animated ones stays one sample.
    let Node::Mesh(m) = &back.objects[0].children[0].node else { panic!() };
    assert_eq!(m.positions.len(), 5);
    assert_eq!(m.face_counts, vec![4, 3]);
}

#[test]
fn craft_mesh_reads_the_archive_with_the_same_winding_and_uvs() {
    let bytes = write(&still(), &Limits::default()).unwrap();
    let scene = craft_mesh::abc::read(&bytes, &craft_mesh::Limits::default()).unwrap();
    let root = &scene.nodes[scene.roots[0]];
    assert_eq!(root.name, "Shape");
    assert_eq!(&root.transform[12..15], &[1.0, 2.0, 3.0]);
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.positions.len(), 5);
    let part = &mesh.parts[0];
    let corners: Vec<u32> = part.corners.iter().map(|c| c.position).collect();
    assert_eq!(corners, vec![0, 1, 2, 3, 1, 4, 2], "counter-clockwise again after the reader turns Alembic's clockwise order round");
    let uv = &mesh.uv_sets[0];
    assert_eq!(uv[part.corners[0].uv as usize], [0.0, 1.0], "UVs keep their top-left origin");
    assert_eq!(uv[part.corners[5].uv as usize], [0.9, 0.5]);
}

#[test]
fn inconsistent_archives_are_refused() {
    let l = Limits::default();
    let mut a = still();
    let Node::Mesh(m) = &mut a.objects[0].children[0].node else { panic!() };
    m.face_indices[0] = 9;
    assert!(matches!(write(&a, &l), Err(Error::Invalid(_))), "a point index past the points");
    let mut a = still();
    let Node::Mesh(m) = &mut a.objects[0].children[0].node else { panic!() };
    m.face_counts[0] = 5;
    assert!(matches!(write(&a, &l), Err(Error::Invalid(_))), "counts and indices disagree");
    let mut a = still();
    let Node::Xform(x) = &mut a.objects[0].node else { panic!() };
    x.matrices = vec![translate(0.0, 0.0, 0.0); 3];
    let Node::Mesh(m) = &mut a.objects[0].children[0].node else { panic!() };
    m.positions = vec![m.positions[0].clone(); 2];
    assert!(matches!(write(&a, &l), Err(Error::Invalid(_))), "3 and 2 samples");
    let mut a = still();
    let Node::Xform(x) = &mut a.objects[0].node else { panic!() };
    x.matrices[0][12] = f64::NAN;
    assert!(write(&a, &l).is_err());
    assert!(write(&Archive { fps: 0.0, ..still() }, &l).is_err());
    let mut a = still();
    a.objects[0].name = "a/b".into();
    assert!(write(&a, &l).is_err());
}

#[test]
fn limits_bound_reading() {
    let mut a = still();
    let Node::Mesh(m) = &mut a.objects[0].children[0].node else { panic!() };
    m.positions = vec![m.positions[0].clone(); 50];
    let Node::Xform(x) = &mut a.objects[0].node else { panic!() };
    x.matrices = vec![translate(0.0, 0.0, 0.0); 50];
    let bytes = write(&a, &Limits::default()).unwrap();
    assert!(matches!(read(&bytes, &Limits { max_samples: 10, ..Limits::default() }), Err(Error::TooLarge(_))));
    assert!(matches!(read(&bytes, &Limits { max_bytes: 500, ..Limits::default() }), Err(Error::TooLarge(_))));
    assert!(matches!(read(&bytes, &Limits { max_objects: 1, ..Limits::default() }), Err(Error::TooLarge(_))));
    assert!(matches!(write(&a, &Limits { max_samples: 10, ..Limits::default() }), Err(Error::TooLarge(_))));
    assert!(matches!(read(b"\x89HDF\r\n\x1a\n........", &Limits::default()), Err(Error::Unsupported(_))));
    assert!(read(b"Ogaw", &Limits::default()).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    /// Damaged archives give errors or archives, never a panic.
    #[test]
    fn damaged_archives_never_panic(at in 0usize..4096, byte in any::<u8>(), cut in 16usize..4096) {
        let mut bytes = write(&still(), &Limits::default()).unwrap();
        let n = bytes.len();
        if let Some(b) = bytes.get_mut(at % n) {
            *b = byte;
        }
        let _ = read(&bytes, &Limits::default());
        bytes.truncate(cut % n);
        let _ = read(&bytes, &Limits::default());
    }
}
