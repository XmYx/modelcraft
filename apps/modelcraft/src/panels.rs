//! Menus, toolbar, tool options, status bar, the dockable panels (scene tree, properties with the
//! build history, brushes, paint) and the dialogs (command palette, numeric transform, rename,
//! recovery, about).

use egui::{Color32, RichText};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::ops::plant::{MAX_PLANT_AGE, MAX_PLANT_DETAIL, PlantSpecies};
use modelcraft_engine::ops::primitives::Primitive;
use modelcraft_engine::scene::{Object, ObjectId, ObjectKind, Source, StepOp};
use modelcraft_engine::sculpt::{BrushKind, Falloff, Stamp};

use crate::actions::{self, Action, CLONERS, DEFORMERS, PRIMITIVES};
use crate::app::{ModelApp, NavPreset, PanelId, SelectMode, Workspace};
use crate::dock::Move;
use crate::theme;

pub(crate) fn set_name(ui: &egui::Ui, resp: &egui::Response, name: impl Into<String>) {
    let name = name.into();
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_label(name));
}

pub(crate) fn action_button(app: &mut ModelApp, ui: &mut egui::Ui, a: Action) {
    let ctx = ui.ctx().clone();
    // A command with no key gets no shortcut text: an empty one would end its accessible name
    // with a space ("Project UVs: Planar ").
    let keys = a.shortcut_text(app);
    let b = if keys.is_empty() { egui::Button::new(a.label()) } else { egui::Button::new(a.label()).shortcut_text(keys) };
    if ui.add(b).clicked() {
        app.act(&ctx, a);
        ui.close();
    }
}

pub fn menu_bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    egui::Panel::top("menu").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tl!("File"), |ui| {
                for a in [Action::New, Action::Open] {
                    action_button(app, ui, a);
                }
                ui.menu_button(tl!("Open Recent"), |ui| {
                    if app.recent.is_empty() {
                        ui.label(RichText::new(tl!("No recent files")).color(theme::text_dim()));
                    }
                    for r in app.recent.clone() {
                        if ui.button(&r).clicked() {
                            app.guard(crate::app::Pending::OpenPath(r.into()));
                            ui.close();
                        }
                    }
                });
                for a in [Action::Save, Action::SaveAs, Action::SaveIncremental, Action::Import] {
                    action_button(app, ui, a);
                }
                crate::links_ui::menu(app, ui);
                ui.menu_button(tl!("Asset Library"), |ui| {
                    for o in crate::assets_ui::ALL {
                        action_button(app, ui, Action::Assets(o));
                    }
                });
                ui.menu_button(tl!("Export"), |ui| {
                    for a in
                        [Action::ExportGlb, Action::ExportObj, Action::ExportStl, Action::ExportFbx, Action::Export3mf, Action::ExportUsda, Action::ExportAbc]
                    {
                        action_button(app, ui, a);
                    }
                });
                ui.menu_button(tl!("Exchange Settings"), |ui| crate::exchange_ui::menu(app, ui));
                ui.separator();
                if ui.button(tl!("Quit")).clicked() {
                    app.guard(crate::app::Pending::Quit);
                }
            });
            ui.menu_button(tl!("Edit"), |ui| {
                for a in [
                    Action::Undo,
                    Action::Redo,
                    Action::Delete,
                    Action::Duplicate,
                    Action::Rename,
                    Action::TransformDialog,
                    Action::Palette,
                    Action::KeyboardShortcuts,
                    Action::Preferences,
                ] {
                    action_button(app, ui, a);
                }
                ui.separator();
                ui.checkbox(&mut app.doc.keep_history, tl!("Keep Undo History in Saved Files"));
                let mut on = app.agents.is_on();
                if ui.checkbox(&mut on, tl!("Allow Agents to Control ModelCraft")).changed() {
                    app.allow_agents = on;
                    if on { crate::agents::start(app, ui.ctx()) } else { crate::agents::stop(app) }
                }
                ui.separator();
                for o in crate::object_manager::ALL {
                    action_button(app, ui, Action::Objects(*o));
                }
            });
            ui.menu_button(tl!("Select"), |ui| {
                for a in [Action::SelectAll, Action::SelectNone, Action::SelectLoop, Action::SelectRing, Action::GrowSelection, Action::ShrinkSelection] {
                    action_button(app, ui, a);
                }
                ui.separator();
                for a in [Action::ModeObject, Action::ModeVertex, Action::ModeEdge, Action::ModeFace, Action::ToggleComponentMode] {
                    action_button(app, ui, a);
                }
                ui.separator();
                for o in crate::soft_ui::ALL {
                    action_button(app, ui, Action::Soft(o));
                }
            });
            crate::create_menu::menu(app, ui);
            crate::menus::mesh_menu(app, ui);
            ui.menu_button(tl!("Sculpt"), |ui| {
                for k in modelcraft_engine::sculpt::brush::KINDS {
                    action_button(app, ui, Action::Brush(*k));
                }
                ui.separator();
                for a in [
                    Action::Symmetry,
                    Action::TopoSymmetry,
                    Action::FindTopoPairs,
                    Action::MaskClear,
                    Action::MaskInvert,
                    Action::MaskFill,
                    Action::BrushBigger,
                    Action::BrushSmaller,
                ] {
                    action_button(app, ui, a);
                }
                ui.separator();
                for a in [
                    Action::DetailUp,
                    Action::DetailDown,
                    Action::DetailReconstruct,
                    Action::ShapeAdd,
                    Action::LiveDetail,
                    Action::EvenRemesh,
                    Action::QuadRemesh,
                ] {
                    action_button(app, ui, a);
                }
                crate::sculpt_groups_ui::menu(app, ui);
                ui.separator();
                for o in crate::sculpt_bool_ui::ALL {
                    action_button(app, ui, Action::BoolParts(o));
                }
            });
            ui.menu_button(tl!("Paint"), |ui| {
                crate::texture_paint_ui::menu(app, ui);
                ui.separator();
                for o in crate::matpaint_ui::ALL {
                    action_button(app, ui, Action::MatPaint(o));
                }
            });
            ui.menu_button(tl!("Scripts"), |ui| crate::script_ui::menu(app, ui));
            ui.menu_button(tl!("View"), |ui| {
                for ws in crate::dock::WORKSPACES {
                    action_button(app, ui, Action::Workspace(ws));
                }
                ui.separator();
                for a in [
                    Action::ToggleSnap,
                    Action::ToggleQuad,
                    Action::Frame,
                    Action::ViewPerspective,
                    Action::ViewFront,
                    Action::ViewRight,
                    Action::ViewTop,
                    Action::NextPanel,
                    Action::CoordinatePanel,
                    Action::VariantsPanel,
                    Action::SceneNodes,
                    Action::AttributeNodes,
                    Action::ToolRail,
                    Action::IconPalettes,
                    Action::TimeBar,
                    Action::RadialMenu,
                    Action::RenderView,
                ] {
                    action_button(app, ui, a);
                }
                ui.separator();
                crate::view_extras::menu(app, ui);
                crate::view_header::menu(app, ui);
                ui.separator();
                crate::snap_ui::menu(app, ui);
                crate::stage_ui::view_menu(app, ui);
                ui.checkbox(&mut app.show_wire, tl!("Wireframe on Selection"));
                ui.checkbox(&mut app.show_patches, tl!("Show Patches"));
                ui.menu_button(tl!("Navigation"), |ui| {
                    for n in [NavPreset::AltMouse, NavPreset::MiddleMouse, NavPreset::RightMouse] {
                        ui.radio_value(&mut app.nav, n, n.label());
                    }
                });
                ui.menu_button(tl!("Panels"), |ui| {
                    for p in PanelId::ALL {
                        let mut shown = app.layouts.shown(app.workspace, p);
                        if ui.checkbox(&mut shown, p.label()).changed() {
                            crate::dock::move_panel(app, p, if shown { Move::Show } else { Move::Hide });
                        }
                    }
                    ui.separator();
                    action_button(app, ui, Action::StackedLayout);
                    if ui.button(tl!("Reset Panels")).clicked() {
                        app.layouts.reset(app.workspace);
                        app.status = tl!("Panels reset");
                        ui.close();
                    }
                });
            });
            crate::uv_ui::menu(app, ui);
            crate::anim_ui::menu(app, ui);
            crate::rig_ui::menu(app, ui);
            crate::sim_ui::menu(app, ui);
            crate::render_ui::menu(app, ui);
            crate::spline_ui::menu(app, ui);
            crate::organize_ui::menu(app, ui);
            crate::hair_ui::menu(app, ui);
            crate::menus::window_menu(app, ui);
            ui.menu_button(tl!("Help"), |ui| {
                action_button(app, ui, Action::Palette);
                action_button(app, ui, Action::KeyboardShortcuts);
                action_button(app, ui, Action::About);
            });
        });
    });
}

fn tab(ui: &mut egui::Ui, on: bool, label: String, tip: String) -> bool {
    let r = ui.add(egui::Button::selectable(on, label)).on_hover_text(tip);
    r.clicked()
}

/// A toolbar toggle drawn as the suite's icon button (craft-ui `IconButton`, an icon of the suite
/// set): `label` is its accessible name, `tip` its tooltip, `on` its selected look.
pub(crate) fn icon_tab(ui: &mut egui::Ui, on: bool, icon: &'static str, label: String, tip: String) -> bool {
    use craft_ui::contract::{Props as _, Show as _};
    let spec = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(icon));
    craft_ui::buttons::IconButton::new(spec).label(label).tooltip(tip).selected(on).id_salt(("modelcraft-toolbar", icon)).show(ui).clicked()
}

/// The main toolbar, the same in every workspace: the workspaces, the selection modes (always
/// drawn; disabled with the reason where a workspace cannot use them), the transform tools, Snap
/// and Add, and Four Views at the right end. The modes never move into More; the items after
/// them do when the window is narrow.
pub fn toolbar(app: &mut ModelApp, ui: &mut egui::Ui) {
    use crate::toolbar::Item;
    let ctx = ui.ctx().clone();
    egui::Panel::top("toolbar").frame(egui::Frame::NONE.fill(theme::panel_deep()).inner_margin(egui::Margin::symmetric(6, 3))).show(ui, |ui| {
        ui.horizontal(|ui| {
            for ws in crate::dock::WORKSPACES {
                let a = Action::Workspace(ws);
                if tab(ui, app.workspace == ws, ws.label(), format!("{} ({})", a.label(), a.shortcut_text(app))) {
                    app.act(&ctx, a);
                }
            }
            ui.separator();
            let modes = crate::tool_rail::mode_items(app, 0, true);
            crate::toolbar::strip(app, ui, "toolbar-modes", modes);
            ui.separator();
            let quad_w = ui.spacing().interact_size.y + 8.0;
            let mut items = crate::tool_rail::tool_items(app, 0, true);
            items.extend(crate::snap_bar::items(app));
            let add = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("plus"));
            items.push(Item::menu("add", add, tl!("Add Object"), tl!("Add an object"), add_menu).section(3));
            let room = (ui.available_width() - quad_w).max(0.0);
            ui.allocate_ui_with_layout(egui::vec2(room, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                crate::toolbar::strip(app, ui, "toolbar", items);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_tab(ui, app.quad, "layout_grid", tl!("Four Views"), crate::tool_rail::with_key(app, Action::ToggleQuad.label(), Action::ToggleQuad)) {
                    app.act(&ctx, Action::ToggleQuad);
                }
            });
        });
    });
}

/// The toolbar's Add menu: primitives, the Smooth Cage, deformers and cloners.
pub(crate) fn add_menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    for p in PRIMITIVES {
        action_button(app, ui, Action::AddPrimitive(p));
    }
    ui.separator();
    action_button(app, ui, Action::AddCage);
    for d in DEFORMERS {
        action_button(app, ui, Action::AddDeformer(d));
    }
    ui.separator();
    for c in CLONERS {
        action_button(app, ui, Action::AddCloner(c));
    }
}

pub(crate) fn drag(ui: &mut egui::Ui, v: &mut f32, speed: f32, range: std::ops::RangeInclusive<f32>, name: String) -> egui::Response {
    ui.label(name.clone());
    let r = ui.add(egui::DragValue::new(v).speed(speed).range(range).max_decimals(3));
    set_name(ui, &r, name);
    r
}

/// [`drag`] with a key marker before it (see `key_marker`): `path` is the attribute it edits.
pub(crate) fn drag_k(ui: &mut egui::Ui, path: &str, v: &mut f32, speed: f32, range: std::ops::RangeInclusive<f32>, name: String) -> egui::Response {
    crate::key_marker::marker(ui, path, &name);
    ui.label(name.clone());
    let r = crate::formula_field::number(ui, path, &name, v, speed, Some(range.clone()), None);
    // A number with a natural range gets a slider beside it, unless a formula drives it.
    let driven = crate::key_marker::scope(ui).is_some_and(|s| s.formulas.contains_key(path));
    if !driven && let Some(s) = range_slider(ui, v, range, &name) {
        return r.union(s);
    }
    r
}

/// The widest range a number field gets a slider for: wider ranges (positions, sizes) are only
/// typed or dragged.
pub(crate) const SLIDER_MAX_SPAN: f32 = 100.0;

/// A short slider for `v` when `range` is a natural one (finite, at most [`SLIDER_MAX_SPAN`]
/// wide). Its name is the field's, marked as the slider, so the two never share a name.
pub(crate) fn range_slider(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, name: &str) -> Option<egui::Response> {
    let (lo, hi) = (*range.start(), *range.end());
    let span = hi - lo;
    if !(lo.is_finite() && hi.is_finite() && span > 0.0 && span <= SLIDER_MAX_SPAN) {
        return None;
    }
    let r = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = 72.0;
            ui.add(egui::Slider::new(v, range).show_value(false))
        })
        .inner;
    set_name(ui, &r, crate::tlf!("{name}, slider", name = name));
    Some(r)
}

/// The tool options of the workspace and selection mode, as toolbar items: the commands at hand
/// and the numbers they read. Sections are separated by a rule.
fn tool_option_items<'a>(workspace: Workspace, mode: SelectMode) -> Vec<crate::toolbar::Item<'a>> {
    use crate::toolbar::Item;
    let buttons = |list: &[Action], section: u16| -> Vec<Item<'a>> { list.iter().map(|a| Item::action(*a).section(section)).collect() };
    let mut items: Vec<Item<'a>> = Vec::new();
    match workspace {
        Workspace::Model | Workspace::Uv | Workspace::Animate | Workspace::Groom | Workspace::Nodes => {
            items.extend(buttons(&crate::create_menu::workspace_actions(workspace), 0));
            match mode {
                SelectMode::Face => {
                    items.push(Item::action(Action::Extrude).section(1));
                    items.push(
                        Item::custom("extrude-distance", 110.0, |app, ui| {
                            drag(ui, &mut app.ops.extrude, 0.01, -100.0..=100.0, tl!("Distance"));
                        })
                        .section(1),
                    );
                    items.push(Item::action(Action::Inset).section(2));
                    items.push(
                        Item::custom("inset-amount", 110.0, |app, ui| {
                            drag(ui, &mut app.ops.inset, 0.01, 0.0..=0.99, tl!("Amount"));
                        })
                        .section(2),
                    );
                    items.extend(buttons(&[Action::Bridge, Action::GrowSelection, Action::ShrinkSelection, Action::Flip, Action::Delete], 3));
                }
                SelectMode::Edge => {
                    items.push(Item::action(Action::Bevel).section(1));
                    items.push(
                        Item::custom("bevel-width", 110.0, |app, ui| {
                            drag(ui, &mut app.ops.bevel, 0.005, 0.0..=10.0, tl!("Width"));
                        })
                        .section(1),
                    );
                    items.push(Item::action(Action::LoopCut).section(2));
                    items.push(
                        Item::custom("loop-cuts", 90.0, |app, ui| {
                            ui.label(tl!("Cuts"));
                            let r = ui.add(egui::DragValue::new(&mut app.ops.cuts).range(1..=64));
                            set_name(ui, &r, tl!("Cuts"));
                        })
                        .section(2),
                    );
                    items.extend(buttons(&[Action::Extrude, Action::SelectLoop, Action::SelectRing, Action::FillHole, Action::Delete], 3));
                }
                SelectMode::Vertex => {
                    items.extend(buttons(&[Action::Merge, Action::Bevel, Action::Delete, Action::TransformDialog], 1));
                }
                SelectMode::Object => {
                    items.push(Item::action(Action::Subdivide).section(1));
                    items.push(
                        Item::custom("subdivide-levels", 90.0, |app, ui| {
                            ui.label(tl!("Levels"));
                            let r = ui.add(egui::DragValue::new(&mut app.ops.subdivide).range(1..=4));
                            set_name(ui, &r, tl!("Levels"));
                        })
                        .section(1),
                    );
                    items.extend(buttons(&[Action::AddCage, Action::Mirror(0), Action::Collapse, Action::TransformDialog], 2));
                }
            }
        }
        Workspace::Sculpt => {
            items.push(Item::custom("brush-name", 80.0, |app, ui| {
                ui.label(RichText::new(actions::brush_label(app.brush.kind)).color(theme::accent()).strong());
            }));
            items.push(
                Item::custom("brush-radius", 250.0, |app, ui| {
                    ui.label(tl!("Radius"));
                    let r = ui.add(egui::Slider::new(&mut app.brush_px, 4.0..=400.0).suffix(" px"));
                    set_name(ui, &r, tl!("Brush radius"));
                })
                .section(1),
            );
            items.push(
                Item::custom("brush-strength", 250.0, |app, ui| {
                    ui.label(tl!("Strength"));
                    let r = ui.add(egui::Slider::new(&mut app.brush.strength, 0.0..=1.0));
                    set_name(ui, &r, tl!("Brush strength"));
                })
                .section(1),
            );
            items.push(
                Item::custom("brush-mirror-x", 90.0, |app, ui| {
                    ui.checkbox(&mut app.brush.symmetry.x, tl!("Mirror X"));
                })
                .section(2),
            );
            items.push(
                Item::custom("brush-invert", 80.0, |app, ui| {
                    ui.checkbox(&mut app.brush.invert, tl!("Invert"));
                })
                .section(2),
            );
            items.push(
                Item::custom("brush-pressure-strength", 200.0, |app, ui| {
                    ui.checkbox(&mut app.brush.pressure_strength, tl!("Pressure sets strength"));
                })
                .section(2),
            );
            items.push(
                Item::custom("brush-pressure-size", 170.0, |app, ui| {
                    ui.checkbox(&mut app.brush.pressure_radius, tl!("Pressure sets size"));
                })
                .section(2),
            );
        }
        Workspace::Paint => {
            items.push(Item::custom("show-patches", 130.0, |app, ui| {
                ui.checkbox(&mut app.show_patches, tl!("Show Patches"));
            }));
            items.extend(crate::paint_ui::ALL.into_iter().map(|o| Item::action(Action::Paint(o)).section(1)));
            items.extend(crate::matpaint_ui::ALL.into_iter().map(|o| Item::action(Action::MatPaint(o)).section(2)));
            items.push(Item::action(Action::ExportGlb).section(3));
        }
    }
    items
}

/// The tool options bar. What does not fit the window's width moves into its More menu
/// ([`crate::toolbar::strip`]), so nothing runs off the edge.
pub fn tool_options(app: &mut ModelApp, ui: &mut egui::Ui) {
    let items = tool_option_items(app.workspace, app.mode);
    egui::Panel::top("tool-options").frame(egui::Frame::NONE.fill(theme::panel()).inner_margin(egui::Margin::symmetric(8, 3))).show(ui, |ui| {
        ui.horizontal(|ui| crate::toolbar::strip(app, ui, "tool-options", items));
    });
}

/// The status bar, as in the suite's apps: the status and the tool's hint on the left, measured
/// numbers on the right, each a "name: value" item between thin dividers.
pub fn status_bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    let tris = app.doc.triangle_count();
    let frame = egui::Frame::NONE.fill(theme::chrome()).inner_margin(egui::Margin::symmetric(8, 3)).stroke(egui::Stroke::new(1.0, theme::divider()));
    egui::Panel::bottom("status").frame(frame).show(ui, |ui| {
        ui.horizontal(|ui| {
            let status = ui.label(RichText::new(&app.status).color(theme::text()).small());
            ui.ctx().accesskit_node_builder(status.id, |n| n.set_live(egui::accesskit::Live::Polite));
            if let Some(hint) = crate::tool_hints::hint(app) {
                ui.separator();
                ui.label(RichText::new(hint).color(theme::text_dim()).small());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut items: Vec<String> = Vec::new();
                items.push(crate::tlf!("Version {version}", version = env!("CARGO_PKG_VERSION")));
                let ft: Vec<f32> = app.frame_times.iter().copied().collect();
                if !ft.is_empty() {
                    let mean = ft.iter().sum::<f32>() / ft.len() as f32;
                    items.push(crate::tlf!("{fps} fps", fps = format!("{:.0}", 1.0 / mean.max(1e-4))));
                }
                items.push(match &app.gpu {
                    Some(g) => crate::tlf!("GPU: {name}", name = g.rs.adapter.get_info().name),
                    None => tl!("no GPU"),
                });
                if let (Some(g), Some(_)) = (&app.gpu, &app.doc.sculpt) {
                    items.push(crate::tlf!("upload {ms} ms", ms = format!("{:.2}", g.upload_ms)));
                }
                items.push(crate::tlf!("{count} history steps", count = app.doc.undo.len()));
                if app.mode != SelectMode::Object && app.workspace.models() {
                    items.push(crate::tlf!("{count} components selected", count = app.components.len()));
                }
                if app.workspace != Workspace::Sculpt {
                    items.push(crate::tool_rail::mode_status(app.mode));
                }
                if let Some((drawn, total)) = app.views.get(app.active_view).and_then(|v| v.normals_cut) {
                    items.push(crate::tlf!("{drawn} of {total} normals drawn", drawn = group_digits(drawn), total = group_digits(total)));
                }
                items.push(crate::tlf!("{count} triangles", count = group_digits(tris)));
                // Right to left: the first item sits at the far right.
                for (i, item) in items.into_iter().enumerate() {
                    if i > 0 {
                        ui.add(egui::Separator::default().vertical().spacing(10.0));
                    }
                    ui.label(RichText::new(item).color(theme::text_dim()).small());
                }
            });
        });
    });
}

pub fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A panel's body in its dock group. Its options sit in the group's tab row ([`panel_header`]).
pub fn dock_panel(app: &mut ModelApp, ui: &mut egui::Ui, p: PanelId) {
    panel_body(app, ui, p);
    ui.add_space(8.0);
}

/// The panel's controls in its dock group's tab row: the keyboard focus target F6 lands on (it
/// shows the panel's name while focused) and the options menu (Dock Left, Dock Right, Tab With …,
/// Float, Hide), the keyboard path for every move a drag makes.
pub fn panel_header(app: &mut ModelApp, ui: &mut egui::Ui, p: PanelId) {
    let idx = PanelId::ALL.iter().position(|x| *x == p).unwrap_or(0);
    let header_id = egui::Id::unique(("panel-focus", idx));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0, ui.spacing().interact_size.y), egui::Sense::hover());
    let resp = ui.interact(rect, header_id, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, p.label()));
    let menu = ui.menu_button("...", |ui| {
        for (m, l) in [
            (Move::Left, tl!("Dock Left")),
            (Move::Right, tl!("Dock Right")),
            (Move::Below, tl!("Dock Below the Viewport")),
            (Move::Float, tl!("Float")),
            (Move::Hide, tl!("Hide")),
        ] {
            if ui.button(l).clicked() {
                crate::dock::move_panel(app, p, m);
                ui.close();
            }
        }
        for other in app.layouts.shown_panels(app.workspace).into_iter().filter(|o| *o != p) {
            if ui.button(crate::tlf!("Tab With {panel}", panel = other.label())).clicked() {
                crate::dock::move_panel(app, p, Move::TabWith(other));
                ui.close();
            }
        }
        if p == PanelId::Animation {
            ui.separator();
            crate::sound_ui::menu_entries(app, ui);
        }
    });
    set_name(ui, &menu.response, crate::tlf!("Panel options: {panel}", panel = p.label()));
    // F6 lands on the focus target; its ring goes round the options button, so the focus shows.
    if resp.has_focus() {
        let ring = menu.response.rect.union(rect).expand(1.0);
        ui.painter().rect_stroke(ring, 3.0, egui::Stroke::new(2.0, theme::accent()), egui::StrokeKind::Outside);
    }
}

pub fn panel_body(app: &mut ModelApp, ui: &mut egui::Ui, p: PanelId) {
    match p {
        PanelId::Tree => crate::object_manager::tree(app, ui),
        PanelId::Properties => properties(app, ui),
        PanelId::Brushes => brushes(app, ui),
        PanelId::Paint => paint(app, ui),
        PanelId::History => undo_history(app, ui),
        PanelId::Simulation => crate::sim_ui::panel(app, ui),
        PanelId::Coordinates => crate::coord_ui::panel(app, ui),
        PanelId::Variants => crate::variants_ui::panel(app, ui),
        PanelId::Assets => crate::assets_ui::panel(app, ui),
        PanelId::SceneNodes => crate::node_panes::body(app, ui, crate::node_panes::Host::Scene),
        PanelId::AttributeNodes => crate::node_panes::body(app, ui, crate::node_panes::Host::Attribute),
        PanelId::MaterialNodes => crate::node_panes::body(app, ui, crate::node_panes::Host::Material),
        PanelId::Animation => crate::anim_ui::pane(app, ui),
        PanelId::UvEditor => crate::uv_ui::pane(app, ui),
        PanelId::RenderView => crate::render_view::pane(app, ui),
    }
}

// ---------------------------------------------------------------- scene tree

/// A small drawn badge for an object's kind (fonts may lack symbol glyphs, so nothing here is text).
pub(crate) fn kind_badge(ui: &mut egui::Ui, o: &Object) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let blue = theme::readable(Color32::from_rgb(120, 180, 240));
    match &o.kind {
        ObjectKind::Group => {
            p.rect_stroke(rect.shrink(2.0), 1.0, egui::Stroke::new(1.2, theme::text_dim()), egui::StrokeKind::Inside);
        }
        ObjectKind::Mesh { steps, .. } => {
            let pts = vec![c + egui::vec2(0.0, -5.0), c + egui::vec2(5.0, 0.0), c + egui::vec2(0.0, 5.0), c + egui::vec2(-5.0, 0.0)];
            if steps.is_empty() {
                p.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.2, blue)));
            } else {
                p.add(egui::Shape::convex_polygon(pts, blue, egui::Stroke::NONE));
            }
        }
        ObjectKind::SmoothCage { .. } => {
            let g = theme::readable(Color32::from_rgb(130, 210, 120));
            p.circle_stroke(c, 5.0, egui::Stroke::new(1.2, g));
            p.circle_filled(c, 2.0, g);
        }
        ObjectKind::Array { .. } => {
            let g = theme::readable(Color32::from_rgb(130, 210, 120));
            for dx in [-4.0, 0.0, 4.0] {
                p.rect_stroke(
                    egui::Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(3.5, 8.0)),
                    0.0,
                    egui::Stroke::new(1.0, g),
                    egui::StrokeKind::Inside,
                );
            }
        }
        ObjectKind::Symmetry { .. } => {
            let g = theme::readable(Color32::from_rgb(130, 210, 120));
            p.line_segment([c + egui::vec2(0.0, -6.0), c + egui::vec2(0.0, 6.0)], egui::Stroke::new(1.0, g));
            p.rect_stroke(
                egui::Rect::from_center_size(c + egui::vec2(-3.5, 0.0), egui::vec2(5.0, 8.0)),
                0.0,
                egui::Stroke::new(1.0, g),
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                egui::Rect::from_center_size(c + egui::vec2(3.5, 0.0), egui::vec2(5.0, 8.0)),
                0.0,
                egui::Stroke::new(1.0, g),
                egui::StrokeKind::Inside,
            );
        }
        ObjectKind::Field { .. } => {
            // A soft disc: strong in the middle, fading out.
            let t = theme::readable(Color32::from_rgb(110, 210, 200));
            p.circle_stroke(c, 5.0, egui::Stroke::new(1.0, t.gamma_multiply(0.5)));
            p.circle_filled(c, 2.5, t);
        }
        ObjectKind::CloneModifier { .. } => {
            // Three squares that grow: a change that ramps along the clones.
            let o = theme::readable(Color32::from_rgb(240, 170, 90));
            for (dx, s) in [(-4.0, 2.0), (0.0, 3.0), (4.0, 4.0)] {
                p.rect_stroke(
                    egui::Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(s, s)),
                    0.0,
                    egui::Stroke::new(1.0, o),
                    egui::StrokeKind::Inside,
                );
            }
        }
        ObjectKind::Generator { .. } => {
            // Two squares with a plus between them: meshes joined into one.
            let g = theme::readable(Color32::from_rgb(130, 210, 120));
            for dx in [-4.0, 4.0] {
                p.rect_stroke(
                    egui::Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(4.0, 7.0)),
                    0.0,
                    egui::Stroke::new(1.0, g),
                    egui::StrokeKind::Inside,
                );
            }
            p.line_segment([c + egui::vec2(-1.5, 0.0), c + egui::vec2(1.5, 0.0)], egui::Stroke::new(1.0, g));
        }
        ObjectKind::Cloner { .. } => {
            // Three small squares: one source, many clones.
            let o = theme::readable(Color32::from_rgb(240, 170, 90));
            for dx in [-4.0, 0.0, 4.0] {
                p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(3.0, 3.0)), 0.0, o);
            }
        }
        ObjectKind::SplineGenerator { .. } => {
            // A profile and the surface it makes.
            let g = theme::readable(Color32::from_rgb(130, 210, 120));
            p.circle_stroke(c + egui::vec2(0.0, -3.5), 2.5, egui::Stroke::new(1.2, g));
            p.line_segment([c + egui::vec2(-2.5, -3.5), c + egui::vec2(-4.0, 4.5)], egui::Stroke::new(1.0, g));
            p.line_segment([c + egui::vec2(2.5, -3.5), c + egui::vec2(4.0, 4.5)], egui::Stroke::new(1.0, g));
            p.line_segment([c + egui::vec2(-4.0, 4.5), c + egui::vec2(4.0, 4.5)], egui::Stroke::new(1.0, g));
        }
        ObjectKind::Spline { .. } => {
            // A curve with a handle.
            let k = theme::readable(Color32::from_rgb(130, 200, 240));
            let pts: Vec<egui::Pos2> = (0..=10).map(|j| c + egui::vec2(j as f32 - 5.0, -(j as f32 * 0.63).sin() * 4.0)).collect();
            p.add(egui::Shape::line(pts, egui::Stroke::new(1.4, k)));
            p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(-5.0, 0.0), egui::vec2(3.0, 3.0)), 0.0, k);
        }
        ObjectKind::Deformer { .. } => {
            let m = theme::readable(Color32::from_rgb(200, 140, 230));
            let pts: Vec<egui::Pos2> = (0..=10).map(|k| c + egui::vec2(k as f32 - 5.0, (k as f32 * 1.2).sin() * 3.0)).collect();
            p.add(egui::Shape::line(pts, egui::Stroke::new(1.4, m)));
        }
        ObjectKind::Joint { .. } => {
            // A bone: a small circle with a line.
            let j = theme::readable(Color32::from_rgb(115, 205, 240));
            p.circle_stroke(c + egui::vec2(-3.0, 3.0), 2.5, egui::Stroke::new(1.2, j));
            p.line_segment([c + egui::vec2(-1.0, 1.0), c + egui::vec2(5.0, -5.0)], egui::Stroke::new(1.4, j));
        }
        ObjectKind::Hair { .. } => {
            // Hair: three curved strands.
            let k = theme::readable(Color32::from_rgb(215, 170, 110));
            for dx in [-4.0f32, 0.0, 4.0] {
                let pts: Vec<egui::Pos2> = (0..=6).map(|j| c + egui::vec2(dx + (j as f32 * 0.6).sin() * 1.5, 5.0 - j as f32 * 1.6)).collect();
                p.add(egui::Shape::line(pts, egui::Stroke::new(1.2, k)));
            }
        }
        ObjectKind::PointDeformer { .. } => {
            // A stack deformer: a small grid.
            let g = theme::readable(Color32::from_rgb(200, 140, 230));
            p.rect_stroke(egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0)), 0.0, egui::Stroke::new(1.2, g), egui::StrokeKind::Inside);
            p.line_segment([c + egui::vec2(-5.0, 0.0), c + egui::vec2(5.0, 0.0)], egui::Stroke::new(1.0, g));
            p.line_segment([c + egui::vec2(0.0, -5.0), c + egui::vec2(0.0, 5.0)], egui::Stroke::new(1.0, g));
        }
        ObjectKind::Skin { .. } => {
            // A skin: two linked circles.
            let k = theme::readable(Color32::from_rgb(240, 200, 120));
            p.circle_stroke(c + egui::vec2(-2.5, 0.0), 3.0, egui::Stroke::new(1.2, k));
            p.circle_stroke(c + egui::vec2(2.5, 0.0), 3.0, egui::Stroke::new(1.2, k));
        }
        ObjectKind::Instance { .. } => {
            // An instance: the mesh diamond drawn dashed, linked to its master.
            let pts = [c + egui::vec2(0.0, -5.0), c + egui::vec2(5.0, 0.0), c + egui::vec2(0.0, 5.0), c + egui::vec2(-5.0, 0.0)];
            p.add(egui::Shape::dashed_line(&[pts[0], pts[1], pts[2], pts[3], pts[0]], egui::Stroke::new(1.2, blue), 2.0, 2.0));
        }
        ObjectKind::Light { .. } | ObjectKind::Camera { .. } => crate::stage_ui::badge(p, c, &o.kind),
        ObjectKind::Volume { .. } => {
            // A volume: a dotted cube of voxels.
            let v = theme::readable(Color32::from_rgb(150, 190, 240));
            for dx in [-3.5f32, 0.0, 3.5] {
                for dy in [-3.5f32, 0.0, 3.5] {
                    p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(dx, dy), egui::vec2(2.0, 2.0)), 0.0, v);
                }
            }
        }
        ObjectKind::Sim { .. } => {
            // A simulation: a falling dot over a small arc.
            let t = theme::readable(Color32::from_rgb(120, 220, 200));
            p.circle_filled(c + egui::vec2(0.0, -3.0), 2.0, t);
            p.line_segment([c + egui::vec2(-5.0, 5.0), c + egui::vec2(5.0, 5.0)], egui::Stroke::new(1.2, t));
        }
    }
}

// ---------------------------------------------------------------- properties

/// Edit a value with live preview while dragging and one undo step at the end.
pub(crate) fn commit_edit(app: &mut ModelApp, resp: &egui::Response, preview: impl FnOnce(&mut Object), cmd: impl FnOnce() -> Command, id: ObjectId) {
    if resp.changed() && resp.dragged() {
        if app.prop_snapshot.is_none() {
            app.prop_snapshot = Some(Box::new(app.doc.scene.clone()));
        }
        if let Ok(o) = app.doc.scene.edit(id) {
            preview(o);
        }
        return;
    }
    let end = resp.drag_stopped() || (resp.changed() && !resp.dragged());
    if !end {
        if resp.changed()
            && let Ok(o) = app.doc.scene.edit(id)
        {
            preview(o);
        }
        return;
    }
    if let Some(s) = app.prop_snapshot.take() {
        app.doc.scene = *s;
    }
    app.run(cmd());
}

pub(crate) fn vec3_row(ui: &mut egui::Ui, label: &str, v: &mut Vec3, speed: f32) -> Vec<egui::Response> {
    let mut out = Vec::new();
    ui.horizontal(|ui| {
        ui.add_sized([62.0, 18.0], egui::Label::new(RichText::new(label).color(theme::text_dim())));
        for (axis, c, val) in [("X", theme::axis_letters()[0], &mut v.x), ("Y", theme::axis_letters()[1], &mut v.y), ("Z", theme::axis_letters()[2], &mut v.z)]
        {
            ui.label(RichText::new(axis).color(c).small());
            let r = ui.add_sized([58.0, 18.0], egui::DragValue::new(val).speed(speed).max_decimals(3));
            set_name(ui, &r, format!("{label} {axis}"));
            out.push(r);
        }
    });
    out
}

/// The attribute paths of a three-number field.
#[derive(Clone, Copy)]
pub(crate) enum KeyPaths {
    /// `<prefix>.x`, `<prefix>.y`, `<prefix>.z` (the transform).
    Axes(&'static str),
    /// `<prefix>.0`, `<prefix>.1`, `<prefix>.2` (a vector stored as a list).
    Index(&'static str),
}

impl KeyPaths {
    fn path(self, axis: usize) -> String {
        match self {
            KeyPaths::Axes(p) => format!("{p}.{}", ["x", "y", "z"][axis.min(2)]),
            KeyPaths::Index(p) => format!("{p}.{}", axis.min(2)),
        }
    }
}

/// [`vec3_row`] with a key marker before each number, on a line under its label so the three
/// numbers and their markers fit the panel.
pub(crate) fn vec3_row_k(ui: &mut egui::Ui, label: &str, paths: KeyPaths, v: &mut Vec3, speed: f32) -> Vec<egui::Response> {
    vec3_row_unit(ui, label, paths, v, speed, "")
}

/// [`vec3_row_k`] with a unit after each value (the length unit, a degree sign).
pub(crate) fn vec3_row_unit(ui: &mut egui::Ui, label: &str, paths: KeyPaths, v: &mut Vec3, speed: f32, suffix: &str) -> Vec<egui::Response> {
    let mut out = Vec::new();
    // A negative zero (a rotation that came back round) reads as 0, not -0.
    for c in [&mut v.x, &mut v.y, &mut v.z] {
        if *c == 0.0 {
            *c = 0.0;
        }
    }
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::text_dim()));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (i, (axis, c, val)) in
                [("X", theme::axis_letters()[0], &mut v.x), ("Y", theme::axis_letters()[1], &mut v.y), ("Z", theme::axis_letters()[2], &mut v.z)]
                    .into_iter()
                    .enumerate()
            {
                let name = format!("{label} {axis}");
                let path = paths.path(i);
                crate::key_marker::marker(ui, &path, &name);
                ui.label(RichText::new(axis).color(c).small());
                let width = if suffix.is_empty() { 54.0 } else { 62.0 };
                out.push(crate::formula_field::number_unit(ui, &path, &name, val, speed, None, Some(width), suffix));
            }
        });
    });
    out
}

fn properties(app: &mut ModelApp, ui: &mut egui::Ui) {
    crate::properties_nav::bar(app, ui);
    // A locked object is shown as if it were the selection; `with_shown` gives the selection back
    // however the body returns.
    crate::properties_nav::with_shown(app, |app| {
        if crate::properties_nav::search_results(app, ui) {
            return;
        }
        match app.active() {
            Some(id) => {
                crate::key_marker::begin(app, ui, id);
                properties_body(app, ui);
                crate::key_marker::end(app, ui);
            }
            None => properties_body(app, ui),
        }
    });
}

fn properties_body(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(id) = app.active() else {
        crate::panels::empty_state(ui, tl!("Nothing selected: pick an object in the view or the Scene panel to see its properties."));
        return;
    };
    let Some(obj) = app.doc.scene.get(id).cloned() else { return };
    ui.horizontal(|ui| {
        kind_badge(ui, &obj);
        ui.label(RichText::new(&obj.name).strong());
        ui.label(RichText::new(tl!(obj.kind.type_name())).color(theme::text_dim()).small());
    });
    crate::properties_pages::tabs(app, ui);
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Basic) {
        crate::properties_pages::basic(app, ui, id, &obj);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Coordinates) {
        // Transform.
        crate::theme::Section::new(tl!("Transform")).default_open(true).show(ui, |ui| {
            let mut t = obj.transform;
            let mut euler = t.euler_degrees();
            let per = app.unit.per_metre();
            let mut shown = t.translation * per;
            let pos = vec3_row_unit(ui, &tl!("Position"), KeyPaths::Axes("translate"), &mut shown, 0.01, app.unit.suffix());
            if pos.iter().any(|r| r.changed()) {
                t.translation = shown / per;
            }
            let rot = vec3_row_unit(ui, &tl!("Rotation"), KeyPaths::Axes("rotate"), &mut euler, 0.5, "°");
            let scl = vec3_row_k(ui, &tl!("Scale"), KeyPaths::Axes("scale"), &mut t.scale, 0.01);
            t.set_euler_degrees(euler);
            let t = t.sanitized();
            for r in pos.iter().chain(&rot).chain(&scl) {
                if r.changed() || r.drag_stopped() {
                    let batch = crate::object_manager::transform_batch(app, id, obj.transform, t);
                    commit_edit(app, r, |o| o.transform = t, || batch, id);
                    break;
                }
            }
        });
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Object) {
        match &obj.kind {
            ObjectKind::Mesh { source: Source::Primitive { primitive }, .. } => {
                crate::theme::Section::new(tl!("Shape")).default_open(true).show(ui, |ui| primitive_fields(app, ui, id, *primitive));
            }
            ObjectKind::SmoothCage { levels, render_levels } => {
                let render_levels = *render_levels;
                crate::theme::Section::new(tl!("Smooth Cage")).default_open(true).show(ui, |ui| {
                    let mut l = *levels;
                    ui.horizontal(|ui| {
                        ui.label(tl!("Levels"));
                        let r = ui.add(egui::DragValue::new(&mut l).range(0..=6));
                        set_name(ui, &r, tl!("Smooth cage levels"));
                        commit_edit(app, &r, |o| o.kind = ObjectKind::SmoothCage { levels: l, render_levels }, || Command::SetCageLevels { id, levels: l }, id);
                    });
                    // Final renders may subdivide further (or less) than the viewport.
                    let mut own = render_levels.is_some();
                    let r = ui.checkbox(&mut own, tl!("Own render levels"));
                    set_name(ui, &r, tl!("Own render levels"));
                    if r.changed() {
                        app.run(Command::SetCageRenderLevels { id, levels: own.then_some(l) });
                    }
                    if let Some(mut rl) = render_levels {
                        ui.horizontal(|ui| {
                            ui.label(tl!("Render levels"));
                            let r = ui.add(egui::DragValue::new(&mut rl).range(0..=6));
                            set_name(ui, &r, tl!("Smooth cage render levels"));
                            commit_edit(
                                app,
                                &r,
                                |o| o.kind = ObjectKind::SmoothCage { levels: l, render_levels: Some(rl) },
                                || Command::SetCageRenderLevels { id, levels: Some(rl) },
                                id,
                            );
                        });
                    }
                    ui.label(RichText::new(tl!("Shows its first mesh child subdivided. Edit the child; the cage follows.")).color(theme::text_dim()).small());
                });
            }
            ObjectKind::Array { array } => {
                crate::theme::Section::new(tl!("Array")).default_open(true).show(ui, |ui| crate::generator_ui::array_fields(app, ui, id, *array));
            }
            ObjectKind::Symmetry { axis, weld } => {
                crate::theme::Section::new(tl!("Symmetry")).default_open(true).show(ui, |ui| crate::generator_ui::symmetry_fields(app, ui, id, *axis, *weld));
            }
            ObjectKind::Generator { generator } => {
                crate::theme::Section::new(crate::procedural_ui::generator_label(generator.kind()))
                    .default_open(true)
                    .show(ui, |ui| crate::procedural_ui::fields(app, ui, id, generator));
            }
            ObjectKind::SplineGenerator { generator } => {
                crate::theme::Section::new(crate::spline_gen_ui::kind_label(generator.kind()))
                    .default_open(true)
                    .show(ui, |ui| crate::spline_gen_ui::fields(app, ui, id, generator));
            }
            ObjectKind::Spline { source, tess } => {
                crate::theme::Section::new(tl!("Spline")).default_open(true).show(ui, |ui| crate::spline_ui::fields(app, ui, id, source, *tess));
            }
            ObjectKind::Field { field } => {
                crate::theme::Section::new(tl!("Falloff Field")).default_open(true).show(ui, |ui| crate::field_ui::fields(app, ui, id, field));
            }
            ObjectKind::CloneModifier { modifier, target } => {
                crate::theme::Section::new(tl!("Clone Modifier"))
                    .default_open(true)
                    .show(ui, |ui| crate::modifier_ui::fields(app, ui, id, modifier.clone(), *target));
                crate::field_layers_ui::list(app, ui, id);
            }
            ObjectKind::Cloner { cloner, target } => {
                crate::theme::Section::new(tl!("Clones")).default_open(true).show(ui, |ui| crate::clone_ui::fields(app, ui, id, *cloner, *target));
            }
            ObjectKind::Deformer { deformer, limits, target, .. } => {
                crate::theme::Section::new(actions::deformer_label(deformer.kind()))
                    .default_open(true)
                    .show(ui, |ui| crate::deformer_params_ui::fields(app, ui, id, deformer.clone(), *limits, *target));
                crate::field_layers_ui::list(app, ui, id);
            }
            ObjectKind::Light { light } => {
                crate::theme::Section::new(tl!("Light")).default_open(true).show(ui, |ui| crate::stage_ui::light_fields(app, ui, id, light));
            }
            ObjectKind::Camera { camera } => {
                crate::theme::Section::new(tl!("Camera")).default_open(true).show(ui, |ui| crate::stage_ui::camera_fields(app, ui, id, camera));
            }
            ObjectKind::Volume { volume } => {
                crate::theme::Section::new(tl!("Volume")).default_open(true).show(ui, |ui| crate::volume_ui::fields(app, ui, id, volume));
            }
            _ => {}
        }
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Material)
        && matches!(
            obj.kind,
            ObjectKind::Mesh { .. }
                | ObjectKind::SmoothCage { .. }
                | ObjectKind::Array { .. }
                | ObjectKind::Symmetry { .. }
                | ObjectKind::Generator { .. }
                | ObjectKind::SplineGenerator { .. }
                | ObjectKind::Instance { .. }
        )
    {
        crate::theme::Section::new(tl!("Material")).default_open(false).show(ui, |ui| {
        if obj.material.graph.is_some() {
            // The graph's surface node decides these where it renders; say so where they are.
            ui.label(RichText::new(tl!("This material has a node graph: its surface node sets the render's colour, metallic, roughness and emission. Edit them in Material Nodes.")).color(theme::text_dim()));
        }
        let mut m = obj.material.clone();
        let mut rgb = [m.base_color[0], m.base_color[1], m.base_color[2]];
        ui.horizontal(|ui| {
            ui.label(tl!("Base colour"));
            let r = ui.color_edit_button_rgb(&mut rgb);
            set_name(ui, &r, tl!("Base colour"));
            m.base_color = [rgb[0], rgb[1], rgb[2], m.base_color[3]];
            let mm = m.clone();
            let batch = crate::object_manager::material_batch(app, id, mm.clone());
            commit_edit(app, &r, |o| o.material = mm.clone(), || batch, id);
        });
        let mut m2 = obj.material.clone();
        ui.horizontal(|ui| {
            let r = drag_k(ui, "material.metallic", &mut m2.metallic, 0.01, 0.0..=1.0, tl!("Metallic"));
            let mm = m2.clone();
            let batch = crate::object_manager::material_batch(app, id, mm.clone());
            commit_edit(app, &r, |o| o.material = mm.clone(), || batch, id);
        });
        let mut m3 = obj.material.clone();
        ui.horizontal(|ui| {
            let r = drag_k(ui, "material.roughness", &mut m3.roughness, 0.01, 0.0..=1.0, tl!("Roughness"));
            let mm = m3.clone();
            let batch = crate::object_manager::material_batch(app, id, mm.clone());
            commit_edit(app, &r, |o| o.material = mm.clone(), || batch, id);
        });
        crate::material_ui::rows(app, ui, id, &obj);
        crate::displacement_ui::rows(app, ui, id, &obj);
        ui.horizontal(|ui| {
            ui.label(tl!("MaterialCraft link"));
            ui.label(RichText::new(obj.material.linked.clone().unwrap_or_else(|| tl!("none"))).color(theme::text_dim()));
            if ui.button(tl!("Link .mcmat…")).clicked()
                && let Some(p) = rfd::FileDialog::new().add_filter("MaterialCraft", &["mcmat"]).pick_file()
            {
                let mut m = obj.material.clone();
                m.linked = Some(p.display().to_string());
                app.run(Command::SetMaterial { id, material: m });
            }
        });
        if ui.button(tl!("Import MaterialX…")).clicked()
            && let Some(p) = rfd::FileDialog::new().add_filter("MaterialX", &[modelcraft_engine::formats::materialx::EXTENSION]).pick_file()
        {
            crate::assets_ui::import_materialx(app, id, &p);
        }
        if obj.material.linked.is_some() || obj.material.graph.is_some() {
            crate::material_ui::map_rows(app, ui, id, &obj);
        }
    });
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Object) {
        crate::deform_ui::properties(app, ui, id);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Rig) {
        crate::constraint_ui::properties(app, ui, id);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Tags) {
        crate::organize_ui::properties(app, ui, id);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Object) {
        crate::hair_ui::properties(app, ui, id);
        crate::links_ui::properties(app, ui, id);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::History)
        && let Some(target) = app.edit_target()
    {
        history(app, ui, target);
        crate::mesh_tools::section(app, ui);
        crate::soft_ui::section(app, ui);
    }
    if crate::properties_pages::shows(app, crate::properties_pages::Page::Object)
        && let Some((verts, tris)) = app.doc.sculpt.as_ref().map(|s| (s.mesh.vertex_count(), s.mesh.live_triangle_count()))
    {
        crate::theme::Section::new(tl!("Sculpt")).default_open(true).show(ui, |ui| {
            ui.label(crate::tlf!("{count} vertices", count = group_digits(verts)));
            ui.label(crate::tlf!("{count} triangles", count = group_digits(tris)));
            ui.horizontal_wrapped(|ui| {
                for a in [Action::MaskClear, Action::MaskInvert, Action::MaskFill] {
                    if ui.button(a.label()).clicked() {
                        app.act(&ctx, a);
                    }
                }
            });
        });
    }
}

fn history(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let ctx = ui.ctx().clone();
    let Some(obj) = app.doc.scene.get(id).cloned() else { return };
    let evaluated = app.doc.eval.evaluate(&app.doc.scene, id);
    let errors: Vec<_> = evaluated.errors.into_iter().chain(evaluated.warnings).collect();
    crate::theme::Section::new(tl!("Build History")).default_open(true).show(ui, |ui| {
        let base = match &obj.kind {
            ObjectKind::Mesh { source: Source::Primitive { primitive }, .. } => crate::tlf!("Source: {shape}", shape = primitive.kind().replace('_', " ")),
            _ => tl!("Source: stored mesh"),
        };
        ui.label(RichText::new(base).color(theme::text_dim()));
        let steps = obj.steps().to_vec();
        if steps.is_empty() {
            ui.label(RichText::new(tl!("No steps yet: edit components to build history.")).color(theme::text_dim()).small());
        }
        let mut remove = None;
        for (i, step) in steps.iter().enumerate() {
            let err = errors.iter().find(|e| e.step == i);
            ui.horizontal(|ui| {
                let mut on = step.enabled;
                let label = tl!(step.op.name());
                let r = ui.checkbox(&mut on, format!("{}. {}", i + 1, label));
                set_name(ui, &r, crate::tlf!("Step {n}: {name}", n = i + 1, name = label));
                if r.changed() {
                    app.run(Command::EnableStep { id, index: i, enabled: on });
                }
                if let Some(e) = err {
                    ui.label(RichText::new("!").strong().color(theme::readable(theme::palette().warn))).on_hover_text(&e.message);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let x = ui.small_button("x");
                    set_name(ui, &x, crate::tlf!("Remove step {n}", n = i + 1));
                    if x.clicked() {
                        remove = Some(i);
                    }
                });
            });
            step_fields(app, ui, id, i, &step.op);
        }
        if let Some(i) = remove {
            app.run(Command::RemoveStep { id, index: i });
        }
        if !steps.is_empty() && ui.button(Action::Collapse.label()).clicked() {
            app.act(&ctx, Action::Collapse);
        }
    });
}

fn step_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, i: usize, op: &StepOp) {
    let mut edited = op.clone();
    let r = ui.indent(("step", i), |ui| {
        ui.horizontal_wrapped(|ui| match &mut edited {
            StepOp::Inset { amount, .. } => Some(drag(ui, amount, 0.01, 0.0..=0.99, tl!("Amount"))),
            StepOp::Weld { distance } => Some(drag(ui, distance, 0.0001, 0.0..=1.0, tl!("Distance"))),
            StepOp::EvenRemesh { cell } => Some(drag(ui, cell, 0.001, 0.0001..=1000.0, tl!("Cell size"))),
            StepOp::CloseHoles { max_edges } => {
                ui.label(tl!("Largest hole (edges, 0 for all)"));
                let r = ui.add(egui::DragValue::new(max_edges).range(0..=1_000_000));
                set_name(ui, &r, tl!("Largest hole (edges, 0 for all)"));
                Some(r)
            }
            StepOp::Decimate { ratio, .. } => Some(drag(ui, ratio, 0.005, 0.001..=1.0, tl!("Share of triangles kept"))),
            StepOp::Subdivide { levels } => {
                ui.label(tl!("Levels"));
                let r = ui.add(egui::DragValue::new(levels).range(1..=4));
                set_name(ui, &r, tl!("Levels"));
                Some(r)
            }
            other => crate::modeling_ui::fields(ui, other),
        })
        .inner
    });
    if let Some(r) = r.inner {
        let e = edited.clone();
        commit_edit(
            app,
            &r,
            |o| {
                if let ObjectKind::Mesh { steps, .. } = &mut o.kind
                    && let Some(s) = steps.get_mut(i)
                {
                    s.op = e.clone();
                }
            },
            || Command::SetStep { id, index: i, op: edited.clone() },
            id,
        );
    }
}

/// A length field of a primitive: shown and typed in the preference's unit (`per` per metre,
/// `suffix` after the number), kept in metres.
fn drag_len(ui: &mut egui::Ui, path: &str, v: &mut f32, name: String, per: f32, suffix: &str) -> egui::Response {
    crate::key_marker::marker(ui, path, &name);
    ui.label(name.clone());
    let mut shown = *v * per;
    let r = crate::formula_field::number_unit(ui, path, &name, &mut shown, 0.01 * per, Some(0.001 * per..=1e4 * per), None, suffix);
    if r.changed() {
        *v = shown / per;
    }
    r
}

fn primitive_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, p: Primitive) {
    let mut q = p;
    // Lengths show and take the preference's unit; the scene keeps metres.
    let (per, suffix) = (app.unit.per_metre(), app.unit.suffix());
    let mut rs: Vec<egui::Response> = Vec::new();
    let int = |ui: &mut egui::Ui, v: &mut u32, max: u32, name: String| {
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(v).range(1..=max));
        set_name(ui, &r, name);
        r
    };
    ui.horizontal_wrapped(|ui| match &mut q {
        Primitive::Cube { size, segments } => {
            let mut shown = *size * per;
            let rows = vec3_row_unit(ui, &tl!("Size"), KeyPaths::Index("primitive.size"), &mut shown, 0.01 * per, suffix);
            if rows.iter().any(|r| r.changed()) {
                *size = shown / per;
            }
            rs.extend(rows);
            rs.push(int(ui, segments, 256, tl!("Segments")));
        }
        Primitive::Plane { width, depth, segments } => {
            rs.push(drag_len(ui, "primitive.width", width, tl!("Width"), per, suffix));
            rs.push(drag_len(ui, "primitive.depth", depth, tl!("Depth"), per, suffix));
            rs.push(int(ui, segments, 1024, tl!("Segments")));
        }
        Primitive::Sphere { radius, segments, rings } => {
            rs.push(drag_len(ui, "primitive.radius", radius, tl!("Radius"), per, suffix));
            rs.push(int(ui, segments, 1024, tl!("Segments")));
            rs.push(int(ui, rings, 1024, tl!("Rings")));
        }
        Primitive::RoundCube { radius, segments } => {
            rs.push(drag_len(ui, "primitive.radius", radius, tl!("Radius"), per, suffix));
            rs.push(int(ui, segments, 1024, tl!("Segments")));
        }
        Primitive::Cylinder { radius, height, sides, rings, caps } => {
            rs.push(drag_len(ui, "primitive.radius", radius, tl!("Radius"), per, suffix));
            rs.push(drag_len(ui, "primitive.height", height, tl!("Height"), per, suffix));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(int(ui, rings, 1024, tl!("Rings")));
            rs.push(ui.checkbox(caps, tl!("Caps")));
        }
        Primitive::Cone { radius, height, sides, caps } => {
            rs.push(drag_len(ui, "primitive.radius", radius, tl!("Radius"), per, suffix));
            rs.push(drag_len(ui, "primitive.height", height, tl!("Height"), per, suffix));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(ui.checkbox(caps, tl!("Caps")));
        }
        Primitive::Torus { radius, tube, segments, sides } => {
            rs.push(drag_len(ui, "primitive.radius", radius, tl!("Radius"), per, suffix));
            rs.push(drag_len(ui, "primitive.tube", tube, tl!("Tube"), per, suffix));
            rs.push(int(ui, segments, 1024, tl!("Segments")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
        }
        Primitive::Disc { radius, inner_radius, sides, rings } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
            rs.push(drag(ui, inner_radius, 0.01, 0.0..=1e4, tl!("Hole radius")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(int(ui, rings, 1024, tl!("Rings")));
        }
        Primitive::Polygon { radius, sides } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
        }
        Primitive::Tube { radius, inner_radius, height, sides, rings, caps } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
            rs.push(drag(ui, inner_radius, 0.01, 0.0..=1e4, tl!("Inner radius")));
            rs.push(drag(ui, height, 0.01, 0.001..=1e4, tl!("Height")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(int(ui, rings, 1024, tl!("Rings")));
            rs.push(ui.checkbox(caps, tl!("Caps")));
        }
        Primitive::Capsule { radius, height, sides, rings } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
            rs.push(drag(ui, height, 0.01, 0.001..=1e4, tl!("Height")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(int(ui, rings, 1024, tl!("Rings")));
        }
        Primitive::Pyramid { width, depth, height } => {
            rs.push(drag(ui, width, 0.01, 0.001..=1e4, tl!("Width")));
            rs.push(drag(ui, depth, 0.01, 0.001..=1e4, tl!("Depth")));
            rs.push(drag(ui, height, 0.01, 0.001..=1e4, tl!("Height")));
        }
        Primitive::Platonic { radius, .. } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
        }
        Primitive::Landscape { width, depth, height, segments, seed, scale, octaves } => {
            rs.push(drag(ui, width, 0.01, 0.001..=1e4, tl!("Width")));
            rs.push(drag(ui, depth, 0.01, 0.001..=1e4, tl!("Depth")));
            rs.push(drag(ui, height, 0.01, -1e4..=1e4, tl!("Height")));
            rs.push(int(ui, segments, 1024, tl!("Segments")));
            ui.label(tl!("Seed"));
            let r = ui.add(egui::DragValue::new(seed));
            set_name(ui, &r, tl!("Seed"));
            rs.push(r);
            rs.push(drag(ui, scale, 0.05, 0.01..=256.0, tl!("Feature scale")));
            rs.push(int(ui, octaves, 8, tl!("Octaves")));
        }
        Primitive::Coil { radius, tube, height, turns, segments, sides, caps } => {
            rs.push(drag(ui, radius, 0.01, 0.001..=1e4, tl!("Radius")));
            rs.push(drag(ui, tube, 0.005, 0.001..=1e4, tl!("Tube radius")));
            rs.push(drag(ui, height, 0.01, 0.001..=1e4, tl!("Height")));
            rs.push(drag(ui, turns, 0.05, 0.05..=modelcraft_engine::ops::coil::MAX_TURNS, tl!("Turns")));
            rs.push(int(ui, segments, 1024, tl!("Segments per turn")));
            rs.push(int(ui, sides, 1024, tl!("Sides")));
            rs.push(ui.checkbox(caps, tl!("Caps")));
        }
        Primitive::Plant { species, age, seed, detail, season } => {
            ui.label(tl!("Species"));
            let combo = egui::ComboBox::from_id_salt(("plant-species", id.0))
                .selected_text(actions::plant_label(*species))
                .show_ui(ui, |ui| PlantSpecies::ALL.map(|s| ui.selectable_value(species, s, actions::plant_label(s))).to_vec());
            set_name(ui, &combo.response, tl!("Species"));
            rs.extend(combo.inner.unwrap_or_default());
            rs.push(drag(ui, age, 0.5, 1.0..=MAX_PLANT_AGE, tl!("Age (years)")));
            ui.label(tl!("Seed"));
            let r = ui.add(egui::DragValue::new(seed));
            set_name(ui, &r, tl!("Seed"));
            rs.push(r);
            ui.label(tl!("Detail"));
            let r = ui.add(egui::DragValue::new(detail).range(0..=MAX_PLANT_DETAIL));
            set_name(ui, &r, tl!("Detail"));
            rs.push(r);
            rs.push(drag(ui, season, 0.01, 0.0..=1.0, tl!("Autumn colour")));
        }
    });
    if let Some(r) = rs.iter().find(|r| r.changed() || r.drag_stopped()) {
        commit_edit(
            app,
            r,
            |o| {
                if let ObjectKind::Mesh { source, .. } = &mut o.kind {
                    *source = Source::Primitive { primitive: q };
                }
            },
            || Command::SetPrimitive { id, primitive: q },
            id,
        );
    }
}

/// The undo history as a list: activating an entry undoes or redoes to just after it.
fn undo_history(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let done = app.doc.undo.labels();
    let undone = app.doc.undo.redo_labels();
    if done.is_empty() && undone.is_empty() {
        empty_state(ui, tl!("Nothing to undo yet: each change you make is listed here as a step."));
        return;
    }
    let mut target: Option<isize> = None;
    let n = done.len();
    let first = n.saturating_sub(200);
    if first > 0 {
        ui.label(RichText::new(crate::tlf!("{count} earlier steps", count = first)).color(theme::text_dim()).small());
    }
    for (i, l) in done.iter().enumerate().skip(first) {
        let r = ui.add(egui::Button::selectable(i + 1 == n, format!("{}. {}", i + 1, l)).frame_when_inactive(false));
        set_name(ui, &r, crate::tlf!("History step {n}: {name}", n = i + 1, name = l));
        if r.clicked() {
            target = Some(i as isize + 1);
        }
        history_menu(ui, &r, i as isize + 1, &mut target);
    }
    for (k, l) in undone.iter().enumerate() {
        let r = ui.add(egui::Button::selectable(false, RichText::new(format!("{}. {}", n + k + 1, l)).color(theme::text_dim())).frame_when_inactive(false));
        set_name(ui, &r, crate::tlf!("Undone step {n}: {name}", n = n + k + 1, name = l));
        if r.clicked() {
            target = Some((n + k + 1) as isize);
        }
        history_menu(ui, &r, (n + k + 1) as isize, &mut target);
    }
    if let Some(t) = target {
        let delta = t - n as isize;
        let a = if delta < 0 { Action::Undo } else { Action::Redo };
        for _ in 0..delta.unsigned_abs() {
            app.act(&ctx, a);
        }
    }
}

/// A history row's context menu: go to that step, or one step back or forward.
fn history_menu(ui: &egui::Ui, r: &egui::Response, step: isize, target: &mut Option<isize>) {
    crate::context_menu::attach(ui, r, |ui| {
        if ui.button(tl!("Go to This Step")).clicked() {
            *target = Some(step);
            ui.close();
        }
        if ui.button(tl!("Go to the Step Before")).clicked() {
            *target = Some((step - 1).max(0));
            ui.close();
        }
    });
}

/// The context menu of a button that runs `a`: run it, and put it on or take it off the Quick Bar.
pub(crate) fn action_menu(app: &mut ModelApp, ui: &egui::Ui, r: &egui::Response, a: Action) {
    crate::context_menu::attach(ui, r, |ui| {
        crate::context_menu::entry(app, ui, a);
        ui.separator();
        let on = crate::shelf::contains(app, a);
        if ui.button(if on { tl!("Remove from the Quick Bar") } else { tl!("Add to the Quick Bar") }).clicked() {
            crate::shelf::toggle(app, a);
            ui.close();
        }
    });
}

// ---------------------------------------------------------------- brushes and paint

/// What an empty panel says: one line on what to do next, wrapped to the panel.
pub(crate) fn empty_state(ui: &mut egui::Ui, text: String) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text).color(theme::text_dim())).wrap())
}

/// A collapsible section of a panel: a heading that opens and closes (open at first, and kept
/// as the user left it).
pub(crate) fn section(ui: &mut egui::Ui, salt: &'static str, title: String, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt(salt).default_open(true).show(ui, body);
}

/// A small framed list of `rows` rows (`row` draws each), striped so the rows read apart.
pub(crate) fn list(ui: &mut egui::Ui, salt: &'static str, rows: usize, mut row: impl FnMut(&mut egui::Ui, usize)) {
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::NONE.stroke(border).corner_radius(3.0).inner_margin(egui::Margin::same(2)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for i in 0..rows {
            ui.push_id((salt, i), |ui| {
                let fill = if i % 2 == 1 { ui.visuals().faint_bg_color } else { egui::Color32::TRANSPARENT };
                egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(4, 1)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    row(ui, i);
                });
            });
        }
    });
}

/// A list row that can be picked: its text, marked when it is the current one.
pub(crate) fn list_row(ui: &mut egui::Ui, current: bool, text: String) -> egui::Response {
    let w = ui.available_width();
    ui.add_sized([w, 20.0], egui::Button::selectable(current, text).frame_when_inactive(false))
}

fn brushes(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    crate::brush_tiles::grid(app, ui);
    if app.doc.sculpt.is_some() && app.brush.kind == BrushKind::Mask {
        ui.horizontal_wrapped(|ui| {
            use modelcraft_engine::MaskOp as M;
            let more = [M::Blur, M::Sharpen, M::Grow, M::Shrink, M::Hollows, M::Ridges].map(Action::MaskOp);
            for a in [Action::MaskClear, Action::MaskInvert, Action::MaskFill].into_iter().chain(more) {
                if ui.button(a.label()).clicked() {
                    app.act(&ctx, a);
                }
            }
        });
    }
    ui.add(
        egui::Label::new(
            RichText::new(tl!("Ctrl inverts, Shift smooths. Pen pressure scales strength (and size when enabled).")).color(theme::text_dim()).small(),
        )
        .wrap(),
    );
    section(ui, "sculpt-stroke", tl!("Stroke"), |ui| {
        egui::Grid::new("brush-settings").num_columns(2).show(ui, |ui| {
            ui.label(tl!("Falloff"));
            let r = egui::ComboBox::from_id_salt("falloff").selected_text(falloff_label(app.brush.falloff)).show_ui(ui, |ui| {
                for f in [Falloff::Smooth, Falloff::Sphere, Falloff::Linear, Falloff::Sharp, Falloff::Constant, Falloff::Root, Falloff::Needle] {
                    ui.selectable_value(&mut app.brush.falloff, f, falloff_label(f));
                }
            });
            set_name(ui, &r.response, tl!("Falloff"));
            ui.end_row();
            ui.label(tl!("Stamp"));
            let shown = match app.brush.stamp {
                Stamp::Picture { id, .. } => crate::sculpt_alpha_ui::picture_name(app, id),
                s => stamp_label(s),
            };
            let r = egui::ComboBox::from_id_salt("stamp").selected_text(shown).show_ui(ui, |ui| {
                for s in [Stamp::None, Stamp::Noise { scale: 6.0 }, Stamp::Rings { count: 4.0 }, Stamp::Square] {
                    ui.selectable_value(&mut app.brush.stamp, s, stamp_label(s));
                }
                for a in modelcraft_engine::sculpt::alpha::ALPHAS {
                    let s = Stamp::Image { alpha: *a, turn: 0.0 };
                    let on = matches!(app.brush.stamp, Stamp::Image { alpha, .. } if alpha == *a);
                    if ui.selectable_label(on, stamp_label(s)).clicked() {
                        app.brush.stamp = s;
                    }
                }
                crate::sculpt_alpha_ui::stamp_entries(app, ui);
            });
            set_name(ui, &r.response, tl!("Stamp"));
            ui.end_row();
        });
        crate::sculpt_ui::stroke_options(app, ui);
    });
    section(ui, "sculpt-symmetry", tl!("Symmetry"), |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.brush.symmetry.x, "X");
            ui.checkbox(&mut app.brush.symmetry.y, "Y");
            ui.checkbox(&mut app.brush.symmetry.z, "Z");
        });
        crate::sculpt_ui::radial(app, ui);
    });
    section(ui, "sculpt-presets", tl!("Presets"), |ui| crate::sculpt_ui::presets(app, ui));
    crate::sculpt_ui::layers(app, ui);
    crate::sculpt_groups_ui::panel(app, ui);
    crate::sculpt_bool_ui::section(app, ui);
}

fn falloff_label(f: Falloff) -> String {
    match f {
        Falloff::Smooth => tl!("Smooth"),
        Falloff::Sphere => tl!("Dome"),
        Falloff::Linear => tl!("Linear"),
        Falloff::Sharp => tl!("Sharp"),
        Falloff::Constant => tl!("Flat"),
        Falloff::Root => tl!("Shoulder"),
        Falloff::Needle => tl!("Needle"),
    }
}

fn stamp_label(s: Stamp) -> String {
    match s {
        Stamp::None => tl!("None"),
        Stamp::Noise { .. } => tl!("Noise"),
        Stamp::Rings { .. } => tl!("Rings"),
        Stamp::Square => tl!("Square"),
        Stamp::Image { alpha, .. } => crate::sculpt_ui::alpha_label(alpha),
        Stamp::Picture { .. } => tl!("Imported picture"),
    }
}

/// The Paint panel in sections: Colour, Brush, Paint and Fill (`paint_ui`), Materials on
/// Surface, Texture Layers and Projection.
fn paint(app: &mut ModelApp, ui: &mut egui::Ui) {
    crate::paint_ui::pane(app, ui);
    section(ui, "paint-materials", tl!("Materials on Surface"), |ui| crate::matpaint_ui::pane(app, ui));
    section(ui, "paint-textures", tl!("Texture Layers"), |ui| crate::texture_paint_ui::pane(app, ui));
    section(ui, "paint-projection", tl!("Projection"), |ui| crate::projection_paint_ui::pane(app, ui));
}

// ---------------------------------------------------------------- dialogs

#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub index: usize,
    pub opened: bool,
}

pub fn dialogs(app: &mut ModelApp, ctx: &egui::Context) {
    crate::render_view::update(app, ctx);
    crate::render_ui::show(app, ctx);
    crate::bake_ui::show(app, ctx);
    crate::node_panes::sync(app);
    crate::pose_ui::show(app, ctx);
    crate::character_ui::show(app, ctx);
    crate::motion_path_ui::show(app, ctx);
    crate::sequencer_ui::show(app, ctx);
    crate::capture_ui::show(app, ctx);
    crate::picture_viewer::show(app, ctx);
    crate::script_ui::show(app, ctx);
    crate::plugin_ui::show(app, ctx);
    save_prompt(app, ctx);
    palette(app, ctx);
    numeric(app, ctx);
    crate::modeling_ui::show(app, ctx);
    crate::cut_ui::show(app, ctx);
    crate::spline_points_ui::show(app, ctx);
    crate::retopo_ui::show(app, ctx);
    crate::sculpt_groups_ui::dialogs(app, ctx);
    rename(app, ctx);
    if app.about {
        let mut open = true;
        egui::Window::new(tl!("About ModelCraft")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
            ctx,
            |ui| {
                ui.label(RichText::new(crate::args::version()).strong());
                ui.label(tl!("Open-source 3D modeling and sculpting, built in pure Rust. Part of the ArtCraft Crafting Apps."));
                ui.label(tl!("Licensed under MIT or Apache-2.0."));
            },
        );
        app.about = open;
    }
    if app.recovery.is_some() {
        egui::Window::new(tl!("Recover unsaved work")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(tl!("ModelCraft closed before your last changes were saved. Replay them from the journal?"));
            ui.horizontal(|ui| {
                if ui.button(tl!("Recover")).clicked() {
                    app.recover(true);
                }
                if ui.button(tl!("Discard")).clicked() {
                    app.recover(false);
                }
            });
        });
    }
}

/// "Save changes?" before New, Open or Quit. Save is focused, so Enter saves and Esc cancels.
fn save_prompt(app: &mut ModelApp, ctx: &egui::Context) {
    if app.pending.is_none() {
        return;
    }
    let mut answer: Option<Option<bool>> = None;
    let name = app.doc.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tl!("Untitled"));
    egui::Window::new(tl!("Save changes?")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.label(crate::tlf!("{file} has changes that are not saved.", file = name));
        ui.label(RichText::new(tl!("The crash journal keeps them until you choose.")).color(theme::text_dim()).small());
        ui.horizontal(|ui| {
            let save = ui.button(tl!("Save"));
            if !ui.memory(|m| m.focused().is_some()) {
                save.request_focus();
            }
            if save.clicked() {
                answer = Some(Some(true));
            }
            if ui.button(tl!("Don't Save")).clicked() {
                answer = Some(Some(false));
            }
            if ui.button(tl!("Cancel")).clicked() {
                answer = Some(None);
            }
        });
    });
    if let Some(a) = answer {
        app.answer_pending(a);
    }
}

fn palette(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut p) = app.palette.take() else { return };
    let q = p.query.to_lowercase();
    let matches: Vec<(Action, String)> =
        actions::all().into_iter().filter(|a| q.is_empty() || a.label().to_lowercase().contains(&q)).map(|a| (a, a.shortcut_text(app))).collect();
    let mut run = None;
    let mut keep = true;
    egui::Window::new(tl!("Command Palette")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, [0.0, 80.0]).default_width(420.0).show(
        ctx,
        |ui| {
            let edit = ui.add(egui::TextEdit::singleline(&mut p.query).hint_text(tl!("Type a command…")).desired_width(400.0));
            set_name(ui, &edit, tl!("Command search"));
            if !p.opened {
                edit.request_focus();
                p.opened = true;
            }
            let (up, down, enter, esc) = ui.input(|i| {
                (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape))
            });
            if edit.changed() {
                p.index = 0;
            }
            if down {
                p.index = (p.index + 1).min(matches.len().saturating_sub(1));
            }
            if up {
                p.index = p.index.saturating_sub(1);
            }
            if enter {
                run = matches.get(p.index).map(|m| m.0);
            }
            if esc {
                keep = false;
            }
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (i, (a, keys)) in matches.iter().enumerate().take(200) {
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::Button::selectable(i == p.index, a.label()));
                        if i == p.index {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            run = Some(*a);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(keys.as_str()).color(theme::text_dim()).small());
                        });
                    });
                }
            });
        },
    );
    if let Some(a) = run {
        app.act(ctx, a);
        return;
    }
    if keep {
        app.palette = Some(p);
    }
}

fn numeric(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut n) = app.numeric else { return };
    let mut open = true;
    let mut apply = false;
    let target = if app.mode != SelectMode::Object && !app.components.is_empty() {
        tl!("selected components")
    } else {
        app.active().and_then(|id| app.doc.scene.get(id)).map(|o| o.name.clone()).unwrap_or_else(|| tl!("nothing"))
    };
    egui::Window::new(tl!("Transform by Numbers")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            ui.label(crate::tlf!("Applies to: {target}", target = target));
            let first = vec3_row(ui, &tl!("Move"), &mut n.translate, 0.01);
            vec3_row(ui, &tl!("Rotate"), &mut n.rotate_deg, 0.5);
            vec3_row(ui, &tl!("Scale"), &mut n.scale, 0.01);
            if app.numeric.is_some_and(|o| o.translate == Vec3::ZERO && o.rotate_deg == Vec3::ZERO && o.scale == Vec3::ONE)
                && !ui.memory(|m| m.focused().is_some())
                && let Some(r) = first.first()
            {
                r.request_focus();
            }
            ui.horizontal(|ui| {
                if ui.button(tl!("Apply")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
            });
        },
    );
    if apply {
        app.apply_numeric(n);
        app.numeric = None;
        return;
    }
    app.numeric = if open { Some(n) } else { None };
}

fn rename(app: &mut ModelApp, ctx: &egui::Context) {
    // While the Scene panel shows, the name is edited in the object's row (`object_manager`);
    // this window is for workspaces without one.
    if app.objects.tree_pass + 1 >= ctx.cumulative_pass_nr() {
        return;
    }
    let Some((id, mut name)) = app.rename.take() else { return };
    let mut open = true;
    let mut done = false;
    egui::Window::new(tl!("Rename")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut name));
        set_name(ui, &r, tl!("New name"));
        if !r.has_focus() && !r.lost_focus() {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            done = true;
        }
        if ui.button(tl!("Rename")).clicked() {
            done = true;
        }
    });
    if done {
        app.run(Command::Rename { id, name });
    } else if open {
        app.rename = Some((id, name));
    }
}
