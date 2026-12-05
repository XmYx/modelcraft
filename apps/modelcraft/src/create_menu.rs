//! The grouped Create menu, the optional icon palettes and the action strips of the UV, Animate and
//! Groom workspaces.
//!
//! The Create menu has one submenu per kind of thing (primitives, generators, clones, deformers,
//! fields, rig, simulation); lights and cameras will join when those objects exist. The icon
//! palettes (View ▸ Icon Palettes, off by default) put the same groups, as fold-outs of icon
//! buttons, in a column on the right (the modes and tools are on the tool rail). The icons are
//! drawn with the painter, so there are no asset files; every button has a translated name and
//! the same action as its menu entry.

use egui::{Align2, Color32, FontId, Painter, Rect, Sense, Stroke, vec2};

use crate::actions::{ARRAYS, Action, CLONERS, DEFORMERS, FIELDS, MODIFIERS, PRIMITIVES};
use crate::app::{ModelApp, Workspace};
use crate::glyphs::Glyph;
use crate::theme;
use modelcraft_engine::scene::TagKind;

/// One group of create commands.
pub struct Group {
    pub name: String,
    pub items: Vec<Action>,
}

/// The create commands by group, in menu order.
pub fn groups() -> Vec<Group> {
    use crate::rig_ui::RigAction;
    use crate::sim_ui::SimAction;
    let mut generators = vec![Action::AddCage];
    generators.extend(ARRAYS.iter().map(|a| Action::AddArray(a)));
    generators.push(Action::AddSymmetry);
    generators.extend(modelcraft_engine::scene::generator::KINDS.iter().map(|g| Action::AddGenerator(g)));
    generators.push(Action::Proc(crate::proc_ui::ProcAction::SplitPieces));
    generators.push(Action::AddGroup);
    let mut clones: Vec<Action> = CLONERS.iter().map(|c| Action::AddCloner(c)).collect();
    clones.extend(MODIFIERS.iter().map(|m| Action::AddCloneModifier(m)));
    clones.extend(
        [
            crate::proc_ui::ProcAction::TracePaths,
            crate::proc_ui::ProcAction::ConnectClones,
            crate::proc_ui::ProcAction::PickClones,
            crate::proc_ui::ProcAction::SimulateClones,
        ]
        .map(Action::Proc),
    );
    vec![
        Group { name: tl!("Primitives"), items: PRIMITIVES.iter().map(|p| Action::AddPrimitive(p)).collect() },
        Group { name: tl!("Generators"), items: generators },
        Group { name: tl!("Clones"), items: clones },
        Group {
            name: tl!("Deformers"),
            items: DEFORMERS
                .iter()
                .map(|d| Action::AddDeformer(d))
                .chain(
                    [
                        crate::proc_ui::ProcAction::BindWrap,
                        crate::proc_ui::ProcAction::BindWire,
                        crate::proc_ui::ProcAction::PaintDeformerWeights,
                        crate::proc_ui::ProcAction::EditLatticePoints,
                    ]
                    .map(Action::Proc),
                )
                .collect(),
        },
        Group { name: tl!("Fields"), items: FIELDS.iter().map(|f| Action::AddField(f)).collect() },
        Group { name: tl!("Volumes"), items: crate::volume_ui::ALL.map(Action::Volume).to_vec() },
        Group {
            name: tl!("Lights and cameras"),
            items: crate::stage_ui::StageAction::ALL.iter().take(8).copied().map(Action::Stage).chain([Action::ReferenceImage]).collect(),
        },
        Group {
            name: tl!("Rig"),
            items: [
                RigAction::AddJoint,
                RigAction::AddIk,
                RigAction::AddBiped,
                RigAction::AddQuadruped,
                RigAction::AddBlendShape,
                RigAction::AddLattice,
                RigAction::AddCluster,
            ]
            .map(Action::Rig)
            .to_vec(),
        },
        Group { name: tl!("Materials"), items: crate::matgraph_ui::MatAction::ALL.map(Action::Material).to_vec() },
        Group {
            name: tl!("Tags"),
            items: [
                crate::organize_ui::Op::AddTag(TagKind::Display),
                crate::organize_ui::Op::AddTag(TagKind::Render),
                crate::organize_ui::Op::ToggleProtection,
                crate::organize_ui::Op::AddTag(TagKind::LookAt),
                crate::organize_ui::Op::AddTag(TagKind::Smoothing),
            ]
            .map(Action::Organize)
            .to_vec(),
        },
        Group {
            name: tl!("Simulation"),
            items: [SimAction::AddRigidBody, SimAction::AddCollider, SimAction::AddCloth, SimAction::AddParticles].map(Action::Sim).to_vec(),
        },
    ]
}

/// The Create menu: a submenu per group.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Create"), |ui| {
        for g in groups() {
            ui.menu_button(g.name, |ui| {
                for a in g.items {
                    crate::panels::action_button(app, ui, a);
                }
            });
        }
    });
}

/// The actions the UV, Animate and Groom workspaces keep at hand under the toolbar.
pub fn workspace_actions(ws: Workspace) -> Vec<Action> {
    use crate::anim_ui::AnimAction;
    use crate::hair_ui::HairAction;
    use crate::uv_ui::UvAction;
    match ws {
        Workspace::Uv => {
            [UvAction::Editor, UvAction::MarkSeam, UvAction::ClearSeam, UvAction::Unwrap, UvAction::Relax, UvAction::Pack].map(Action::Uv).to_vec()
        }
        // Playback, keying and the panel's toggle are on the transport under the view; the strip
        // keeps the animation tools that have no button there.
        Workspace::Animate => [
            AnimAction::MotionPaths,
            AnimAction::Ghosts,
            AnimAction::EditMotionPath,
            AnimAction::PoseLibrary,
            AnimAction::CapturePreview,
            AnimAction::CameraSequencer,
            AnimAction::MakeClip,
        ]
        .map(Action::Anim)
        .to_vec(),
        Workspace::Groom => [HairAction::Add, HairAction::ToggleGroom, HairAction::Regrow, HairAction::Bake].map(Action::Hair).to_vec(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- icon palettes

const BUTTON: f32 = 28.0;

/// Room kept beside the palette's headings for its scroll bar.
const SCROLL_ROOM: f32 = 12.0;

/// Draw the Create fold-outs on the right when the icon palettes are on. The modes and tools that
/// were the left column are on the tool rail now (`crate::tool_rail`).
pub fn palettes(app: &mut ModelApp, ui: &mut egui::Ui) {
    if !app.icon_palettes || !app.workspace.models() {
        return;
    }
    let frame = egui::Frame::NONE.fill(theme::panel_deep()).inner_margin(egui::Margin::symmetric(4, 6));
    // As wide as its longest heading needs. A heading wider than the panel ("Lights and cameras")
    // overflowed it; a right-hand panel whose content overflows takes less room from its
    // neighbours than it is drawn in, so the dock reached over the palette's first column and
    // those buttons did not answer the mouse.
    let heading = groups().iter().map(|g| theme::Section::title_width(ui, &g.name)).fold(0.0, f32::max);
    let chrome = ui.spacing().indent + 2.0 * ui.spacing().button_padding.x + SCROLL_ROOM + 8.0;
    let width = (BUTTON * 3.0 + 40.0).max((heading + chrome).ceil());
    egui::Panel::right("create-palette").resizable(false).exact_size(width).frame(frame).show(ui, |ui| create_column(app, ui));
}

fn create_column(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    egui::ScrollArea::vertical().id_salt("create-palette-scroll").show(ui, |ui| {
        for (n, g) in groups().into_iter().enumerate() {
            crate::theme::Section::new(g.name).id_salt(("create-group", n)).default_open(n == 0).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    for a in g.items {
                        let name = a.label();
                        let kind = icon_of(a);
                        if icon_button(ui, name.clone(), |p, r, c| match &kind {
                            Icon::Shape(s) => crate::glyphs::draw(p, r, c, *s),
                            Icon::Letter(l) => letter(p, r, c, l),
                        })
                        .clicked()
                        {
                            app.act(&ctx, a);
                        }
                    }
                });
            });
        }
    });
}

/// A square icon button that runs a command.
fn icon_button(ui: &mut egui::Ui, name: String, draw: impl FnOnce(&Painter, Rect, Color32)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let lit = resp.hovered() || resp.has_focus();
    let bg = if lit { theme::widget_hover() } else { theme::widget() };
    let p = ui.painter();
    p.rect_filled(rect, 4.0, bg);
    if resp.has_focus() {
        p.rect_stroke(rect, 4.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
    }
    draw(p, rect.shrink(6.0), if lit { theme::text() } else { theme::text_dim() });
    resp.on_hover_text(name)
}

enum Icon {
    Shape(Glyph),
    Letter(String),
}

fn icon_of(a: Action) -> Icon {
    match a {
        Action::AddPrimitive(kind) => match kind {
            "cube" => Icon::Shape(Glyph::Cube),
            "sphere" => Icon::Shape(Glyph::Sphere),
            "cylinder" => Icon::Shape(Glyph::Cylinder),
            "cone" => Icon::Shape(Glyph::Cone),
            "plane" => Icon::Shape(Glyph::Plane),
            "torus" => Icon::Shape(Glyph::Torus),
            other => Icon::Letter(other.chars().next().unwrap_or('?').to_uppercase().to_string()),
        },
        other => Icon::Letter(other.label().trim_start_matches("Add ").chars().next().unwrap_or('?').to_uppercase().to_string()),
    }
}

fn letter(p: &Painter, r: Rect, c: Color32, text: &str) {
    p.text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), c);
}
