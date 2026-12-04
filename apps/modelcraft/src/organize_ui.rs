//! Organising objects in the interface: the Organize section of Properties (layer, tags, pivot,
//! user attributes, attribute presets, instance), the Layers window and the Organize menu. All of
//! it goes through [`OrganizeCommand`], so it is scriptable, undoable and works on a whole
//! selection at once.

use egui::RichText;
use modelcraft_engine::scene::organize::{ComponentKind, StoredSelection};
use modelcraft_engine::scene::{DisplayMode, Object, ObjectId, ObjectKind, Tag, TagKind, UserValue};
use modelcraft_engine::{Command, OrganizeCommand as O};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::panels::{commit_edit, set_name, vec3_row};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Layers,
    NewLayer,
    Instance,
    MakeUnique,
    PivotToCenter,
    ToggleProtection,
    /// Put a tag on the selection (look at: the last selected object is the target).
    AddTag(TagKind),
    /// Take a tag of this kind off the selection.
    RemoveTag(TagKind),
    /// Keep the current point, edge or face selection on the object in its selection tag.
    StoreSelection,
}

pub const ALL: &[Op] = &[
    Op::Layers,
    Op::NewLayer,
    Op::Instance,
    Op::MakeUnique,
    Op::PivotToCenter,
    Op::ToggleProtection,
    Op::AddTag(TagKind::Display),
    Op::AddTag(TagKind::Render),
    Op::AddTag(TagKind::LookAt),
    Op::AddTag(TagKind::Smoothing),
    Op::StoreSelection,
    Op::RemoveTag(TagKind::Display),
    Op::RemoveTag(TagKind::Render),
    Op::RemoveTag(TagKind::Protection),
    Op::RemoveTag(TagKind::LookAt),
    Op::RemoveTag(TagKind::Smoothing),
];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Layers => tl!("Layers…"),
            Op::NewLayer => tl!("New Layer from Selection"),
            Op::Instance => tl!("Create Instance"),
            Op::MakeUnique => tl!("Make Instance Unique"),
            Op::PivotToCenter => tl!("Pivot to Center"),
            Op::ToggleProtection => tl!("Protect or Unprotect"),
            Op::AddTag(k) => crate::tlf!("Add {tag} Tag", tag = tag_label(k)),
            Op::RemoveTag(k) => crate::tlf!("Remove {tag} Tag", tag = tag_label(k)),
            Op::StoreSelection => tl!("Store Selection in Tag"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Layers => "organize.layers",
            Op::NewLayer => "organize.new_layer",
            Op::Instance => "organize.instance",
            Op::MakeUnique => "organize.make_unique",
            Op::PivotToCenter => "organize.pivot_to_center",
            Op::ToggleProtection => "organize.protect",
            Op::AddTag(TagKind::Display) => "organize.tag_display",
            Op::AddTag(TagKind::Render) => "organize.tag_render",
            Op::AddTag(TagKind::Protection) => "organize.tag_protection",
            Op::AddTag(TagKind::LookAt) => "organize.tag_look_at",
            Op::AddTag(TagKind::Smoothing) => "organize.tag_smoothing",
            Op::RemoveTag(TagKind::Display) => "organize.untag_display",
            Op::RemoveTag(TagKind::Render) => "organize.untag_render",
            Op::RemoveTag(TagKind::Protection) => "organize.untag_protection",
            Op::RemoveTag(TagKind::LookAt) => "organize.untag_look_at",
            Op::RemoveTag(TagKind::Smoothing) => "organize.untag_smoothing",
            Op::RemoveTag(TagKind::Selection) => "organize.untag_selection",
            Op::AddTag(TagKind::Selection) => "organize.tag_selection",
            Op::StoreSelection => "organize.store_selection",
        }
    }
}

#[derive(Default)]
pub struct State {
    pub layers_open: bool,
    /// The name typed for a new layer.
    pub layer_name: String,
    /// The name typed for a new user attribute.
    pub attr_name: String,
    /// The name typed for a new preset.
    pub preset_name: String,
}

pub fn mode_label(m: DisplayMode) -> String {
    match m {
        DisplayMode::Auto => tl!("Follow the View"),
        DisplayMode::Smooth => tl!("Smooth Shaded"),
        DisplayMode::Flat => tl!("Flat Shaded"),
        DisplayMode::Wireframe => tl!("Wireframe"),
        DisplayMode::SeeThrough => tl!("See-Through"),
        DisplayMode::BoundingBox => tl!("Bounding Box"),
    }
}

pub(crate) fn tag_label(k: TagKind) -> String {
    match k {
        TagKind::Display => tl!("Display"),
        TagKind::Render => tl!("Render"),
        TagKind::Protection => tl!("Protection"),
        TagKind::LookAt => tl!("Look At"),
        TagKind::Smoothing => tl!("Smoothing"),
        TagKind::Selection => tl!("Selection"),
    }
}

/// The selected objects that exist, in selection order.
fn selected(app: &ModelApp) -> Vec<ObjectId> {
    app.selection.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect()
}

/// The objects an edit of `id` in Properties applies to: the whole selection when it holds `id`.
fn targets(app: &ModelApp, id: ObjectId) -> Vec<ObjectId> {
    let sel = selected(app);
    if sel.contains(&id) { sel } else { vec![id] }
}

fn org(app: &mut ModelApp, c: O) -> bool {
    app.run(Command::Organize(c))
}

/// Puts object `id` into renders or keeps it out, as one undo step. Only the Render tag's
/// "visible" switch changes: a matte, an object ID and the camera, reflection and shadow switches
/// stay as they were. A tag left with nothing but defaults is removed.
pub(crate) fn set_in_renders(app: &mut ModelApp, id: ObjectId, visible: bool) -> bool {
    match in_renders_command(app, id, visible) {
        Some(c) => app.run(c),
        None => false,
    }
}

/// The command [`set_in_renders`] runs, for a batch of many objects; `None` when there is nothing
/// to change.
pub(crate) fn in_renders_command(app: &ModelApp, id: ObjectId, visible: bool) -> Option<Command> {
    let obj = app.doc.scene.get(id)?;
    let current = obj.tags.iter().find(|t| t.kind() == TagKind::Render).cloned();
    match Tag::render_with_visibility(current.as_ref(), visible) {
        Some(tag) => Some(Command::Organize(O::SetTag { ids: vec![id], tag })),
        None if current.is_some() => Some(Command::Organize(O::RemoveTag { ids: vec![id], kind: "render".into() })),
        None => None,
    }
}

pub fn run(app: &mut ModelApp, op: Op) {
    let sel = selected(app);
    if sel.is_empty() && !matches!(op, Op::Layers) {
        app.status = tl!("Select objects first");
        return;
    }
    match op {
        Op::Layers => app.organize.layers_open = !app.organize.layers_open,
        Op::NewLayer => {
            let name = match app.organize.layer_name.trim() {
                "" => crate::tlf!("Layer {n}", n = app.doc.scene.layers.len() + 1),
                n => n.to_string(),
            };
            if org(app, O::AddLayer { name, ids: sel }) {
                app.organize.layer_name.clear();
            }
        }
        Op::Instance => {
            org(app, O::Instance { ids: sel });
        }
        Op::MakeUnique => {
            let ids: Vec<ObjectId> =
                sel.into_iter().filter(|id| matches!(app.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Instance { .. }))).collect();
            if ids.is_empty() {
                app.status = tl!("Select an instance first");
            } else {
                org(app, O::MakeUnique { ids });
            }
        }
        Op::PivotToCenter => {
            org(app, O::PivotToCenter { ids: sel });
        }
        Op::ToggleProtection => {
            let all = sel.iter().all(|id| app.doc.scene.tag(*id, TagKind::Protection).is_some());
            if all {
                org(app, O::RemoveTag { ids: sel, kind: "protection".into() });
            } else {
                org(app, O::SetTag { ids: sel, tag: Tag::Protection { position: true, rotation: true, scale: true } });
            }
        }
        Op::AddTag(kind) => match Tag::default_of(kind) {
            Some(tag) => {
                org(app, O::SetTag { ids: sel, tag });
            }
            // Look at: every selected object but the last looks at the last.
            None => match sel.split_last() {
                Some((target, rest)) if !rest.is_empty() => {
                    org(app, O::SetTag { ids: rest.to_vec(), tag: Tag::LookAt { target: *target, constraint: 0 } });
                }
                _ => app.status = tl!("Select the objects, then the one to look at"),
            },
        },
        Op::StoreSelection => store_selection(app),
        Op::RemoveTag(kind) => {
            let ids: Vec<ObjectId> = sel.into_iter().filter(|id| app.doc.scene.tag(*id, kind).is_some()).collect();
            if ids.is_empty() {
                app.status = crate::tlf!("No {tag} tag on the selection", tag = tag_label(kind));
            } else {
                org(app, O::RemoveTag { ids, kind: kind.id().into() });
            }
        }
    }
}

/// What the current component mode stores as.
fn component_kind(mode: crate::app::SelectMode) -> Option<ComponentKind> {
    match mode {
        crate::app::SelectMode::Vertex => Some(ComponentKind::Point),
        crate::app::SelectMode::Edge => Some(ComponentKind::Edge),
        crate::app::SelectMode::Face => Some(ComponentKind::Face),
        crate::app::SelectMode::Object => None,
    }
}

/// Add the current component selection to the active object's selection tag as a new named
/// set, in one undo step (the tag is made when the object has none).
fn store_selection(app: &mut ModelApp) {
    let (Some(id), Some(kind)) = (app.active(), component_kind(app.mode)) else {
        app.status = tl!("Select points, edges or faces first");
        return;
    };
    if app.components.is_empty() {
        app.status = tl!("Select points, edges or faces first");
        return;
    }
    let mut sets = match app.doc.scene.tag(id, TagKind::Selection) {
        Some(Tag::Selection { sets }) => sets.clone(),
        _ => Vec::new(),
    };
    if sets.len() >= modelcraft_engine::scene::organize::MAX_STORED_SETS {
        app.status = tl!("This object holds as many stored selections as it can");
        return;
    }
    let name = crate::tlf!("Selection {n}", n = sets.len() + 1);
    sets.push(StoredSelection { name: name.clone(), kind, indices: app.components.iter().copied().collect() });
    if org(app, O::SetTag { ids: vec![id], tag: Tag::Selection { sets } }) {
        app.status = crate::tlf!("Stored as {name}", name = name);
    }
}

/// Select a stored set of object `id` again, leaving out indices its mesh no longer has.
fn restore_selection(app: &mut ModelApp, id: ObjectId, set: &StoredSelection) {
    let mesh = {
        let scene = app.doc.scene.clone();
        app.doc.eval.evaluate(&scene, id).mesh
    };
    let count = match set.kind {
        ComponentKind::Point => mesh.vertex_count(),
        ComponentKind::Edge => mesh.edge_count(),
        ComponentKind::Face => mesh.face_count(),
    } as u32;
    app.select_only(id);
    app.mode = match set.kind {
        ComponentKind::Point => crate::app::SelectMode::Vertex,
        ComponentKind::Edge => crate::app::SelectMode::Edge,
        ComponentKind::Face => crate::app::SelectMode::Face,
    };
    app.components = set.indices.iter().copied().filter(|i| *i < count).collect();
    let lost = set.indices.len() - app.components.len();
    app.status = if lost == 0 {
        crate::tlf!("{name} selected", name = set.name)
    } else {
        crate::tlf!("{name} selected; {n} no longer on the mesh", name = set.name, n = lost)
    };
}

/// The tag entries of the object context menu (the viewport's and the tree row's): Add Tag with
/// the kinds some selected object lacks, Remove Tag with the kinds some selected object has.
/// Empty groups are left out, so no entry is dead.
pub fn context_entries(app: &ModelApp) -> Vec<(Option<String>, Vec<Action>)> {
    let sel = selected(app);
    if sel.is_empty() {
        return Vec::new();
    }
    let has = |k: TagKind| sel.iter().any(|id| app.doc.scene.tag(*id, k).is_some());
    let lacks = |k: TagKind| sel.iter().any(|id| app.doc.scene.tag(*id, k).is_none());
    let add: Vec<Action> = TagKind::ALL
        .into_iter()
        .filter(|k| lacks(*k) && (*k != TagKind::LookAt || sel.len() > 1))
        .map(|k| Action::Organize(if k == TagKind::Protection { Op::ToggleProtection } else { Op::AddTag(k) }))
        .collect();
    let remove: Vec<Action> = TagKind::ALL.into_iter().filter(|k| has(*k)).map(|k| Action::Organize(Op::RemoveTag(k))).collect();
    let mut out = Vec::new();
    if !add.is_empty() {
        out.push((Some(tl!("Add Tag")), add));
    }
    if !remove.is_empty() {
        out.push((Some(tl!("Remove Tag")), remove));
    }
    out
}

pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Organize"), |ui| {
        for op in ALL {
            let action = Action::Organize(*op);
            let b = egui::Button::new(action.label()).shortcut_text(action.shortcut_text(app));
            if ui.add(b).clicked() {
                run(app, *op);
                ui.close();
            }
        }
        ui.separator();
        ui.menu_button(tl!("Display Mode"), |ui| {
            for m in [DisplayMode::Smooth, DisplayMode::Flat, DisplayMode::Wireframe, DisplayMode::SeeThrough, DisplayMode::BoundingBox] {
                let on = app.display_mode == m || (m == DisplayMode::Smooth && app.display_mode == DisplayMode::Auto);
                if ui.radio(on, mode_label(m)).clicked() {
                    app.display_mode = m;
                    ui.close();
                }
            }
        });
    });
}

/// The Organize section of Properties for the active object `id`.
pub fn properties(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some(obj) = app.doc.scene.get(id).cloned() else { return };
    // The Object Tags section shows for an object with tags (or a tag just made active); without
    // tags, Add Tag stays in Organization and the panel keeps its height.
    let wanted = app.objects.focus_tag_field && app.objects.active_tag.is_some_and(|(at, _)| at == id);
    let tagged = !obj.tags.is_empty() || wanted;
    if tagged {
        tags(app, ui, id, &obj);
        add_tag_menu(app, ui, id, &obj);
    }
    crate::theme::Section::new(tl!("Organization")).id_salt("organization-section").default_open(false).show(ui, |ui| {
        layer_row(app, ui, id, &obj);
        if !tagged {
            add_tag_menu(app, ui, id, &obj);
        }
        pivot(app, ui, id, &obj);
        user_attributes(app, ui, id, &obj);
        presets(app, ui, id);
        if let ObjectKind::Instance { of } = obj.kind {
            let master = app.doc.scene.get(of).map(|o| o.name.clone()).unwrap_or_default();
            ui.separator();
            ui.label(RichText::new(crate::tlf!("Instance of {name}", name = master)).color(theme::text_dim()));
            ui.horizontal(|ui| {
                if ui.button(tl!("Select Master")).clicked() {
                    app.select_only(of);
                }
                if ui.button(tl!("Make Unique")).clicked() {
                    org(app, O::MakeUnique { ids: targets(app, id) });
                }
            });
        }
    });
}

pub(crate) fn layer_row(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    let layers: Vec<(u32, String)> = app.doc.scene.layers.iter().map(|l| (l.id, l.name.clone())).collect();
    let current = obj.layer.and_then(|l| layers.iter().find(|(i, _)| *i == l)).map(|(_, n)| n.clone());
    ui.horizontal(|ui| {
        ui.label(tl!("Layer"));
        let shown = current.clone().unwrap_or_else(|| tl!("No Layer"));
        let r = ui.menu_button(shown.clone(), |ui| {
            if ui.button(tl!("No Layer")).clicked() {
                org(app, O::AssignLayer { ids: targets(app, id), layer: None });
                ui.close();
            }
            for (lid, name) in &layers {
                if ui.button(name).clicked() {
                    org(app, O::AssignLayer { ids: targets(app, id), layer: Some(*lid) });
                    ui.close();
                }
            }
            ui.separator();
            if ui.button(tl!("New Layer from Selection")).clicked() {
                run(app, Op::NewLayer);
                ui.close();
            }
        });
        set_name(ui, &r.response, crate::tlf!("Layer: {name}", name = shown));
    });
}

/// Gives `r` the focus when it is the first field of the active tag and Properties was asked to
/// focus it (a click or Enter on the tag in the Scene panel).
fn first_field(app: &mut ModelApp, id: ObjectId, kind: TagKind, r: &egui::Response) {
    if app.objects.focus_tag_field && app.objects.active_tag == Some((id, kind)) {
        r.request_focus();
        r.scroll_to_me(Some(egui::Align::Center));
        app.objects.focus_tag_field = false;
    }
}

/// The fields of one stored tag.
fn tag_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, tag: &Tag) {
    let kind = tag.kind();
    ui.horizontal_wrapped(|ui| match tag {
        Tag::Display { mode } => {
            let r = ui.menu_button(mode_label(*mode), |ui| {
                for m in DisplayMode::ALL {
                    if ui.radio(m == *mode, mode_label(m)).clicked() {
                        org(app, O::SetTag { ids: targets(app, id), tag: Tag::Display { mode: m } });
                        ui.close();
                    }
                }
            });
            set_name(ui, &r.response, tl!("Display tag mode"));
            first_field(app, id, kind, &r.response);
        }
        Tag::Render { visible, camera, reflections, shadows, matte, object_id } => {
            // Each switch changes one field and keeps the others.
            let mut f = [*visible, *camera, *reflections, *shadows, *matte];
            let names = [tl!("Renders"), tl!("Seen by the Camera"), tl!("Seen in Reflections"), tl!("Casts Shadows"), tl!("Matte")];
            let mut changed = false;
            for (k, name) in names.iter().enumerate() {
                let r = ui.checkbox(&mut f[k], name.clone());
                if k == 0 {
                    first_field(app, id, kind, &r);
                }
                changed |= r.changed();
            }
            let mut oid = *object_id;
            ui.label(tl!("Object ID"));
            let r = ui.add(egui::DragValue::new(&mut oid).range(0..=modelcraft_engine::scene::organize::MAX_OBJECT_ID));
            set_name(ui, &r, tl!("Object ID"));
            changed |= (r.changed() && !r.dragged()) || r.drag_stopped();
            if changed {
                let tag = Tag::Render { visible: f[0], camera: f[1], reflections: f[2], shadows: f[3], matte: f[4], object_id: oid };
                org(app, O::SetTag { ids: targets(app, id), tag });
            }
        }
        Tag::Selection { sets } => {
            let mut restore: Option<StoredSelection> = None;
            let mut gone: Option<usize> = None;
            ui.vertical(|ui| {
                if sets.is_empty() {
                    ui.label(
                        RichText::new(tl!("No stored selections: select points, edges or faces and use Store Selection in Tag"))
                            .color(theme::text_dim())
                            .small(),
                    );
                }
                for (k, s) in sets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(crate::tlf!("{name} ({n})", name = s.name, n = s.indices.len()));
                        let r = ui.small_button(tl!("Select"));
                        set_name(ui, &r, crate::tlf!("Select {name}", name = s.name));
                        if k == 0 {
                            first_field(app, id, kind, &r);
                        }
                        if r.clicked() {
                            restore = Some(s.clone());
                        }
                        let r = ui.small_button(tl!("Remove"));
                        set_name(ui, &r, crate::tlf!("Remove {name}", name = s.name));
                        if r.clicked() {
                            gone = Some(k);
                        }
                    });
                }
            });
            if let Some(s) = restore {
                restore_selection(app, id, &s);
            }
            if let Some(k) = gone {
                let kept: Vec<StoredSelection> = sets.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, s)| s.clone()).collect();
                org(app, O::SetTag { ids: vec![id], tag: Tag::Selection { sets: kept } });
            }
        }
        Tag::Smoothing { angle } => {
            ui.label(tl!("Angle"));
            let mut a = *angle;
            let r = ui.add(egui::DragValue::new(&mut a).range(0.0..=modelcraft_engine::scene::organize::MAX_SMOOTHING_ANGLE).suffix("°").speed(0.5));
            set_name(ui, &r, tl!("Smoothing angle"));
            first_field(app, id, kind, &r);
            if (r.changed() && !r.dragged()) || r.drag_stopped() {
                org(app, O::SetTag { ids: targets(app, id), tag: Tag::Smoothing { angle: a } });
            }
        }
        Tag::Protection { position, rotation, scale } => {
            for (name, value, set) in [(tl!("Position"), *position, 0), (tl!("Rotation"), *rotation, 1), (tl!("Scale"), *scale, 2)] {
                let mut v = value;
                let r = ui.checkbox(&mut v, name.clone());
                set_name(ui, &r, crate::tlf!("Protect {channel}", channel = name.to_lowercase()));
                if set == 0 {
                    first_field(app, id, kind, &r);
                }
                if r.changed() {
                    let mut p = [*position, *rotation, *scale];
                    p[set] = v;
                    org(app, O::SetTag { ids: targets(app, id), tag: Tag::Protection { position: p[0], rotation: p[1], scale: p[2] } });
                }
            }
        }
        Tag::LookAt { target, constraint } => {
            // The target picker: every other object.
            let shown = app.doc.scene.get(*target).map(|o| o.name.clone()).unwrap_or_default();
            ui.label(tl!("Looks at"));
            let others: Vec<(ObjectId, String)> = app.doc.scene.objects().iter().filter(|o| o.id != id).map(|o| (o.id, o.name.clone())).collect();
            let r = ui.menu_button(shown.clone(), |ui| {
                egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                    for (other, name) in &others {
                        if ui.radio(*other == *target, name).clicked() {
                            org(app, O::SetTag { ids: vec![id], tag: Tag::LookAt { target: *other, constraint: 0 } });
                            ui.close();
                        }
                    }
                });
            });
            set_name(ui, &r.response, crate::tlf!("Look At target: {name}", name = shown));
            first_field(app, id, kind, &r.response);
            // Pick the target in the view. A Look At always has a target, so Clear removes the tag.
            let choices: Vec<ObjectId> = others.iter().map(|(o, _)| *o).collect();
            match crate::link_field::actions(app, ui, &format!("look-at-{}", id.0), &tl!("Look At target"), Some(*target), &choices) {
                Some(Some(other)) => {
                    org(app, O::SetTag { ids: vec![id], tag: Tag::LookAt { target: other, constraint: 0 } });
                }
                Some(None) => crate::tag_column::apply(app, id, Some(kind), crate::tag_column::Act::Remove),
                None => {}
            }
            let mut on = app.doc.scene.constraints.get(*constraint).is_none_or(|c| c.enabled);
            let r = ui.checkbox(&mut on, tl!("Enabled"));
            set_name(ui, &r, tl!("Look At enabled"));
            if r.changed() {
                crate::tag_column::apply(app, id, Some(kind), crate::tag_column::Act::Enable(on));
            }
        }
    });
}

/// The Tags section: each stored tag as a block of its own, headed by its picture and the name
/// the Scene panel gives it. The active tag's block is opened, ringed and scrolled to.
fn tags(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    // Open, and opened again when a tag was just made active from the row.
    let wanted = app.objects.focus_tag_field && app.objects.active_tag.is_some_and(|(at, _)| at == id);
    let section = crate::theme::Section::new(tl!("Object Tags")).id_salt("tags-section").default_open(true);
    let section = if wanted { section.open(Some(true)) } else { section };
    section.show(ui, |ui| {
        if obj.tags.is_empty() {
            ui.label(
                RichText::new(tl!("No tags. Add one here or with the plus at the end of the object's row in the Scene panel."))
                    .color(theme::text_dim())
                    .small(),
            );
        }
        for tag in &obj.tags {
            let kind = tag.kind();
            let active = app.objects.active_tag == Some((id, kind));
            // Room before the title for the tag's picture and the normal icon gap after it.
            let title = format!("\u{2003}\u{2003}\u{2002}{}", crate::tag_column::name(kind));
            let mut header = egui::CollapsingHeader::new(title).id_salt(("tag-block", kind.id())).default_open(true);
            if active && app.objects.focus_tag_field {
                header = header.open(Some(true));
            }
            let resp = header.show(ui, |ui| {
                tag_fields(app, ui, id, tag);
                let r = ui.small_button(crate::tlf!("Remove {tag} Tag", tag = tag_label(kind)));
                set_name(ui, &r, crate::tlf!("Remove {tag} Tag", tag = tag_label(kind)));
                if r.clicked() {
                    org(app, O::RemoveTag { ids: targets(app, id), kind: kind.id().into() });
                }
            });
            // Named apart from the row's tag part (an identical name would be two controls a
            // screen reader cannot tell apart); the name starts with the visible label.
            set_name(ui, &resp.header_response, crate::tlf!("{tag} settings", tag = crate::tag_column::name(kind)));
            let head = resp.header_response.rect;
            // The tag's picture before the title, after the open arrow, as the row shows it.
            let at = head.left() + ui.spacing().icon_width + ui.spacing().icon_spacing;
            let pic = egui::Rect::from_min_size(egui::pos2(at, head.center().y - 8.0), egui::vec2(16.0, 16.0));
            crate::tag_column::glyph(app, ui.painter(), pic, tag, theme::text());
            if active {
                ui.painter().rect_stroke(head.expand(1.0), 3.0, egui::Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
            }
        }
    });
}

/// The Add Tag menu of Properties: the kinds the object lacks.
fn add_tag_menu(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    let r = ui.menu_button(tl!("Add Tag"), |ui| {
        for kind in TagKind::ALL {
            if obj.tags.iter().any(|t| t.kind() == kind) {
                continue;
            }
            let label = crate::tlf!("{tag} Tag", tag = tag_label(kind));
            if ui.button(label).clicked() {
                let tag = match Tag::default_of(kind) {
                    Some(t) => Some(t),
                    // Look at: the other selected object is the target.
                    None => selected(app).into_iter().rev().find(|o| *o != id).map(|target| Tag::LookAt { target, constraint: 0 }),
                };
                match tag {
                    Some(tag) => {
                        org(app, O::SetTag { ids: vec![id], tag });
                    }
                    None => app.status = tl!("Select the object to look at as well"),
                }
                ui.close();
            }
        }
    });
    set_name(ui, &r.response, tl!("Add Tag"));
}

fn pivot(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    ui.separator();
    let mut p = obj.pivot;
    let rows = vec3_row(ui, &tl!("Pivot"), &mut p, 0.01);
    for r in &rows {
        if r.changed() || r.drag_stopped() {
            // Moving the pivot keeps the object where it is, in the preview too.
            commit_edit(
                app,
                r,
                |o| {
                    o.set_pivot(p, true);
                },
                || Command::Organize(O::SetPivot { ids: vec![id], pivot: p.to_array(), keep_in_place: true }),
                id,
            );
            break;
        }
    }
    ui.horizontal(|ui| {
        if ui.button(tl!("Pivot to Center")).clicked() {
            org(app, O::PivotToCenter { ids: targets(app, id) });
        }
        if ui.add_enabled(obj.pivot != glam::Vec3::ZERO, egui::Button::new(tl!("Reset Pivot"))).clicked() {
            org(app, O::SetPivot { ids: targets(app, id), pivot: [0.0; 3], keep_in_place: true });
        }
    });
}

fn user_attributes(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    ui.separator();
    ui.label(RichText::new(tl!("User Attributes")).color(theme::text_dim()));
    for (name, value) in &obj.user {
        let set = |app: &mut ModelApp, v: UserValue| {
            org(app, O::SetUserAttr { ids: targets(app, id), name: name.clone(), value: v });
        };
        ui.horizontal(|ui| {
            ui.label(name);
            match value {
                UserValue::Number(n) => {
                    let mut v = *n as f32;
                    let r = ui.add(egui::DragValue::new(&mut v).speed(0.01).max_decimals(4));
                    set_name(ui, &r, name.clone());
                    let nm = name.clone();
                    commit_edit(
                        app,
                        &r,
                        |o| {
                            o.user.insert(nm, UserValue::Number(v as f64));
                        },
                        || Command::Organize(O::SetUserAttr { ids: vec![id], name: name.clone(), value: UserValue::Number(v as f64) }),
                        id,
                    );
                }
                UserValue::Switch(b) => {
                    let mut v = *b;
                    let r = ui.checkbox(&mut v, "");
                    set_name(ui, &r, name.clone());
                    if r.changed() {
                        set(app, UserValue::Switch(v));
                    }
                }
                UserValue::Text(t) => {
                    let mut v = t.clone();
                    let r = ui.add(egui::TextEdit::singleline(&mut v).desired_width(120.0));
                    set_name(ui, &r, name.clone());
                    if r.lost_focus() && v != *t {
                        set(app, UserValue::Text(v));
                    }
                }
                UserValue::Colour(c) | UserValue::Vector(c) => {
                    let colour = matches!(value, UserValue::Colour(_));
                    let mut v = glam::Vec3::from_array(*c);
                    let rows = vec3_row(ui, name, &mut v, 0.01);
                    for r in &rows {
                        if r.changed() || r.drag_stopped() {
                            let new = if colour { UserValue::Colour(v.to_array()) } else { UserValue::Vector(v.to_array()) };
                            let nm = name.clone();
                            let preview = new.clone();
                            commit_edit(
                                app,
                                r,
                                |o| {
                                    o.user.insert(nm, preview);
                                },
                                || Command::Organize(O::SetUserAttr { ids: vec![id], name: name.clone(), value: new }),
                                id,
                            );
                            break;
                        }
                    }
                }
            }
            let r = ui.small_button("×");
            set_name(ui, &r, crate::tlf!("Remove attribute {name}", name = name));
            if r.clicked() {
                org(app, O::RemoveUserAttr { ids: targets(app, id), name: name.clone() });
            }
        });
    }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.organize.attr_name).hint_text(tl!("Attribute name")).desired_width(110.0));
        set_name(ui, &r, tl!("New attribute name"));
        let menu = ui.menu_button(tl!("Add Attribute"), |ui| {
            for (label, v) in [
                (tl!("Number"), UserValue::Number(0.0)),
                (tl!("Switch"), UserValue::Switch(false)),
                (tl!("Text"), UserValue::Text(String::new())),
                (tl!("Colour"), UserValue::Colour([1.0; 3])),
                (tl!("Vector"), UserValue::Vector([0.0; 3])),
            ] {
                if ui.button(label).clicked() {
                    let typed = app.organize.attr_name.trim().to_string();
                    let name = if typed.is_empty() { crate::tlf!("Attribute {n}", n = obj.user.len() + 1) } else { typed };
                    if org(app, O::SetUserAttr { ids: targets(app, id), name, value: v }) {
                        app.organize.attr_name.clear();
                    }
                    ui.close();
                }
            }
        });
        set_name(ui, &menu.response, tl!("Add Attribute"));
    });
}

fn presets(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    ui.separator();
    ui.label(RichText::new(tl!("Attribute Presets")).color(theme::text_dim()));
    let list: Vec<String> = app.doc.scene.presets.iter().map(|p| p.name.clone()).collect();
    for (i, name) in list.iter().enumerate() {
        ui.horizontal(|ui| {
            let r = ui.button(crate::tlf!("Apply {name}", name = name));
            set_name(ui, &r, crate::tlf!("Apply Preset: {name}", name = name));
            if r.clicked() {
                org(app, O::ApplyPreset { index: i, ids: targets(app, id) });
            }
            let r = ui.small_button("×");
            set_name(ui, &r, crate::tlf!("Remove Preset: {name}", name = name));
            if r.clicked() {
                org(app, O::RemovePreset { index: i });
            }
        });
    }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.organize.preset_name).hint_text(tl!("Preset name")).desired_width(110.0));
        set_name(ui, &r, tl!("New preset name"));
        if ui.button(tl!("Save Preset")).clicked() {
            let name = match app.organize.preset_name.trim() {
                "" => crate::tlf!("Preset {n}", n = list.len() + 1),
                n => n.to_string(),
            };
            if org(app, O::SavePreset { from: id, name, parts: None }) {
                app.organize.preset_name.clear();
            }
        }
    });
}

/// The Layers window: every layer with its Show, Render and Lock switches.
/// A layer's context menu in the Layers window (on its name field): select what is on it, put
/// the selection on it, switch it, delete it.
fn layer_menu(app: &mut ModelApp, ui: &mut egui::Ui, l: &modelcraft_engine::scene::DisplayLayer) {
    if ui.button(tl!("Select Objects on Layer")).clicked() {
        app.selection = app.doc.scene.objects().iter().filter(|o| o.layer == Some(l.id)).map(|o| o.id).collect();
        app.components.clear();
        ui.close();
    }
    if !app.selection.is_empty() && ui.button(tl!("Move Selection to Layer")).clicked() {
        let ids = app.selection.clone();
        org(app, O::AssignLayer { ids, layer: Some(l.id) });
        ui.close();
    }
    ui.separator();
    let flip = |visible: Option<bool>, render: Option<bool>, locked: Option<bool>| O::EditLayer { id: l.id, name: None, color: None, visible, render, locked };
    if ui.button(if l.visible { tl!("Hide Layer") } else { tl!("Show Layer") }).clicked() {
        org(app, flip(Some(!l.visible), None, None));
        ui.close();
    }
    if ui.button(if l.render { tl!("Leave Layer out of Renders") } else { tl!("Render Layer") }).clicked() {
        org(app, flip(None, Some(!l.render), None));
        ui.close();
    }
    if ui.button(if l.locked { tl!("Unlock Layer") } else { tl!("Lock Layer") }).clicked() {
        org(app, flip(None, None, Some(!l.locked)));
        ui.close();
    }
    ui.separator();
    if ui.button(tl!("Delete Layer")).clicked() {
        org(app, O::RemoveLayer { id: l.id });
        ui.close();
    }
}

fn rgb(c: [f32; 3]) -> egui::Color32 {
    egui::Color32::from_rgb((c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8)
}

/// The layer's colour as a swatch button with a menu of the eight display colours. The Scene
/// panel's rows show it as a stripe.
fn layer_colour_menu(app: &mut ModelApp, ui: &mut egui::Ui, l: &modelcraft_engine::scene::DisplayLayer) {
    let button = egui::Button::new("").fill(rgb(l.color)).min_size(egui::vec2(16.0, 16.0));
    let (r, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
        for (i, c) in crate::properties_pages::SWATCHES.iter().enumerate() {
            let on = l.color == *c;
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, rgb(*c));
                let r = ui.add(egui::Button::selectable(on, crate::properties_pages::swatch_name(i)));
                set_name(ui, &r, crate::tlf!("Layer colour: {colour}", colour = crate::properties_pages::swatch_name(i)));
                if r.clicked() {
                    if !on {
                        org(app, O::EditLayer { id: l.id, name: None, color: Some(*c), visible: None, render: None, locked: None });
                    }
                    ui.close();
                }
            });
        }
    });
    set_name(ui, &r, crate::tlf!("Layer colour of {name}", name = l.name));
    r.on_hover_text(tl!("Layer colour: shown as a stripe on the layer's rows in the Scene panel"));
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.organize.layers_open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "layers",
        egui::Window::new(tl!("Layers")).id(egui::Id::unique("layers-window")).open(&mut open).default_width(340.0),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "layers", egui::Id::unique("layers-window"));
        let layers = app.doc.scene.layers.clone();
        if layers.is_empty() {
            ui.label(RichText::new(tl!("No layers yet. Select objects and add one.")).color(theme::text_dim()));
        }
        for l in &layers {
            ui.horizontal(|ui| {
                layer_colour_menu(app, ui, l);
                let mut name = l.name.clone();
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0));
                set_name(ui, &r, crate::tlf!("Layer name: {name}", name = l.name));
                if r.lost_focus() && name.trim() != l.name && !name.trim().is_empty() {
                    org(app, O::EditLayer { id: l.id, name: Some(name), color: None, visible: None, render: None, locked: None });
                }
                crate::context_menu::attach(ui, &r, |ui| layer_menu(app, ui, l));
                for (label, on, which) in [(tl!("Show"), l.visible, 0), (tl!("Render"), l.render, 1), (tl!("Lock"), l.locked, 2)] {
                    let mut v = on;
                    let r = ui.checkbox(&mut v, label.clone());
                    set_name(ui, &r, crate::tlf!("{what}: {name}", what = label, name = l.name));
                    if r.changed() {
                        let (visible, render, locked) = match which {
                            0 => (Some(v), None, None),
                            1 => (None, Some(v), None),
                            _ => (None, None, Some(v)),
                        };
                        org(app, O::EditLayer { id: l.id, name: None, color: None, visible, render, locked });
                    }
                }
                let r = ui.small_button(tl!("Select"));
                set_name(ui, &r, crate::tlf!("Select objects on {name}", name = l.name));
                if r.clicked() {
                    let ids: Vec<ObjectId> = app.doc.scene.objects().iter().filter(|o| o.layer == Some(l.id)).map(|o| o.id).collect();
                    app.selection = ids;
                    app.components.clear();
                }
                let r = ui.small_button("×");
                set_name(ui, &r, crate::tlf!("Delete layer {name}", name = l.name));
                if r.clicked() {
                    org(app, O::RemoveLayer { id: l.id });
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut app.organize.layer_name).hint_text(tl!("Layer name")).desired_width(130.0));
            set_name(ui, &r, tl!("New layer name"));
            if ui.button(tl!("New Layer from Selection")).clicked() {
                run(app, Op::NewLayer);
            }
        });
    });
    if !open {
        app.organize.layers_open = false;
    }
}
