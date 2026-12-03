//! Choosing single hair guides and editing them. While grooming, a click near a guide chooses it
//! and Shift+click adds or removes it. Select Next and Select Previous step through the guides by
//! number, and the Guide number field takes a typed number. The chosen guides can then be bent
//! toward a typed tip offset, lengthened, shortened or straightened.
//!
//! The choice is window state, like a component selection, and is not saved. Every edit is a
//! `hair edit_guides` command, so it is undoable, journaled and scriptable. The viewport draws
//! chosen guides in their own colour, and the Properties line says which they are.

use egui::{Rect, RichText};
use modelcraft_engine::Command;
use modelcraft_engine::hair::HairCommand;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_hair::GuideEdit;

use crate::app::ModelApp;
use crate::hair_ui::{HairAction, target_hair};
use crate::panels::set_name;
use crate::theme;

/// How near, in pixels, a click must land to a guide point to choose that guide.
const PICK_PIXELS: f32 = 10.0;
/// Most guide points looked at for one click, so a huge groom cannot stall a click.
const MAX_PICK_POINTS: usize = 2_000_000;
/// Lengthen and Shorten scale the chosen guides by these.
const LONGER: f32 = 1.25;
const SHORTER: f32 = 0.8;
/// The colour chosen guides are drawn in.
pub const CHOSEN_COLOR: [f32; 4] = [0.35, 0.85, 1.0, 1.0];

/// The guides chosen for editing.
#[derive(Clone, Debug, Default)]
pub struct GuidePick {
    /// The hair the chosen guides belong to.
    pub hair: Option<ObjectId>,
    /// The chosen guides by number, sorted, each once.
    pub guides: Vec<u32>,
    /// The tip offset Bend uses, in the emitter's units.
    pub bend: [f32; 3],
}

fn guide_count(app: &ModelApp, hair: ObjectId) -> usize {
    match app.doc.scene.get(hair).map(|o| &o.kind) {
        Some(ObjectKind::Hair { hair }) => hair.guides.len(),
        _ => 0,
    }
}

/// The chosen guides of `hair`: empty when the choice belongs to other hair, without numbers a
/// regrow has left past the end.
pub fn chosen(app: &ModelApp, hair: ObjectId) -> Vec<u32> {
    if app.groom.pick.hair != Some(hair) {
        return Vec::new();
    }
    let count = guide_count(app, hair);
    app.groom.pick.guides.iter().copied().filter(|g| (*g as usize) < count).collect()
}

fn set(app: &mut ModelApp, hair: ObjectId, mut guides: Vec<u32>) {
    guides.sort_unstable();
    guides.dedup();
    app.status = match guides.as_slice() {
        [] => tl!("No hair guide chosen"),
        [one] => crate::tlf!("Hair guide {number} chosen", number = one),
        many => crate::tlf!("{count} hair guides chosen", count = many.len()),
    };
    app.groom.pick.hair = Some(hair);
    app.groom.pick.guides = guides;
}

/// Run one of the single-guide actions.
pub fn act(app: &mut ModelApp, a: HairAction) {
    let Some(hair) = target_hair(app) else {
        app.status = tl!("Select hair first");
        return;
    };
    let count = u32::try_from(guide_count(app, hair)).unwrap_or(u32::MAX);
    let now = chosen(app, hair);
    match a {
        HairAction::NextGuide | HairAction::PreviousGuide => {
            if count == 0 {
                app.status = tl!("This hair has no guides");
                return;
            }
            let next = match (a, now.last(), now.first()) {
                (HairAction::NextGuide, Some(g), _) => (g + 1) % count,
                (HairAction::NextGuide, None, _) => 0,
                (_, _, Some(g)) => (g + count - 1) % count,
                (_, _, None) => count - 1,
            };
            set(app, hair, vec![next]);
        }
        HairAction::ClearGuides => set(app, hair, Vec::new()),
        HairAction::BendGuides => {
            let offset = app.groom.pick.bend;
            edit(app, hair, now, GuideEdit::Bend { offset });
        }
        HairAction::LengthenGuides => edit(app, hair, now, GuideEdit::Length { factor: LONGER }),
        HairAction::ShortenGuides => edit(app, hair, now, GuideEdit::Length { factor: SHORTER }),
        HairAction::StraightenGuides => edit(app, hair, now, GuideEdit::Straighten),
        _ => {}
    }
}

fn edit(app: &mut ModelApp, hair: ObjectId, guides: Vec<u32>, edit: GuideEdit) {
    if guides.is_empty() {
        app.status = tl!("Choose hair guides first: click near one while grooming, or use Select Next Hair Guide");
        return;
    }
    let n = guides.len();
    if app.run(Command::Hair(HairCommand::EditGuides { id: hair, guides, edit })) {
        app.status = crate::tlf!("{count} hair guides edited", count = n);
    }
}

/// A click near a guide of `hair` while grooming chooses it; Shift+click adds or removes it.
/// Returns whether the click was taken (a click away from every guide is left to the view).
pub fn click(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect, hair: ObjectId, emitter: ObjectId) -> bool {
    if !resp.clicked() {
        return false;
    }
    let Some(at) = resp.interact_pointer_pos() else { return false };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    let Some(ObjectKind::Hair { hair: data }) = app.doc.scene.get(hair).map(|o| o.kind.clone()) else { return false };
    let shown = data.at_frame(app.doc.scene.anim.frame);
    let guides = &shown.guides;
    let world = app.doc.scene.world_matrix(emitter);
    let looked_at = guides.len().min(MAX_PICK_POINTS / guides.points_per_strand().max(1));
    let mut best: Option<(f32, u32)> = None;
    for g in 0..looked_at {
        for p in guides.strand(g) {
            let Some(s) = crate::viewport::to_screen(&cam, rect, world.transform_point3(*p)) else { continue };
            let d = s.distance(at);
            if d <= PICK_PIXELS && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, u32::try_from(g).unwrap_or(u32::MAX)));
            }
        }
    }
    let Some((_, g)) = best else { return false };
    let mut now = if ui.input(|i| i.modifiers.shift) { chosen(app, hair) } else { Vec::new() };
    match now.iter().position(|x| *x == g) {
        Some(k) => {
            now.remove(k);
        }
        None => now.push(g),
    }
    set(app, hair, now);
    true
}

fn button(app: &mut ModelApp, ui: &mut egui::Ui, a: HairAction) {
    let r = ui.button(a.label()).on_hover_text(crate::actions::Action::Hair(a).shortcut_text(app));
    if r.clicked() {
        act(app, a);
    }
}

/// The Single Guides part of the hair's Properties.
pub fn properties(app: &mut ModelApp, ui: &mut egui::Ui, hair: ObjectId) {
    let count = guide_count(app, hair);
    let now = chosen(app, hair);
    ui.add_space(6.0);
    ui.label(RichText::new(tl!("Single Guides")).strong());
    let line = match now.as_slice() {
        [] => tl!("No guide chosen: click near a guide while grooming (Shift+click adds), or step through them"),
        [one] => crate::tlf!("Guide {number} of {count} chosen", number = one, count = count),
        many => crate::tlf!("{count} guides chosen", count = many.len()),
    };
    ui.label(RichText::new(line).color(theme::text_dim()).small());
    let last = u32::try_from(count.saturating_sub(1)).unwrap_or(u32::MAX);
    let mut number = now.first().copied().unwrap_or(0);
    let r = ui.add(egui::DragValue::new(&mut number).range(0..=last).speed(1.0).prefix(tl!("Guide ")));
    set_name(ui, &r, tl!("Guide number"));
    if r.changed() && count > 0 {
        set(app, hair, vec![number.min(last)]);
    }
    ui.horizontal_wrapped(|ui| {
        for a in [HairAction::PreviousGuide, HairAction::NextGuide, HairAction::ClearGuides] {
            button(app, ui, a);
        }
    });
    ui.horizontal(|ui| {
        for (axis, name) in [(0, tl!("Bend tip X")), (1, tl!("Bend tip Y")), (2, tl!("Bend tip Z"))] {
            let r = ui.add(
                egui::DragValue::new(&mut app.groom.pick.bend[axis]).speed(0.005).range(-1000.0..=1000.0).max_decimals(3).prefix(["X ", "Y ", "Z "][axis]),
            );
            set_name(ui, &r, name);
        }
    });
    ui.horizontal_wrapped(|ui| {
        for a in [HairAction::BendGuides, HairAction::LengthenGuides, HairAction::ShortenGuides, HairAction::StraightenGuides] {
            button(app, ui, a);
        }
    });
}
