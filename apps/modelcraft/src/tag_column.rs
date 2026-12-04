//! The scene tree's tag column: one picture per stored tag, in the object's tag order, each a
//! control of its own. The picture shows the tag's state; a click or Enter makes it the active
//! tag and opens it on the Properties Tags page; Delete removes it; Space flips its main switch;
//! Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste it; Alt+Left and Alt+Right move it; Left and
//! Right walk the row; its menu has all of that and the kind's own switches. The selected rows
//! end in an Add Tag button.
//!
//! The Display tag's mode pictures are drawn here until the shared shading glyphs land.

use egui::{Color32, Key, Modifiers, Pos2, Stroke, vec2};
use modelcraft_engine::scene::{DisplayMode, Object, ObjectId, Tag, TagKind};
use modelcraft_engine::{Command, OrganizeCommand as O};

use crate::app::ModelApp;
use crate::organize_ui::tag_label;
use crate::theme;

/// The size of a tag's picture.
const SIZE: f32 = 16.0;

/// The most tag parts a row shows; the rest are counted after them.
pub const MAX_SHOWN: usize = 10;

/// What a tag part asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Select the object, make the tag active and open it in Properties.
    Edit,
    Remove,
    /// The main switch: in renders, all three protections, the look-at constraint.
    Switch,
    /// Move the tag this many places along the row.
    Move(i32),
    Copy,
    Cut,
    Paste,
    /// Put the changed tag in its place.
    Set(Tag),
    /// Switch the look-at tag's constraint on or off.
    Enable(bool),
    /// Move the focus along the row: to the part at this index, or back to the name.
    FocusTag(usize),
    FocusName,
    /// The Add Tag menu chose a kind.
    Add(TagKind),
    /// A dragged tag landed: on its own row it moves to `at` among the tags; on another object's
    /// row it moves there, or with `copy` (Ctrl held) is copied.
    Dropped {
        from: ObjectId,
        kind: TagKind,
        copy: bool,
        at: usize,
    },
}

/// A stored tag being dragged from a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagDrag {
    pub from: ObjectId,
    pub kind: TagKind,
}

/// Why `drag` cannot land on object `to`, if it cannot.
pub fn refusal(app: &ModelApp, drag: TagDrag, to: ObjectId) -> Option<String> {
    if drag.from == to {
        return None;
    }
    match app.doc.scene.tag(drag.from, drag.kind) {
        Some(Tag::LookAt { target, .. }) if *target == to => Some(tl!("An object cannot look at itself")),
        Some(_) if app.doc.scene.is_locked(to) => Some(tl!("That object is locked")),
        Some(_) => None,
        None => Some(tl!("The tag is gone")),
    }
}

/// Handles a tag drag over or released on a drop target of the row of `to` (its name, or a tag
/// part at index `at`): shows the "no" cursor where it cannot land, and returns what a release
/// asks for.
pub fn drop_on(app: &mut ModelApp, ui: &egui::Ui, r: &egui::Response, to: ObjectId, at: usize) -> Option<Act> {
    let drag = r.dnd_hover_payload::<TagDrag>()?;
    let drag = *drag;
    if let Some(why) = refusal(app, drag, to) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
        if r.dnd_release_payload::<TagDrag>().is_some() {
            app.status = why;
        }
        return None;
    }
    let mark = if drag.from == to { r.rect.left() - 1.0 } else { r.rect.right() };
    ui.painter().line_segment([egui::pos2(mark, r.rect.top()), egui::pos2(mark, r.rect.bottom())], Stroke::new(2.0, theme::accent()));
    r.dnd_release_payload::<TagDrag>()?;
    let copy = ui.input(|i| i.modifiers.command);
    Some(Act::Dropped { from: drag.from, kind: drag.kind, copy, at })
}

/// The tag's name on the row, as screen readers and the tests read it.
pub fn name(kind: TagKind) -> String {
    crate::tlf!("{tag} tag", tag = tag_label(kind))
}

fn look_at_enabled(app: &ModelApp, tag: &Tag) -> bool {
    match tag {
        Tag::LookAt { constraint, .. } => app.doc.scene.constraints.get(*constraint).is_none_or(|c| c.enabled),
        _ => true,
    }
}

/// The tag's state in words: the tooltip and the part's description.
pub fn state(app: &ModelApp, tag: &Tag) -> String {
    let on_off = |b: bool| if b { tl!("on") } else { tl!("off") };
    match tag {
        Tag::Display { mode } => crate::tlf!("Drawn as {mode}", mode = crate::organize_ui::mode_label(*mode)),
        Tag::Render { visible, camera, reflections, shadows, matte, object_id } => {
            let mut parts = vec![if *visible { tl!("In renders") } else { tl!("Out of renders") }];
            if *matte {
                parts.push(tl!("matte"));
            }
            if !camera {
                parts.push(tl!("hidden from the camera"));
            }
            if !reflections {
                parts.push(tl!("not in reflections"));
            }
            if !shadows {
                parts.push(tl!("casts no shadows"));
            }
            if *object_id > 0 {
                parts.push(crate::tlf!("object ID {id}", id = object_id));
            }
            parts.join(", ")
        }
        Tag::Protection { position, rotation, scale } => {
            crate::tlf!("Position {p}, rotation {r}, scale {s}", p = on_off(*position), r = on_off(*rotation), s = on_off(*scale))
        }
        Tag::LookAt { target, .. } => {
            let target = app.doc.scene.get(*target).map(|o| o.name.clone()).unwrap_or_default();
            if look_at_enabled(app, tag) { crate::tlf!("Looks at {name}", name = target) } else { crate::tlf!("Looks at {name}, switched off", name = target) }
        }
        Tag::Smoothing { angle } => crate::tlf!("Smooth up to {angle}°", angle = format!("{angle:.0}")),
        Tag::Selection { sets } => crate::tlf!("{n} stored selections", n = sets.len()),
    }
}

/// Draws the Display tag's mode in `r`.
fn display_glyph(p: &egui::Painter, r: egui::Rect, mode: DisplayMode, col: Color32) {
    let c = r.center();
    let s = Stroke::new(1.0, col);
    let rad = 5.5;
    match mode {
        DisplayMode::Auto => {
            p.circle_stroke(c, rad, s);
            p.add(egui::Shape::convex_polygon(vec![c + vec2(0.0, -rad), c + vec2(rad, 0.0), c + vec2(0.0, rad)], col, Stroke::NONE));
        }
        DisplayMode::Smooth => {
            p.circle_filled(c, rad, col.gamma_multiply(0.55));
            p.circle_filled(c + vec2(-1.8, -1.8), 2.2, col);
        }
        DisplayMode::Flat => {
            let pts: Vec<Pos2> = (0..6).map(|k| c + vec2((k as f32 * 1.047).cos(), (k as f32 * 1.047).sin()) * rad).collect();
            p.add(egui::Shape::convex_polygon(pts, col.gamma_multiply(0.7), s));
        }
        DisplayMode::Wireframe => {
            p.circle_stroke(c, rad, s);
            p.line_segment([c + vec2(-rad, 0.0), c + vec2(rad, 0.0)], s);
            p.line_segment([c + vec2(0.0, -rad), c + vec2(0.0, rad)], s);
        }
        DisplayMode::SeeThrough => {
            p.circle_filled(c, rad, col.gamma_multiply(0.25));
            p.circle_stroke(c, rad, s);
        }
        DisplayMode::BoundingBox => {
            let b = egui::Rect::from_center_size(c, vec2(10.0, 10.0));
            for (a, z) in
                [(b.left_top(), b.right_top()), (b.right_top(), b.right_bottom()), (b.right_bottom(), b.left_bottom()), (b.left_bottom(), b.left_top())]
            {
                p.extend(egui::Shape::dashed_line(&[a, z], s, 2.0, 1.5));
            }
        }
    }
}

/// Draws `tag`'s picture with its state in `r`.
pub fn glyph(app: &ModelApp, p: &egui::Painter, r: egui::Rect, tag: &Tag, col: Color32) {
    let c = r.center();
    let s = Stroke::new(1.0, col);
    match tag {
        Tag::Display { mode } => display_glyph(p, r, *mode, col),
        Tag::Render { visible, camera, reflections, shadows, matte, object_id } => {
            crate::object_manager::render_mark(p, r.shrink(1.0), *visible, col);
            if !visible {
                p.line_segment([r.left_bottom() + vec2(2.0, -2.0), r.right_top() + vec2(-2.0, 2.0)], Stroke::new(1.5, col));
            }
            if *matte {
                p.text(r.right_top() + vec2(-1.0, 1.0), egui::Align2::RIGHT_TOP, "M", egui::FontId::proportional(7.0), col);
            }
            if *object_id > 0 || !camera || !reflections || !shadows {
                p.circle_filled(r.right_bottom() + vec2(-2.0, -2.0), 1.6, theme::accent());
            }
        }
        Tag::Protection { position, rotation, scale } => {
            let pts = vec![c + vec2(-5.0, -5.0), c + vec2(5.0, -5.0), c + vec2(4.0, 2.0), c + vec2(0.0, 6.0), c + vec2(-4.0, 2.0)];
            p.add(egui::Shape::closed_line(pts, s));
            for (k, on) in [*position, *rotation, *scale].into_iter().enumerate() {
                let at = c + vec2(-3.0 + 3.0 * k as f32, -1.0);
                if on {
                    p.circle_filled(at, 1.1, col);
                } else {
                    p.circle_stroke(at, 1.0, Stroke::new(0.6, col));
                }
            }
        }
        Tag::LookAt { .. } => {
            let col = if look_at_enabled(app, tag) { col } else { col.gamma_multiply(0.4) };
            let s = Stroke::new(1.0, col);
            p.circle_stroke(c, 5.5, s);
            p.circle_stroke(c, 2.8, s);
            p.circle_filled(c, 1.0, col);
        }
        Tag::Smoothing { angle } => {
            // Two faces meeting at the angle, with an arc.
            let a = angle.clamp(0.0, 180.0).to_radians();
            let o = c + vec2(-4.0, 4.0);
            p.line_segment([o, o + vec2(10.0, 0.0)], s);
            p.line_segment([o, o + vec2(a.cos(), -a.sin()) * 10.0], s);
            let arc: Vec<Pos2> = (0..=6).map(|k| o + vec2((a * k as f32 / 6.0).cos(), -(a * k as f32 / 6.0).sin()) * 5.0).collect();
            p.add(egui::Shape::line(arc, s));
        }
        Tag::Selection { sets } => {
            let b = egui::Rect::from_center_size(c, vec2(10.0, 10.0));
            for (a, z) in
                [(b.left_top(), b.right_top()), (b.right_top(), b.right_bottom()), (b.right_bottom(), b.left_bottom()), (b.left_bottom(), b.left_top())]
            {
                p.extend(egui::Shape::dotted_line(&[a, z], col, 2.5, 0.7));
            }
            p.text(c, egui::Align2::CENTER_CENTER, sets.len().min(99).to_string(), egui::FontId::proportional(8.0), col);
        }
    }
}

/// The focus id of the tag of `kind` on the row of `id`.
fn part_id(id: ObjectId, kind: TagKind) -> egui::Id {
    egui::Id::unique(("tree-tag", id.0, kind.id()))
}

/// The keys a focused tag part answers, read before egui turns Space and Enter into a click.
/// `last` is the index of the row's last part.
fn keys(ui: &egui::Ui, index: usize, last: usize) -> Option<Act> {
    ui.input_mut(|i| {
        // A window sends Ctrl+C, Ctrl+X and Ctrl+V as clipboard events.
        let clip = i.events.iter().position(|e| matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)));
        if let Some(at) = clip {
            let e = i.events.remove(at);
            return Some(match e {
                egui::Event::Copy => Act::Copy,
                egui::Event::Cut => Act::Cut,
                _ => Act::Paste,
            });
        }
        // egui ignores extra Shift and Alt when matching, so the Alt keys go first.
        if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
            Some(Act::Move(-1))
        } else if i.consume_key(Modifiers::ALT, Key::ArrowRight) {
            Some(Act::Move(1))
        } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
            Some(if index == 0 { Act::FocusName } else { Act::FocusTag(index - 1) })
        } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
            Some(Act::FocusTag((index + 1).min(last)))
        } else if i.consume_key(Modifiers::NONE, Key::Space) {
            Some(Act::Switch)
        } else if i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace) {
            Some(Act::Remove)
        } else if i.consume_key(Modifiers::COMMAND, Key::C) {
            Some(Act::Copy)
        } else if i.consume_key(Modifiers::COMMAND, Key::X) {
            Some(Act::Cut)
        } else if i.consume_key(Modifiers::COMMAND, Key::V) {
            Some(Act::Paste)
        } else {
            None
        }
    })
}

/// The menu of a tag part.
fn menu(app: &ModelApp, ui: &mut egui::Ui, tag: &Tag, out: &mut Option<Act>) {
    let pick = |ui: &mut egui::Ui, label: String, chord: &str, act: Act, out: &mut Option<Act>| {
        if ui.add(egui::Button::new(label).shortcut_text(chord.to_string())).clicked() {
            *out = Some(act);
            ui.close();
        }
    };
    pick(ui, tl!("Edit"), "Enter", Act::Edit, out);
    pick(ui, tl!("Copy Tag"), "Ctrl+C", Act::Copy, out);
    pick(ui, tl!("Cut Tag"), "Ctrl+X", Act::Cut, out);
    if app.objects.tag_clipboard.is_some() {
        pick(ui, tl!("Paste Tag"), "Ctrl+V", Act::Paste, out);
    }
    pick(ui, tl!("Remove Tag"), "Delete", Act::Remove, out);
    pick(ui, tl!("Move Left"), "Alt+Left", Act::Move(-1), out);
    pick(ui, tl!("Move Right"), "Alt+Right", Act::Move(1), out);
    // The kind's own switches, each a checked row that flips one switch and keeps the others.
    let switches: Vec<(String, bool, Act)> = match tag {
        Tag::Render { visible, camera, reflections, shadows, matte, object_id } => {
            let make = |v: bool, c: bool, r: bool, s: bool, m: bool| {
                Act::Set(Tag::Render { visible: v, camera: c, reflections: r, shadows: s, matte: m, object_id: *object_id })
            };
            let (v, c, r, s, m) = (*visible, *camera, *reflections, *shadows, *matte);
            vec![
                (tl!("In Renders"), v, make(!v, c, r, s, m)),
                (tl!("Matte"), m, make(v, c, r, s, !m)),
                (tl!("Visible to Camera"), c, make(v, !c, r, s, m)),
                (tl!("In Reflections"), r, make(v, c, !r, s, m)),
                (tl!("Casts Shadows"), s, make(v, c, r, !s, m)),
            ]
        }
        Tag::Protection { position, rotation, scale } => {
            let (p, r, s) = (*position, *rotation, *scale);
            vec![
                (tl!("Protect Position"), p, Act::Set(Tag::Protection { position: !p, rotation: r, scale: s })),
                (tl!("Protect Rotation"), r, Act::Set(Tag::Protection { position: p, rotation: !r, scale: s })),
                (tl!("Protect Scale"), s, Act::Set(Tag::Protection { position: p, rotation: r, scale: !s })),
            ]
        }
        Tag::LookAt { .. } => {
            let on = look_at_enabled(app, tag);
            vec![(tl!("Enabled"), on, Act::Enable(!on))]
        }
        _ => Vec::new(),
    };
    if !switches.is_empty() {
        ui.separator();
    }
    for (label, on, act) in switches {
        if ui.add(egui::Button::selectable(on, label)).clicked() {
            *out = Some(act);
            ui.close();
        }
    }
}

/// Draws the tag parts of the row of `o`, and the Add Tag button when the row is selected.
/// Returns what was asked for, with the tag kind it concerns (`None` for Add Tag).
pub fn parts(app: &mut ModelApp, ui: &mut egui::Ui, o: &Object, selected: bool) -> Option<(Option<TagKind>, Act)> {
    let mut out: Option<(Option<TagKind>, Act)> = None;
    let count = o.tags.len().min(MAX_SHOWN);
    let last = if selected { count } else { count.saturating_sub(1) };
    for (index, tag) in o.tags.iter().take(count).enumerate() {
        let kind = tag.kind();
        let id = part_id(o.id, kind);
        let (rect, _) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::hover());
        let focused = ui.memory(|m| m.has_focus(id));
        let mut act = if focused { keys(ui, index, last) } else { None };
        let r = ui.interact(rect, id, egui::Sense::click_and_drag());
        r.dnd_set_drag_payload(TagDrag { from: o.id, kind });
        if let Some(dropped) = drop_on(app, ui, &r, o.id, index) {
            act = Some(dropped);
        }
        let label = name(kind);
        let words = state(app, tag);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_description(words.clone()));
        let r = r.on_hover_text(crate::tlf!("{tag}: {state}. Click to edit it in Properties.", tag = label, state = words));
        if focused {
            app.objects.focused_tag = Some((o.id, kind, app.frames));
        }
        if app.objects.tag_focus == Some((o.id, index)) {
            r.request_focus();
            app.objects.tag_focus = None;
        }
        let active = app.objects.active_tag == Some((o.id, kind));
        let col = if r.hovered() || r.has_focus() || active { theme::text() } else { theme::text_dim() };
        glyph(app, ui.painter(), rect, tag, col);
        if active || r.has_focus() {
            ui.painter().rect_stroke(rect.expand(1.0), 3.0, Stroke::new(if active { 1.5 } else { 1.0 }, theme::accent()), egui::StrokeKind::Inside);
        }
        if r.clicked() {
            act = Some(Act::Edit);
        }
        let mut chosen = None;
        crate::context_menu::attach(ui, &r, |ui| menu(app, ui, tag, &mut chosen));
        if let Some(a) = chosen.or(act) {
            out = Some((Some(kind), a));
        }
    }
    if o.tags.len() > count {
        ui.label(egui::RichText::new(format!("+{}", o.tags.len() - count)).small().color(theme::text_dim()));
    }
    if selected {
        let id = egui::Id::unique(("tree-tag-add", o.id.0));
        let (rect, _) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::hover());
        if ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
            out = Some((None, if count == 0 { Act::FocusName } else { Act::FocusTag(count - 1) }));
        }
        let r = ui.interact(rect, id, egui::Sense::click());
        let label = crate::tlf!("Add Tag to {name}", name = o.name);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if app.objects.tag_focus == Some((o.id, count)) {
            r.request_focus();
            app.objects.tag_focus = None;
        }
        let col = if r.hovered() || r.has_focus() { theme::text() } else { theme::text_dim() };
        let c = rect.center();
        ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], Stroke::new(1.2, col));
        ui.painter().line_segment([c + vec2(0.0, -4.0), c + vec2(0.0, 4.0)], Stroke::new(1.2, col));
        if r.has_focus() {
            ui.painter().rect_stroke(rect.expand(1.0), 3.0, Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
        }
        let r = r.on_hover_text(tl!("Add a tag to this object"));
        let has: Vec<TagKind> = o.tags.iter().map(|t| t.kind()).collect();
        egui::Popup::menu(&r).show(|ui| {
            for kind in TagKind::ALL.into_iter().filter(|k| !has.contains(k)) {
                if ui.button(crate::tlf!("{tag} Tag", tag = tag_label(kind))).clicked() {
                    out = Some((None, Act::Add(kind)));
                    ui.close();
                }
            }
        });
    }
    out
}

/// Runs what a tag part of object `id` asked for.
pub fn apply(app: &mut ModelApp, id: ObjectId, kind: Option<TagKind>, act: Act) {
    let tag = kind.and_then(|k| app.doc.scene.tag(id, k).cloned());
    let index = kind.and_then(|k| app.doc.scene.get(id).and_then(|o| o.tags.iter().position(|t| t.kind() == k)));
    let org = |app: &mut ModelApp, c: O| app.run(Command::Organize(c));
    match act {
        Act::Edit => {
            if let Some(k) = kind {
                if !app.selection.contains(&id) || app.selection.len() > 1 {
                    app.select_only(id);
                }
                app.objects.active_tag = Some((id, k));
                app.objects.focus_tag_field = true;
                app.props_pages.pick(crate::properties_pages::Page::Tags, false);
            }
        }
        Act::Remove => {
            if let Some(k) = kind {
                org(app, O::RemoveTag { ids: vec![id], kind: k.id().into() });
                let left = app.doc.scene.get(id).map_or(0, |o| o.tags.len());
                if left == 0 {
                    app.tree_focus = Some(id);
                } else {
                    app.objects.tag_focus = Some((id, index.unwrap_or(0).min(left - 1)));
                }
            }
        }
        Act::Switch => match tag {
            Some(Tag::Render { visible, .. }) => {
                crate::organize_ui::set_in_renders(app, id, !visible);
            }
            Some(Tag::Protection { position, rotation, scale }) => {
                let all = !(position && rotation && scale);
                org(app, O::SetTag { ids: vec![id], tag: Tag::Protection { position: all, rotation: all, scale: all } });
            }
            Some(t @ Tag::LookAt { .. }) => {
                let on = look_at_enabled(app, &t);
                apply(app, id, kind, Act::Enable(!on));
            }
            _ => app.status = tl!("This tag has no switch; press Enter to edit it"),
        },
        Act::Move(by) => {
            if let (Some(k), Some(at)) = (kind, index) {
                let to = (at as i64 + i64::from(by)).max(0) as usize;
                if to != at && org(app, O::MoveTag { id, kind: k.id().into(), index: to }) {
                    let now = app.doc.scene.get(id).and_then(|o| o.tags.iter().position(|t| t.kind() == k)).unwrap_or(0);
                    app.objects.tag_focus = Some((id, now));
                }
            }
        }
        Act::Copy | Act::Cut => {
            if let Some(t) = tag {
                app.status = crate::tlf!("Copied the {tag} tag", tag = tag_label(t.kind()));
                app.objects.tag_clipboard = Some(t);
                if act == Act::Cut {
                    apply(app, id, kind, Act::Remove);
                }
            }
        }
        Act::Paste => paste(app),
        Act::Set(t) => {
            org(app, O::SetTag { ids: vec![id], tag: t });
        }
        Act::Enable(on) => {
            if let Some(Tag::LookAt { constraint, .. }) = tag {
                app.run(Command::Rig(modelcraft_engine::RigCommand::SetConstraint {
                    id: constraint,
                    weight: None,
                    enabled: Some(on),
                    name: None,
                    source_weights: None,
                    solver: None,
                    iterations: None,
                    pole: None,
                }));
            }
        }
        Act::Dropped { from, kind: k, copy, at } => {
            let Some(t) = app.doc.scene.tag(from, k).cloned() else { return };
            if from == id {
                // Along its own row: the place of the tag it was dropped on.
                if org(app, O::MoveTag { id, kind: k.id().into(), index: at }) {
                    app.objects.tag_focus = Some((id, at.min(app.doc.scene.get(id).map_or(0, |o| o.tags.len().saturating_sub(1)))));
                }
            } else if copy {
                org(app, O::SetTag { ids: vec![id], tag: t });
            } else {
                let commands =
                    vec![Command::Organize(O::SetTag { ids: vec![id], tag: t }), Command::Organize(O::RemoveTag { ids: vec![from], kind: k.id().into() })];
                app.run(Command::Batch { label: Some("Move tag".into()), commands });
            }
        }
        Act::FocusTag(i) => app.objects.tag_focus = Some((id, i)),
        Act::FocusName => app.tree_focus = Some(id),
        Act::Add(k) => {
            if !app.selection.contains(&id) {
                app.select_only(id);
            }
            if k == TagKind::Protection {
                crate::organize_ui::run(app, crate::organize_ui::Op::ToggleProtection);
            } else {
                crate::organize_ui::run(app, crate::organize_ui::Op::AddTag(k));
            }
        }
    }
}

/// Paste Tag: the copied tag onto every selected object, as one undo step.
pub fn paste(app: &mut ModelApp) {
    let Some(tag) = app.objects.tag_clipboard.clone() else {
        app.status = tl!("Copy a tag first");
        return;
    };
    let mut ids: Vec<ObjectId> = app.selection.iter().copied().filter(|i| app.doc.scene.get(*i).is_some()).collect();
    if let Tag::LookAt { target, .. } = &tag {
        ids.retain(|i| i != target);
    }
    if ids.is_empty() {
        app.status = tl!("Select objects to paste the tag onto");
        return;
    }
    let n = ids.len();
    if app.run(Command::Organize(O::SetTag { ids, tag: tag.clone() })) {
        app.status = crate::tlf!("Pasted the {tag} tag onto {n} objects", tag = tag_label(tag.kind()), n = n);
    }
}
