//! The Asset Library panel: the scenes, models, materials and panoramas in the folders the user
//! keeps assets in, with a search field, a kind filter and pictures of each asset.
//!
//! Activating an asset (Enter on it, or a click) does what fits its kind: a model is imported, a
//! scene opened (asking about unsaved changes first), a material applied to the selected objects
//! (one undo step) and a panorama used to light the Render View. Each asset is a focusable button
//! named by its name and kind, so the list is walked with Tab; its context menu (right click, or
//! Shift+F10 / the menu key on the focused asset) names the action.
//!
//! The folders are scanned when the panel is first shown and on Rescan (bounded by
//! `modelcraft_formats::library`). Pictures are made off the UI thread, one at a time, by a worker
//! that reads each file once: model and scene files are rasterised, panoramas scaled down and
//! tone mapped; materials show their kind's letter.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::formats::library::{self, Asset, AssetKind, Scan};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Most library folders.
pub const MAX_FOLDERS: usize = 32;
/// Side of an asset's picture.
pub const THUMB: u32 = 96;
/// Largest file the picture worker reads.
pub const MAX_THUMB_FILE: u64 = 256 << 20;
/// Most pictures kept.
pub const MAX_THUMBS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Show the panel and put the keyboard focus in it.
    Show,
    AddFolder,
    Rescan,
}

pub const ALL: [Op; 3] = [Op::Show, Op::AddFolder, Op::Rescan];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Show => tl!("Asset Library"),
            Op::AddFolder => tl!("Add Library Folder…"),
            Op::Rescan => tl!("Rescan Asset Library"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Show => "view.asset_library",
            Op::AddFolder => "file.add_library_folder",
            Op::Rescan => "file.rescan_library",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            Op::Show => Some("Cmd+Shift+L"),
            _ => None,
        }
    }
}

/// A picture made by the worker: its size and RGBA, or nothing for a file it could not read.
type Picture = Option<(usize, usize, Vec<u8>)>;

/// The panel's state.
#[derive(Default)]
pub struct AssetsUi {
    /// The folders kept in the preferences.
    pub folders: Vec<PathBuf>,
    /// A folder for this session only (`--asset-folder`), never saved.
    pub session: Option<PathBuf>,
    pub scan: Option<Scan>,
    pub query: String,
    pub kind: Option<AssetKind>,
    thumbs: HashMap<PathBuf, egui::TextureHandle>,
    asked: HashSet<PathBuf>,
    worker: Option<(Sender<(PathBuf, AssetKind)>, Receiver<(PathBuf, Picture)>)>,
}

impl AssetsUi {
    /// The panel's state with a folder for this session only.
    pub fn with_session(session: Option<PathBuf>) -> Self {
        AssetsUi { session, ..AssetsUi::default() }
    }

    pub fn rescan(&mut self) {
        let mut all = self.folders.clone();
        all.extend(self.session.iter().cloned());
        self.scan = Some(library::scan(&all));
        self.thumbs.clear();
        self.asked.clear();
    }

    /// Adds a folder (once); false when there are already [`MAX_FOLDERS`].
    pub fn add_folder(&mut self, dir: PathBuf) -> bool {
        if self.folders.contains(&dir) {
            return true;
        }
        if self.folders.len() >= MAX_FOLDERS {
            return false;
        }
        self.folders.push(dir);
        self.rescan();
        true
    }

    fn request(&mut self, a: &Asset) {
        if self.asked.len() >= MAX_THUMBS || !self.asked.insert(a.path.clone()) {
            return;
        }
        let (tx, _) = self.worker.get_or_insert_with(spawn_worker);
        let _ = tx.send((a.path.clone(), a.kind));
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some((_, rx)) = &self.worker else { return };
        while let Ok((path, picture)) = rx.try_recv() {
            if let Some((w, h, rgba)) = picture {
                let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                let tex = ctx.load_texture(format!("asset:{}", path.display()), image, egui::TextureOptions::LINEAR);
                self.thumbs.insert(path, tex);
            }
        }
    }
}

fn spawn_worker() -> (Sender<(PathBuf, AssetKind)>, Receiver<(PathBuf, Picture)>) {
    let (req_tx, req_rx) = channel::<(PathBuf, AssetKind)>();
    let (res_tx, res_rx) = channel::<(PathBuf, Picture)>();
    let _ = std::thread::Builder::new().name("asset-pictures".into()).spawn(move || {
        while let Ok((path, kind)) = req_rx.recv() {
            let picture = picture(&path, kind);
            if res_tx.send((path, picture)).is_err() {
                break;
            }
        }
    });
    (req_tx, res_rx)
}

/// The world-space triangles of exchange items.
fn item_triangles(items: &[modelcraft_engine::formats::exchange::Item]) -> (Vec<glam::Vec3>, Vec<[u32; 3]>) {
    let mut world = vec![glam::Mat4::IDENTITY; items.len()];
    let (mut pos, mut tris) = (Vec::new(), Vec::new());
    for (i, it) in items.iter().enumerate() {
        let parent = it.parent.filter(|p| *p < i).map_or(glam::Mat4::IDENTITY, |p| world[p]);
        world[i] = parent * it.transform.matrix();
        let Some(mesh) = &it.mesh else { continue };
        if pos.len() + mesh.positions().len() > u32::MAX as usize / 2 {
            break;
        }
        let base = pos.len() as u32;
        pos.extend(mesh.positions().iter().map(|p| world[i].transform_point3(*p)));
        let (t, _) = mesh.triangulate();
        tris.extend(t.into_iter().map(|[a, b, c]| [a + base, b + base, c + base]));
    }
    (pos, tris)
}

/// Makes an asset's picture (on the worker thread).
fn picture(path: &Path, kind: AssetKind) -> Picture {
    if std::fs::metadata(path).ok()?.len() > MAX_THUMB_FILE {
        return None;
    }
    match kind {
        AssetKind::Model => {
            use modelcraft_engine::formats::exchange;
            let bytes = std::fs::read(path).ok()?;
            let k = exchange::Kind::from_path(path)?;
            let (items, _) = exchange::import(&bytes, k, &mut |_| None).ok()?;
            let (pos, tris) = item_triangles(&items);
            Some((THUMB as usize, THUMB as usize, library::thumbnail(&pos, &tris, THUMB)))
        }
        AssetKind::Scene => {
            let scene = modelcraft_engine::formats::project::open(path).ok()?;
            let mut d = modelcraft_engine::Document::from_scene(scene);
            let (pos, tris) = item_triangles(&d.export_items());
            Some((THUMB as usize, THUMB as usize, library::thumbnail(&pos, &tris, THUMB)))
        }
        AssetKind::Panorama => {
            let image = modelcraft_render::trace::load_panorama(&path.display().to_string()).ok()?;
            let (w, h) = (image.width().max(1) as usize, image.height().max(1) as usize);
            let (tw, th) = (THUMB as usize * 2, THUMB as usize);
            let data = image.data();
            let c = image.channels().max(1);
            let mut rgba = Vec::with_capacity(tw * th * 4);
            for y in 0..th {
                for x in 0..tw {
                    let (sx, sy) = (x * w / tw, y * h / th);
                    let i = (sy * w + sx) * c;
                    for k in 0..3 {
                        let v = data.get(i + k.min(c - 1)).copied().unwrap_or(0.0).max(0.0);
                        // Tone mapped and encoded for display.
                        rgba.push(((v / (1.0 + v)).powf(1.0 / 2.2) * 255.0) as u8);
                    }
                    rgba.push(255);
                }
            }
            Some((tw, th, rgba))
        }
        // A ball wearing the material: a ModelCraft material read from its file, a MaterialCraft
        // one linked by its path.
        AssetKind::Material => {
            let material = if is_own_material(path) {
                read_own_material(path).ok()?
            } else {
                modelcraft_engine::scene::Material { linked: Some(path.display().to_string()), ..Default::default() }
            };
            let rgba = modelcraft_render::preview::material_ball(&material, THUMB, 8, &std::sync::atomic::AtomicBool::new(false)).ok()?;
            Some((THUMB as usize, THUMB as usize, rgba))
        }
    }
}

/// Whether the file holds a whole material ModelCraft reads (`.mcmaterial`, MaterialX `.mtlx`)
/// rather than a MaterialCraft one, which is linked.
fn is_own_material(path: &Path) -> bool {
    use modelcraft_engine::formats::{material_file, materialx};
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(material_file::EXTENSION) || e.eq_ignore_ascii_case(materialx::EXTENSION))
}

fn is_materialx(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(modelcraft_engine::formats::materialx::EXTENSION))
}

/// A ModelCraft or MaterialX material file read whole; MaterialX also says what it skipped.
pub(crate) fn read_own_material(path: &Path) -> Result<modelcraft_engine::scene::Material, String> {
    if is_materialx(path) {
        let got = modelcraft_engine::formats::materialx::open(path, None).map_err(|e| e.to_string())?;
        Ok(got.material)
    } else {
        modelcraft_engine::formats::material_file::open(path).map_err(|e| e.to_string())
    }
}

fn kind_label(k: AssetKind) -> String {
    match k {
        AssetKind::Scene => tl!("Scene"),
        AssetKind::Model => tl!("Model"),
        AssetKind::Material => tl!("Material"),
        AssetKind::Panorama => tl!("Panorama"),
    }
}

/// What activating an asset does, named for its menu.
fn action_label(k: AssetKind) -> String {
    match k {
        AssetKind::Scene => tl!("Open"),
        AssetKind::Model => tl!("Import"),
        AssetKind::Material => tl!("Apply to Selection"),
        AssetKind::Panorama => tl!("Light the Render View"),
    }
}

/// Does what fits the asset's kind.
pub fn activate(app: &mut ModelApp, a: &Asset) {
    let path = a.path.display().to_string();
    match a.kind {
        AssetKind::Model => {
            app.run(Command::Import { path, up: app.exchange.up, scale: app.exchange.scale });
        }
        AssetKind::Scene => app.guard(crate::app::Pending::OpenPath(a.path.clone())),
        AssetKind::Material => {
            let ids = app.selection.clone();
            if ids.is_empty() {
                app.status = tl!("Select objects to apply the material to");
                return;
            }
            // A ModelCraft material replaces the whole material; a MaterialCraft one is linked.
            let own = if is_own_material(&a.path) {
                match read_own_material(&a.path) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        app.status = crate::tlf!("Could not read {name}: {error}", name = a.name, error = e);
                        return;
                    }
                }
            } else {
                None
            };
            let commands: Vec<Command> = ids
                .into_iter()
                .filter_map(|id| {
                    let material = match &own {
                        Some(m) => m.clone(),
                        None => {
                            let mut material = app.doc.scene.get(id)?.material.clone();
                            material.linked = Some(path.clone());
                            material
                        }
                    };
                    Some(Command::SetMaterial { id, material })
                })
                .collect();
            app.run(Command::Batch { commands, label: Some(tl!("Apply material")) });
        }
        AssetKind::Panorama => match modelcraft_render::trace::load_panorama(&path) {
            Ok(image) => {
                app.render_view.panorama = Some((path, image));
                app.render_view.light = crate::render_view::Light::Panorama;
                app.status = crate::tlf!("{name} lights the Render View", name = a.name);
            }
            Err(e) => app.status = e,
        },
    }
}

pub fn run(app: &mut ModelApp, op: Op, ctx: &egui::Context) {
    match op {
        Op::Show => {
            use crate::app::PanelId;
            if !app.layouts.shown(app.workspace, PanelId::Assets) {
                crate::dock::move_panel(app, PanelId::Assets, crate::dock::Move::Show);
            }
            app.layouts.raise(crate::dock::Pane::Assets);
            let idx = PanelId::ALL.iter().position(|x| *x == PanelId::Assets).unwrap_or(0);
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("panel-focus", idx))));
        }
        Op::AddFolder => {
            if let Some(dir) = rfd::FileDialog::new().set_title(op.label()).pick_folder() {
                if !app.assets.add_folder(dir) {
                    app.status = crate::tlf!("At most {n} library folders", n = MAX_FOLDERS);
                }
                app.store_prefs();
            }
        }
        Op::Rescan => app.assets.rescan(),
    }
}

/// The panel.
pub fn panel(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    app.assets.receive(&ctx);
    if app.assets.scan.is_none() {
        app.assets.rescan();
    }
    ui.horizontal_wrapped(|ui| {
        for op in [Op::AddFolder, Op::Rescan] {
            if ui.button(op.label()).clicked() {
                run(app, op, &ctx);
            }
        }
    });
    if app.assets.folders.is_empty() && app.assets.session.is_none() {
        ui.label(RichText::new(tl!("Add a folder to see the models, scenes, materials and panoramas in it.")).color(theme::text_dim()));
        return;
    }
    let mut remove = None;
    for (i, f) in app.assets.folders.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(f.display().to_string()).color(theme::text_dim()).small());
            let r = ui.small_button(tl!("Remove"));
            set_name(ui, &r, crate::tlf!("Remove library folder {path}", path = f.display()));
            if r.clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        app.assets.folders.remove(i);
        app.assets.rescan();
        app.store_prefs();
    }
    let r = ui.add(egui::TextEdit::singleline(&mut app.assets.query).hint_text(tl!("Search assets")));
    set_name(ui, &r, tl!("Search assets"));
    ui.horizontal_wrapped(|ui| {
        let all = app.assets.kind.is_none();
        if ui.add(egui::Button::selectable(all, tl!("All"))).clicked() {
            app.assets.kind = None;
        }
        for k in AssetKind::ALL {
            if ui.add(egui::Button::selectable(app.assets.kind == Some(k), kind_label(k))).clicked() {
                app.assets.kind = Some(k);
            }
        }
    });
    let Some(scan) = app.assets.scan.clone() else { return };
    if scan.truncated {
        ui.label(RichText::new(tl!("The folders hold more than the library lists; showing the first part.")).color(theme::text_dim()).small());
    }
    let shown: Vec<Asset> = library::filter(&scan.assets, &app.assets.query, app.assets.kind).into_iter().cloned().collect();
    ui.label(RichText::new(crate::tlf!("{n} assets", n = shown.len())).color(theme::text_dim()).small());
    let mut activated = None;
    egui::ScrollArea::vertical().id_salt("asset-library").show_rows(ui, THUMB as f32 * 0.5 + 8.0, shown.len(), |ui, rows| {
        for a in &shown[rows] {
            ui.horizontal(|ui| {
                let wide = if a.kind == AssetKind::Panorama { 2.0 } else { 1.0 };
                let size = egui::vec2(THUMB as f32 * 0.5 * wide, THUMB as f32 * 0.5);
                match app.assets.thumbs.get(&a.path) {
                    Some(t) => {
                        ui.add(egui::Image::new((t.id(), size)));
                    }
                    None => {
                        app.assets.request(a);
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        ui.painter().rect_filled(rect, 4.0, theme::widget());
                        let letter = kind_label(a.kind).chars().next().unwrap_or('?').to_string();
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(18.0), theme::text_dim());
                    }
                }
                let r = ui.button(&a.name);
                set_name(ui, &r, crate::tlf!("{name}, {kind}", name = a.name, kind = kind_label(a.kind)));
                if r.clicked() {
                    activated = Some(a.clone());
                }
                r.context_menu(|ui| {
                    if ui.button(action_label(a.kind)).clicked() {
                        activated = Some(a.clone());
                        ui.close();
                    }
                });
            });
        }
    });
    if let Some(a) = activated {
        activate(app, &a);
    }
}

/// Put the MaterialX surface in `path` on object `id` as its whole material (one undo step), and
/// say what the file had that the material cannot hold.
pub fn import_materialx(app: &mut ModelApp, id: modelcraft_engine::scene::ObjectId, path: &Path) {
    match modelcraft_engine::formats::materialx::open(path, None) {
        Ok(got) => {
            if app.run(Command::SetMaterial { id, material: got.material }) {
                app.status = if got.warnings.is_empty() {
                    crate::tlf!("{name} applied", name = got.name)
                } else {
                    crate::tlf!("{name} applied; skipped: {what}", name = got.name, what = got.warnings.join("; "))
                };
            }
        }
        Err(e) => app.status = crate::tlf!("Could not read {path}: {error}", path = path.display(), error = e),
    }
}
