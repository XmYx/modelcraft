//! The joints and collision groups of a rigid body in the Simulation panel: a list of joints, each
//! with its kind, the body it joins (or the world), its anchor, axis and limits, and a motor or a
//! spring; and the groups the body is in and collides with. Every field has its own accessible
//! name (with the joint's number); every change goes through the `sim set_kind` command like the
//! rest of the panel.

use egui::RichText;
use modelcraft_engine::simulation::rigid::{JointKind, JointSpec, MAX_JOINTS, Motor, RigidSettings, Spring};

use crate::app::ModelApp;
use crate::panels::{drag, set_name};
use crate::sim_ui::{check, combo};
use crate::theme;

/// Most collision groups.
pub const GROUPS: u16 = 16;

pub fn kind_label(k: JointKind) -> String {
    match k {
        JointKind::Fixed => tl!("Fixed"),
        JointKind::Hinge => tl!("Hinge"),
        JointKind::Point => tl!("Ball"),
        JointKind::Slider => tl!("Slider"),
        JointKind::Spring => tl!("Spring"),
    }
}

/// Three numbers in a row, named "`name` X/Y/Z".
fn vec3(ui: &mut egui::Ui, v: &mut [f32; 3], speed: f32, name: &str, drags: &mut Vec<egui::Response>) {
    ui.horizontal(|ui| {
        for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
            drags.push(drag(ui, &mut v[k], speed, -100_000.0..=100_000.0, format!("{name} {axis}")));
        }
    });
}

/// The joint list and the collision groups. `bodies` are the other rigid bodies' mesh ids and
/// names. Returns whether a discrete change (a combo, a check box, a button) was made; number
/// fields report through `drags`.
pub fn fields(ui: &mut egui::Ui, r: &mut RigidSettings, owner: u64, bodies: &[(u64, String)], drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    ui.label(RichText::new(tl!("Joints")).strong());
    let mut remove = None;
    for (i, j) in r.joints.iter_mut().enumerate() {
        let n = i + 1;
        ui.separator();
        let kinds: Vec<(JointKind, String)> =
            [JointKind::Fixed, JointKind::Hinge, JointKind::Point, JointKind::Slider, JointKind::Spring].iter().map(|k| (*k, kind_label(*k))).collect();
        discrete |= combo(ui, ("joint-kind", owner ^ (i as u64) << 32), crate::tlf!("Joint {n} kind", n = n), &mut j.kind, &kinds);
        let mut others: Vec<(Option<u64>, String)> = vec![(None, tl!("The world"))];
        others.extend(bodies.iter().filter(|(id, _)| *id != owner).map(|(id, name)| (Some(*id), name.clone())));
        // A joint to a body that is gone shows as the world until it is changed.
        let mut other = j.other.filter(|o| others.iter().any(|(id, _)| *id == Some(*o)));
        if combo(ui, ("joint-other", owner ^ (i as u64) << 32), crate::tlf!("Joint {n} joins", n = n), &mut other, &others) {
            j.other = other;
            discrete = true;
        }
        vec3(ui, &mut j.anchor, 0.01, &crate::tlf!("Joint {n} anchor", n = n), drags);
        if matches!(j.kind, JointKind::Hinge | JointKind::Slider) {
            vec3(ui, &mut j.axis, 0.01, &crate::tlf!("Joint {n} axis", n = n), drags);
            let mut limited = j.limit.is_some();
            if check(ui, &mut limited, crate::tlf!("Joint {n} limits", n = n)) {
                j.limit = limited.then_some(if j.kind == JointKind::Hinge { [-45.0, 45.0] } else { [-1.0, 1.0] });
                discrete = true;
            }
            if let Some(l) = &mut j.limit {
                ui.horizontal(|ui| {
                    let unit = if j.kind == JointKind::Hinge { tl!("degrees") } else { tl!("metres") };
                    drags.push(drag(ui, &mut l[0], 0.1, -100_000.0..=100_000.0, crate::tlf!("Joint {n} lowest ({unit})", n = n, unit = unit.clone())));
                    drags.push(drag(ui, &mut l[1], 0.1, -100_000.0..=100_000.0, crate::tlf!("Joint {n} highest ({unit})", n = n, unit = unit)));
                });
            }
            let mut motor = j.motor.is_some();
            if check(ui, &mut motor, crate::tlf!("Joint {n} motor", n = n)) {
                j.motor = motor.then_some(Motor { speed: if j.kind == JointKind::Hinge { 90.0 } else { 1.0 }, max_force: 0.0 });
                if motor {
                    j.spring = None;
                }
                discrete = true;
            }
            if let Some(m) = &mut j.motor {
                ui.horizontal(|ui| {
                    drags.push(drag(ui, &mut m.speed, 0.5, -100_000.0..=100_000.0, crate::tlf!("Joint {n} motor speed", n = n)));
                    drags.push(drag(ui, &mut m.max_force, 1.0, 0.0..=1e9, crate::tlf!("Joint {n} motor strength (0: any)", n = n)));
                });
            }
        }
        if matches!(j.kind, JointKind::Hinge | JointKind::Slider | JointKind::Spring) {
            let mut sprung = j.spring.is_some();
            if j.kind != JointKind::Spring && check(ui, &mut sprung, crate::tlf!("Joint {n} spring", n = n)) {
                j.spring = sprung.then(Spring::default);
                if sprung {
                    j.motor = None;
                }
                discrete = true;
            }
            if j.kind == JointKind::Spring && j.spring.is_none() {
                j.spring = Some(Spring { target: 1.0, ..Spring::default() });
                discrete = true;
            }
            if let Some(s) = &mut j.spring {
                ui.horizontal(|ui| {
                    drags.push(drag(ui, &mut s.stiffness, 1.0, 0.0..=1e9, crate::tlf!("Joint {n} stiffness", n = n)));
                    drags.push(drag(ui, &mut s.damping, 0.1, 0.0..=1e9, crate::tlf!("Joint {n} damping", n = n)));
                    let name = match j.kind {
                        JointKind::Hinge => crate::tlf!("Joint {n} rest angle", n = n),
                        JointKind::Slider => crate::tlf!("Joint {n} rest position", n = n),
                        _ => crate::tlf!("Joint {n} rest length", n = n),
                    };
                    drags.push(drag(ui, &mut s.target, 0.01, -100_000.0..=100_000.0, name));
                });
            }
            if j.kind == JointKind::Spring {
                let mut end = j.other_anchor.unwrap_or(j.anchor);
                vec3(ui, &mut end, 0.01, &crate::tlf!("Joint {n} other end", n = n), drags);
                j.other_anchor = Some(end);
            }
        }
        let rm = ui.button(crate::tlf!("Remove joint {n}", n = n));
        if rm.clicked() {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        r.joints.remove(i);
        discrete = true;
    }
    let add = ui.add_enabled(r.joints.len() < MAX_JOINTS, egui::Button::new(tl!("Add Joint")));
    set_name(ui, &add, tl!("Add Joint"));
    if add.clicked() {
        r.joints.push(JointSpec::new(JointKind::Hinge, None, [0.0; 3]));
        discrete = true;
    }
    ui.separator();
    ui.label(RichText::new(tl!("Collision groups")).strong());
    ui.label(RichText::new(tl!("Two bodies collide when each is in a group the other collides with")).color(theme::text_dim()).small());
    egui::CollapsingHeader::new(tl!("Groups")).id_salt(("rigid-groups", owner)).show(ui, |ui| {
        for g in 0..GROUPS {
            ui.horizontal(|ui| {
                let bit = 1u16 << g;
                let (mut member, mut hits) = (r.groups & bit != 0, r.collides_with & bit != 0);
                if check(ui, &mut member, crate::tlf!("In group {g}", g = g + 1)) {
                    r.groups ^= bit;
                    discrete = true;
                }
                if check(ui, &mut hits, crate::tlf!("Collides with group {g}", g = g + 1)) {
                    r.collides_with ^= bit;
                    discrete = true;
                }
            });
        }
    });
    discrete
}

/// Most line segments drawn for joints.
const MAX_JOINT_SEGMENTS: usize = 20_000;

/// World-space line segments showing the joints of every visible rigid body (where they are at the
/// simulation's start): a cross at the anchor, the axis of a hinge or slider, a line to the body
/// joined, and a zigzag for a spring.
pub fn joint_lines(app: &ModelApp) -> Vec<([f32; 3], [f32; 3], [f32; 4])> {
    use glam::Vec3;
    use modelcraft_engine::scene::ObjectKind;
    use modelcraft_engine::simulation::SimKind;
    let scene = &app.doc.scene;
    let mut out: Vec<([f32; 3], [f32; 3], [f32; 4])> = Vec::new();
    for o in scene.objects().iter().filter(|o| scene.visible(o.id)) {
        let ObjectKind::Sim { sim } = &o.kind else { continue };
        let SimKind::Rigid(r) = &sim.kind else { continue };
        let selected = app.selection.contains(&o.id) || o.parent.is_some_and(|p| app.selection.contains(&p));
        let color = if selected { [1.0, 0.75, 0.30, 1.0] } else { [0.75, 0.55, 0.25, 0.8] };
        let mut seg = |a: Vec3, b: Vec3| {
            if out.len() < MAX_JOINT_SEGMENTS && a.is_finite() && b.is_finite() {
                out.push((a.to_array(), b.to_array(), color));
            }
        };
        for j in &r.joints {
            let a = Vec3::from_array(j.anchor);
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                seg(a - axis * 0.08, a + axis * 0.08);
            }
            if matches!(j.kind, JointKind::Hinge | JointKind::Slider) {
                let d = Vec3::from_array(j.axis).normalize_or(Vec3::Y) * 0.4;
                seg(a - d, a + d);
            }
            let other = j.other.and_then(|id| scene.get(modelcraft_engine::scene::ObjectId(id))).map(|m| scene.world_matrix(m.id).transform_point3(Vec3::ZERO));
            if j.kind == JointKind::Spring {
                let b = j.other_anchor.map_or(a, Vec3::from_array);
                let d = b - a;
                let side = d.cross(if d.normalize_or_zero().y.abs() > 0.9 { Vec3::X } else { Vec3::Y }).normalize_or_zero() * 0.06;
                let mut last = a;
                for k in 1..=10 {
                    let p = a + d * (k as f32 / 10.0) + if k < 10 { side * if k % 2 == 0 { 1.0 } else { -1.0 } } else { Vec3::ZERO };
                    seg(last, p);
                    last = p;
                }
            } else if let Some(b) = other {
                seg(a, b);
            }
        }
    }
    out
}
