//! The cage the viewport hands the GPU subdivides to exactly the mesh the CPU draws (so a
//! GPU-drawn Smooth Cage looks the same), the topology key tells moves from real changes, and the
//! preference is a named check box.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use glam::{Quat, Vec3};
use modelcraft_engine::ops::subdivide_stencil::{apply, stencils};
use modelcraft_engine::scene::Transform;
use modelcraft_engine::{Command, Document};

use super::*;
use crate::ui_tests::harness;

/// A Smooth Cage of `levels` around a cube placed off its origin, turned and scaled: (cage, cube).
fn smooth_cage(d: &mut Document, levels: u32) -> (ObjectId, ObjectId) {
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let t = Transform { translation: Vec3::new(0.5, -0.25, 1.0), rotation: Quat::from_rotation_y(0.6), scale: Vec3::new(1.0, 1.5, 0.75) };
    d.execute(Command::SetTransform { id: cube, transform: t }).unwrap();
    let cage = d.execute(Command::AddSmoothCage { input: Some(cube), levels }).unwrap().created[0];
    (cage, cube)
}

/// The largest distance between the GPU's input subdivided by stencils and the CPU's mesh.
fn worst(d: &mut Document, cage: ObjectId) -> f32 {
    let c = cage_of(&d.scene, &mut d.eval, cage).expect("a smooth cage");
    let (refined, s) = stencils(&c.mesh, c.levels).unwrap();
    let cpu = d.eval.evaluate(&d.scene, cage).mesh;
    assert_eq!((refined.vertex_count(), refined.face_count()), (cpu.vertex_count(), cpu.face_count()));
    apply(&s, c.mesh.positions()).iter().zip(cpu.positions()).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

#[test]
fn the_gpu_cage_subdivides_to_the_mesh_the_cpu_draws() {
    let mut d = Document::new();
    for levels in [1, 2, 3] {
        let (cage, _) = smooth_cage(&mut d, levels);
        assert!(worst(&mut d, cage) < 1e-5, "{levels} levels");
    }
    // Not a Smooth Cage, and a Smooth Cage with nothing inside, give nothing to draw this way.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(cage_of(&d.scene, &mut d.eval, cube).is_none());
    let empty = d.execute(Command::AddSmoothCage { input: None, levels: 2 }).unwrap().created[0];
    assert!(cage_of(&d.scene, &mut d.eval, empty).is_none());
}

#[test]
fn the_topology_key_tells_a_moved_cage_from_a_changed_one() {
    let mut d = Document::new();
    let (cage, cube) = smooth_cage(&mut d, 2);
    let c = cage_of(&d.scene, &mut d.eval, cage).unwrap();
    let key = topology_key(&c.mesh, c.levels);
    // Asking again with nothing changed gives the same change key.
    assert_eq!(cage_of(&d.scene, &mut d.eval, cage).unwrap().change, c.change);
    // Moving the cube changes the change key, not the topology.
    let moved = Transform { translation: Vec3::new(2.0, 0.0, 0.0), ..Transform::default() };
    d.execute(Command::SetTransform { id: cube, transform: moved }).unwrap();
    let m = cage_of(&d.scene, &mut d.eval, cage).unwrap();
    assert_ne!(m.change, c.change);
    assert_eq!(topology_key(&m.mesh, m.levels), key);
    // More levels, a crease, or different faces change the topology.
    assert_ne!(topology_key(&c.mesh, 3), key);
    let mut creased = (*c.mesh).clone();
    creased.update_edge_tags(&[0], |t| t.crease = 2.0);
    assert_ne!(topology_key(&creased, 2), key);
    let sphere = modelcraft_engine::ops::primitives::Primitive::Sphere { radius: 1.0, segments: 8, rings: 4 }.build().unwrap();
    assert_ne!(topology_key(&sphere, 2), key);
}

#[test]
fn gpu_subdivision_is_a_named_preference_on_by_default() {
    let mut h = harness();
    h.run();
    assert!(h.state().gpu_subdivision, "on by default");
    assert!(crate::prefs::Prefs::default().gpu_subdivision);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    h.run();
    h.get_by_label("Display").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Subdivide Smooth Cages on the GPU").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert!(!h.state().gpu_subdivision, "Space turns it off");
}

/// Run a future that needs no waking to completion (wgpu's native requests resolve at once).
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

/// The app's GPU state on a headless device, as the window would make it (`None`: no GPU).
fn headless() -> Option<crate::gpu::GpuState> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let rs = block_on(egui_wgpu::RenderState::create(&egui_wgpu::WgpuConfiguration::default(), &instance, None, egui_wgpu::RendererOptions::default())).ok()?;
    Some(crate::gpu::GpuState::new(rs))
}

#[test]
fn the_app_draws_a_smooth_cage_from_the_gpu_when_there_is_one() {
    // Declared before the device, so it is released after the device is dropped.
    let _turn = crate::gpu::gpu_test_turn();
    let Some(mut g) = headless() else {
        eprintln!("no GPU adapter: the app's GPU subdivision check is skipped");
        return;
    };
    let mut d = Document::new();
    let (cage, cube) = smooth_cage(&mut d, 2);
    let check = |g: &mut crate::gpu::GpuState, d: &mut Document| {
        let c = cage_of(&d.scene, &mut d.eval, cage).unwrap();
        let key = g.subdivided(cage.0, &c).expect("the GPU takes the cage");
        let got = g.cage_vertices(cage.0).unwrap();
        let cpu = d.eval.evaluate(&d.scene, cage).mesh;
        assert_eq!(got.len(), cpu.vertex_count());
        let worst = got.iter().zip(cpu.positions()).map(|(v, p)| Vec3::from_array(v.pos).distance(*p)).fold(0.0, f32::max);
        assert!(worst < 1e-4, "the GPU's surface is the CPU's: {worst}");
        key
    };
    g.begin_frame();
    let key = check(&mut g, &mut d);
    assert_eq!(g.gpu_cages(), 1);
    // Moving the cube updates the same entry (no new stencils) and the GPU follows.
    let moved = Transform { translation: Vec3::new(-1.0, 2.0, 0.5), rotation: Quat::from_rotation_x(0.4), ..Transform::default() };
    d.execute(Command::SetTransform { id: cube, transform: moved }).unwrap();
    g.begin_frame();
    assert_eq!(check(&mut g, &mut d), key);
    assert_eq!(g.gpu_cages(), 1);
    // The refined mesh draws like any other.
    let spec = crate::gpu::DrawSpec {
        key: Some(key),
        model: glam::Mat4::IDENTITY,
        color: [0.8; 4],
        selected: false,
        show_mask: false,
        patch_tint: false,
        uv_checker: false,
        roughness: 0.5,
        metallic: 0.0,
        emission: [0.0; 3],
        texture: None,
    };
    let cam = modelcraft_render::Camera::default();
    assert!(g.draw(0, [64, 64], cam.view_proj(1.0), cam.eye(), [0.0, 0.0, 0.0, 1.0], &[spec], &[], &[], &[]).is_some());
    eprintln!("the app's GPU subdivision was checked on {}", g.rs.adapter.get_info().name);
}
