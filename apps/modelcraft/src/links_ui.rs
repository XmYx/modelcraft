//! File references in the app: File ▸ Reference File… and Reload References, and the Reference
//! section of a reference's Properties (the file, its proxy, reload, change file, make local).
//!
//! Every action runs a `link` command, so each is one undo step and journaled; each has a palette
//! entry and a menu item, and the proxy is a combo box reachable by keyboard.

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::links::LinkCommand;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::links::Proxy;

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Pick a file and reference it.
    Add,
    /// Read every changed referenced file again.
    ReloadAll,
    /// Read the selected references again, changed or not.
    ReloadSelected,
    /// Point the selected reference at another file.
    Repath,
    MakeLocal,
    /// Show the selected references this way.
    Proxy(Proxy),
    /// Send the selection (or the scene) into the live-link folder.
    SendLive,
    /// Follow the selected references' files, or stop.
    ToggleFollow,
    /// Open the selected reference's project to change it (asking about unsaved changes first).
    EditSource,
}

pub const ALL: [Op; 11] = [
    Op::Add,
    Op::ReloadAll,
    Op::ReloadSelected,
    Op::Repath,
    Op::MakeLocal,
    Op::Proxy(Proxy::Full),
    Op::Proxy(Proxy::Boxes),
    Op::Proxy(Proxy::Unloaded),
    Op::SendLive,
    Op::ToggleFollow,
    Op::EditSource,
];

/// The files a reference can point at.
pub const EXTENSIONS: &[&str] = &["modelcraft", "glb", "gltf", "obj", "stl", "ply", "fbx", "3mf", "usda", "usd", "usdz", "usdc", "abc"];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Add => tl!("Reference File…"),
            Op::ReloadAll => tl!("Reload References"),
            Op::ReloadSelected => tl!("Reload Selected Reference"),
            Op::Repath => tl!("Change Referenced File…"),
            Op::MakeLocal => tl!("Make Reference Local"),
            Op::Proxy(Proxy::Full) => tl!("Show Reference in Full"),
            Op::Proxy(Proxy::Boxes) => tl!("Show Reference as Boxes"),
            Op::Proxy(Proxy::Unloaded) => tl!("Unload Reference"),
            Op::SendLive => tl!("Send to Live Link"),
            Op::ToggleFollow => tl!("Follow Referenced File"),
            Op::EditSource => tl!("Edit Referenced Project"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Add => "file.reference",
            Op::ReloadAll => "file.reload_references",
            Op::ReloadSelected => "file.reload_reference",
            Op::Repath => "file.repath_reference",
            Op::MakeLocal => "file.make_reference_local",
            Op::Proxy(Proxy::Full) => "file.reference_full",
            Op::Proxy(Proxy::Boxes) => "file.reference_boxes",
            Op::Proxy(Proxy::Unloaded) => "file.reference_unload",
            Op::SendLive => "file.live_link_send",
            Op::ToggleFollow => "file.reference_follow",
            Op::EditSource => "file.edit_reference",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            Op::Add => Some("Cmd+Alt+I"),
            Op::ReloadAll => Some("Cmd+Alt+R"),
            Op::SendLive => Some("Cmd+Alt+L"),
            _ => None,
        }
    }
}

fn proxy_label(p: Proxy) -> String {
    match p {
        Proxy::Full => tl!("Full"),
        Proxy::Boxes => tl!("Boxes"),
        Proxy::Unloaded => tl!("Unloaded"),
    }
}

/// The references among the selection.
fn selected_links(app: &ModelApp) -> Vec<ObjectId> {
    app.selection.iter().copied().filter(|id| app.doc.scene.get(*id).is_some_and(|o| o.link.is_some())).collect()
}

fn pick(title: String) -> Option<String> {
    rfd::FileDialog::new().set_title(title).add_filter(tl!("3D files and projects"), EXTENSIONS).pick_file().map(|p| p.display().to_string())
}

pub fn run(app: &mut ModelApp, op: Op) {
    match op {
        Op::Add => {
            if let Some(path) = pick(op.label()) {
                add(app, path);
            }
        }
        Op::ReloadAll => {
            app.run(Command::Link(LinkCommand::Reload { ids: Vec::new(), force: false }));
        }
        Op::ReloadSelected => {
            let ids = selected_links(app);
            if ids.is_empty() {
                app.status = tl!("Select a reference first");
                return;
            }
            app.run(Command::Link(LinkCommand::Reload { ids, force: true }));
        }
        Op::Repath => {
            let Some(id) = selected_links(app).first().copied() else {
                app.status = tl!("Select a reference first");
                return;
            };
            if let Some(path) = pick(op.label()) {
                app.run(Command::Link(LinkCommand::Repath { id, path }));
            }
        }
        Op::MakeLocal => {
            let Some(id) = selected_links(app).first().copied() else {
                app.status = tl!("Select a reference first");
                return;
            };
            app.run(Command::Link(LinkCommand::MakeLocal { id }));
        }
        Op::Proxy(proxy) => {
            let ids = selected_links(app);
            if ids.is_empty() {
                app.status = tl!("Select a reference first");
                return;
            }
            let commands: Vec<Command> = ids.into_iter().map(|id| Command::Link(LinkCommand::Proxy { id, proxy })).collect();
            app.run(Command::Batch { commands, label: Some(op.label()) });
        }
        Op::SendLive => send_live(app),
        Op::EditSource => {
            let Some(link) = selected_links(app).first().and_then(|id| app.doc.scene.get(*id)).and_then(|o| o.link.as_deref().cloned()) else {
                app.status = tl!("Select a reference first");
                return;
            };
            let path = modelcraft_engine::links::resolve(&app.doc, &link.path);
            if path.extension().is_some_and(|e| e == modelcraft_engine::formats::project::EXTENSION) {
                // Saving it there and coming back reloads the reference (Reload References).
                app.guard(crate::app::Pending::OpenPath(path));
            } else {
                app.status = crate::tlf!("{file} is not a ModelCraft project: edit it in the application that made it", file = path.display());
            }
        }
        Op::ToggleFollow => {
            let ids = selected_links(app);
            if ids.is_empty() {
                app.status = tl!("Select a reference first");
                return;
            }
            let follow = !ids.iter().all(|id| app.doc.scene.get(*id).and_then(|o| o.link.as_ref()).is_some_and(|l| l.follow));
            let commands: Vec<Command> = ids.into_iter().map(|id| Command::Link(LinkCommand::Follow { id, follow })).collect();
            app.run(Command::Batch { commands, label: Some(op.label()) });
        }
    }
}

/// The live link: the shared folder, its listing (read at most once a second) and when followed
/// files were last checked.
#[derive(Default)]
pub struct LiveLink {
    /// The folder; `None` uses the platform's ([`folder`]). Tests point it at a temporary one.
    pub folder: Option<std::path::PathBuf>,
    inbox: Vec<modelcraft_engine::live_link::Slot>,
    listed: Option<std::time::Instant>,
    pub(crate) checked: Option<std::time::Instant>,
}

/// The live-link folder shared by the Craft apps.
pub fn folder(app: &ModelApp) -> Option<std::path::PathBuf> {
    app.live_link.folder.clone().or_else(|| craft_settings::paths::data_dir(modelcraft_engine::live_link::FOLDER))
}

fn send_live(app: &mut ModelApp) {
    let Some(dir) = folder(app) else {
        app.status = tl!("No folder for the live link on this system");
        return;
    };
    let ids = app.selection.clone();
    let name = ids.first().and_then(|id| app.doc.scene.get(*id)).map_or_else(|| tl!("Scene"), |o| o.name.clone());
    match modelcraft_engine::live_link::send(&app.doc, &ids, &name, &dir) {
        Ok(_) => {
            app.status = crate::tlf!("Sent {name} to the live link", name = name);
            app.live_link.listed = None;
        }
        Err(e) => app.status = e.to_string(),
    }
}

/// Reads changed followed files again, at most once a second (a cheap check of size and time).
pub fn tick(app: &mut ModelApp, ctx: &egui::Context) {
    let now = std::time::Instant::now();
    if app.live_link.checked.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(1)) {
        return;
    }
    app.live_link.checked = Some(now);
    let ids = modelcraft_engine::links::changed(&app.doc);
    if !ids.is_empty() && app.drag.is_none() {
        app.run(Command::Link(LinkCommand::Reload { ids, force: false }));
        ctx.request_repaint();
    }
    if app.doc.scene.objects().iter().any(|o| o.link.as_ref().is_some_and(|l| l.follow)) {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}

/// The File ▸ Live Link menu: send, and the models waiting in the folder.
fn live_menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    crate::panels::action_button(app, ui, crate::actions::Action::Link(Op::SendLive));
    ui.separator();
    let stale = app.live_link.listed.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(1));
    if stale {
        app.live_link.inbox = folder(app).map(|d| modelcraft_engine::live_link::inbox(&d)).unwrap_or_default();
        app.live_link.listed = Some(std::time::Instant::now());
    }
    if app.live_link.inbox.is_empty() {
        ui.label(RichText::new(tl!("Nothing has been sent yet.")).color(theme::text_dim()));
    }
    for slot in app.live_link.inbox.clone() {
        let label = crate::tlf!("Receive {name} (from {app})", name = slot.manifest.name, app = slot.manifest.from);
        if ui.button(label).clicked() {
            receive(app, &slot);
            ui.close();
        }
    }
}

/// After a project opens: say which referenced files changed or are missing.
pub fn opened(app: &mut ModelApp) {
    let stale = modelcraft_engine::links::stale(&app.doc);
    if !stale.is_empty() {
        let n = stale.len();
        app.status = crate::tlf!("{n} referenced files changed or are missing: Reload References (Ctrl+Alt+R) reads them again", n = n);
    }
}

/// References a sent model and follows it.
pub fn receive(app: &mut ModelApp, slot: &modelcraft_engine::live_link::Slot) {
    app.run(Command::Link(LinkCommand::Add { path: slot.path.display().to_string(), parent: None, up: Default::default(), scale: None, follow: true }));
}

/// References `path` with the exchange settings' axis and unit.
pub fn add(app: &mut ModelApp, path: String) {
    use modelcraft_engine::formats::exchange::Up;
    use modelcraft_engine::scene::links::LinkUp;
    let up = match app.exchange.up {
        Up::Auto => LinkUp::Auto,
        Up::Y => LinkUp::Y,
        Up::Z => LinkUp::Z,
    };
    app.run(Command::Link(LinkCommand::Add { path, parent: None, up, scale: app.exchange.scale, follow: false }));
}

/// The File menu's reference items.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    for op in [Op::Add, Op::ReloadAll] {
        crate::panels::action_button(app, ui, crate::actions::Action::Link(op));
    }
    ui.menu_button(tl!("Live Link"), |ui| live_menu(app, ui));
}

/// The Reference section of a reference's Properties.
pub fn properties(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some(link) = app.doc.scene.get(id).and_then(|o| o.link.as_deref().cloned()) else { return };
    egui::CollapsingHeader::new(tl!("Reference")).default_open(true).show(ui, |ui| {
        let r = ui.label(RichText::new(&link.path).color(theme::text_dim()));
        set_name(ui, &r, crate::tlf!("Referenced file: {path}", path = link.path));
        let mut proxy = link.proxy;
        let r = egui::ComboBox::from_id_salt(("reference-proxy", id.0))
            .selected_text(proxy_label(proxy))
            .show_ui(ui, |ui| {
                for p in Proxy::ALL {
                    ui.selectable_value(&mut proxy, p, proxy_label(p));
                }
            })
            .response;
        set_name(ui, &r, crate::tlf!("Proxy: {value}", value = proxy_label(proxy)));
        if proxy != link.proxy {
            app.run(Command::Link(LinkCommand::Proxy { id, proxy }));
        }
        let mut follow = link.follow;
        if ui.checkbox(&mut follow, tl!("Follow changes to the file")).changed() {
            app.run(Command::Link(LinkCommand::Follow { id, follow }));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(tl!("Reload")).clicked() {
                app.run(Command::Link(LinkCommand::Reload { ids: vec![id], force: true }));
            }
            if ui.button(Op::Repath.label()).clicked()
                && let Some(path) = pick(Op::Repath.label())
            {
                app.run(Command::Link(LinkCommand::Repath { id, path }));
            }
            if ui.button(Op::MakeLocal.label()).clicked() {
                app.run(Command::Link(LinkCommand::MakeLocal { id }));
            }
        });
    });
}
