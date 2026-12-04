//! The time bar: the strip under the viewport that holds the transport (`transport.rs`), the
//! app's one set of playback controls. It is on by default (View ▸ Time Bar hides it) and stays
//! while the Animation panel is open, which has no transport of its own.

use modelcraft_engine::scene::ObjectId;

use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::theme;

/// Height of the strip in points: the suite's icon buttons and a margin.
pub const HEIGHT: f32 = 34.0;
/// At most this many key ticks are kept; more keys than pixels would only cost time.
pub const MAX_TICKS: usize = 2048;

/// The bar's switch and its cached key times.
#[derive(Default)]
pub struct TimeBar {
    /// Hidden from View ▸ Time Bar.
    pub hidden: bool,
    /// Key times of the selection, kept while the document and the selection do not change.
    cache: Option<KeyCache>,
    /// How many times the key times were collected (tests check the cache holds).
    pub collected: u64,
    /// The transport's saved choices (the buttons it shows).
    pub prefs: crate::transport::TransportPrefs,
    /// The marker open in the Edit Marker dialog.
    pub marker_edit: Option<crate::markers_ui::MarkerEdit>,
    /// For pictures (`--screenshot-state transport-more`): keep the transport's More menu open.
    pub open_more: bool,
}

struct KeyCache {
    revision: u64,
    selection: Vec<ObjectId>,
    times: Vec<f64>,
}

/// Whether the bar shows in the current frame.
pub fn visible(app: &ModelApp) -> bool {
    !app.time_bar.hidden
}

/// Key times of the selected objects (all objects when nothing is selected), at most
/// [`MAX_TICKS`], recomputed only when the document or the selection changed.
pub fn key_times(app: &mut ModelApp) -> &[f64] {
    let revision = app.doc.revision;
    let fresh = app.time_bar.cache.as_ref().is_some_and(|c| c.revision == revision && c.selection == app.selection);
    if !fresh {
        let mut times = app.doc.scene.anim.key_times(&app.selection);
        times.truncate(MAX_TICKS);
        app.time_bar.collected += 1;
        app.time_bar.cache = Some(KeyCache { revision, selection: app.selection.clone(), times });
    }
    app.time_bar.cache.as_ref().map(|c| c.times.as_slice()).unwrap_or(&[])
}

/// Draw the bar at the bottom of `ui` (the viewport pane), if it is shown.
pub fn show(app: &mut ModelApp, ui: &mut egui::Ui) {
    if !visible(app) {
        return;
    }
    egui::Panel::bottom("time-bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(theme::panel()).inner_margin(egui::Margin::symmetric(6, 3)))
        .show(ui, |ui| {
            crate::radial::note_zone(ui.ctx(), crate::radial::Zone::Timeline, ui.max_rect());
            ui.horizontal_centered(|ui| crate::transport::bar(app, ui));
        });
}

/// The time bar's context menu (on the frame field and the slider): playback, keys at this
/// frame, and the panel.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    use crate::actions::Action;
    let a = |x: AnimAction| Action::Anim(x);
    crate::context_menu::entries(
        app,
        ui,
        [a(AnimAction::PlayPause), a(AnimAction::FirstFrame), a(AnimAction::PrevKey), a(AnimAction::NextKey), a(AnimAction::LastFrame)],
    );
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::KeyTransform), a(AnimAction::AutoKey), a(AnimAction::PasteKeys)]);
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::CachedPlayback), a(AnimAction::CameraSequencer)]);
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::TogglePanel), Action::TimeBar]);
}
