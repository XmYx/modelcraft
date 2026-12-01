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
}

pub const ALL: [Op; 8] =
    [Op::Add, Op::ReloadAll, Op::ReloadSelected, Op::Repath, Op::MakeLocal, Op::Proxy(Proxy::Full), Op::Proxy(Proxy::Boxes), Op::Proxy(Proxy::Unloaded)];

/// The files a reference can point at.
pub const EXTENSIONS: &[&str] = &["modelcraft", "glb", "gltf", "obj", "stl", "ply", "fbx", "3mf", "usda", "usd", "usdz"];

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
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            Op::Add => Some("Cmd+Alt+I"),
            Op::ReloadAll => Some("Cmd+Alt+R"),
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
    }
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
    app.run(Command::Link(LinkCommand::Add { path, parent: None, up, scale: app.exchange.scale }));
}

/// The File menu's reference items.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    for op in [Op::Add, Op::ReloadAll] {
        crate::panels::action_button(app, ui, crate::actions::Action::Link(op));
    }
}

/// The Reference section of a reference's Properties.
pub fn properties(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some(link) = app.doc.scene.get(id).and_then(|o| o.link.as_deref().cloned()) else { return };
    egui::CollapsingHeader::new(tl!("Reference")).default_open(true).show(ui, |ui| {
        let r = ui.label(RichText::new(&link.path).color(theme::TEXT_DIM));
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
