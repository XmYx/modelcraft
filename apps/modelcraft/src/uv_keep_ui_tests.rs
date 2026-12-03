//! kittest tests that UVs survive operations run from the app: a bridge across a tube's rims and
//! an even remesh, both by keyboard from the command palette, leave every face with UV area at the
//! mesh's texel density instead of dropped or flattened UVs.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::uvfill::{face_area, face_uv_area, texel_density};
use modelcraft_engine::scene::{ObjectId, StepOp};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn mesh(h: &mut Harness<'static, ModelApp>) -> std::sync::Arc<PolyMesh> {
    let id: ObjectId = h.state().selection[0];
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn steps(h: &Harness<'static, ModelApp>) -> Vec<StepOp> {
    let id = h.state().selection[0];
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

/// The share of the surface (by area) whose UV area over model area lies within `lo..hi` of
/// `want` (the texel density squared).
fn share_at_density(m: &PolyMesh, want: f32, lo: f32, hi: f32) -> f32 {
    let (mut good, mut total) = (0.0f32, 0.0f32);
    for f in 0..m.face_count() as u32 {
        let a = face_area(m, f);
        total += a;
        let r = face_uv_area(m, f) / a.max(1e-12);
        if r > want * lo && r < want * hi {
            good += a;
        }
    }
    good / total.max(1e-12)
}

#[test]
fn a_bridge_from_the_palette_keeps_uvs_at_the_texel_density() {
    use modelcraft_engine::scene::Primitive;
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Tube");
    let id = h.state().selection[0];
    let primitive = Primitive::Tube { radius: 1.0, inner_radius: 0.5, height: 2.0, sides: 8, rings: 1, caps: false };
    h.state_mut().run(modelcraft_engine::Command::SetPrimitive { id, primitive });
    h.key_press(Key::Num3);
    h.run();
    let m = mesh(&mut h);
    let want = texel_density(&m).unwrap().powi(2);
    let border: Vec<u32> = (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).collect();
    let top = |inner: bool| {
        border
            .iter()
            .copied()
            .find(|e| {
                let p = m.position(m.edge_vertices(*e).0);
                p.y > 0.5 && (p.length() < 1.3) == inner
            })
            .unwrap()
    };
    h.state_mut().components = [top(false), top(true)].into_iter().collect();
    palette(&mut h, "Bridge Edge Loops…");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(matches!(steps(&h).last(), Some(StepOp::BridgeLoops { .. })), "{:?}", steps(&h));
    let out = mesh(&mut h);
    assert!(out.face_count() > m.face_count());
    assert!(out.has_uvs(), "the bridge kept the UVs");
    assert!(out.corner_uvs().iter().all(|u| u.is_finite()));
    // The bridge faces unfold at the tube's texel density, not as thin 0..1 strips.
    for f in m.face_count() as u32..out.face_count() as u32 {
        let r = face_uv_area(&out, f) / face_area(&out, f).max(1e-12);
        assert!(r > want * 0.8 && r < want * 1.2, "bridge face {f}: ratio {r} against {want}");
    }
}

#[test]
fn an_even_remesh_from_the_palette_keeps_uvs() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let before = mesh(&mut h);
    let want = texel_density(&before).unwrap().powi(2);
    palette(&mut h, "Even Remesh");
    assert!(steps(&h).iter().any(|s| matches!(s, StepOp::EvenRemesh { .. })), "{:?}", steps(&h));
    assert!(h.state().status.starts_with("Even remesh:"), "{}", h.state().status);
    let out = mesh(&mut h);
    assert!(out.face_count() > before.face_count());
    assert!(out.has_uvs(), "the remeshed quads took the cube's UVs");
    let share = share_at_density(&out, want, 0.5, 1.5);
    assert!(share > 0.9, "only {share} of the surface at the texel density");
}
