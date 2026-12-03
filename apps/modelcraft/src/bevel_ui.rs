//! The bevel fields shared by the generators with bevelled caps (Extrude and Text): width,
//! segments, shape and which caps. The width and segments are drag fields (one undo step per
//! drag); the pickers are combo boxes that work from the keyboard.

use modelcraft_engine::ops::cap_bevel::{BevelEnds, BevelShape, CapBevel, MAX_SEGMENTS, MAX_WIDTH};
use modelcraft_engine::scene::ObjectId;

use crate::generator_ui::pick;
use crate::panels::{drag, set_name};

fn shape_label(s: BevelShape) -> String {
    match s {
        BevelShape::Chamfer => tl!("Chamfer"),
        BevelShape::Round => tl!("Round"),
    }
}

/// `faces` names the ends as text does (front and back) instead of start and end.
fn ends_label(e: BevelEnds, faces: bool) -> String {
    match (e, faces) {
        (BevelEnds::Both, false) => tl!("Both caps"),
        (BevelEnds::Start, false) => tl!("Start cap"),
        (BevelEnds::End, false) => tl!("End cap"),
        (BevelEnds::Both, true) => tl!("Front and back"),
        (BevelEnds::Start, true) => tl!("Back"),
        (BevelEnds::End, true) => tl!("Front"),
    }
}

/// The bevel fields. Pushes the drag fields' responses to `drags`; returns true when a picker
/// changed (a discrete edit that commits at once).
pub fn fields(ui: &mut egui::Ui, id: ObjectId, bevel: &mut CapBevel, drags: &mut Vec<egui::Response>, faces: bool) -> bool {
    let mut discrete = false;
    ui.horizontal(|ui| drags.push(drag(ui, &mut bevel.width, 0.002, 0.0..=MAX_WIDTH, tl!("Bevel width"))));
    ui.horizontal(|ui| {
        let name = tl!("Bevel segments");
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(&mut bevel.segments).speed(0.2).range(1..=MAX_SEGMENTS));
        set_name(ui, &r, name);
        drags.push(r);
    });
    let shapes: Vec<String> = BevelShape::ALL.iter().map(|s| shape_label(*s)).collect();
    let cur = BevelShape::ALL.iter().position(|s| *s == bevel.shape).unwrap_or(0);
    if let Some(i) = pick(ui, ("bevel-shape", id.0), tl!("Bevel shape"), cur, &shapes)
        && let Some(s) = BevelShape::ALL.get(i)
    {
        bevel.shape = *s;
        discrete = true;
    }
    let ends: Vec<String> = BevelEnds::ALL.iter().map(|e| ends_label(*e, faces)).collect();
    let cur = BevelEnds::ALL.iter().position(|e| *e == bevel.ends).unwrap_or(0);
    if let Some(i) = pick(ui, ("bevel-ends", id.0), tl!("Bevel on"), cur, &ends)
        && let Some(e) = BevelEnds::ALL.get(i)
    {
        bevel.ends = *e;
        discrete = true;
    }
    discrete
}
