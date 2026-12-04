//! The Pose Library window: save the selected objects' pose under a name, apply a saved pose
//! (to every object it holds or only the selected ones, part of the way with Blend, keyed or
//! not), rename and remove poses, and share the library between projects as a `.mcposes` file.
//!
//! Every button runs a `pose` command, so each is one undo step, saved, scriptable and
//! journaled. The window takes focus when it opens and Esc closes it.

use egui::{Key, RichText};
use modelcraft_engine::{Command, PoseCommand};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Most poses listed (the rest stay reachable through the command).
const MAX_ROWS: usize = 500;
/// Largest pose file read.
const MAX_FILE: usize = 64 << 20;

pub struct State {
    pub open: bool,
    /// The name "Save Pose" uses.
    pub name: String,
    /// The pose the buttons below the list work on.
    pub chosen: Option<String>,
    /// How far "Apply" goes (0..1).
    pub blend: f32,
    /// Key the transforms when applying.
    pub key: bool,
    /// The name being typed for the chosen pose.
    pub rename: String,
    pub focus_pending: bool,
    pub had_focus: bool,
}

impl Default for State {
    fn default() -> Self {
        State { open: false, name: String::new(), chosen: None, blend: 1.0, key: false, rename: String::new(), focus_pending: false, had_focus: false }
    }
}

pub fn toggle(app: &mut ModelApp) {
    app.poses.open = !app.poses.open;
    app.poses.focus_pending = app.poses.open;
    app.status = if app.poses.open { tl!("Pose Library shown") } else { tl!("Pose Library hidden") };
}

fn run(app: &mut ModelApp, c: PoseCommand) -> bool {
    app.run(Command::Pose(c))
}

/// Save the selection as the pose in the name field (or "Pose N").
pub fn save(app: &mut ModelApp) {
    if app.selection.is_empty() {
        app.status = tl!("Select the objects to save in the pose");
        return;
    }
    let typed = app.poses.name.trim().to_string();
    let name = if typed.is_empty() {
        (1..=modelcraft_engine::scene::pose::MAX_POSES + 1)
            .map(|i| crate::tlf!("Pose {number}", number = i))
            .find(|n| app.doc.scene.pose_index(n).is_none())
            .unwrap_or_default()
    } else {
        typed
    };
    let ids = app.selection.clone();
    if run(app, PoseCommand::Save { name: name.clone(), ids }) {
        app.poses.chosen = Some(name.clone());
        app.poses.rename = name.clone();
        app.poses.name.clear();
        app.status = crate::tlf!("Pose {name} saved", name = name);
    }
}

/// Apply `pose`: to the selected objects it holds when `selected`, else to all of them.
pub fn apply(app: &mut ModelApp, pose: &str, selected: bool) {
    let ids = if selected {
        if app.selection.is_empty() {
            app.status = tl!("Select the objects to pose");
            return;
        }
        Some(app.selection.clone())
    } else {
        None
    };
    let (blend, key) = (app.poses.blend.clamp(0.0, 1.0), app.poses.key);
    if run(app, PoseCommand::Apply { pose: pose.to_string(), ids, blend, key }) {
        app.status = if key { crate::tlf!("Pose {name} applied and keyed", name = pose) } else { crate::tlf!("Pose {name} applied", name = pose) };
    }
}

/// Write the library (every pose) to `path`.
pub fn export_to(app: &mut ModelApp, path: &std::path::Path) {
    let result = modelcraft_engine::pose::export(&app.doc.scene, &[])
        .map_err(|e| e.to_string())
        .and_then(|bytes| craft_atomic::atomic_write(path, &bytes).map_err(|e| e.to_string()));
    app.status = match result {
        Ok(()) => crate::tlf!("{count} poses written to {file}", count = app.doc.scene.poses.len(), file = path.display().to_string()),
        Err(e) => crate::tlf!("Could not write the poses: {error}", error = e),
    };
}

/// Add the poses of a pose file; poses with a name already used get a numbered name.
pub fn import_from(app: &mut ModelApp, path: &std::path::Path) {
    let too_large = std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE as u64);
    let lib = if too_large {
        Err(tl!("the file is too large"))
    } else {
        read_limited(path).and_then(|b| modelcraft_engine::scene::pose::PoseLibrary::from_json(&b).map_err(|e| e.to_string()))
    };
    match lib {
        Ok(lib) => {
            let count = lib.poses.len();
            if run(app, PoseCommand::Import { poses: lib.poses, replace: false }) {
                app.status = crate::tlf!("{count} poses added", count = count);
            }
        }
        Err(e) => app.status = crate::tlf!("Could not read the poses: {error}", error = e),
    }
}

/// The file's bytes, refusing more than [`MAX_FILE`] even if it grows while it is read.
fn read_limited(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE { Err(tl!("the file is too large")) } else { Ok(bytes) }
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let p = &mut app.poses;
    if p.open && p.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        p.open = false;
        p.had_focus = false;
        app.status = tl!("Pose Library hidden");
        return true;
    }
    false
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.poses.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "pose-library",
        egui::Window::new(tl!("Pose Library")).id(egui::Id::unique("pose-library")).open(&mut open).default_width(340.0),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "pose-library", egui::Id::unique("pose-library"));
        body(app, ui);
        let layer = ui.layer_id();
        app.poses.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.poses.open = false;
        app.poses.had_focus = false;
    }
}

fn body(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tl!(
            "Save the pose of the selected objects, then apply it again or blend towards it. Poses find their objects by name in other projects."
        ))
        .color(theme::text_dim())
        .small(),
    );
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.poses.name).hint_text(tl!("Pose name")).desired_width(170.0));
        set_name(ui, &r, tl!("Pose name"));
        if std::mem::take(&mut app.poses.focus_pending) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.button(tl!("Save Pose")).clicked() || enter {
            save(app);
        }
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Blend"));
        let r = ui.add(egui::Slider::new(&mut app.poses.blend, 0.0..=1.0).fixed_decimals(2));
        set_name(ui, &r, tl!("Blend"));
        ui.checkbox(&mut app.poses.key, tl!("Key when applying"));
    });
    ui.separator();
    let poses: Vec<(String, usize)> = app.doc.scene.poses.iter().take(MAX_ROWS).map(|p| (p.name.clone(), p.entries.len())).collect();
    if poses.is_empty() {
        ui.label(RichText::new(tl!("No poses yet. Select objects and save one.")).color(theme::text_dim()));
    }
    if app.poses.chosen.as_ref().is_some_and(|c| !poses.iter().any(|(n, _)| n == c)) {
        app.poses.chosen = None;
    }
    let mut apply_now: Option<String> = None;
    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        for (name, count) in &poses {
            ui.horizontal(|ui| {
                let chosen = app.poses.chosen.as_deref() == Some(name.as_str());
                let r = ui.radio(chosen, name.clone());
                if r.clicked() && !chosen {
                    app.poses.chosen = Some(name.clone());
                    app.poses.rename = name.clone();
                }
                ui.label(RichText::new(crate::tlf!("{count} objects", count = *count)).color(theme::text_dim()).small());
                let b = ui.small_button(tl!("Apply"));
                set_name(ui, &b, crate::tlf!("Apply {name}", name = name));
                if b.clicked() {
                    apply_now = Some(name.clone());
                }
            });
        }
    });
    if let Some(name) = apply_now {
        apply(app, &name, false);
    }
    if let Some(chosen) = app.poses.chosen.clone() {
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(tl!("Apply to Selected")).clicked() {
                apply(app, &chosen, true);
            }
            if ui.button(tl!("Remove Pose")).clicked() && run(app, PoseCommand::Remove { pose: chosen.clone() }) {
                app.status = crate::tlf!("Pose {name} removed", name = chosen);
                app.poses.chosen = None;
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut app.poses.rename).desired_width(170.0));
            set_name(ui, &r, tl!("New name of the pose"));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button(tl!("Rename Pose")).clicked() || enter) && app.poses.rename.trim() != chosen {
                let name = app.poses.rename.trim().to_string();
                if run(app, PoseCommand::Rename { pose: chosen.clone(), name: name.clone() }) {
                    app.status = crate::tlf!("Pose renamed to {name}", name = name);
                    app.poses.chosen = Some(name);
                }
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.add_enabled(!poses.is_empty(), egui::Button::new(tl!("Export Library…"))).clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter(tl!("Pose library"), &["mcposes"]).set_file_name("poses.mcposes").save_file()
        {
            export_to(app, &path);
        }
        if ui.button(tl!("Import Library…")).clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter(tl!("Pose library"), &["mcposes"]).pick_file()
        {
            import_from(app, &path);
        }
    });
}
