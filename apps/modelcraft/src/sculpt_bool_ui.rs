//! Boolean parts while sculpting: put the selected objects inside a boolean that shows the result
//! live, give each part a role (Union, Subtract, Intersect), sculpt any part and see the boolean
//! follow when the stroke ends, and make the result a mesh of its own. Each runs one `live_bool`
//! command ([`modelcraft_engine::LiveBoolCommand`]), so it is one undo step; they are in the Sculpt
//! menu, the palette and the Sculpt panel's Boolean Parts section.
//!
//! The part being sculpted is hidden inside the boolean, so the viewport outlines it in the colour
//! of its role, and draws it whole while a stroke runs (the boolean keeps its last result until the
//! stroke ends).

use std::collections::HashMap;

use egui::RichText;
use glam::{Mat4, Vec3};
use modelcraft_engine::ops::boolean::BoolOp;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::{Command, LiveBoolCommand};

use crate::app::{ModelApp, Workspace};
use crate::theme;

/// Above this many triangles the part is not outlined (the edge table would be too large).
const MAX_OUTLINE_TRIANGLES: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Put the selection inside a new boolean, or take the parts out of the one it is in.
    Toggle,
    Role(BoolOp),
    MakeReal,
}

pub const ALL: [Op; 5] = [Op::Toggle, Op::Role(BoolOp::Union), Op::Role(BoolOp::Subtract), Op::Role(BoolOp::Intersect), Op::MakeReal];

pub fn role_label(r: BoolOp) -> String {
    match r {
        BoolOp::Union => tl!("Union"),
        BoolOp::Subtract => tl!("Subtract"),
        BoolOp::Intersect => tl!("Intersect"),
    }
}

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Toggle => tl!("Boolean Parts"),
            Op::Role(r) => crate::tlf!("Part Role: {role}", role = role_label(r)),
            Op::MakeReal => tl!("Make Boolean Real"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Toggle => "sculpt.boolean_parts",
            Op::Role(BoolOp::Union) => "sculpt.part_union",
            Op::Role(BoolOp::Subtract) => "sculpt.part_subtract",
            Op::Role(BoolOp::Intersect) => "sculpt.part_intersect",
            Op::MakeReal => "sculpt.make_boolean_real",
        }
    }
}

/// The silhouette edge table of the part being sculpted, kept while its triangles stay the same.
#[derive(Default)]
pub struct State {
    edges: Option<((u64, u64, usize, u64), Vec<[u32; 4]>)>,
}

/// The boolean the active object (or the part being sculpted) belongs to, or is.
fn boolean(app: &ModelApp) -> Option<modelcraft_engine::scene::ObjectId> {
    let scene = &app.doc.scene;
    let is_bool = |id| matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Generator { generator: Generator::Boolean { .. } }));
    let from = |id| if is_bool(id) { Some(id) } else { scene.boolean_of(id) };
    app.doc.sculpt.as_ref().and_then(|s| scene.boolean_of(s.id)).or_else(|| app.active().and_then(from))
}

/// The part being sculpted, when it is a boolean part.
pub fn sculpted_part(app: &ModelApp) -> Option<modelcraft_engine::scene::ObjectId> {
    app.doc.sculpt.as_ref().map(|s| s.id).filter(|id| app.doc.scene.boolean_of(*id).is_some())
}

/// What to sculpt when the active object is a boolean: the part already being sculpted, else its
/// first mesh part.
pub fn sculpt_target(app: &ModelApp) -> Option<modelcraft_engine::scene::ObjectId> {
    let scene = &app.doc.scene;
    let a = app.active()?;
    let ObjectKind::Generator { generator: g @ Generator::Boolean { .. } } = &scene.get(a)?.kind else { return None };
    let parts = scene.generator_inputs(a, g);
    if let Some(s) = app.doc.sculpt.as_ref().filter(|s| parts.contains(&s.id)) {
        return Some(s.id);
    }
    parts.into_iter().find(|p| matches!(scene.get(*p).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })))
}

/// Run one operation.
pub fn run(app: &mut ModelApp, op: Op) {
    match op {
        Op::Toggle => match boolean(app) {
            Some(id) => {
                if app.run(Command::LiveBool(LiveBoolCommand::Ungroup { id })) {
                    app.status = tl!("The parts are separate objects again");
                    if app.workspace == Workspace::Sculpt {
                        app.begin_sculpt();
                    }
                }
            }
            None => {
                // In the order picked: the first part that adds is the base.
                let ids = app.selection.clone();
                if ids.len() < 2 {
                    app.status = tl!("Select two or more closed objects to make boolean parts");
                    return;
                }
                if app.run(Command::LiveBool(LiveBoolCommand::Group { ids })) {
                    app.status = tl!("Boolean parts: give each part a role, then sculpt it");
                    if app.workspace == Workspace::Sculpt {
                        app.begin_sculpt();
                    }
                }
            }
        },
        Op::Role(role) => {
            let ids = match sculpted_part(app) {
                Some(p) => vec![p],
                None => app.selection.iter().copied().filter(|id| app.doc.scene.boolean_of(*id).is_some()).collect(),
            };
            if ids.is_empty() {
                app.status = tl!("Sculpt or select a boolean part first");
                return;
            }
            if app.run(Command::LiveBool(LiveBoolCommand::SetRole { ids, role: Some(role) })) {
                app.status = crate::tlf!("Part role: {role}", role = role_label(role));
            }
        }
        Op::MakeReal => {
            let Some(id) = boolean(app) else {
                app.status = tl!("Sculpt or select a boolean part first");
                return;
            };
            if app.run(Command::LiveBool(LiveBoolCommand::MakeReal { id })) {
                app.status = tl!("Made the boolean real; the parts are kept, hidden");
                if app.workspace == Workspace::Sculpt {
                    app.begin_sculpt();
                }
            }
        }
    }
}

/// The Sculpt panel's section: the role of the part being sculpted and the list of parts (picking
/// one sculpts it).
pub fn section(app: &mut ModelApp, ui: &mut egui::Ui) {
    let Some(b) = boolean(app) else { return };
    let scene = &app.doc.scene;
    let Some(ObjectKind::Generator { generator: g }) = scene.get(b).map(|o| &o.kind) else { return };
    let parts: Vec<(modelcraft_engine::scene::ObjectId, String, BoolOp)> = scene
        .generator_inputs(b, g)
        .into_iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let o = scene.get(p)?;
            let role = o.bool_role.unwrap_or(if i == 0 { BoolOp::Union } else { BoolOp::Subtract });
            Some((p, o.name.clone(), role))
        })
        .collect();
    let current = sculpted_part(app);
    let error = app.doc.eval.evaluate(&app.doc.scene, b).errors.first().map(|e| e.message.clone());
    crate::theme::Section::new(tl!("Boolean Parts")).default_open(true).show(ui, |ui| {
        if let Some(part) = current
            && let Some((_, _, now)) = parts.iter().find(|(p, ..)| *p == part)
        {
            ui.label(tl!("Part role"));
            ui.horizontal(|ui| {
                for r in [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect] {
                    let r_resp = ui.radio(*now == r, role_label(r));
                    let label = crate::tlf!("{role}, part role", role = role_label(r));
                    ui.ctx().accesskit_node_builder(r_resp.id, |n| n.set_label(label));
                    if r_resp.clicked() && *now != r {
                        run(app, Op::Role(r));
                    }
                }
            });
        }
        ui.label(RichText::new(tl!("Parts (pick one to sculpt it)")).color(theme::text_dim()).small());
        for (p, name, role) in &parts {
            let text = crate::tlf!("{name} ({role})", name = name, role = role_label(*role));
            if ui.selectable_label(current == Some(*p), text).clicked() && current != Some(*p) {
                app.selection = vec![*p];
                app.components.clear();
                app.begin_sculpt();
            }
        }
        if let Some(e) = error {
            ui.label(RichText::new(crate::tlf!("Cannot combine: {error}", error = e)).small());
        }
        ui.horizontal_wrapped(|ui| {
            for op in [Op::MakeReal, Op::Toggle] {
                let text = if op == Op::Toggle { tl!("Release Parts") } else { op.label() };
                if ui.button(text).clicked() {
                    run(app, op);
                }
            }
        });
    });
}

/// The part being sculpted, drawn whole while a stroke runs on it (the boolean shows its last
/// result until the stroke ends).
pub fn drawn_part(app: &ModelApp) -> Option<modelcraft_engine::scene::ObjectId> {
    sculpted_part(app).filter(|_| app.doc.sculpt.as_ref().is_some_and(|s| s.mesh.in_stroke()))
}

/// The outline of the part being sculpted as seen from `eye` (world space), in its role's colour:
/// the edges between a triangle facing the eye and one facing away, and open edges.
pub fn outline(app: &mut ModelApp, eye: Vec3) -> Vec<(Vec3, Vec3, [f32; 4])> {
    let Some(part) = sculpted_part(app) else { return Vec::new() };
    let role = app.doc.scene.get(part).and_then(|o| o.bool_role).unwrap_or(BoolOp::Union);
    let color = match role {
        BoolOp::Union => [0.45, 0.9, 0.55, 1.0],
        BoolOp::Subtract => [1.0, 0.5, 0.42, 1.0],
        BoolOp::Intersect => [0.5, 0.72, 1.0, 1.0],
    };
    let w: Mat4 = app.doc.scene.world_matrix(part);
    let Some(s) = app.doc.sculpt.as_ref() else { return Vec::new() };
    let tris = s.mesh.triangles();
    if tris.len() > MAX_OUTLINE_TRIANGLES {
        return Vec::new();
    }
    let key = (s.id.0, s.step_id, tris.len(), s.mesh.topology_rev());
    if app.sculpt_bool.edges.as_ref().is_none_or(|(k, _)| *k != key) {
        app.sculpt_bool.edges = Some((key, edge_table(tris)));
    }
    let Some((_, edges)) = &app.sculpt_bool.edges else { return Vec::new() };
    let eye_local = w.inverse().transform_point3(eye);
    let pos = &s.mesh.positions;
    let p = |v: u32| pos.get(v as usize).copied().unwrap_or(Vec3::ZERO);
    let front: Vec<bool> = tris
        .iter()
        .map(|t| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            (b - a).cross(c - a).dot(eye_local - a) > 0.0
        })
        .collect();
    let facing = |t: u32| front.get(t as usize).copied().unwrap_or(false);
    edges
        .iter()
        .filter(|[_, _, t0, t1]| *t1 == u32::MAX || facing(*t0) != facing(*t1))
        .map(|[a, b, ..]| (w.transform_point3(p(*a)), w.transform_point3(p(*b)), color))
        .collect()
}

/// Each edge once, with the one or two triangles on it (`u32::MAX`: none on the other side).
fn edge_table(tris: &[[u32; 3]]) -> Vec<[u32; 4]> {
    let mut at: HashMap<(u32, u32), usize> = HashMap::with_capacity(tris.len() * 3 / 2 + 1);
    let mut edges: Vec<[u32; 4]> = Vec::with_capacity(tris.len() * 3 / 2 + 1);
    for (t, tri) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (tri[k], tri[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            match at.get(&key) {
                Some(&i) => {
                    if let Some(e) = edges.get_mut(i)
                        && e[3] == u32::MAX
                    {
                        e[3] = t as u32;
                    }
                }
                None => {
                    at.insert(key, edges.len());
                    edges.push([key.0, key.1, t as u32, u32::MAX]);
                }
            }
        }
    }
    edges
}
