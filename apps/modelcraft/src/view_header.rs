//! The slim icon header of each view, and an optional statistics overlay with a grid-spacing
//! readout.
//!
//! Left to right: the view's name (a menu of the side to look from, the cameras and the saved
//! views), five shading toggles, the Look menu and the Overlays popover; at the right end Orbit,
//! Pan and Zoom (drag on them, or focus one and use the arrow keys), Frame, the
//! perspective/orthographic toggle, Show This View Alone (Back to Four Views when alone) and More.
//! A narrow view drops the navigation buttons first, then Look, then folds the shading toggles
//! into one menu; the name and Overlays stay.
//!
//! Every setting here belongs to its own view ([`ViewOptions`] lives in [`View`]); a view that has
//! not been changed follows the app-wide setting (View menu, Organize ▸ Display Mode, Preferences),
//! so a header only ever changes the view it is in. Each control's name starts with what it is and
//! says which view it belongs to. The same settings are commands for the active view
//! ([`ViewCmd`]), in the palette and the View menu.

use craft_ui::contract::{Props as _, Show as _};
use craft_ui::primitives::IconSpec;
use egui::{FontId, Id, Rect, Sense, Ui, UiBuilder, vec2};
use modelcraft_engine::scene::{DisplayMode, ObjectId};
use modelcraft_render::{Projection, ViewPreset};

use crate::app::ModelApp;
use crate::glyphs::Glyph;
use crate::theme;

/// Height of the header strip.
pub const HEADER_H: f32 = 22.0;

/// Most camera objects a view's Camera menu lists.
const MAX_CAMERAS_LISTED: usize = 64;

/// Most objects the statistics add up when nothing is selected.
const MAX_STAT_OBJECTS: usize = 4000;

/// What one view overrides. `None` follows the app-wide setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewOptions {
    pub display: Option<DisplayMode>,
    pub grid: Option<bool>,
    pub axes: Option<bool>,
    pub patches: Option<bool>,
    /// Show the statistics overlay.
    pub stats: bool,
    /// Draw the render frame; `None` draws it while the view looks through a camera.
    pub safe_frames: Option<bool>,
    /// How surfaces are shaded: the studio light on object colours or a fixed look.
    pub look: modelcraft_render::gpu::Look,
    /// What the Filter menu leaves out of this view (bits of [`Part`]).
    pub hidden: u8,
    /// Draw the selected meshes' point normals.
    pub point_normals: bool,
    /// Draw the selected meshes' polygon normals.
    pub polygon_normals: bool,
    /// The normals' length in metres; `None` is [`crate::view_helpers::DEFAULT_NORMAL_LENGTH`].
    pub normal_length: Option<f32>,
    /// Mark every object's origin, not only the selected ones'.
    pub origins: bool,
}

pub fn look_label(l: modelcraft_render::gpu::Look) -> String {
    use modelcraft_render::gpu::Look;
    match l {
        Look::Studio => tl!("Studio Light"),
        Look::Clay => tl!("Clay"),
        Look::Wax => tl!("Red Wax"),
        Look::Chrome => tl!("Chrome"),
        Look::Toon => tl!("Toon"),
        Look::Normals => tl!("Normal Colours"),
    }
}

/// The kinds of thing a view's Filter menu shows or hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Geometry,
    Splines,
    LightsAndCameras,
    Bones,
    MotionPaths,
    HairGuides,
    Wireframes,
}

pub const PARTS: [Part; 7] = [Part::Geometry, Part::Splines, Part::LightsAndCameras, Part::Bones, Part::MotionPaths, Part::HairGuides, Part::Wireframes];

impl Part {
    pub fn label(self) -> String {
        match self {
            Part::Geometry => tl!("Meshes, generators and clones"),
            Part::Splines => tl!("Splines"),
            Part::LightsAndCameras => tl!("Lights and cameras"),
            Part::Bones => tl!("Bones"),
            Part::MotionPaths => tl!("Motion paths"),
            Part::HairGuides => tl!("Hair guides"),
            Part::Wireframes => tl!("Wireframes and cages"),
        }
    }
    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// Whether view `i` shows this kind of thing.
pub fn shows(app: &ModelApp, i: usize, p: Part) -> bool {
    app.views.get(i).is_none_or(|v| v.options.hidden & p.bit() == 0)
}

pub fn display_of(app: &ModelApp, i: usize) -> DisplayMode {
    app.views.get(i).and_then(|v| v.options.display).unwrap_or(app.display_mode)
}
pub fn grid_of(app: &ModelApp, i: usize) -> bool {
    app.views.get(i).and_then(|v| v.options.grid).unwrap_or(app.show_grid)
}
pub fn axes_of(app: &ModelApp, i: usize) -> bool {
    app.views.get(i).and_then(|v| v.options.axes).unwrap_or(app.show_axes)
}
pub fn patches_of(app: &ModelApp, i: usize) -> bool {
    app.views.get(i).and_then(|v| v.options.patches).unwrap_or(app.show_patches)
}

/// The lines of the statistics overlay for view `i`.
pub fn stats_lines(app: &mut ModelApp, i: usize) -> Vec<String> {
    let mut out = Vec::new();
    let selected = app.active();
    let (name, points, polygons) = match selected {
        Some(id) => {
            let e = app.doc.eval.evaluate(&app.doc.scene, id);
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            (name, e.mesh.vertex_count(), e.mesh.face_count())
        }
        None => {
            let ids: Vec<_> = app.doc.scene.objects().iter().map(|o| o.id).filter(|id| !app.doc.scene.is_cage_input(*id)).take(MAX_STAT_OBJECTS).collect();
            let n = ids.len();
            let (mut v, mut f) = (0, 0);
            for id in ids {
                let e = app.doc.eval.evaluate(&app.doc.scene, id);
                v += e.mesh.vertex_count();
                f += e.mesh.face_count();
            }
            (crate::tlf!("{count} objects", count = n), v, f)
        }
    };
    out.push(name);
    out.push(crate::tlf!("{count} points", count = crate::panels::group_digits(points)));
    out.push(crate::tlf!("{count} polygons", count = crate::panels::group_digits(polygons)));
    if let Some(id) = selected
        && let Some(layer) = app.doc.sculpt_layer(id)
    {
        out.push(crate::tlf!("Detail level {level}", level = layer.level));
    }
    // A mesh holds a position and about a dozen bytes of connectivity per point and polygon corner.
    let bytes = points * 12 + polygons * 4 * 12;
    out.push(crate::tlf!("About {size} of mesh data", size = size_text(bytes)));
    if grid_of(app, i) {
        let per = app.unit.per_metre();
        out.push(crate::tlf!("Grid spacing {value}{unit}", value = number_text(app.views[i].grid_step * per), unit = app.unit.suffix()));
    }
    out
}

fn number_text(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".into() } else { s.to_string() }
}

fn size_text(bytes: usize) -> String {
    match bytes {
        b if b >= 10 << 20 => crate::tlf!("{n} MB", n = b >> 20),
        b if b >= 10 << 10 => crate::tlf!("{n} KB", n = b >> 10),
        b => crate::tlf!("{n} bytes", n = b),
    }
}

/// Draw the statistics overlay when the view shows it. The text is one node in the accessibility
/// tree with a polite live region, so it is read out when it changes and not on every frame.
/// The view-transform readout of view `i`: how it projects, where its eye is and which camera it
/// looks through. Not a live region: it changes with every orbit.
pub fn view_lines(app: &ModelApp, i: usize) -> Vec<String> {
    let Some(v) = app.views.get(i) else { return Vec::new() };
    let cam = v.camera;
    let projection = match cam.projection {
        modelcraft_render::Projection::Perspective => {
            crate::tlf!("Perspective, {angle}° vertical angle", angle = format!("{:.0}", cam.fov_y.to_degrees()))
        }
        modelcraft_render::Projection::Orthographic => tl!("Orthographic"),
    };
    let per = app.unit.per_metre();
    let e = cam.eye() * per;
    let mut out = vec![
        projection,
        crate::tlf!("Eye {x}, {y}, {z}{unit}", x = number_text(e.x), y = number_text(e.y), z = number_text(e.z), unit = app.unit.suffix()),
        crate::tlf!("Turn {yaw}°, tilt {pitch}°", yaw = format!("{:.0}", cam.yaw.to_degrees()), pitch = format!("{:.0}", cam.pitch.to_degrees())),
    ];
    if let Some(id) = app.stage.looking_through(i)
        && let Some(o) = app.doc.scene.get(id)
    {
        out.push(crate::tlf!("Looking through {camera}", camera = o.name));
    }
    out
}

pub fn stats_overlay(app: &mut ModelApp, ui: &mut Ui, i: usize, rect: Rect) {
    if !app.views.get(i).is_some_and(|v| v.options.stats) {
        return;
    }
    let lines = stats_lines(app, i);
    let text = lines.join("\n");
    let view_text = view_lines(app, i).join("\n");
    view_readout(ui, i, rect, &view_text);
    let font = FontId::monospace(11.0);
    let origin = rect.min + vec2(8.0, HEADER_H + 4.0);
    let galley = ui.painter().layout(text.clone(), font, theme::text(), 260.0);
    let area = Rect::from_min_size(origin, galley.size()).expand2(vec2(6.0, 3.0));
    let p = ui.painter_at(rect);
    p.rect_filled(area, 3.0, theme::chrome());
    p.galley(origin, galley, theme::text());
    let resp = ui.interact(area, Id::unique(("view-statistics", i)), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

/// The view readout at the top right of the view, under the header.
fn view_readout(ui: &mut Ui, i: usize, rect: Rect, text: &str) {
    let font = FontId::monospace(11.0);
    let galley = ui.painter().layout(text.to_string(), font, theme::text(), 260.0);
    let origin = rect.right_top() + vec2(-8.0 - galley.size().x, HEADER_H + 4.0);
    let area = Rect::from_min_size(origin, galley.size()).expand2(vec2(6.0, 3.0));
    let p = ui.painter_at(rect);
    p.rect_filled(area, 3.0, theme::chrome());
    p.galley(origin, galley, theme::text());
    let resp = ui.interact(area, Id::unique(("view-readout", i)), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

// ---------------------------------------------------------------- names

/// The name of a view preset.
pub fn preset_label(p: ViewPreset) -> String {
    match p {
        ViewPreset::Perspective => tl!("Perspective"),
        ViewPreset::Front => tl!("Front"),
        ViewPreset::Right => tl!("Right"),
        ViewPreset::Top => tl!("Top"),
        ViewPreset::Back => tl!("Back"),
        ViewPreset::Left => tl!("Left"),
        ViewPreset::Bottom => tl!("Bottom"),
    }
}

/// The name view `i` goes by: its side, or "Orthographic" for a free view without perspective.
pub fn view_name(app: &ModelApp, i: usize) -> String {
    let Some(v) = app.views.get(i) else { return String::new() };
    if v.preset == ViewPreset::Perspective && v.camera.projection == Projection::Orthographic { tl!("Orthographic") } else { preset_label(v.preset) }
}

/// The five shading modes a view can show, in the header's order.
pub const SHADES: [DisplayMode; 5] = [DisplayMode::Smooth, DisplayMode::Flat, DisplayMode::Wireframe, DisplayMode::SeeThrough, DisplayMode::BoundingBox];

/// The short name of a shading mode, as its header toggle shows it.
pub fn shade_label(m: DisplayMode) -> String {
    match m {
        DisplayMode::Smooth => tl!("Smooth"),
        DisplayMode::Flat => tl!("Flat"),
        DisplayMode::Wireframe => tl!("Wireframe"),
        DisplayMode::SeeThrough => tl!("See-Through"),
        DisplayMode::BoundingBox => tl!("Bounding Box"),
        DisplayMode::Auto => tl!("Follow the Scene Shading"),
    }
}

fn shade_glyph(m: DisplayMode) -> Glyph {
    match m {
        DisplayMode::Flat => Glyph::Flat,
        DisplayMode::Wireframe => Glyph::Wireframe,
        DisplayMode::SeeThrough => Glyph::SeeThrough,
        DisplayMode::BoundingBox => Glyph::BoundingBox,
        DisplayMode::Smooth | DisplayMode::Auto => Glyph::Smooth,
    }
}

// ---------------------------------------------------------------- overlays and commands

/// What a view draws over its shading: each a checkbox of the Overlays popover and a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Grid,
    AxisTriad,
    Statistics,
    SafeFrames,
    /// App-wide: the wireframe drawn over selected objects.
    WireOnSelection,
    Patches,
    PointNormals,
    PolygonNormals,
    Origins,
}

impl Overlay {
    pub const ALL: [Overlay; 9] = [
        Overlay::Grid,
        Overlay::AxisTriad,
        Overlay::Statistics,
        Overlay::SafeFrames,
        Overlay::WireOnSelection,
        Overlay::PointNormals,
        Overlay::PolygonNormals,
        Overlay::Origins,
        Overlay::Patches,
    ];

    pub fn label(self) -> String {
        match self {
            Overlay::Grid => tl!("Grid"),
            Overlay::AxisTriad => tl!("Axis Triad"),
            Overlay::Statistics => tl!("Statistics"),
            Overlay::SafeFrames => tl!("Safe Frames"),
            Overlay::WireOnSelection => tl!("Wireframe on Selection"),
            Overlay::Patches => tl!("Patches"),
            Overlay::PointNormals => tl!("Point Normals"),
            Overlay::PolygonNormals => tl!("Polygon Normals"),
            Overlay::Origins => tl!("Object Origins"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Overlay::Grid => "grid",
            Overlay::AxisTriad => "axis_triad",
            Overlay::Statistics => "statistics",
            Overlay::SafeFrames => "safe_frames",
            Overlay::WireOnSelection => "wire_on_selection",
            Overlay::Patches => "patches",
            Overlay::PointNormals => "point_normals",
            Overlay::PolygonNormals => "polygon_normals",
            Overlay::Origins => "origins",
        }
    }

    /// Whether view `i` draws it.
    pub fn is_on(self, app: &ModelApp, i: usize) -> bool {
        match self {
            Overlay::Grid => grid_of(app, i),
            Overlay::AxisTriad => axes_of(app, i),
            Overlay::Statistics => app.views.get(i).is_some_and(|v| v.options.stats),
            Overlay::SafeFrames => crate::view_extras::safe_frames_of(app, i),
            Overlay::WireOnSelection => app.show_wire,
            Overlay::Patches => patches_of(app, i),
            Overlay::PointNormals => app.views.get(i).is_some_and(|v| v.options.point_normals),
            Overlay::PolygonNormals => app.views.get(i).is_some_and(|v| v.options.polygon_normals),
            Overlay::Origins => app.views.get(i).is_some_and(|v| v.options.origins),
        }
    }

    /// Turn it on or off in view `i` (everywhere for Wireframe on Selection).
    pub fn set(self, app: &mut ModelApp, i: usize, on: bool) {
        if i >= app.views.len() {
            return;
        }
        let o = &mut app.views[i].options;
        match self {
            Overlay::Grid => o.grid = Some(on),
            Overlay::AxisTriad => o.axes = Some(on),
            Overlay::Statistics => o.stats = on,
            Overlay::SafeFrames => o.safe_frames = Some(on),
            Overlay::WireOnSelection => app.show_wire = on,
            Overlay::Patches => o.patches = Some(on),
            Overlay::PointNormals => o.point_normals = on,
            Overlay::PolygonNormals => o.polygon_normals = on,
            Overlay::Origins => o.origins = on,
        }
    }
}

/// The view settings as commands for the active view: the palette, the View menu and keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewCmd {
    /// Shade the view this way; again, back to the scene's shading.
    Shade(DisplayMode),
    FollowShading,
    ToggleProjection,
    Overlay(Overlay),
}

impl ViewCmd {
    pub fn all() -> Vec<ViewCmd> {
        let mut v: Vec<ViewCmd> = SHADES.iter().map(|m| ViewCmd::Shade(*m)).collect();
        v.extend([ViewCmd::FollowShading, ViewCmd::ToggleProjection]);
        v.extend(Overlay::ALL.iter().map(|o| ViewCmd::Overlay(*o)));
        v
    }

    pub fn label(self) -> String {
        match self {
            ViewCmd::Shade(DisplayMode::Smooth) => tl!("Smooth Shading"),
            ViewCmd::Shade(DisplayMode::Flat) => tl!("Flat Shading"),
            ViewCmd::Shade(DisplayMode::Wireframe) => tl!("Wireframe Shading"),
            ViewCmd::Shade(DisplayMode::SeeThrough) => tl!("See-Through Shading"),
            ViewCmd::Shade(DisplayMode::BoundingBox) => tl!("Bounding Box Shading"),
            ViewCmd::Shade(DisplayMode::Auto) | ViewCmd::FollowShading => tl!("Follow the Scene Shading"),
            ViewCmd::ToggleProjection => tl!("Toggle Projection"),
            ViewCmd::Overlay(o) => crate::tlf!("Show {overlay}", overlay = o.label()),
        }
    }

    pub fn id(self) -> String {
        match self {
            ViewCmd::Shade(m) => format!("view.shade_{}", shade_key(m)),
            ViewCmd::FollowShading => "view.shade_follow".into(),
            ViewCmd::ToggleProjection => "view.toggle_projection".into(),
            ViewCmd::Overlay(o) => format!("view.overlay_{}", o.key()),
        }
    }

    pub fn default_binding(self) -> Option<&'static str> {
        Some(match self {
            // Function keys: Alt with a digit (as the view presets use) did not reach these
            // commands in the app's tests.
            ViewCmd::ToggleProjection => "F5",
            ViewCmd::Shade(DisplayMode::Smooth) => "Shift+F1",
            ViewCmd::Shade(DisplayMode::Flat) => "Shift+F2",
            ViewCmd::Shade(DisplayMode::Wireframe) => "Shift+F3",
            ViewCmd::Shade(DisplayMode::SeeThrough) => "Shift+F4",
            ViewCmd::Shade(DisplayMode::BoundingBox) => "Shift+F5",
            _ => return None,
        })
    }
}

fn shade_key(m: DisplayMode) -> &'static str {
    match m {
        DisplayMode::Smooth => "smooth",
        DisplayMode::Flat => "flat",
        DisplayMode::Wireframe => "wireframe",
        DisplayMode::SeeThrough => "see_through",
        DisplayMode::BoundingBox => "bounding_box",
        DisplayMode::Auto => "auto",
    }
}

/// View ▸ Active View: the view commands, for the active view.
pub fn menu(app: &mut ModelApp, ui: &mut Ui) {
    ui.menu_button(tl!("Active View"), |ui| {
        for (n, c) in ViewCmd::all().into_iter().enumerate() {
            if n == SHADES.len() + 2 {
                ui.separator();
            }
            crate::panels::action_button(app, ui, crate::actions::Action::ViewSetting(c));
        }
    });
}

/// Run a view command on the active view.
pub fn run(app: &mut ModelApp, cmd: ViewCmd) {
    let i = app.active_view.min(app.views.len().saturating_sub(1));
    match cmd {
        ViewCmd::Shade(m) => toggle_shade(app, i, m),
        ViewCmd::FollowShading => {
            app.views[i].options.display = None;
            app.status = tl!("The view follows the scene's shading");
        }
        ViewCmd::ToggleProjection => toggle_projection(app, i),
        ViewCmd::Overlay(o) => {
            let on = !o.is_on(app, i);
            o.set(app, i, on);
            app.status = if on { crate::tlf!("{overlay} shown", overlay = o.label()) } else { crate::tlf!("{overlay} hidden", overlay = o.label()) };
        }
    }
}

/// Shade view `i` as `m`; when it already is, go back to the scene's shading.
pub fn toggle_shade(app: &mut ModelApp, i: usize, m: DisplayMode) {
    let Some(v) = app.views.get_mut(i) else { return };
    if v.options.display == Some(m) {
        v.options.display = None;
        app.status = tl!("The view follows the scene's shading");
    } else {
        v.options.display = Some(m);
        app.status = crate::tlf!("{mode} shading", mode = shade_label(m));
    }
}

/// Switch view `i` between perspective and orthographic, keeping what it frames: the orthographic
/// view is as high at the target as the perspective one. A flat side view that turns perspective
/// becomes the free Perspective view.
pub fn toggle_projection(app: &mut ModelApp, i: usize) {
    let Some(v) = app.views.get_mut(i) else { return };
    v.camera.projection = match v.camera.projection {
        Projection::Perspective => Projection::Orthographic,
        Projection::Orthographic => {
            v.preset = ViewPreset::Perspective;
            Projection::Perspective
        }
    };
    app.status = match app.views[i].camera.projection {
        Projection::Perspective => tl!("Perspective projection"),
        Projection::Orthographic => tl!("Orthographic projection"),
    };
}

// ---------------------------------------------------------------- the header

/// Side of a header button.
const BUTTON: f32 = 20.0;

/// What a header of a given width shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    pub nav: bool,
    pub look: bool,
    pub shading_buttons: bool,
}

impl Fit {
    /// The parts a header `width` wide shows when the view's name takes `name`: the navigation
    /// buttons go first, then Look, then the shading toggles fold into one menu.
    pub(crate) fn of(width: f32, name: f32) -> Fit {
        let step = BUTTON + 2.0;
        // Name, Overlays, Frame, projection, alone, More and the gaps around three rules.
        let base = name + step * 5.0 + 24.0;
        let full_shading = step * 5.0;
        let mut fit = Fit { nav: true, look: true, shading_buttons: true };
        let need =
            |f: &Fit| base + if f.shading_buttons { full_shading } else { step } + if f.look { step } else { 0.0 } + if f.nav { step * 3.0 } else { 0.0 };
        for drop in 0..3 {
            if need(&fit) <= width {
                break;
            }
            match drop {
                0 => fit.nav = false,
                1 => fit.look = false,
                _ => fit.shading_buttons = false,
            }
        }
        fit
    }
}

fn svg(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new(name))
}

/// An icon button of a header: `name` is its accessible name, `tip` its tooltip.
fn icon(ui: &mut Ui, salt: (usize, &'static str), spec: IconSpec<'static>, name: String, tip: String, selected: bool) -> craft_ui::buttons::ButtonOutput {
    craft_ui::buttons::IconButton::new(spec)
        .label(name)
        .tooltip(tip)
        .selected(selected)
        .size(craft_theme::ControlSize::Sm)
        .id_salt(("view-header", salt.0, salt.1))
        .show(ui)
}

/// An icon button of a header that opens a menu or a popover.
fn icon_menu(ui: &mut Ui, salt: (usize, &'static str), spec: IconSpec<'static>, name: String, tip: String, popover: bool, body: impl FnOnce(&mut Ui)) {
    let out = craft_ui::buttons::IconButton::new(spec)
        .label(name)
        .tooltip(tip)
        .size(craft_theme::ControlSize::Sm)
        .popup(craft_ui::runtime::access::PopupKind::Menu)
        .popup_mark(craft_ui::buttons::PopupMark::Menu)
        .id_salt(("view-header", salt.0, salt.1))
        .show(ui);
    let mut popup = egui::Popup::menu(&out.response);
    if popover {
        popup = popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    }
    popup.show(body);
}

/// "Name, Top view": the name of a header control of a view.
fn of_view(what: &str, view: &str) -> String {
    crate::tlf!("{what}, {view} view", what = what, view = view)
}

/// Draw the header of view `i` over the top of `rect`.
pub fn header(app: &mut ModelApp, ui: &mut Ui, i: usize, rect: Rect) {
    if i >= app.views.len() {
        return;
    }
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
    ui.painter().rect_filled(bar, 0.0, theme::chrome());
    let view = view_name(app, i);
    let name_w = ui.painter().layout_no_wrap(view.clone(), egui::TextStyle::Button.resolve(ui.style()), theme::text()).size().x + 20.0;
    let fit = Fit::of(bar.width(), name_w);
    ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(4.0, 1.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding = vec2(6.0, 1.0);
        name_menu(app, ui, i, &view);
        ui.separator();
        if fit.shading_buttons {
            for m in SHADES {
                let on = app.views[i].options.display == Some(m);
                let tip = crate::tool_rail::with_key(app, ViewCmd::Shade(m).label(), crate::actions::Action::ViewSetting(ViewCmd::Shade(m)));
                if icon(ui, (i, shade_key(m)), crate::glyphs::spec(shade_glyph(m)), of_view(&shade_label(m), &view), tip, on).clicked() {
                    app.active_view = i;
                    toggle_shade(app, i, m);
                }
            }
        } else {
            let current = app.views[i].options.display.unwrap_or(DisplayMode::Auto);
            icon_menu(ui, (i, "shading"), crate::glyphs::spec(shade_glyph(current)), of_view(&tl!("Shading"), &view), tl!("Shading"), false, |ui| {
                shading_menu(ui, app, i)
            });
        }
        if fit.look {
            let look = look_label(app.views[i].options.look);
            icon_menu(ui, (i, "look"), svg("sun"), of_view(&tl!("Look"), &view), crate::tlf!("Look: {look}", look = look), false, |ui| look_menu(ui, app, i));
        }
        icon_menu(ui, (i, "overlays"), svg("layers"), of_view(&tl!("Overlays"), &view), tl!("Overlays and what this view shows"), true, |ui| {
            overlays_popover(ui, app, i)
        });
        // The right-hand group, in visual order after a gap.
        let step = BUTTON + ui.spacing().item_spacing.x;
        let right = step * if fit.nav { 7.0 } else { 4.0 };
        let gap = (ui.available_width() - right).max(0.0);
        ui.add_space(gap);
        if fit.nav {
            for nav in [Nav::Orbit, Nav::Pan, Nav::Zoom] {
                nav_button(app, ui, i, rect, nav, &view);
            }
        }
        let frame_tip = crate::tool_rail::with_key(app, crate::actions::Action::Frame.label(), crate::actions::Action::Frame);
        if icon(ui, (i, "frame"), svg("maximize_2"), of_view(&tl!("Frame"), &view), frame_tip, false).clicked() {
            app.active_view = i;
            app.frame_selection();
        }
        let ortho = app.views[i].camera.projection == Projection::Orthographic;
        let glyph = if ortho { Glyph::Orthographic } else { Glyph::Perspective };
        let tip = crate::tool_rail::with_key(app, ViewCmd::ToggleProjection.label(), crate::actions::Action::ViewSetting(ViewCmd::ToggleProjection));
        if icon(ui, (i, "projection"), crate::glyphs::spec(glyph), of_view(&tl!("Orthographic"), &view), tip, ortho).clicked() {
            app.active_view = i;
            toggle_projection(app, i);
        }
        if app.quad {
            if icon(ui, (i, "alone"), svg("app_window"), of_view(&tl!("Show This View Alone"), &view), tl!("Show This View Alone"), false).clicked() {
                app.quad = false;
                app.active_view = i;
            }
        } else if icon(ui, (i, "four"), svg("layout_grid"), of_view(&tl!("Back to Four Views"), &view), tl!("Back to Four Views"), false).clicked() {
            app.quad = true;
        }
        icon_menu(ui, (i, "more"), svg("more"), of_view(&tl!("More"), &view), tl!("More view settings"), false, |ui| more_menu(ui, app, i));
    });
}

/// The view-name menu: the side to look from, the cameras, the saved views.
fn name_menu(app: &mut ModelApp, ui: &mut Ui, i: usize, view: &str) {
    let colour = if app.active_view == i { theme::accent_text() } else { theme::text() };
    let r = ui.menu_button(egui::RichText::new(view).color(colour).size(12.0), |ui| {
        let looking = app.stage.looking_through(i);
        for p in ViewPreset::ALL {
            if ui.radio(looking.is_none() && app.views[i].preset == p, preset_label(p)).clicked() {
                if looking.is_some() {
                    crate::stage_ui::act(app, crate::stage_ui::StageAction::StopLookingThrough);
                }
                app.set_view_of(i, p);
                app.active_view = i;
                ui.close();
            }
        }
        ui.separator();
        camera_entries(ui, app, i);
        ui.separator();
        crate::saved_views::menu(ui, app, i);
    });
    crate::panels::set_name(ui, &r.response, crate::tlf!("{view} view menu", view = view));
}

/// The view's own camera, or any camera object in the scene to look through.
fn camera_entries(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    let looking = app.stage.looking_through(i);
    if ui.radio(looking.is_none(), tl!("Editor Camera")).clicked() {
        if looking.is_some() {
            app.active_view = i;
            crate::stage_ui::act(app, crate::stage_ui::StageAction::StopLookingThrough);
        }
        ui.close();
    }
    let cameras: Vec<(ObjectId, String)> =
        app.doc.scene.objects().iter().filter(|o| app.doc.scene.camera_data(o.id).is_some()).take(MAX_CAMERAS_LISTED).map(|o| (o.id, o.name.clone())).collect();
    for (id, name) in cameras {
        if ui.radio(looking == Some(id), name).clicked() {
            crate::stage_ui::look_through(app, i, id);
            app.active_view = i;
            ui.close();
        }
    }
}

/// The shading toggles folded into one menu (a narrow view).
fn shading_menu(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    let current = app.views[i].options.display;
    if ui.radio(current.is_none(), shade_label(DisplayMode::Auto)).clicked() {
        app.views[i].options.display = None;
        ui.close();
    }
    ui.separator();
    for m in SHADES {
        if ui.radio(current == Some(m), shade_label(m)).clicked() {
            app.views[i].options.display = Some(m);
            ui.close();
        }
    }
}

fn look_menu(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    for l in modelcraft_render::gpu::Look::ALL {
        if ui.radio(app.views[i].options.look == l, look_label(l)).clicked() {
            app.views[i].options.look = l;
            ui.close();
        }
    }
}

/// The Overlays popover: what is drawn over the shading, what kinds of thing this view shows, and
/// Reset View Options. It stays open while boxes are ticked.
fn overlays_popover(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    for o in Overlay::ALL {
        let mut on = o.is_on(app, i);
        if ui.checkbox(&mut on, o.label()).changed() {
            o.set(app, i, on);
        }
        if o == Overlay::PolygonNormals {
            normal_length_field(ui, app, i);
        }
    }
    ui.separator();
    ui.label(egui::RichText::new(tl!("Show in this view")).color(theme::text_dim()).small());
    for p in PARTS {
        let mut on = shows(app, i, p);
        if ui.checkbox(&mut on, p.label()).changed() {
            app.views[i].options.hidden ^= p.bit();
        }
    }
    if ui.button(tl!("Show Everything")).clicked() {
        app.views[i].options.hidden = 0;
    }
    ui.separator();
    if ui.button(tl!("Reset View Options")).clicked() {
        app.views[i].options = ViewOptions::default();
        ui.close();
    }
}

/// The one length field of both kinds of normals, in the preference's unit.
fn normal_length_field(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    let u = app.unit;
    let mut shown = app.views[i].options.normal_length.unwrap_or(crate::view_helpers::DEFAULT_NORMAL_LENGTH) * u.per_metre();
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(tl!("Normal length"));
        let r = ui.add(egui::DragValue::new(&mut shown).range(0.0001..=100_000.0).speed(0.01).suffix(u.suffix()));
        crate::panels::set_name(ui, &r, tl!("Normal length"));
        if r.changed() && shown.is_finite() && shown > 0.0 {
            app.views[i].options.normal_length = Some(shown / u.per_metre());
        }
    });
}

/// More: one or four views, following the scene's shading, and resetting the camera.
fn more_menu(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    if ui.radio(!app.quad, tl!("Single View")).clicked() {
        app.quad = false;
        app.active_view = i;
        ui.close();
    }
    if ui.radio(app.quad, tl!("Four Views")).clicked() {
        app.quad = true;
        ui.close();
    }
    ui.separator();
    if ui.add_enabled(app.views[i].options.display.is_some(), egui::Button::new(shade_label(DisplayMode::Auto))).clicked() {
        app.views[i].options.display = None;
        ui.close();
    }
    if ui.button(tl!("Reset Camera")).clicked() {
        let preset = app.views[i].preset;
        app.views[i].camera = modelcraft_render::Camera::preset(preset);
        ui.close();
    }
}

/// The press-and-drag navigation buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Orbit,
    Pan,
    Zoom,
}

/// A navigation button: dragging on it orbits, pans or zooms view `i` (for pens, trackpads and
/// one-button mice); with the keyboard focus on it the arrow keys do the same in steps.
fn nav_button(app: &mut ModelApp, ui: &mut Ui, i: usize, rect: Rect, nav: Nav, view: &str) {
    let (what, glyph) = match nav {
        Nav::Orbit => (tl!("Orbit"), Glyph::Orbit),
        Nav::Pan => (tl!("Pan"), Glyph::Pan),
        Nav::Zoom => (tl!("Zoom"), Glyph::Zoom),
    };
    let name = of_view(&what, view);
    let (r, resp) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let hint = tl!("Drag on the button, or focus it and use the arrow keys");
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_description(hint.clone()));
    let lit = resp.hovered() || resp.has_focus() || resp.dragged();
    let p = ui.painter();
    if lit {
        p.rect_filled(r, 3.0, theme::widget_hover());
    }
    if resp.has_focus() {
        p.rect_stroke(r, 3.0, egui::Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
    }
    crate::glyphs::draw(p, r.shrink(3.0), if lit { theme::text() } else { theme::text_dim() }, glyph);
    let resp = resp.on_hover_text(format!("{what}\n{hint}"));
    let mut d = if resp.dragged() { resp.drag_delta() } else { egui::Vec2::ZERO };
    if resp.has_focus() {
        let step = 10.0;
        ui.input_mut(|inp| {
            for (k, dx, dy) in
                [(egui::Key::ArrowLeft, -step, 0.0), (egui::Key::ArrowRight, step, 0.0), (egui::Key::ArrowUp, 0.0, -step), (egui::Key::ArrowDown, 0.0, step)]
            {
                if inp.consume_key(egui::Modifiers::NONE, k) {
                    d += vec2(dx, dy);
                }
            }
        });
    }
    if d == egui::Vec2::ZERO {
        return;
    }
    app.active_view = i;
    let h = rect.height().max(1.0);
    match nav {
        Nav::Orbit => crate::viewport::orbit_view(app, i, d.x * 0.008, d.y * 0.008),
        Nav::Pan => app.views[i].camera.pan(d.x / h, d.y / h),
        Nav::Zoom => app.views[i].camera.zoom((d.y * 0.01).exp()),
    }
}
