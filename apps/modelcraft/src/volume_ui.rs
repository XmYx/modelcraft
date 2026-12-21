//! Volume modeling in the app: Mesh to Volume, Volume Boolean (Union, Subtract, Intersect), Smooth
//! Volume, Dilate Volume, Erode Volume, Volume Noise, Volume Billows and Volume to Mesh. Each runs one `volume`
//! command ([`modelcraft_engine::VolumeCommand`]), so it is one undo step; they are in the Create
//! menu's Volumes submenu and the command palette. The Properties section of a volume object
//! edits its kind, voxel size, iso value, fog density, colour and scatter direction, and adaptivity; every control
//! has a name that starts with its visible label and works from the keyboard.

use std::ops::RangeInclusive;
use std::sync::Arc;

use egui::RichText;
use modelcraft_engine::ops::implicit::Blend;
use modelcraft_engine::ops::sparse_volume::{Filter, GridClass, MAX_VOXEL, MIN_VOXEL};
use modelcraft_engine::scene::volume::{VolumeDetail, VolumeObject};
use modelcraft_engine::scene::{Object, ObjectId, ObjectKind};
use modelcraft_engine::{Command, VolumeCommand};

use crate::app::ModelApp;
use crate::panels::{commit_edit, drag, set_name};
use crate::theme;

/// Band of a volume made from a mesh in the app, in voxels each side of the surface: room for a
/// few dilates and erodes (each narrows it by its distance).
pub const BAND: f32 = 6.0;
/// Voxels across the longest side of a mesh made into a volume.
pub const VOXELS_ACROSS: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// The active closed object as a signed-distance volume.
    FromMesh,
    /// The first selected volume combined with the second.
    Boolean(Blend),
    Smooth,
    /// Grow the surface by one voxel.
    Dilate,
    /// Shrink the surface by one voxel.
    Erode,
    Noise,
    /// Grow a signed distance into billows of smoke (it becomes fog).
    Billow,
    /// The active volume's surface as a new mesh.
    ToMesh,
}

pub const ALL: [Op; 10] = [
    Op::FromMesh,
    Op::Boolean(Blend::Union),
    Op::Boolean(Blend::Subtract),
    Op::Boolean(Blend::Intersect),
    Op::Smooth,
    Op::Dilate,
    Op::Erode,
    Op::Noise,
    Op::Billow,
    Op::ToMesh,
];

pub fn blend_label(b: Blend) -> String {
    match b {
        Blend::Union => tl!("Union"),
        Blend::Subtract => tl!("Subtract"),
        Blend::Intersect => tl!("Intersect"),
    }
}

pub fn kind_label(c: GridClass) -> String {
    match c {
        GridClass::Sdf => tl!("Signed distance"),
        GridClass::Fog => tl!("Fog"),
    }
}

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::FromMesh => tl!("Mesh to Volume"),
            Op::Boolean(b) => crate::tlf!("Volume Boolean: {op}", op = blend_label(b)),
            Op::Smooth => tl!("Smooth Volume"),
            Op::Dilate => tl!("Dilate Volume"),
            Op::Erode => tl!("Erode Volume"),
            Op::Noise => tl!("Volume Noise"),
            Op::Billow => tl!("Volume Billows"),
            Op::ToMesh => tl!("Volume to Mesh"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::FromMesh => "volume.from_mesh",
            Op::Boolean(Blend::Union) => "volume.union",
            Op::Boolean(Blend::Subtract) => "volume.subtract",
            Op::Boolean(Blend::Intersect) => "volume.intersect",
            Op::Smooth => "volume.smooth",
            Op::Dilate => "volume.dilate",
            Op::Erode => "volume.erode",
            Op::Noise => "volume.noise",
            Op::Billow => "volume.billow",
            Op::ToMesh => "volume.to_mesh",
        }
    }
}

/// The voxel size for making a volume of object `id`: its longest side over [`VOXELS_ACROSS`].
fn voxel_for(app: &mut ModelApp, id: ObjectId) -> f32 {
    let m = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
    if m.vertex_count() == 0 {
        return 0.1;
    }
    let (lo, hi) = m.bounds();
    let v = (hi - lo).max_element() / VOXELS_ACROSS;
    if v.is_finite() && v > 0.0 { v.clamp(MIN_VOXEL, MAX_VOXEL) } else { 0.1 }
}

/// Run `make` on the active volume, or say to select one.
fn on_volume(app: &mut ModelApp, make: impl FnOnce(ObjectId, &VolumeObject) -> VolumeCommand) {
    let Some((id, v)) = app.active().and_then(|id| app.doc.scene.volume(id).map(|v| (id, v.clone()))) else {
        app.status = tl!("Select a volume first");
        return;
    };
    let cmd = {
        let v: &VolumeObject = &v;
        make(id, v)
    };
    app.run(Command::Volume(cmd));
}

/// A `set` command for `id` that changes nothing yet.
/// The fields of a `Set` that change (the rest stay as they are).
#[derive(Default)]
struct Change {
    iso: Option<f32>,
    density: Option<f32>,
    color: Option<[f32; 3]>,
    adaptivity: Option<f32>,
    voxel: Option<f32>,
    mode: Option<GridClass>,
    anisotropy: Option<f32>,
    detail: Option<VolumeDetail>,
}

/// `Set` on `id` changing only what `f` fills in.
fn change(id: ObjectId, f: impl FnOnce(&mut Change)) -> VolumeCommand {
    let mut c = Change::default();
    f(&mut c);
    VolumeCommand::Set {
        id,
        iso: c.iso,
        density: c.density,
        color: c.color,
        adaptivity: c.adaptivity,
        voxel: c.voxel,
        mode: c.mode,
        anisotropy: c.anisotropy,
        detail: c.detail,
    }
}

/// Run one operation.
pub fn run(app: &mut ModelApp, op: Op) {
    match op {
        Op::FromMesh => {
            let Some(id) = app.active() else {
                app.status = tl!("Select a closed mesh to make a volume of it");
                return;
            };
            let voxel = voxel_for(app, id);
            if app.run(Command::Volume(VolumeCommand::FromMesh { id, voxel, mode: GridClass::Sdf, band: BAND, fill: true })) {
                app.status = tl!("Made a volume: edit it in Properties, or smooth, combine and mesh it from the Create menu");
            }
        }
        Op::Boolean(blend) => {
            let volumes: Vec<ObjectId> = app.selection.iter().copied().filter(|id| app.doc.scene.volume(*id).is_some()).collect();
            let [a, b] = volumes.as_slice() else {
                app.status = tl!("Select two volumes: the first is kept, the second joins, cuts or overlaps it");
                return;
            };
            let (a, b) = (*a, *b);
            app.run(Command::Volume(VolumeCommand::Boolean { a, b, blend, smooth: 0.0 }));
        }
        Op::Smooth => on_volume(app, |id, _| VolumeCommand::Smooth { id, filter: Filter::Gaussian, iterations: 2 }),
        Op::Dilate => on_volume(app, |id, v| VolumeCommand::Offset { id, distance: v.grid.voxel() }),
        Op::Erode => on_volume(app, |id, v| VolumeCommand::Offset { id, distance: -v.grid.voxel() }),
        Op::Noise => on_volume(app, |id, v| {
            let voxel = v.grid.voxel();
            VolumeCommand::Noise { id, amplitude: voxel, frequency: 1.0 / (8.0 * voxel), octaves: 3, seed: 1 }
        }),
        // Billows a little smaller than the band allows, a soft edge of two voxels, the largest
        // billows about a fifth of the band's reach across.
        Op::Billow => on_volume(app, |id, v| {
            let voxel = v.grid.voxel();
            let edge = 2.0 * voxel;
            let amplitude = (v.grid.background() - 0.5 * voxel - edge).max(0.0) * 0.9;
            VolumeCommand::Billow { id, amplitude, frequency: 1.0 / (4.0 * amplitude.max(voxel)), octaves: 5, roughness: 0.5, edge, seed: 1 }
        }),
        Op::ToMesh => on_volume(app, |id, _| VolumeCommand::ToMesh { id, iso: None, adaptivity: None }),
    }
}

/// Apply `f` to the volume of object `o` (a live preview while a value is dragged).
fn preview(o: &mut Object, f: impl FnOnce(&mut VolumeObject)) {
    if let ObjectKind::Volume { volume } = &mut o.kind {
        f(Arc::make_mut(volume));
    }
}

fn note(ui: &mut egui::Ui, text: String) {
    ui.label(RichText::new(text).color(theme::text_dim()).small());
}

/// The render detail of fog volume `id`: its depth, and the other settings once it has any.
fn detail_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, now: VolumeDetail) {
    let row = |app: &mut ModelApp, ui: &mut egui::Ui, step: f32, range: RangeInclusive<f32>, name: String, field: fn(&mut VolumeDetail) -> &mut f32| {
        let mut next = now;
        ui.horizontal(|ui| {
            let r = drag(ui, field(&mut next), step, range, name);
            commit_edit(app, &r, |o| preview(o, |v| v.detail = next), || Command::Volume(change(id, |ch| ch.detail = Some(next))), id);
        });
    };
    row(app, ui, 0.01, 0.0..=1.0, tl!("Render detail"), |d| &mut d.amount);
    if now.amount > 0.0 {
        row(app, ui, (now.size * 0.02).max(1e-3), 1e-4..=1e6, tl!("Detail size"), |d| &mut d.size);
        row(app, ui, 0.01, 0.0..=1.0, tl!("Detail roughness"), |d| &mut d.roughness);
        row(app, ui, 0.05, 1.0..=64.0, tl!("Detail sharpness"), |d| &mut d.sharpness);
        row(app, ui, 0.01, 0.0..=4.0, tl!("Detail swirl"), |d| &mut d.swirl);
        row(app, ui, 0.01, 0.05..=20.0, tl!("Detail stretch"), |d| &mut d.stretch);
    }
}

/// The Properties section of volume `id`.
pub fn fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, v: &VolumeObject) {
    let grid = v.grid.clone();
    let class = grid.class();
    ui.label(tl!("Kind"));
    ui.horizontal(|ui| {
        for c in [GridClass::Sdf, GridClass::Fog] {
            let r = ui.radio(class == c, kind_label(c));
            set_name(ui, &r, crate::tlf!("{kind}, volume kind", kind = kind_label(c)));
            if r.clicked() && class != c {
                app.run(Command::Volume(change(id, |ch| ch.mode = Some(c))));
            }
        }
    });
    let mut voxel = grid.voxel();
    ui.horizontal(|ui| {
        let speed = (voxel * 0.05).max(1e-4);
        let r = drag(ui, &mut voxel, speed, MIN_VOXEL..=MAX_VOXEL, tl!("Voxel size"));
        // Resampling runs once, when the value is set; dragging shows the number only.
        commit_edit(app, &r, |_| {}, || Command::Volume(change(id, |ch| ch.voxel = Some(voxel))), id);
    });
    let mut iso = v.iso;
    ui.horizontal(|ui| {
        let (step, range) = match class {
            GridClass::Sdf => (grid.voxel() * 0.1, -grid.background()..=grid.background()),
            GridClass::Fog => (0.01, 1e-4..=1e3),
        };
        let r = drag(ui, &mut iso, step, range, tl!("Iso value"));
        commit_edit(app, &r, |o| preview(o, |v| v.iso = iso), || Command::Volume(change(id, |ch| ch.iso = Some(iso))), id);
    });
    if class == GridClass::Fog {
        let mut density = v.density;
        ui.horizontal(|ui| {
            let r = drag(ui, &mut density, 0.05, 0.0..=modelcraft_engine::scene::volume::MAX_DENSITY_SCALE, tl!("Density"));
            commit_edit(app, &r, |o| preview(o, |v| v.density = density), || Command::Volume(change(id, |ch| ch.density = Some(density))), id);
        });
        let mut color = v.color;
        ui.horizontal(|ui| {
            ui.label(tl!("Colour"));
            let r = ui.color_edit_button_rgb(&mut color);
            set_name(ui, &r, tl!("Colour"));
            commit_edit(app, &r, |o| preview(o, |v| v.color = color), || Command::Volume(change(id, |ch| ch.color = Some(color))), id);
        });
        let mut anisotropy = v.anisotropy;
        ui.horizontal(|ui| {
            let max = modelcraft_engine::scene::volume::MAX_ANISOTROPY;
            let r = drag(ui, &mut anisotropy, 0.01, -max..=max, tl!("Scatter direction"));
            commit_edit(app, &r, |o| preview(o, |v| v.anisotropy = anisotropy), || Command::Volume(change(id, |ch| ch.anisotropy = Some(anisotropy))), id);
        });
        detail_fields(app, ui, id, v.detail);
    }
    let mut adaptivity = v.adaptivity;
    ui.horizontal(|ui| {
        let r = drag(ui, &mut adaptivity, 0.01, 0.0..=1.0, tl!("Adaptivity"));
        commit_edit(app, &r, |o| preview(o, |v| v.adaptivity = adaptivity), || Command::Volume(change(id, |ch| ch.adaptivity = Some(adaptivity))), id);
    });
    let band = if class == GridClass::Sdf { grid.background() / grid.voxel() } else { 0.0 };
    note(
        ui,
        match class {
            GridClass::Sdf => crate::tlf!(
                "{leaves} blocks of 8 × 8 × 8 voxels; a band of {band} voxels each side of the surface. Dilate and erode narrow the band; Mesh to Volume again restores it.",
                leaves = grid.leaf_count(),
                band = format!("{band:.1}")
            ),
            GridClass::Fog => crate::tlf!(
                "{leaves} blocks of 8 × 8 × 8 voxels. Fog renders as a medium; the viewport shows where it is denser than the iso value.",
                leaves = grid.leaf_count()
            ),
        },
    );
    let error = app.doc.eval.evaluate(&app.doc.scene, id).errors.first().map(|e| e.message.clone());
    if let Some(e) = error {
        ui.label(RichText::new(crate::tlf!("Cannot show the surface: {error}", error = e)).small());
    }
    ui.horizontal_wrapped(|ui| {
        // Billows grow from a signed distance only.
        let billow = (class == GridClass::Sdf).then_some(Op::Billow);
        for op in [Some(Op::Smooth), Some(Op::Dilate), Some(Op::Erode), Some(Op::Noise), billow, Some(Op::ToMesh)].into_iter().flatten() {
            if ui.button(op.label()).clicked() {
                run(app, op);
            }
        }
    });
}
