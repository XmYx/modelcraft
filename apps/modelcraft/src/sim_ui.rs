//! Simulation in the app: the Simulation menu, the Simulation panel and the bake worker.
//!
//! The panel shows the simulation of the selected object (or the selected simulation) with its
//! timing, its kind's settings, what its cache holds, and Bake, Cancel, Clear Cache and Play Cache.
//! A bake runs on its own thread from a copy of the scene's data ([`modelcraft_engine::BakeJob`]),
//! reports its progress through atomics the panel reads every frame, can be cancelled from the
//! button, the palette or Escape, and is stored as one undo step when it finishes.
//!
//! Everything the panel does is a `sim` command, so it is undoable, journaled and scriptable;
//! every control has an accessible name and the actions are in the command palette.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

use egui::RichText;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::cloth::ClothSettings;
use modelcraft_engine::simulation::forces::{ForceKind, ForceSettings};
use modelcraft_engine::simulation::liquid::{LiquidEngine, LiquidSettings, LiquidSource};
use modelcraft_engine::simulation::particles::{ColorBy, Direction, EmitterKind, ParticleSettings};
use modelcraft_engine::simulation::rigid::{BodyRole, RigidSettings, ShapeKind};
use modelcraft_engine::simulation::rope::RopeSettings;
use modelcraft_engine::simulation::smoke::{GasEngine, MAX_PLUME_SIDE, MAX_SIDE, Plume, PlumeFire, SmokeSettings};
use modelcraft_engine::simulation::{CancelFlag, Observer, Progress, SimError, SimKind, SimObject, VolumeDetail};
use modelcraft_engine::{BakeJob, BakeResult, Command, SimCommand};

use crate::app::{ModelApp, SelectMode};
use crate::panels::{commit_edit, drag, set_name};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimAction {
    AddRigidBody,
    AddCollider,
    AddCloth,
    AddSoftBody,
    AddLiquid,
    AddRope,
    AddSmoke,
    AddFire,
    AddParticles,
    AddForce(ForceKind),
    Bake,
    CancelBake,
    ClearCache,
    PlayCache,
    PinVertices,
    ReleaseVertices,
    GrabCloth,
    MoveClothVertices,
    ClearGrabs,
    PaintPins,
    ClothPinsWindow,
    PinMasked,
    ReleaseMasked,
    TogglePanel,
}

impl SimAction {
    pub const ALL: [SimAction; 29] = [
        SimAction::AddRigidBody,
        SimAction::AddCollider,
        SimAction::AddCloth,
        SimAction::AddSoftBody,
        SimAction::AddLiquid,
        SimAction::AddRope,
        SimAction::AddSmoke,
        SimAction::AddFire,
        SimAction::AddParticles,
        SimAction::AddForce(ForceKind::Gravity),
        SimAction::AddForce(ForceKind::Wind),
        SimAction::AddForce(ForceKind::Turbulence),
        SimAction::AddForce(ForceKind::Vortex),
        SimAction::AddForce(ForceKind::Attract),
        SimAction::AddForce(ForceKind::Drag),
        SimAction::Bake,
        SimAction::CancelBake,
        SimAction::ClearCache,
        SimAction::PlayCache,
        SimAction::PinVertices,
        SimAction::ReleaseVertices,
        SimAction::GrabCloth,
        SimAction::MoveClothVertices,
        SimAction::ClearGrabs,
        SimAction::PaintPins,
        SimAction::ClothPinsWindow,
        SimAction::PinMasked,
        SimAction::ReleaseMasked,
        SimAction::TogglePanel,
    ];

    pub fn label(self) -> String {
        match self {
            SimAction::AddRigidBody => tl!("Add Rigid Body"),
            SimAction::AddCollider => tl!("Add Collider"),
            SimAction::AddCloth => tl!("Add Cloth"),
            SimAction::AddSoftBody => tl!("Add Soft Body"),
            SimAction::AddLiquid => tl!("Add Liquid"),
            SimAction::AddRope => tl!("Add Rope"),
            SimAction::AddSmoke => tl!("Add Smoke"),
            SimAction::AddFire => tl!("Add Fire"),
            SimAction::AddParticles => tl!("Add Particles"),
            SimAction::AddForce(ForceKind::Gravity) => tl!("Add Gravity Force"),
            SimAction::AddForce(ForceKind::Wind) => tl!("Add Wind Force"),
            SimAction::AddForce(ForceKind::Turbulence) => tl!("Add Turbulence Force"),
            SimAction::AddForce(ForceKind::Vortex) => tl!("Add Vortex Force"),
            SimAction::AddForce(ForceKind::Attract) => tl!("Add Attractor Force"),
            SimAction::AddForce(ForceKind::Drag) => tl!("Add Drag Force"),
            SimAction::Bake => tl!("Bake Simulation"),
            SimAction::CancelBake => tl!("Cancel Simulation"),
            SimAction::ClearCache => tl!("Clear Simulation Cache"),
            SimAction::PlayCache => tl!("Play Simulation Cache"),
            SimAction::PinVertices => tl!("Pin Selected Cloth Vertices"),
            SimAction::ReleaseVertices => tl!("Release Selected Cloth Vertices"),
            SimAction::GrabCloth => tl!("Grab Cloth"),
            SimAction::MoveClothVertices => tl!("Move Cloth Vertices"),
            SimAction::ClearGrabs => tl!("Clear Cloth Grabs"),
            SimAction::PaintPins => tl!("Paint Pin Weights"),
            SimAction::ClothPinsWindow => tl!("Cloth Pins"),
            SimAction::PinMasked => tl!("Pin Sculpt-Masked Cloth Vertices"),
            SimAction::ReleaseMasked => tl!("Release Sculpt-Masked Cloth Vertices"),
            SimAction::TogglePanel => tl!("Simulation Panel"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            SimAction::AddRigidBody => "sim.add_rigid_body",
            SimAction::AddCollider => "sim.add_collider",
            SimAction::AddCloth => "sim.add_cloth",
            SimAction::AddSoftBody => "sim.add_soft_body",
            SimAction::AddLiquid => "sim.add_liquid",
            SimAction::AddRope => "sim.add_rope",
            SimAction::AddSmoke => "sim.add_smoke",
            SimAction::AddFire => "sim.add_fire",
            SimAction::AddParticles => "sim.add_particles",
            SimAction::AddForce(ForceKind::Gravity) => "sim.add_force.gravity",
            SimAction::AddForce(ForceKind::Wind) => "sim.add_force.wind",
            SimAction::AddForce(ForceKind::Turbulence) => "sim.add_force.turbulence",
            SimAction::AddForce(ForceKind::Vortex) => "sim.add_force.vortex",
            SimAction::AddForce(ForceKind::Attract) => "sim.add_force.attract",
            SimAction::AddForce(ForceKind::Drag) => "sim.add_force.drag",
            SimAction::Bake => "sim.bake",
            SimAction::CancelBake => "sim.cancel",
            SimAction::ClearCache => "sim.clear_cache",
            SimAction::PlayCache => "sim.play_cache",
            SimAction::PinVertices => "sim.pin_vertices",
            SimAction::ReleaseVertices => "sim.release_vertices",
            SimAction::GrabCloth => "sim.grab_cloth",
            SimAction::MoveClothVertices => "sim.move_cloth_vertices",
            SimAction::ClearGrabs => "sim.clear_grabs",
            SimAction::PaintPins => "sim.paint_pins",
            SimAction::ClothPinsWindow => "sim.cloth_pins",
            SimAction::PinMasked => "sim.pin_masked",
            SimAction::ReleaseMasked => "sim.release_masked",
            SimAction::TogglePanel => "sim.toggle_panel",
        }
    }

    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            SimAction::Bake => Some("Cmd+Alt+B"),
            _ => None,
        }
    }
}

/// A bake in progress on its own thread.
struct Running {
    name: String,
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    cancel: CancelFlag,
    handle: JoinHandle<Result<BakeResult, SimError>>,
    since: Instant,
}

/// What the bake thread tells the app.
struct Watch {
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    cancel: CancelFlag,
}

impl Observer for Watch {
    fn progress(&mut self, p: Progress) {
        self.total.store(p.total, Ordering::Relaxed);
        self.done.store(p.done, Ordering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// The app's simulation state: the bake in progress, if any.
#[derive(Default)]
pub struct SimUi {
    running: Option<Running>,
    /// The Grab Cloth tool and the Move Cloth Vertices window.
    pub grab: crate::cloth_grab_ui::GrabUi,
    /// The pin brush and the Cloth Pins window.
    pub pins: crate::cloth_pins_ui::PinUi,
}

impl SimUi {
    /// Whether a bake is running.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Progress of the running bake: frames done, frames in all.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.running.as_ref().map(|r| (r.done.load(Ordering::Relaxed), r.total.load(Ordering::Relaxed)))
    }
}

/// The simulation object the panel works on: the selected one, or the one under the selected object.
pub fn current(app: &ModelApp) -> Option<ObjectId> {
    let id = app.active()?;
    if matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Sim { .. })) {
        return Some(id);
    }
    app.doc.scene.sim_children(id).into_iter().find(|(_, s)| !matches!(s.kind, SimKind::Force(_))).map(|(s, _)| s)
}

fn sim_object(app: &ModelApp, id: ObjectId) -> Option<Arc<SimObject>> {
    match app.doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Sim { sim }) => Some(sim.clone()),
        _ => None,
    }
}

/// What the object context menu offers for simulation ([`crate::view_menu::object_groups`]), with
/// one object selected: for a simulation (or a mesh that has one) Bake, or Cancel while a bake
/// runs, then Play and Clear for a cache it holds and the panel; the cloth tools for cloth and soft
/// bodies; and for a mesh without a simulation an "Add Simulation" submenu. Nothing for forces,
/// several objects or other kinds, so no entry is dead.
pub fn context_entries(app: &ModelApp) -> Vec<crate::view_menu::Group> {
    use crate::actions::Action::Sim;
    if app.selection.len() != 1 {
        return Vec::new();
    }
    match current(app).and_then(|id| sim_object(app, id)) {
        Some(sim) if matches!(sim.kind, SimKind::Force(_)) => Vec::new(),
        Some(sim) => {
            let mut run = vec![if app.sim.busy() { SimAction::CancelBake } else { SimAction::Bake }];
            if sim.cache.is_some() {
                run.extend([SimAction::PlayCache, SimAction::ClearCache]);
            }
            run.push(SimAction::TogglePanel);
            let mut g = vec![(None, run.into_iter().map(Sim).collect())];
            if matches!(sim.kind, SimKind::Cloth(_) | SimKind::Soft(_)) {
                let cloth = [SimAction::GrabCloth, SimAction::MoveClothVertices, SimAction::PaintPins, SimAction::ClothPinsWindow];
                g.push((Some(tl!("Cloth")), cloth.map(Sim).to_vec()));
            }
            g
        }
        None if app.active().is_some_and(|id| matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))) => {
            let kinds = [
                SimAction::AddRigidBody,
                SimAction::AddCollider,
                SimAction::AddCloth,
                SimAction::AddSoftBody,
                SimAction::AddLiquid,
                SimAction::AddRope,
                SimAction::AddSmoke,
                SimAction::AddFire,
                SimAction::AddParticles,
            ];
            vec![(Some(tl!("Add Simulation")), kinds.map(Sim).to_vec())]
        }
        None => Vec::new(),
    }
}

fn add(app: &mut ModelApp, kind: &str) {
    let Some(mesh) = app.active() else {
        app.status = tl!("Select the object that gets the simulation first");
        return;
    };
    // A simulation sits under the object it drives; selecting the simulation selects its mesh.
    let mesh = match app.doc.scene.get(mesh).map(|o| (&o.kind, o.parent)) {
        Some((ObjectKind::Sim { .. }, Some(p))) => p,
        _ => mesh,
    };
    if app.run(Command::Sim(SimCommand::Add { mesh, kind: kind.into() })) {
        app.status = tl!("Simulation added; set its frames, then bake it");
    }
}

/// Start baking the simulation `id` on a thread.
fn start_bake(app: &mut ModelApp, id: ObjectId) {
    if app.sim.running.is_some() {
        app.status = tl!("A simulation is already baking");
        return;
    }
    let job: BakeJob = match app.doc.prepare_bake(id) {
        Ok(j) => j,
        Err(e) => {
            app.status = crate::tlf!("Bake failed: {error}", error = e);
            return;
        }
    };
    let (done, total, cancel) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), CancelFlag::new());
    let mut watch = Watch { done: done.clone(), total: total.clone(), cancel: cancel.clone() };
    let spawned = std::thread::Builder::new().name("simulation".into()).spawn(move || job.run(&mut watch));
    match spawned {
        Ok(handle) => {
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            app.status = crate::tlf!("Baking {name}…", name = name);
            app.sim.running = Some(Running { name, done, total, cancel, handle, since: Instant::now() });
        }
        Err(e) => app.status = crate::tlf!("Bake failed: {error}", error = e),
    }
}

/// Ask the running bake to stop at the end of its frame.
pub fn cancel(app: &mut ModelApp) {
    match &app.sim.running {
        Some(r) => {
            r.cancel.cancel();
            app.status = tl!("Stopping the simulation…");
        }
        None => app.status = tl!("No simulation is baking"),
    }
}

/// Collect a finished bake and store it. Called every frame; cheap when nothing runs. Escape
/// cancels a running bake.
pub fn tick(app: &mut ModelApp, ctx: &egui::Context) {
    // The hair windows share this per-frame hook.
    crate::hair_geo_ui::window(app, ctx);
    crate::cloth_grab_ui::window(app, ctx);
    crate::cloth_pins_ui::window(app, ctx);
    let Some(r) = &app.sim.running else { return };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        r.cancel.cancel();
    }
    if !r.handle.is_finished() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        return;
    }
    let Some(r) = app.sim.running.take() else { return };
    let seconds = r.since.elapsed().as_secs_f32();
    match r.handle.join() {
        Ok(Ok(result)) => match app.doc.store_bake(result) {
            Ok(out) => {
                app.status = crate::tlf!(
                    "Baked {name} in {seconds} s: {note}",
                    name = r.name,
                    seconds = format!("{seconds:.1}"),
                    note = out.warnings.first().cloned().unwrap_or_default()
                );
            }
            Err(e) => app.status = crate::tlf!("Bake failed: {error}", error = e),
        },
        Ok(Err(SimError::Cancelled { done })) => app.status = crate::tlf!("Simulation cancelled after {frames} frames; nothing was stored", frames = done),
        Ok(Err(e)) => app.status = crate::tlf!("Bake failed: {error}", error = e),
        Err(_) => app.status = tl!("The simulation stopped unexpectedly; nothing was stored"),
    }
    app.prune_selection();
}

pub fn act(app: &mut ModelApp, a: SimAction) {
    match a {
        SimAction::AddRigidBody => add(app, "rigid_active"),
        SimAction::AddCollider => add(app, "rigid_passive"),
        SimAction::AddCloth => add(app, "cloth"),
        SimAction::AddSoftBody => add(app, "soft"),
        SimAction::AddLiquid => add(app, "liquid"),
        SimAction::AddRope => add(app, "rope"),
        SimAction::AddSmoke => add(app, "smoke"),
        SimAction::AddFire => add(app, "fire"),
        SimAction::AddParticles => add(app, "particles"),
        SimAction::AddForce(force) => {
            if app.run(Command::Sim(SimCommand::AddForce { force, parent: None, name: None })) {
                app.status = tl!("Force added: move or turn it to aim it; it acts on the next bake of particles, cloth, hair and rigid bodies");
            }
        }
        SimAction::Bake => match current(app) {
            Some(id) => start_bake(app, id),
            None => app.status = tl!("Select an object with a simulation first"),
        },
        SimAction::CancelBake => cancel(app),
        SimAction::ClearCache => match current(app) {
            Some(id) => {
                if app.run(Command::Sim(SimCommand::ClearCache { id })) {
                    app.status = tl!("Simulation cache cleared");
                }
            }
            None => app.status = tl!("Select an object with a simulation first"),
        },
        SimAction::PlayCache => {
            let Some(sim) = current(app).and_then(|id| sim_object(app, id)) else {
                app.status = tl!("Select an object with a simulation first");
                return;
            };
            let Some(cache) = &sim.cache else {
                app.status = tl!("Bake the simulation first");
                return;
            };
            let start = cache.start;
            app.doc.set_frame(start);
            if !app.anim.playback.playing {
                crate::anim_ui::act(app, crate::anim_ui::AnimAction::PlayPause);
            }
            app.status = crate::tlf!("Playing the cache from frame {frame}", frame = start);
        }
        SimAction::PinVertices | SimAction::ReleaseVertices => {
            let Some(id) = current(app) else {
                app.status = tl!("Select a cloth first");
                return;
            };
            if app.mode != SelectMode::Vertex || app.components.is_empty() {
                app.status = tl!("Select cloth vertices in vertex mode first");
                return;
            }
            let vertices: Vec<u32> = app.components.iter().copied().collect();
            app.run(Command::Sim(SimCommand::PinVertices { id, vertices, pin: a == SimAction::PinVertices }));
        }
        SimAction::GrabCloth => crate::cloth_grab_ui::toggle(app),
        SimAction::MoveClothVertices => crate::cloth_grab_ui::open_window(app),
        SimAction::ClearGrabs => crate::cloth_grab_ui::clear(app),
        SimAction::PaintPins => crate::cloth_pins_ui::toggle(app),
        SimAction::ClothPinsWindow => crate::cloth_pins_ui::open_window(app),
        SimAction::PinMasked => crate::cloth_pins_ui::pin_masked(app, true),
        SimAction::ReleaseMasked => crate::cloth_pins_ui::pin_masked(app, false),
        SimAction::TogglePanel => {
            let shown = app.layouts.shown(app.workspace, crate::app::PanelId::Simulation);
            let m = if shown { crate::dock::Move::Hide } else { crate::dock::Move::Show };
            crate::dock::move_panel(app, crate::app::PanelId::Simulation, m);
        }
    }
}

pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Simulate"), |ui| {
        for a in SimAction::ALL {
            if matches!(a, SimAction::Bake | SimAction::PinVertices | SimAction::AddForce(ForceKind::Gravity)) {
                ui.separator();
            }
            let action = crate::actions::Action::Sim(a);
            let b = egui::Button::new(action.label()).shortcut_text(action.shortcut_text(app));
            if ui.add(b).clicked() {
                act(app, a);
                ui.close();
            }
        }
    });
}

// ---------------------------------------------------------------- force objects in the viewport

/// Most line segments drawn for force objects.
const MAX_FORCE_SEGMENTS: usize = 20_000;

/// World-space line segments showing every visible force object: an arrow for gravity and wind,
/// a ring for a vortex, a star for an attractor, a zigzag for turbulence, a box for drag, and its
/// falloff radius as three rings.
pub fn force_lines(app: &ModelApp) -> Vec<([f32; 3], [f32; 3], [f32; 4])> {
    use glam::Vec3;
    let scene = &app.doc.scene;
    let mut out = Vec::new();
    for o in scene.objects().iter().filter(|o| scene.visible(o.id)) {
        let ObjectKind::Sim { sim } = &o.kind else { continue };
        let SimKind::Force(f) = &sim.kind else { continue };
        let w = scene.world_matrix(o.id);
        if !w.is_finite() {
            continue;
        }
        let selected = app.selection.contains(&o.id);
        let color = if selected { [0.45, 0.85, 1.0, 1.0] } else { [0.30, 0.62, 0.80, 0.9] };
        let mut seg = |a: Vec3, b: Vec3| {
            if out.len() < MAX_FORCE_SEGMENTS {
                out.push((w.transform_point3(a).to_array(), w.transform_point3(b).to_array(), color));
            }
        };
        let ring = |seg: &mut dyn FnMut(Vec3, Vec3), u: Vec3, v: Vec3, r: f32| {
            for k in 0..24 {
                let (a0, a1) = (k as f32 / 24.0 * std::f32::consts::TAU, (k + 1) as f32 / 24.0 * std::f32::consts::TAU);
                seg((u * a0.cos() + v * a0.sin()) * r, (u * a1.cos() + v * a1.sin()) * r);
            }
        };
        let arrow = |seg: &mut dyn FnMut(Vec3, Vec3), from: Vec3, to: Vec3, side: Vec3| {
            seg(from, to);
            let back = (from - to).normalize_or_zero() * 0.2;
            seg(to, to + back + side * 0.1);
            seg(to, to + back - side * 0.1);
        };
        match f.kind {
            ForceKind::Gravity => arrow(&mut seg, Vec3::ZERO, -Vec3::Y, Vec3::X),
            ForceKind::Wind => {
                for dy in [-0.15f32, 0.15] {
                    arrow(&mut seg, Vec3::new(-0.5, dy, 0.0), Vec3::new(0.5, dy, 0.0), Vec3::Y);
                }
            }
            ForceKind::Vortex => {
                ring(&mut seg, Vec3::X, Vec3::Z, 0.5);
                seg(Vec3::new(0.0, -0.5, 0.0), Vec3::new(0.0, 0.5, 0.0));
            }
            ForceKind::Attract => {
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    seg(-axis * 0.3, axis * 0.3);
                }
            }
            ForceKind::Turbulence => {
                for k in 0..8 {
                    let (x0, x1) = (k as f32 / 8.0 - 0.5, (k + 1) as f32 / 8.0 - 0.5);
                    let (y0, y1) = (if k % 2 == 0 { -0.1 } else { 0.1 }, if k % 2 == 0 { 0.1 } else { -0.1 });
                    seg(Vec3::new(x0, y0, 0.0), Vec3::new(x1, y1, 0.0));
                }
            }
            ForceKind::Drag => {
                let c = [Vec3::new(-0.3, -0.3, 0.0), Vec3::new(0.3, -0.3, 0.0), Vec3::new(0.3, 0.3, 0.0), Vec3::new(-0.3, 0.3, 0.0)];
                for k in 0..4 {
                    seg(c[k], c[(k + 1) % 4]);
                }
            }
        }
        if f.radius > 0.0 {
            // The falloff in world units: undo the object's scale so the rings show the true reach.
            let scale = w.to_scale_rotation_translation().0;
            let r = Vec3::splat(f.radius) / scale.abs().max(Vec3::splat(1e-6));
            ring(&mut seg, Vec3::X * r.x, Vec3::Y * r.y, 1.0);
            ring(&mut seg, Vec3::X * r.x, Vec3::Z * r.z, 1.0);
            ring(&mut seg, Vec3::Y * r.y, Vec3::Z * r.z, 1.0);
        }
    }
    out
}

// ---------------------------------------------------------------- the panel

fn kind_label(kind: &SimKind) -> String {
    match kind {
        SimKind::Cache => tl!("Cache from a file"),
        SimKind::Rigid(r) if r.role == BodyRole::Passive => tl!("Collider"),
        SimKind::Rigid(_) => tl!("Rigid body"),
        SimKind::Cloth(_) => tl!("Cloth"),
        SimKind::Soft(_) => tl!("Soft body"),
        SimKind::Liquid(_) => tl!("Liquid"),
        SimKind::Rope(_) => tl!("Rope"),
        SimKind::Smoke(s) if s.fuel_rate > 0.0 => tl!("Fire"),
        SimKind::Smoke(_) => tl!("Smoke"),
        SimKind::Particles(_) => tl!("Particles"),
        SimKind::Force(f) => force_label(f.kind),
    }
}

fn force_label(k: ForceKind) -> String {
    match k {
        ForceKind::Gravity => tl!("Gravity force"),
        ForceKind::Wind => tl!("Wind force"),
        ForceKind::Turbulence => tl!("Turbulence force"),
        ForceKind::Vortex => tl!("Vortex force"),
        ForceKind::Attract => tl!("Attractor force"),
        ForceKind::Drag => tl!("Drag force"),
    }
}

fn force_fields(ui: &mut egui::Ui, f: &mut ForceSettings, id: ObjectId, drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    let kinds: Vec<(ForceKind, String)> = ForceKind::ALL.iter().map(|k| (*k, force_label(*k))).collect();
    discrete |= combo(ui, ("sim-force", id.0), tl!("Force"), &mut f.kind, &kinds);
    let hint = match f.kind {
        ForceKind::Gravity => tl!("Pulls along the object's -Y axis"),
        ForceKind::Wind => tl!("Air moving along the object's +X axis"),
        ForceKind::Turbulence => tl!("A smooth random push that drifts"),
        ForceKind::Vortex => tl!("Swirls around the object's +Y axis"),
        ForceKind::Attract => tl!("Pulls toward the object; a negative strength pushes away"),
        ForceKind::Drag => tl!("Slows everything down"),
    };
    ui.label(RichText::new(hint).color(theme::text_dim()).small());
    ui.horizontal(|ui| {
        let name = if f.kind == ForceKind::Wind { tl!("Wind speed") } else { tl!("Strength") };
        drags.push(crate::panels::drag_k(ui, modelcraft_engine::scene::attr::FORCE_STRENGTH, &mut f.strength, 0.05, -10_000.0..=10_000.0, name));
        drags.push(drag(ui, &mut f.radius, 0.05, 0.0..=1_000_000.0, tl!("Falloff radius (0: everywhere)")));
    });
    if matches!(f.kind, ForceKind::Wind | ForceKind::Turbulence) {
        ui.horizontal(|ui| {
            if f.kind == ForceKind::Wind {
                drags.push(drag(ui, &mut f.turbulence, 0.01, 0.0..=1.0, tl!("Gusts")));
            }
            drags.push(drag(ui, &mut f.scale, 0.05, 0.01..=10_000.0, tl!("Feature size")));
            drags.push(drag(ui, &mut f.speed, 0.01, 0.0..=1000.0, tl!("Change speed")));
        });
    }
    ui.label(RichText::new(tl!("Acts on")).color(theme::text_dim()).small());
    ui.horizontal_wrapped(|ui| {
        discrete |= check(ui, &mut f.affects.particles, tl!("Acts on particles"));
        discrete |= check(ui, &mut f.affects.cloth, tl!("Acts on cloth"));
        discrete |= check(ui, &mut f.affects.hair, tl!("Acts on hair"));
        discrete |= check(ui, &mut f.affects.rigid, tl!("Acts on rigid bodies"));
    });
    discrete
}

/// A combo box over `options`; returns whether the choice changed.
pub(crate) fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, id: (&'static str, u64), name: String, value: &mut T, options: &[(T, String)]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let shown = options.iter().find(|(v, _)| v == value).map(|(_, l)| l.clone()).unwrap_or_default();
        let r = egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
            for (v, l) in options {
                if ui.selectable_label(value == v, l).clicked() && value != v {
                    *value = *v;
                    changed = true;
                }
            }
        });
        set_name(ui, &r.response, name);
        if changed {
            r.response.request_focus();
        }
    });
    changed
}

pub(crate) fn check(ui: &mut egui::Ui, value: &mut bool, name: String) -> bool {
    let r = ui.checkbox(value, name.clone());
    set_name(ui, &r, name);
    r.changed()
}

/// An integer field with an accessible name.
pub(crate) fn count(ui: &mut egui::Ui, v: &mut u32, range: std::ops::RangeInclusive<u32>, name: String) -> egui::Response {
    ui.label(name.clone());
    let r = ui.add(egui::DragValue::new(v).speed(0.2).range(range));
    set_name(ui, &r, name);
    r
}

fn rigid_fields(ui: &mut egui::Ui, r: &mut RigidSettings, id: ObjectId, owner: u64, bodies: &[(u64, String)], drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    discrete |= combo(ui, ("sim-role", id.0), tl!("Role"), &mut r.role, &[(BodyRole::Active, tl!("Active")), (BodyRole::Passive, tl!("Passive (collider)"))]);
    discrete |= combo(
        ui,
        ("sim-shape", id.0),
        tl!("Collision shape"),
        &mut r.shape,
        &[
            (ShapeKind::Auto, tl!("Automatic")),
            (ShapeKind::Box, tl!("Box")),
            (ShapeKind::Sphere, tl!("Sphere")),
            (ShapeKind::Hull, tl!("Convex hull")),
            (ShapeKind::Mesh, tl!("Mesh (colliders only)")),
        ],
    );
    if r.role == BodyRole::Active {
        ui.horizontal(|ui| drags.push(drag(ui, &mut r.mass, 0.05, 0.001..=1_000_000.0, tl!("Mass (kg)"))));
        ui.horizontal(|ui| {
            drags.push(drag(ui, &mut r.linear_damping, 0.01, 0.0..=100.0, tl!("Linear damping")));
            drags.push(drag(ui, &mut r.angular_damping, 0.01, 0.0..=100.0, tl!("Angular damping")));
        });
        discrete |= check(ui, &mut r.can_sleep, tl!("Sleep when settled"));
    }
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut r.friction, 0.01, 0.0..=10.0, tl!("Friction")));
        drags.push(drag(ui, &mut r.bounciness, 0.01, 0.0..=1.0, tl!("Bounciness")));
    });
    ui.label(RichText::new(tl!("World: set by the body you bake")).color(theme::text_dim()).small());
    ui.horizontal(|ui| drags.push(drag(ui, &mut r.gravity[1], 0.05, -1000.0..=1000.0, tl!("Gravity Y"))));
    let mut ground = r.ground.is_some();
    if check(ui, &mut ground, tl!("Ground plane")) {
        r.ground = ground.then_some(0.0);
        discrete = true;
    }
    if let Some(g) = &mut r.ground {
        ui.horizontal(|ui| drags.push(drag(ui, g, 0.05, -100_000.0..=100_000.0, tl!("Ground height"))));
    }
    discrete |= crate::sim_joints_ui::fields(ui, r, owner, bodies, drags);
    discrete
}

/// Tearing: a check box, and the stretch an edge tears at while it is on.
fn tear_fields(ui: &mut egui::Ui, c: &mut ClothSettings, drags: &mut Vec<egui::Response>) -> bool {
    let mut on = c.tear > 0.0;
    let changed = check(ui, &mut on, tl!("Tearing"));
    if changed {
        c.tear = if on { DEFAULT_TEAR } else { 0.0 };
    }
    if c.tear > 0.0 {
        let range = modelcraft_engine::simulation::cloth::MIN_TEAR..=modelcraft_engine::simulation::cloth::MAX_TEAR;
        ui.horizontal(|ui| drags.push(drag(ui, &mut c.tear, 0.01, range, tl!("Tears at stretch"))));
    }
    changed
}

/// The stretch a cloth tears at when tearing is switched on: twice its rest length.
const DEFAULT_TEAR: f32 = 2.0;

fn cloth_fields(ui: &mut egui::Ui, c: &mut ClothSettings, id: ObjectId, drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    ui.horizontal(|ui| drags.push(drag(ui, &mut c.mass, 0.01, 0.001..=100_000.0, tl!("Mass (kg)"))));
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut c.stretch, 0.005, 0.0..=1.0, tl!("Stretch stiffness")));
        drags.push(drag(ui, &mut c.shear, 0.005, 0.0..=1.0, tl!("Shear stiffness")));
        drags.push(drag(ui, &mut c.bend, 0.005, 0.0..=1.0, tl!("Bend stiffness")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut c.damping, 0.01, 0.0..=100.0, tl!("Damping")));
        drags.push(drag(ui, &mut c.thickness, 0.001, 0.0001..=10.0, tl!("Thickness")));
        drags.push(drag(ui, &mut c.friction, 0.01, 0.0..=2.0, tl!("Friction")));
    });
    ui.horizontal(|ui| drags.push(count(ui, &mut c.iterations, 1..=16, tl!("Iterations per substep"))));
    discrete |= check(ui, &mut c.collide, tl!("Collide with other objects"));
    if c.collide {
        // The cloth then bakes with the rigid world and moves its active bodies.
        discrete |= check(ui, &mut c.push, tl!("Pushes rigid bodies"));
    }
    discrete |= check(ui, &mut c.self_collision, tl!("Self collision"));
    discrete |= check(ui, &mut c.pin_mask, tl!("Pin vertices with a sculpt mask"));
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut c.wind.strength, 0.05, 0.0..=200.0, tl!("Wind speed")));
        drags.push(drag(ui, &mut c.wind.turbulence, 0.01, 0.0..=1.0, tl!("Turbulence")));
    });
    ui.horizontal(|ui| drags.push(drag(ui, &mut c.gravity[1], 0.05, -1000.0..=1000.0, tl!("Gravity Y"))));
    ui.label(RichText::new(crate::tlf!("{count} pinned vertices", count = c.pinned.len())).color(theme::text_dim()).small());
    let _ = id;
    discrete
}

fn particle_fields(ui: &mut egui::Ui, p: &mut ParticleSettings, id: ObjectId, drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    discrete |= combo(
        ui,
        ("sim-emitter", id.0),
        tl!("Emitter"),
        &mut p.emitter,
        &[(EmitterKind::Point, tl!("Point")), (EmitterKind::Surface, tl!("Surface")), (EmitterKind::Volume, tl!("Volume"))],
    );
    discrete |= combo(
        ui,
        ("sim-direction", id.0),
        tl!("Direction"),
        &mut p.direction,
        &[(Direction::Normal, tl!("Along the surface normal")), (Direction::Fixed, tl!("Fixed direction")), (Direction::Random, tl!("Any way"))],
    );
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.rate, 1.0, 0.0..=1_000_000.0, tl!("Rate per second")));
        drags.push(count(ui, &mut p.burst, 0..=1_000_000, tl!("Burst at start")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.lifetime, 0.05, 0.01..=100_000.0, tl!("Lifetime (s)")));
        drags.push(drag(ui, &mut p.lifetime_variation, 0.01, 0.0..=1.0, tl!("Lifetime variation")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.speed, 0.05, 0.0..=1000.0, tl!("Speed")));
        drags.push(drag(ui, &mut p.speed_variation, 0.01, 0.0..=1.0, tl!("Speed variation")));
        drags.push(drag(ui, &mut p.spread, 0.5, 0.0..=180.0, tl!("Spread (degrees)")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.gravity[1], 0.05, -1000.0..=1000.0, tl!("Gravity Y")));
        drags.push(drag(ui, &mut p.drag, 0.01, 0.0..=1000.0, tl!("Drag")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.wind.strength, 0.05, 0.0..=200.0, tl!("Wind speed")));
        drags.push(drag(ui, &mut p.wind.turbulence, 0.01, 0.0..=1.0, tl!("Turbulence")));
        drags.push(drag(ui, &mut p.noise_strength, 0.05, 0.0..=1000.0, tl!("Noise")));
    });
    discrete |= check(ui, &mut p.collide, tl!("Collide with other objects"));
    discrete |= check(ui, &mut p.self_collide, tl!("Particles hit each other"));
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.bounciness, 0.01, 0.0..=1.0, tl!("Bounciness")));
        drags.push(drag(ui, &mut p.friction, 0.01, 0.0..=1.0, tl!("Friction")));
    });
    ui.horizontal(|ui| {
        drags.push(count(ui, &mut p.capacity, 1..=1_000_000, tl!("Pool size")));
        drags.push(drag(ui, &mut p.size, 0.001, 0.0001..=1000.0, tl!("Particle size")));
    });
    discrete |= check(ui, &mut p.sprites, tl!("Draw as cards facing the camera"));
    ui.horizontal(|ui| {
        drags.push(count(ui, &mut p.trail_frames, 0..=modelcraft_engine::simulation::particles::MAX_TRAIL_FRAMES, tl!("Trail length (frames)")));
        drags.push(drag(ui, &mut p.trail_width, 0.01, 0.01..=10.0, tl!("Trail width")));
    });
    ui.label(RichText::new(crate::tlf!("{count} attractors", count = p.attractors.len())).color(theme::text_dim()).small());
    discrete |= combo(
        ui,
        ("sim-color-by", id.0),
        tl!("Colour by"),
        &mut p.color_by,
        &[(ColorBy::None, tl!("One colour")), (ColorBy::Age, tl!("Age")), (ColorBy::Speed, tl!("Speed"))],
    );
    if p.color_by != ColorBy::None {
        ui.horizontal(|ui| {
            for (c, name) in [(&mut p.color_start, tl!("Start colour")), (&mut p.color_end, tl!("End colour"))] {
                ui.label(name.clone());
                let mut rgba = egui::Rgba::from_rgba_premultiplied(c[0], c[1], c[2], c[3]);
                let r = egui::color_picker::color_edit_button_rgba(ui, &mut rgba, egui::color_picker::Alpha::Opaque);
                set_name(ui, &r, name);
                if r.changed() {
                    *c = [rgba.r(), rgba.g(), rgba.b(), rgba.a()];
                    discrete = true;
                }
            }
        });
        if p.color_by == ColorBy::Speed {
            ui.horizontal(|ui| drags.push(drag(ui, &mut p.speed_full, 0.1, 0.001..=100_000.0, tl!("Speed for the end colour"))));
        }
    }
    ui.horizontal(|ui| drags.push(drag(ui, &mut p.size_end, 0.01, 0.0..=100.0, tl!("Size at death"))));
    ui.label(RichText::new(tl!("Colour and size over life need a bake")).color(theme::text_dim()).small());
    discrete
}

fn liquid_fields(ui: &mut egui::Ui, l: &mut LiquidSettings, id: ObjectId, drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    discrete |= combo(
        ui,
        ("sim-liquid-source", id.0),
        tl!("Liquid comes from"),
        &mut l.source,
        &[(LiquidSource::Fill, tl!("Fills the mesh")), (LiquidSource::Pour, tl!("Pours from the surface"))],
    );
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut l.spacing, 0.002, 0.002..=10.0, tl!("Particle spacing")));
        drags.push(count(ui, &mut l.capacity, 1..=modelcraft_engine::simulation::liquid::MAX_LIQUID_PARTICLES as u32, tl!("Most particles")));
    });
    if l.source == LiquidSource::Pour {
        ui.horizontal(|ui| {
            drags.push(drag(ui, &mut l.rate, 1.0, 0.0..=1_000_000.0, tl!("Pour rate per second")));
            drags.push(drag(ui, &mut l.speed, 0.05, 0.0..=1000.0, tl!("Pour speed")));
        });
    }
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut l.viscosity, 0.005, 0.0..=1.0, tl!("Viscosity")));
        drags.push(drag(ui, &mut l.vorticity, 0.01, 0.0..=10.0, tl!("Swirl")));
        drags.push(count(ui, &mut l.iterations, 1..=12, tl!("Iterations per substep")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut l.gravity[1], 0.05, -1000.0..=1000.0, tl!("Gravity Y")));
        drags.push(drag(ui, &mut l.domain, 0.1, 0.01..=100_000.0, tl!("Domain size")));
    });
    let mut ground = l.ground.is_some();
    if check(ui, &mut ground, tl!("Ground plane")) {
        l.ground = ground.then_some(0.0);
        discrete = true;
    }
    if let Some(g) = &mut l.ground {
        ui.horizontal(|ui| drags.push(drag(ui, g, 0.05, -100_000.0..=100_000.0, tl!("Ground height"))));
    }
    discrete |= check(ui, &mut l.collide, tl!("Collide with other objects"));
    discrete |= check(ui, &mut l.surface, tl!("Show as a surface"));
    // The GPU solver bakes many more particles in the same time; it needs a graphics adapter.
    let mut gpu = l.engine == LiquidEngine::Gpu;
    discrete |= check(ui, &mut gpu, tl!("GPU solver"));
    l.engine = if gpu { LiquidEngine::Gpu } else { LiquidEngine::Classic };
    discrete
}

fn smoke_fields(ui: &mut egui::Ui, s: &mut SmokeSettings, drags: &mut Vec<egui::Response>) -> bool {
    ui.horizontal(|ui| {
        drags.push(count(ui, &mut s.resolution, 4..=if s.plume.is_some() { MAX_PLUME_SIDE } else { MAX_SIDE }, tl!("Grid resolution")));
        drags.push(drag(ui, &mut s.domain_scale, 0.05, 1.0..=100.0, tl!("Domain size")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut s.smoke_rate, 0.05, 0.0..=100.0, tl!("Smoke rate")));
        drags.push(drag(ui, &mut s.heat_rate, 0.05, 0.0..=100.0, tl!("Heat rate")));
        drags.push(drag(ui, &mut s.fuel_rate, 0.05, 0.0..=100.0, tl!("Fuel rate (fire)")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut s.buoyancy, 0.05, -1000.0..=1000.0, tl!("Buoyancy")));
        drags.push(drag(ui, &mut s.weight, 0.05, -1000.0..=1000.0, tl!("Smoke weight")));
        drags.push(drag(ui, &mut s.vorticity, 0.05, 0.0..=100.0, tl!("Swirl")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut s.smoke_fade, 0.01, 0.0..=100.0, tl!("Smoke fade")));
        drags.push(drag(ui, &mut s.cooling, 0.01, 0.0..=100.0, tl!("Cooling")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut s.burn_rate, 0.05, 0.0..=100.0, tl!("Burn rate")));
        drags.push(drag(ui, &mut s.ignition, 0.01, 0.0..=100.0, tl!("Ignition heat")));
        drags.push(count(ui, &mut s.iterations, 1..=200, tl!("Pressure iterations")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut s.render_density, 0.5, 0.0..=10000.0, tl!("Render density")));
        drags.push(drag(ui, &mut s.glow, 0.1, 0.0..=10000.0, tl!("Glow")));
        drags.push(drag(ui, &mut s.anisotropy, 0.01, -0.95..=0.95, tl!("Scatter direction")));
    });
    // Finer folds than the grid's cells, carved in by the render.
    let mut detail = s.detail.unwrap_or(VolumeDetail { size: 4.0, ..VolumeDetail::default() });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut detail.amount, 0.01, 0.0..=1.0, tl!("Render detail")));
        if detail.amount > 0.0 {
            let step = (detail.size * 0.02).max(1e-3);
            drags.push(drag(ui, &mut detail.size, step, 1e-4..=1e6, tl!("Detail size")));
            drags.push(drag(ui, &mut detail.roughness, 0.01, 0.0..=1.0, tl!("Detail roughness")));
            drags.push(drag(ui, &mut detail.sharpness, 0.05, 1.0..=64.0, tl!("Detail sharpness")));
        }
    });
    if s.detail.is_some() || detail.amount > 0.0 {
        s.detail = Some(detail);
    }
    let mut discrete = false;
    ui.horizontal(|ui| {
        let name = tl!("Smoke colour");
        ui.label(name.clone());
        let mut rgb = s.smoke_color;
        let r = egui::color_picker::color_edit_button_rgb(ui, &mut rgb);
        set_name(ui, &r, name);
        if r.changed() {
            s.smoke_color = rgb;
            discrete = true;
        }
        drags.push(drag(ui, &mut s.smoke_absorption, 0.005, 0.0..=10.0, tl!("Smoke absorption")));
    });
    // A blowing source (a nozzle) and the room ahead of it.
    let speed = modelcraft_engine::simulation::smoke::MAX_EMIT_SPEED;
    ui.horizontal(|ui| {
        for (v, name) in s.emit_velocity.iter_mut().zip([tl!("Jet X"), tl!("Jet Y"), tl!("Jet Z")]) {
            drags.push(drag(ui, v, 0.05, -speed..=speed, name));
        }
    });
    let offset = modelcraft_engine::simulation::smoke::MAX_DOMAIN_OFFSET;
    ui.horizontal(|ui| {
        for (v, name) in s.domain_offset.iter_mut().zip([tl!("Domain offset X"), tl!("Domain offset Y"), tl!("Domain offset Z")]) {
            drags.push(drag(ui, v, 0.01, -offset..=offset, name));
        }
    });
    discrete |= check(ui, &mut s.open_sides, tl!("Open sides"));
    discrete |= check(ui, &mut s.lights, tl!("Flame lights the scene"));
    // The GPU solver bakes the same settings with finer detail; it needs a graphics adapter.
    let mut gpu = s.engine == GasEngine::Gpu;
    discrete |= check(ui, &mut gpu, tl!("GPU solver"));
    s.engine = if gpu { GasEngine::Gpu } else { GasEngine::Classic };
    if !gpu {
        // Only the GPU solver runs a plume.
        s.plume = None;
        return discrete;
    }
    let mut plume = s.plume.is_some();
    if check(ui, &mut plume, tl!("World-size plume (metres and kelvin)")) {
        discrete = true;
        s.plume = plume.then(Box::default);
    }
    if let Some(p) = &mut s.plume {
        let mut burns = p.fire.is_some();
        if check(ui, &mut burns, tl!("Burning fuel")) {
            p.fire = burns.then(PlumeFire::default);
            discrete = true;
        }
        discrete |= check(ui, &mut p.keep_motion, tl!("Keep motion for blur"));
        let mut thrown = p.thrown_from.is_some();
        if check(ui, &mut thrown, tl!("Thrown from a point")) {
            // Start at the middle of the box: a point the user can see and move.
            let middle = [0, 1, 2].map(|i| (p.low[i] + p.high[i]) * 0.5);
            p.thrown_from = thrown.then_some(middle);
            discrete = true;
        }
        plume_fields(ui, p, drags);
    }
    discrete
}

/// The physical settings of smoke at the size of the world.
fn plume_fields(ui: &mut egui::Ui, p: &mut Plume, drags: &mut Vec<egui::Response>) {
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.low[0], 0.5, -1e5..=1e5, tl!("Box low X")));
        drags.push(drag(ui, &mut p.low[1], 0.5, -1e5..=1e5, tl!("Box low Y")));
        drags.push(drag(ui, &mut p.low[2], 0.5, -1e5..=1e5, tl!("Box low Z")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.high[0], 0.5, -1e5..=1e5, tl!("Box high X")));
        drags.push(drag(ui, &mut p.high[1], 0.5, -1e5..=1e5, tl!("Box high Y")));
        drags.push(drag(ui, &mut p.high[2], 0.5, -1e5..=1e5, tl!("Box high Z")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.smoke, 0.05, 0.0..=1000.0, tl!("Smoke per second")));
        drags.push(drag(ui, &mut p.temperature, 5.0, 0.0..=5000.0, tl!("Source temperature (K)")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.velocity[1], 0.1, -200.0..=200.0, tl!("Upward speed (m/s)")));
        drags.push(drag(ui, &mut p.expansion, 0.05, 0.0..=100.0, tl!("Expansion")));
        drags.push(drag(ui, &mut p.emit_seconds, 0.1, 0.0..=1e6, tl!("Runs for (s, 0 always)")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.buoyancy, 0.05, -100.0..=100.0, tl!("Lift")));
        drags.push(drag(ui, &mut p.vorticity, 0.01, 0.0..=20.0, tl!("Curl kept")));
        drags.push(drag(ui, &mut p.flicker, 0.01, 0.0..=1.0, tl!("Flicker")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.turbulence, 0.1, 0.0..=1000.0, tl!("Turbulence")));
        drags.push(drag(ui, &mut p.turbulence_size, 0.1, 0.001..=1000.0, tl!("Eddy size (m)")));
        drags.push(count(ui, &mut p.turbulence_octaves, 0..=8, tl!("Eddy sizes")));
        drags.push(drag(ui, &mut p.turbulence_gain, 0.01, 0.0..=2.0, tl!("Small eddies")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.wind[0], 0.1, -200.0..=200.0, tl!("Wind X")));
        drags.push(drag(ui, &mut p.wind[2], 0.1, -200.0..=200.0, tl!("Wind Z")));
        drags.push(drag(ui, &mut p.wind_drag, 0.01, 0.0..=100.0, tl!("Wind pull")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut p.velocity[0], 0.1, -200.0..=200.0, tl!("Jet X (m/s)")));
        drags.push(drag(ui, &mut p.velocity[2], 0.1, -200.0..=200.0, tl!("Jet Z (m/s)")));
        drags.push(drag(ui, &mut p.push, 0.5, 0.0..=100.0, tl!("Jet push")));
    });
    if let Some(from) = &mut p.thrown_from {
        ui.horizontal(|ui| {
            drags.push(drag(ui, &mut from[0], 0.05, -1e5..=1e5, tl!("Thrown from X")));
            drags.push(drag(ui, &mut from[1], 0.05, -1e5..=1e5, tl!("Thrown from Y")));
            drags.push(drag(ui, &mut from[2], 0.05, -1e5..=1e5, tl!("Thrown from Z")));
        });
    }
    if let Some(f) = &mut p.fire {
        plume_fire_fields(ui, f, drags);
    }
}

/// How the fuel of a world-size plume burns.
fn plume_fire_fields(ui: &mut egui::Ui, f: &mut PlumeFire, drags: &mut Vec<egui::Response>) {
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut f.fuel, 0.5, 0.0..=1000.0, tl!("Fuel per second")));
        drags.push(drag(ui, &mut f.burn_rate, 0.05, 0.0..=200.0, tl!("Burnt per second")));
        drags.push(drag(ui, &mut f.expansion, 0.05, 0.0..=50.0, tl!("Flame swell")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut f.ignition, 5.0, 300.0..=3000.0, tl!("Ignites at (K)")));
        drags.push(drag(ui, &mut f.heat, 10.0, 0.0..=10_000.0, tl!("Fuel heat (K)")));
        drags.push(drag(ui, &mut f.hottest, 10.0, 400.0..=6000.0, tl!("Hottest (K)")));
        drags.push(drag(ui, &mut f.radiation, 50.0, 0.0..=1e6, tl!("Radiated (K/s)")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut f.soot, 0.02, 0.0..=50.0, tl!("Soot")));
        drags.push(drag(ui, &mut f.soot_glow, 0.02, 0.0..=10.0, tl!("Soot glow")));
        drags.push(drag(ui, &mut f.burn_glow, 0.01, 0.0..=1.0, tl!("Burning gas glow")));
    });
}

fn rope_fields(ui: &mut egui::Ui, r: &mut RopeSettings, drags: &mut Vec<egui::Response>) -> bool {
    let mut discrete = false;
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut r.stretch, 0.005, 0.0..=1.0, tl!("Stretch stiffness")));
        drags.push(drag(ui, &mut r.bend, 0.005, 0.0..=1.0, tl!("Bend stiffness")));
        drags.push(drag(ui, &mut r.damping, 0.01, 0.0..=100.0, tl!("Damping")));
    });
    ui.horizontal(|ui| {
        drags.push(drag(ui, &mut r.thickness, 0.001, 0.0001..=10.0, tl!("Thickness")));
        drags.push(drag(ui, &mut r.friction, 0.01, 0.0..=2.0, tl!("Friction")));
        drags.push(count(ui, &mut r.iterations, 1..=64, tl!("Iterations per substep")));
    });
    ui.horizontal(|ui| drags.push(drag(ui, &mut r.gravity[1], 0.05, -1000.0..=1000.0, tl!("Gravity Y"))));
    discrete |= check(ui, &mut r.pin_start, tl!("Pin the start"));
    discrete |= check(ui, &mut r.pin_end, tl!("Pin the end"));
    discrete |= check(ui, &mut r.collide, tl!("Collide with other objects"));
    discrete
}

/// The settings of the simulation's kind; commits like the other property sections.
fn kind_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, sim: &SimObject) {
    let mut kind = sim.kind.clone();
    let mut drags: Vec<egui::Response> = Vec::new();
    let discrete = match &mut kind {
        SimKind::Cache => {
            ui.label(RichText::new(tl!("This cache came from a file; delete the simulation to remove it.")).color(theme::text_dim()).small());
            false
        }
        SimKind::Rigid(r) => {
            // The meshes of the other rigid bodies, which a joint can join.
            let scene = &app.doc.scene;
            let bodies: Vec<(u64, String)> = scene
                .objects()
                .iter()
                .filter(|o| matches!(&o.kind, ObjectKind::Sim { sim } if matches!(sim.kind, SimKind::Rigid(_))))
                .filter_map(|o| o.parent.and_then(|p| scene.get(p)).map(|m| (m.id.0, m.name.clone())))
                .collect();
            let owner = scene.get(id).and_then(|o| o.parent).map_or(0, |p| p.0);
            rigid_fields(ui, r, id, owner, &bodies, &mut drags)
        }
        SimKind::Cloth(c) => {
            let shape = cloth_fields(ui, c, id, &mut drags);
            tear_fields(ui, c, &mut drags) || shape
        }
        SimKind::Liquid(l) => liquid_fields(ui, l, id, &mut drags),
        SimKind::Rope(r) => rope_fields(ui, r, &mut drags),
        SimKind::Smoke(s) => smoke_fields(ui, s, &mut drags),
        SimKind::Soft(c) => {
            ui.horizontal(|ui| {
                drags.push(drag(ui, &mut c.volume, 0.01, 0.0..=1.0, tl!("Keep volume")));
                drags.push(drag(ui, &mut c.shape, 0.01, 0.0..=1.0, tl!("Keep shape")));
                drags.push(drag(ui, &mut c.inflate, 0.01, 0.1..=10.0, tl!("Inflate")));
            });
            cloth_fields(ui, c, id, &mut drags)
        }
        SimKind::Particles(p) => particle_fields(ui, p, id, &mut drags),
        SimKind::Force(f) => force_fields(ui, f, id, &mut drags),
    };
    if kind == sim.kind {
        return;
    }
    if discrete {
        app.run(Command::Sim(SimCommand::SetKind { id, kind }));
    } else if let Some(r) = drags.iter().find(|r| r.changed() || r.drag_stopped()) {
        let preview = kind.clone();
        commit_edit(
            app,
            r,
            move |o| {
                if let ObjectKind::Sim { sim } = &mut o.kind {
                    Arc::make_mut(sim).kind = preview;
                }
            },
            || Command::Sim(SimCommand::SetKind { id, kind }),
            id,
        );
    }
}

/// Start, end, frame rate, substeps, seed and cache budget.
fn timing_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, sim: &SimObject) {
    let mut t = sim.timing;
    let (mut seed, mut mib) = (sim.seed, sim.max_cache_mib);
    let mut drags: Vec<egui::Response> = Vec::new();
    ui.horizontal(|ui| {
        let (mut start, mut end) = (t.start_frame as f32, t.end_frame as f32);
        drags.push(drag(ui, &mut start, 0.5, -1_000_000.0..=1_000_000.0, tl!("Start frame")));
        drags.push(drag(ui, &mut end, 0.5, -1_000_000.0..=1_000_000.0, tl!("End frame")));
        t.start_frame = f64::from(start.round());
        t.end_frame = f64::from(end.round());
    });
    ui.horizontal(|ui| {
        let mut fps = t.fps as f32;
        drags.push(drag(ui, &mut fps, 0.1, 1.0..=1000.0, tl!("Frames per second")));
        t.fps = f64::from(fps);
        drags.push(count(ui, &mut t.substeps, 1..=64, tl!("Substeps per frame")));
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Seed"));
        let r = ui.add(egui::DragValue::new(&mut seed).speed(0.2));
        set_name(ui, &r, tl!("Seed"));
        drags.push(r);
        drags.push(count(ui, &mut mib, 1..=2048, tl!("Cache limit (MiB)")));
    });
    if t == sim.timing && seed == sim.seed && mib == sim.max_cache_mib {
        return;
    }
    let cmd = || {
        Command::Sim(SimCommand::Set {
            id,
            start_frame: Some(t.start_frame),
            end_frame: Some(t.end_frame),
            fps: Some(t.fps),
            substeps: Some(t.substeps),
            seed: Some(seed),
            max_cache_mib: Some(mib),
        })
    };
    if let Some(r) = drags.iter().find(|r| r.changed() || r.drag_stopped()) {
        commit_edit(
            app,
            r,
            |o| {
                if let ObjectKind::Sim { sim } = &mut o.kind {
                    let s = Arc::make_mut(sim);
                    s.timing = t.sanitized();
                    s.seed = seed;
                    s.max_cache_mib = mib;
                }
            },
            cmd,
            id,
        );
    }
}

fn cache_line(app: &ModelApp, id: ObjectId, sim: &SimObject) -> String {
    match &sim.cache {
        None => tl!("No cache: bake the simulation to see it"),
        Some(c) => {
            let note = if app.doc.sim_stale(id) { tl!(" (out of date: bake again)") } else { String::new() };
            crate::tlf!(
                "Cache: {frames} frames of {points} points, {mib} MiB, from frame {start}{note}",
                frames = c.frames(),
                points = c.points(),
                mib = format!("{:.1}", c.bytes() as f64 / (1 << 20) as f64),
                start = c.start,
                note = note
            )
        }
    }
}

pub fn panel(app: &mut ModelApp, ui: &mut egui::Ui) {
    // What can be added: the selected object gets a simulation.
    let selected = app.active();
    let owner = selected.and_then(|id| match app.doc.scene.get(id).map(|o| (&o.kind, o.parent)) {
        Some((ObjectKind::Sim { .. }, p)) => p,
        Some(_) => Some(id),
        None => None,
    });
    let Some(sim_id) = current(app) else {
        let line = match owner.and_then(|o| app.doc.scene.get(o)) {
            Some(o) => crate::tlf!("No simulation on {name} yet: add one below.", name = o.name),
            None => tl!("Select an object, then add a simulation to it here."),
        };
        crate::panels::empty_state(ui, line);
        ui.add_enabled_ui(owner.is_some(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for a in [
                    SimAction::AddRigidBody,
                    SimAction::AddCollider,
                    SimAction::AddCloth,
                    SimAction::AddSoftBody,
                    SimAction::AddLiquid,
                    SimAction::AddRope,
                    SimAction::AddSmoke,
                    SimAction::AddFire,
                    SimAction::AddParticles,
                ] {
                    let r = ui.button(a.label());
                    if r.clicked() {
                        act(app, a);
                    }
                }
            });
        });
        ui.label(RichText::new(tl!("Forces act on every simulation:")).color(theme::text_dim()).small());
        ui.horizontal_wrapped(|ui| {
            for k in ForceKind::ALL {
                let a = SimAction::AddForce(k);
                if ui.button(a.label()).clicked() {
                    act(app, a);
                }
            }
        });
        if owner.is_none() {
            ui.label(
                RichText::new(tl!("Select a mesh first: rigid bodies and cloth drive a mesh; particles can come from any object."))
                    .color(theme::text_dim())
                    .small(),
            );
        }
        return;
    };
    let Some(sim) = sim_object(app, sim_id) else { return };
    let name = app.doc.scene.get(sim_id).map(|o| o.name.clone()).unwrap_or_default();
    ui.label(RichText::new(crate::tlf!("{name}: {kind}", name = name, kind = kind_label(&sim.kind))).strong());
    let busy = app.sim.busy();
    // Bake, cancel and the cache.
    ui.horizontal_wrapped(|ui| {
        if sim.kind.is_solver() {
            let r = ui.add_enabled(!busy, egui::Button::new(SimAction::Bake.label()));
            if r.clicked() {
                act(app, SimAction::Bake);
            }
        }
        let r = ui.add_enabled(busy, egui::Button::new(tl!("Cancel")));
        if r.clicked() {
            act(app, SimAction::CancelBake);
        }
        let has_cache = sim.cache.is_some();
        for a in [SimAction::PlayCache, SimAction::ClearCache] {
            let enabled = has_cache && !busy && (a == SimAction::PlayCache || sim.kind.is_solver());
            if ui.add_enabled(enabled, egui::Button::new(a.label())).clicked() {
                act(app, a);
            }
        }
    });
    if let Some((done, total)) = app.sim.progress() {
        let fraction = if total == 0 { 0.0 } else { done as f32 / total as f32 };
        let bar = ui.add(egui::ProgressBar::new(fraction).show_percentage());
        let text = crate::tlf!("Baking: frame {done} of {total}", done = done, total = total);
        bar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, text.clone()));
        ui.ctx().accesskit_node_builder(bar.id, |n| n.set_numeric_value(f64::from(fraction * 100.0)));
        ui.label(RichText::new(tl!("Escape or Cancel stops it after the current frame")).color(theme::text_dim()).small());
    } else if !matches!(sim.kind, SimKind::Force(_)) {
        ui.label(RichText::new(cache_line(app, sim_id, &sim)).color(theme::text_dim()).small());
    }
    ui.add_space(4.0);
    if sim.kind.is_solver() {
        crate::theme::Section::new(tl!("Frames and seed")).default_open(true).show(ui, |ui| timing_fields(app, ui, sim_id, &sim));
    } else if matches!(sim.kind, SimKind::Force(_)) {
        ui.label(RichText::new(tl!("Bake the simulations it acts on again to see a change")).color(theme::text_dim()).small());
    }
    // A key scope as in Properties: a keyable setting (a force's strength) gets its key marker.
    crate::theme::Section::new(tl!("Settings")).default_open(true).show(ui, |ui| {
        crate::key_marker::begin(app, ui, sim_id);
        kind_fields(app, ui, sim_id, &sim);
        crate::key_marker::end(app, ui);
    });
    if matches!(sim.kind, SimKind::Cloth(_) | SimKind::Soft(_)) {
        ui.horizontal_wrapped(|ui| {
            for a in [SimAction::PinVertices, SimAction::ReleaseVertices] {
                if ui.button(a.label()).clicked() {
                    act(app, a);
                }
            }
        });
    }
    let e = app.doc.eval.evaluate(&app.doc.scene, sim_id);
    for err in &e.errors {
        ui.label(RichText::new(&err.message).color(theme::text_dim()).small());
    }
}
