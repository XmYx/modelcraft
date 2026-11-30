//! Hair as geometry in the app: instanced fur (copies of an object at every strand), hair turned
//! into cards or tubes, and fibres grown out of a mesh as polygons. The Properties section of a
//! hair object edits the fur and the conversion by typing; the Hair menu and the command palette
//! run the same [`HairCommand`]s.

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::hair::HairCommand;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_hair::{Amount, FurAlign, FurSpec, GeometrySpec, GrowSpec, MAX_TUBE_SIDES, StrandSet, StrandShape};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::sim_ui::{check, combo};
use crate::theme;

/// Most hairs one conversion from the menu turns into polygons.
pub const MENU_MAX_STRANDS: u32 = 100_000;

/// What the conversion section is set to (kept per window, not in the document).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoUi {
    pub curves: StrandSet,
    pub geometry: GeometrySpec,
    /// Whether `geometry` was typed by the user; otherwise the engine sizes it to the groom.
    pub typed: bool,
    /// Fur settings being edited for one hair object.
    pub fur: Option<(ObjectId, FurSpec)>,
    /// The Grow Fibres window, while it is open.
    pub fibres: Option<FibreDraft>,
}

/// What the Grow Fibres window is set to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FibreDraft {
    pub mesh: ObjectId,
    pub count: u32,
    pub length: f32,
    pub length_jitter: f32,
    /// How far the tips droop, as a share of the length.
    pub droop: f32,
    pub sides: u32,
    pub root_width: f32,
    pub tip_width: f32,
    pub masked: bool,
    pub seed: u64,
    focus_pending: bool,
}

impl FibreDraft {
    /// Sizes that suit `mesh`: fibres a seventh of its diagonal long.
    pub fn for_mesh(mesh: ObjectId, diagonal: f32) -> FibreDraft {
        let length = (diagonal * 0.15).max(1e-3);
        FibreDraft {
            mesh,
            count: 500,
            length,
            length_jitter: 0.2,
            droop: 0.0,
            sides: 6,
            root_width: length * 0.06,
            tip_width: length * 0.02,
            masked: true,
            seed: 1,
            focus_pending: true,
        }
    }

    /// The command the window runs.
    pub fn command(&self) -> HairCommand {
        let grow = GrowSpec {
            amount: Amount::Count(self.count as usize),
            length: self.length,
            length_jitter: self.length_jitter,
            seed: self.seed,
            bend: glam::Vec3::new(0.0, -self.droop, 0.0),
            ..GrowSpec::default()
        };
        let geometry = GeometrySpec { shape: StrandShape::Tube { sides: self.sides }, root_width: self.root_width, tip_width: self.tip_width };
        HairCommand::Fibres { mesh: self.mesh, grow: Some(grow), geometry: Some(geometry), masked: self.masked, name: None }
    }
}

impl Default for GeoUi {
    fn default() -> GeoUi {
        GeoUi { curves: StrandSet::Guides, geometry: GeometrySpec::default(), typed: false, fur: None, fibres: None }
    }
}

/// Turn the target hair into cards (from the guides) or tubes (from the hairs). Typed sizes in
/// Properties are used when there are any; otherwise the engine sizes them to the groom.
pub fn to_mesh(app: &mut ModelApp, tubes: bool) {
    let Some(id) = crate::hair_ui::target_hair(app) else {
        app.status = tl!("Select hair first");
        return;
    };
    let geo = app.groom.geo;
    let geometry = geo.typed.then(|| {
        let shape = match (tubes, geo.geometry.shape) {
            (false, _) => StrandShape::Card,
            (true, StrandShape::Tube { sides }) => StrandShape::Tube { sides },
            (true, StrandShape::Card) => StrandShape::Tube { sides: 6 },
        };
        GeometrySpec { shape, ..geo.geometry }
    });
    let curves = if geo.typed {
        geo.curves
    } else if tubes {
        StrandSet::Strands
    } else {
        StrandSet::Guides
    };
    if app.run(Command::Hair(HairCommand::ToMesh { id, curves, geometry, max: Some(MENU_MAX_STRANDS), name: None })) {
        app.status = if tubes { tl!("Hair turned into tubes: a new mesh object") } else { tl!("Hair turned into cards: a new mesh object") };
    }
}

/// Open the Grow Fibres window for the selected mesh.
pub fn grow_fibres(app: &mut ModelApp) {
    let Some(mesh) = app.active().filter(|id| matches!(app.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))) else {
        app.status = tl!("Select the mesh to grow fibres on first");
        return;
    };
    let (lo, hi) = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh.bounds();
    let diagonal = (hi - lo).length();
    app.groom.geo.fibres = Some(FibreDraft::for_mesh(mesh, if diagonal.is_finite() { diagonal } else { 1.0 }));
    app.status = tl!("Grow Fibres: set the count and sizes, then Grow (Enter); Escape closes");
}

/// The Grow Fibres window (drawn every frame while it is open). Escape or Cancel closes it; Grow
/// runs one command and closes it.
pub fn window(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut w) = app.groom.geo.fibres.take() else { return };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.status = tl!("Grow Fibres closed");
        return;
    }
    let (mut grow, mut cancel) = (false, false);
    egui::Window::new(tl!("Grow Fibres")).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_TOP, [-12.0, 60.0]).show(ctx, |ui| {
        ui.label(tl!("Grows tubes out of the mesh as a new mesh you can sculpt."));
        let mut fields = Vec::new();
        egui::Grid::new("fibre-grid").num_columns(2).show(ui, |ui| {
            ui.label(tl!("Fibre count"));
            let r = ui.add(egui::DragValue::new(&mut w.count).speed(5.0).range(1..=200_000));
            set_name(ui, &r, tl!("Fibre count"));
            fields.push(r);
            ui.end_row();
            fields.push(num(ui, &mut w.length, 0.005, 0.0001..=10_000.0, tl!("Fibre length")));
            ui.end_row();
            fields.push(num(ui, &mut w.length_jitter, 0.01, 0.0..=1.0, tl!("Length variation")));
            ui.end_row();
            fields.push(num(ui, &mut w.droop, 0.01, -2.0..=2.0, tl!("Droop")));
            ui.end_row();
            ui.label(tl!("Fibre sides"));
            let r = ui.add(egui::DragValue::new(&mut w.sides).speed(0.1).range(3..=MAX_TUBE_SIDES));
            set_name(ui, &r, tl!("Fibre sides"));
            fields.push(r);
            ui.end_row();
            fields.push(num(ui, &mut w.root_width, 0.001, 0.00001..=1000.0, tl!("Fibre root width")));
            ui.end_row();
            fields.push(num(ui, &mut w.tip_width, 0.001, 0.0..=1000.0, tl!("Fibre tip width")));
            ui.end_row();
            ui.label(tl!("Fibre seed"));
            let r = ui.add(egui::DragValue::new(&mut w.seed).speed(0.2));
            set_name(ui, &r, tl!("Fibre seed"));
            fields.push(r);
            ui.end_row();
        });
        check(ui, &mut w.masked, tl!("Only where the sculpt mask is"));
        if w.focus_pending
            && let Some(first) = fields.first()
        {
            first.request_focus();
            w.focus_pending = false;
        }
        ui.horizontal(|ui| {
            let r = ui.button(tl!("Grow"));
            set_name(ui, &r, tl!("Grow"));
            grow |= r.clicked();
            cancel |= ui.button(tl!("Cancel")).clicked();
        });
        // Enter grows, unless it just finished typing a number.
        let typed = fields.iter().any(|r| r.lost_focus());
        let nothing_focused = ui.ctx().memory(|m| m.focused()).is_none();
        grow |= ui.input(|i| i.key_pressed(egui::Key::Enter) && (i.modifiers.shift || (nothing_focused && !typed)));
    });
    if cancel {
        app.status = tl!("Grow Fibres closed");
        return;
    }
    if grow {
        if app.run(Command::Hair(w.command())) {
            app.status = tl!("Fibres grown as a new mesh object; sculpt them like any mesh");
            return;
        }
        // The status says why; the window stays so the numbers can change.
    }
    app.groom.geo.fibres = Some(w);
}

/// Turn instanced fur on with the default settings, or off.
pub fn toggle_fur(app: &mut ModelApp) {
    let Some(id) = crate::hair_ui::target_hair(app) else {
        app.status = tl!("Select hair first");
        return;
    };
    let on = matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Hair { hair }) if hair.fur.is_some());
    let fur = if on { None } else { Some(FurSpec::default()) };
    if app.run(Command::Hair(HairCommand::SetFur { id, fur })) {
        app.status = if on {
            tl!("Fur copies off: the hair draws its strands")
        } else {
            tl!("Fur copies on: put a mesh inside the hair object to copy it instead of the feather card")
        };
    }
}

fn num(ui: &mut egui::Ui, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, name: String) -> egui::Response {
    ui.label(name.clone());
    let r = ui.add(egui::DragValue::new(v).speed(speed).range(range).max_decimals(4));
    set_name(ui, &r, name);
    r
}

fn committed(r: &egui::Response) -> bool {
    r.drag_stopped() || (r.changed() && !r.dragged())
}

/// The fur and polygon sections of a hair object's Properties.
pub fn properties(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some(ObjectKind::Hair { hair }) = app.doc.scene.get(id).map(|o| o.kind.clone()) else { return };
    fur_section(app, ui, id, hair.fur);
    polygon_section(app, ui, id);
}

fn fur_section(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, fur: Option<FurSpec>) {
    ui.add_space(6.0);
    ui.label(RichText::new(tl!("Fur Copies")).strong());
    let mut on = fur.is_some();
    if check(ui, &mut on, tl!("Place copies at the strands")) {
        toggle_fur(app);
        return;
    }
    let Some(saved) = fur else {
        ui.label(RichText::new(tl!("Off: the hair draws its strands")).color(theme::TEXT_DIM).small());
        return;
    };
    // The draft follows the document unless a field is being dragged.
    if app.groom.geo.fur.is_none_or(|(f, s)| f != id || (s != saved && !ui.ctx().is_using_pointer())) {
        app.groom.geo.fur = Some((id, saved));
    }
    let Some((_, mut spec)) = app.groom.geo.fur else { return };
    let source = match app.doc.scene.generator_input(id).and_then(|c| app.doc.scene.get(c)) {
        Some(o) => crate::tlf!("Copies of {name}", name = o.name),
        None => tl!("Copies of a feather card; put a mesh inside the hair object to copy it instead"),
    };
    ui.label(RichText::new(source).color(theme::TEXT_DIM).small());
    let mut changed = false;
    changed |= combo(
        ui,
        ("fur-source", id.0),
        tl!("Copies at"),
        &mut spec.source,
        &[(StrandSet::Guides, tl!("Each guide")), (StrandSet::Strands, tl!("Each hair"))],
    );
    changed |= combo(
        ui,
        ("fur-align", id.0),
        tl!("Copies point"),
        &mut spec.align,
        &[(FurAlign::Strand, tl!("Along the strand")), (FurAlign::Normal, tl!("Along the surface normal"))],
    );
    changed |= check(ui, &mut spec.scale_by_length, tl!("Scale copies by strand length"));
    egui::Grid::new(("fur-grid", id.0)).num_columns(2).show(ui, |ui| {
        changed |= committed(&num(ui, &mut spec.size, 0.01, 0.0001..=1000.0, tl!("Copy size")));
        ui.end_row();
        changed |= committed(&num(ui, &mut spec.size_variation, 0.01, 0.0..=1.0, tl!("Size variation")));
        ui.end_row();
        changed |= committed(&num(ui, &mut spec.random_roll, 0.5, 0.0..=180.0, tl!("Random roll (degrees)")));
        ui.end_row();
        ui.label(tl!("Most copies"));
        let r = ui.add(egui::DragValue::new(&mut spec.max_instances).speed(10.0).range(1..=modelcraft_hair::MAX_FUR_INSTANCES as u32));
        set_name(ui, &r, tl!("Most copies"));
        changed |= committed(&r);
        ui.end_row();
    });
    app.groom.geo.fur = Some((id, spec));
    if changed && spec != saved {
        app.run(Command::Hair(HairCommand::SetFur { id, fur: Some(spec) }));
    }
}

fn polygon_section(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    ui.add_space(6.0);
    ui.label(RichText::new(tl!("Hair to Polygons")).strong());
    let mut geo = app.groom.geo;
    geo.typed |= combo(
        ui,
        ("geo-curves", id.0),
        tl!("Polygons from"),
        &mut geo.curves,
        &[(StrandSet::Guides, tl!("The guides")), (StrandSet::Strands, tl!("The hairs (up to 100,000)"))],
    );
    let mut tube = matches!(geo.geometry.shape, StrandShape::Tube { .. });
    if combo(ui, ("geo-shape", id.0), tl!("Polygon shape"), &mut tube, &[(false, tl!("Cards")), (true, tl!("Tubes"))]) {
        geo.geometry.shape = if tube { StrandShape::Tube { sides: 6 } } else { StrandShape::Card };
        geo.typed = true;
    }
    egui::Grid::new(("geo-grid", id.0)).num_columns(2).show(ui, |ui| {
        geo.typed |= num(ui, &mut geo.geometry.root_width, 0.001, 0.00001..=1000.0, tl!("Polygon root width")).changed();
        ui.end_row();
        geo.typed |= num(ui, &mut geo.geometry.tip_width, 0.001, 0.0..=1000.0, tl!("Polygon tip width")).changed();
        ui.end_row();
        if let StrandShape::Tube { sides } = &mut geo.geometry.shape {
            ui.label(tl!("Tube sides"));
            let r = ui.add(egui::DragValue::new(sides).speed(0.1).range(3..=MAX_TUBE_SIDES));
            set_name(ui, &r, tl!("Tube sides"));
            geo.typed |= r.changed();
            ui.end_row();
        }
    });
    app.groom.geo = geo;
    if !geo.typed {
        ui.label(RichText::new(tl!("Sizes follow the groom until you type your own")).color(theme::TEXT_DIM).small());
    }
    let r = ui.button(tl!("Make Polygons"));
    set_name(ui, &r, tl!("Make Polygons"));
    if r.clicked() {
        let geometry = geo.typed.then_some(geo.geometry);
        if app.run(Command::Hair(HairCommand::ToMesh { id, curves: geo.curves, geometry, max: Some(MENU_MAX_STRANDS), name: None })) {
            app.status = tl!("Hair turned into polygons: a new mesh object");
        }
    }
}
