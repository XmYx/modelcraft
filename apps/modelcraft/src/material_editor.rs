//! The Channels view of the Material Nodes window: the selected object's material as a list of
//! channels (Colour, Reflectance, Coat, Sheen, Transmission, Emission, Nodes) beside a rendered
//! preview ball, with the chosen channel's settings on the right.
//!
//! A channel with an on/off switch (coat, sheen, transmission, emission) is on when it has an
//! effect; switching it on gives it a starting amount, switching it off sets the amount to
//! zero. Every change is one `SetMaterial` command (a drag is one step when it ends), like the
//! Material section of Properties.
//!
//! The preview is path traced on the CPU on a worker thread ([`modelcraft_render::preview`])
//! whenever the material changes, and the newest result replaces the picture; a change while
//! one is rendering cancels it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::scene::{Material, Object, ObjectId};

use crate::app::ModelApp;
use crate::panels::{commit_edit, drag_k, set_name};
use crate::theme;

/// Side of the preview picture, in pixels.
pub const PREVIEW_SIZE: u32 = 128;
/// Samples per pixel of the preview.
const PREVIEW_SAMPLES: u32 = 16;

/// A channel of the material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    #[default]
    Colour,
    Reflectance,
    Coat,
    Sheen,
    Transmission,
    Emission,
    Nodes,
}

impl Channel {
    pub const ALL: [Channel; 7] =
        [Channel::Colour, Channel::Reflectance, Channel::Coat, Channel::Sheen, Channel::Transmission, Channel::Emission, Channel::Nodes];

    pub fn label(self) -> String {
        match self {
            Channel::Colour => tl!("Colour"),
            Channel::Reflectance => tl!("Reflectance"),
            Channel::Coat => tl!("Coat"),
            Channel::Sheen => tl!("Sheen"),
            Channel::Transmission => tl!("Transmission"),
            Channel::Emission => tl!("Emission"),
            Channel::Nodes => tl!("Nodes"),
        }
    }

    /// Whether the channel has an effect on `m` (`None` for channels that are always there).
    pub fn on(self, m: &Material) -> Option<bool> {
        match self {
            Channel::Coat => Some(m.coat > 0.0),
            Channel::Sheen => Some(m.sheen > 0.0),
            Channel::Transmission => Some(m.transmission > 0.0),
            Channel::Emission => Some(m.emission_strength > 0.0),
            Channel::Nodes => Some(m.graph.is_some()),
            Channel::Colour | Channel::Reflectance => None,
        }
    }

    /// `m` with the channel switched on or off (Nodes is switched with the graph buttons).
    fn switched(self, m: &Material, on: bool) -> Material {
        let mut m = m.clone();
        match (self, on) {
            (Channel::Coat, true) => m.coat = 1.0,
            (Channel::Coat, false) => m.coat = 0.0,
            (Channel::Sheen, true) => m.sheen = 1.0,
            (Channel::Sheen, false) => m.sheen = 0.0,
            (Channel::Transmission, true) => m.transmission = 1.0,
            (Channel::Transmission, false) => m.transmission = 0.0,
            (Channel::Emission, true) => {
                m.emission_strength = 1.0;
                if m.emission == [0.0; 3] {
                    m.emission = [1.0; 3];
                }
            }
            (Channel::Emission, false) => m.emission_strength = 0.0,
            _ => {}
        }
        m
    }
}

/// A preview being rendered: what it shows, its result when done, and its cancel switch.
type Pending = (u64, Arc<Mutex<Option<Result<Vec<u8>, String>>>>, Arc<AtomicBool>);

/// The Channels view's state.
#[derive(Default)]
pub struct EditorState {
    pub channel: Channel,
    /// The picture and which material it shows.
    preview: Option<(u64, egui::TextureHandle)>,
    pending: Option<Pending>,
    /// How many previews have finished (for tests).
    pub previews_done: u32,
}

/// What a preview depends on: the material's numbers and what its graph makes.
fn preview_key(m: &Material) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let plain = Material { graph: None, ..m.clone() };
    format!("{plain:?}").hash(&mut h);
    if let Some(g) = &m.graph {
        g.hash_output(&mut h);
    }
    h.finish()
}

/// Collect a finished preview, or start one for `m` when the picture shows something else.
fn preview(state: &mut EditorState, ctx: &egui::Context, m: &Material) {
    let key = preview_key(m);
    if let Some((k, slot, _)) = &state.pending {
        let done = slot.lock().ok().and_then(|mut s| s.take());
        match done {
            Some(result) => {
                if let Ok(px) = result {
                    let img = egui::ColorImage::from_rgba_unmultiplied([PREVIEW_SIZE as usize, PREVIEW_SIZE as usize], &px);
                    state.preview = Some((*k, ctx.load_texture("material-preview", img, egui::TextureOptions::LINEAR)));
                    state.previews_done += 1;
                }
                state.pending = None;
            }
            None => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
        }
    }
    let shown = state.preview.as_ref().map(|(k, _)| *k);
    let rendering = state.pending.as_ref().map(|(k, _, _)| *k);
    if shown == Some(key) || rendering == Some(key) {
        return;
    }
    // A newer material: stop the old render and start one.
    if let Some((_, _, cancel)) = state.pending.take() {
        cancel.store(true, Ordering::Relaxed);
    }
    let slot = Arc::new(Mutex::new(None));
    let cancel = Arc::new(AtomicBool::new(false));
    let (s, c, mat) = (slot.clone(), cancel.clone(), m.clone());
    let spawned = std::thread::Builder::new().name("material-preview".into()).spawn(move || {
        let result = modelcraft_render::preview::material_ball(&mat, PREVIEW_SIZE, PREVIEW_SAMPLES, &c);
        if let Ok(mut s) = s.lock() {
            *s = Some(result);
        }
    });
    if spawned.is_ok() {
        state.pending = Some((key, slot, cancel));
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

/// The Channels view for object `id`.
pub fn show(app: &mut ModelApp, ui: &mut egui::Ui, ctx: &egui::Context, id: ObjectId, obj: &Object) {
    let m = obj.material.clone();
    preview(&mut app.materials.editor, ctx, &m);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(PREVIEW_SIZE as f32 + 40.0);
            match &app.materials.editor.preview {
                Some((_, tex)) => {
                    let r = ui.add(egui::Image::new(egui::load::SizedTexture::new(tex.id(), egui::vec2(PREVIEW_SIZE as f32, PREVIEW_SIZE as f32))));
                    ui.ctx().accesskit_node_builder(r.id, |n| {
                        n.set_role(egui::accesskit::Role::Image);
                        n.set_label(crate::tlf!("Preview of the material of {name}", name = obj.name));
                    });
                }
                None => {
                    ui.add_sized([PREVIEW_SIZE as f32, PREVIEW_SIZE as f32], egui::Spinner::new());
                }
            }
            ui.add_space(6.0);
            channel_list(app, ui, id, &m);
        });
        ui.separator();
        ui.vertical(|ui| channel_settings(app, ui, id, obj, &m));
    });
}

/// The channels, each a list entry (Up and Down move, Enter or a click picks); those that can
/// be off have a switch beside them.
fn channel_list(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, m: &Material) {
    let current = app.materials.editor.channel;
    let entry = |k: usize| egui::Id::unique(("material-channel", k));
    for (k, c) in Channel::ALL.into_iter().enumerate() {
        ui.horizontal(|ui| {
            if let Some(on) = c.on(m).filter(|_| c != Channel::Nodes) {
                let mut v = on;
                let r = ui.checkbox(&mut v, "");
                set_name(ui, &r, crate::tlf!("{channel} on", channel = c.label()));
                if r.changed() {
                    app.run(Command::SetMaterial { id, material: c.switched(m, v) });
                }
            } else {
                ui.add_space(24.0);
            }
            let r = ui.push_id(k, |ui| ui.selectable_label(current == c, c.label())).inner;
            let r = ui.interact(r.rect, entry(k), egui::Sense::click()).union(r);
            ui.ctx().accesskit_node_builder(entry(k), |n| {
                n.set_role(egui::accesskit::Role::ListBoxOption);
                n.set_label(c.label());
                n.set_selected(current == c);
            });
            if r.clicked() {
                app.materials.editor.channel = c;
            }
            if ui.memory(|mem| mem.has_focus(entry(k))) {
                ui.memory_mut(|mem| mem.set_focus_lock_filter(entry(k), egui::EventFilter { vertical_arrows: true, ..Default::default() }));
                let step = if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                    Some((k + 1).min(Channel::ALL.len() - 1))
                } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                    Some(k.saturating_sub(1))
                } else {
                    None
                };
                if let Some(next) = step {
                    app.materials.editor.channel = Channel::ALL[next];
                    ui.memory_mut(|mem| mem.request_focus(entry(next)));
                }
            }
        });
    }
}

type Field = fn(&mut Material) -> &mut f32;

/// A number of the material as a field, applied as one step.
#[allow(clippy::too_many_arguments)]
fn number(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, m: &Material, path: &str, label: String, field: Field, range: std::ops::RangeInclusive<f32>) {
    let mut mm = m.clone();
    ui.horizontal(|ui| {
        let r = drag_k(ui, path, field(&mut mm), 0.01, range, label);
        let done = mm.clone();
        commit_edit(app, &r, |o| o.material = done.clone(), || Command::SetMaterial { id, material: done.clone() }, id);
    });
}

/// A colour of the material, applied as one step.
fn colour(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, m: &Material, label: String, get: fn(&mut Material) -> &mut [f32; 3]) {
    let mut mm = m.clone();
    ui.horizontal(|ui| {
        ui.label(label.clone());
        let r = ui.color_edit_button_rgb(get(&mut mm));
        set_name(ui, &r, label);
        let done = mm.clone();
        commit_edit(app, &r, |o| o.material = done.clone(), || Command::SetMaterial { id, material: done.clone() }, id);
    });
}

fn channel_settings(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object, m: &Material) {
    let c = app.materials.editor.channel;
    ui.label(RichText::new(c.label()).strong());
    match c {
        Channel::Colour => {
            let mut mm = m.clone();
            ui.horizontal(|ui| {
                ui.label(tl!("Base colour"));
                let mut rgb = [mm.base_color[0], mm.base_color[1], mm.base_color[2]];
                let r = ui.color_edit_button_rgb(&mut rgb);
                set_name(ui, &r, tl!("Base colour"));
                mm.base_color = [rgb[0], rgb[1], rgb[2], mm.base_color[3]];
                let done = mm.clone();
                commit_edit(app, &r, |o| o.material = done.clone(), || Command::SetMaterial { id, material: done.clone() }, id);
            });
            if m.graph.as_ref().is_some_and(|g| g.surface().is_some_and(|s| s.inputs.first().copied().flatten().is_some())) {
                ui.label(RichText::new(tl!("The material graph feeds the base colour.")).color(theme::text_dim()).small());
            }
        }
        Channel::Reflectance => {
            number(app, ui, id, m, "material.metallic", tl!("Metallic"), |m| &mut m.metallic, 0.0..=1.0);
            number(app, ui, id, m, "material.roughness", tl!("Roughness"), |m| &mut m.roughness, 0.0..=1.0);
        }
        Channel::Coat => {
            number(app, ui, id, m, "material.coat", tl!("Coat"), |m| &mut m.coat, 0.0..=1.0);
            number(app, ui, id, m, "material.coat_roughness", tl!("Coat roughness"), |m| &mut m.coat_roughness, 0.0..=1.0);
        }
        Channel::Sheen => number(app, ui, id, m, "material.sheen", tl!("Sheen"), |m| &mut m.sheen, 0.0..=1.0),
        Channel::Transmission => {
            number(app, ui, id, m, "material.transmission", tl!("Transmission"), |m| &mut m.transmission, 0.0..=1.0);
            number(app, ui, id, m, "material.ior", tl!("Index of refraction"), |m| &mut m.ior, 1.0..=3.0);
            colour(app, ui, id, m, tl!("Tint colour"), |m| &mut m.transmission_color);
            number(app, ui, id, m, "material.transmission_depth", tl!("Tint distance"), |m| &mut m.transmission_depth, 0.0..=1000.0);
        }
        Channel::Emission => {
            colour(app, ui, id, m, tl!("Emission colour"), |m| &mut m.emission);
            number(app, ui, id, m, "material.emission_strength", tl!("Emission strength"), |m| &mut m.emission_strength, 0.0..=1000.0);
        }
        Channel::Nodes => match &m.graph {
            Some(g) => {
                ui.label(crate::tlf!("A material graph of {n} nodes makes maps for this material.", n = g.nodes.len()));
                ui.horizontal(|ui| {
                    if ui.button(tl!("Show on the Canvas")).clicked() {
                        app.materials.view = crate::matgraph_ui::MatView::Canvas;
                    }
                    if ui.button(tl!("Remove Material Graph")).clicked() {
                        crate::matgraph_ui::act(app, crate::matgraph_ui::MatAction::RemoveGraph);
                    }
                });
            }
            None => {
                ui.label(crate::tlf!("{name} has no material graph.", name = obj.name));
                if ui.button(tl!("Add Material Graph")).clicked() {
                    crate::matgraph_ui::act(app, crate::matgraph_ui::MatAction::AddGraph);
                }
            }
        },
    }
}
