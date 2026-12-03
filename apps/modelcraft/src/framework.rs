//! The craft-ui runtime, hosted from ModelCraft's own eframe `App` (craft-libs
//! docs/craft-framework.md, section 2.2), as the other ArtCraft apps host it: [`install`] once when
//! the window is created, [`ModelApp::before_input`] in `raw_input_hook`, [`ModelApp::close_path`]
//! last in `logic`, and [`before_ui`] first in `ui`. Tests and picture runs without a native window
//! install with [`install_headless`].
//!
//! The runtime takes Tab, F6, F10 and Escape for the whole window while none of ModelCraft's own
//! egui widgets has the keyboard. ModelCraft keeps its own shortcut table (`keys.rs`), so the
//! framework's default keys that it binds itself are unbound here ([`command_overrides`]), and the
//! window's Escape is handed back to egui as a key press ([`return_window_escape`]) so the many
//! Escape handlers (stop a bake, close an editor, cancel a tool) keep reading it where they did.

use std::sync::{Arc, OnceLock};

use craft_host::target::ShellInfo;
use craft_host::{AppInfo, Host};
use craft_keymap::Overrides;
use craft_ui::fonts::{I18nScripts, SystemFonts, UiFonts};
use craft_ui::runtime::commands::{CommandInput, CommandSet as _, NavCommand};
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::runtime::focus::{EditSet, KeyUse};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::shell::embed::{self, CloseDecision};
use craft_window::system::WindowSystem;

use crate::app::ModelApp;

/// Each pass of the root window, first in `App::ui`: hands the runtime the native window it
/// answers the hit test of (Windows) and fits the window to its monitor once.
pub use craft_ui::shell::embed::before_ui;

/// The scripts of the interface languages, for the font stack.
static SCRIPTS: I18nScripts = I18nScripts;

/// The runtime's first font stack: egui's bundled faces and no installed system fonts.
/// ModelCraft's own definitions (`i18n::install_fonts`) replace it before anything is drawn.
fn ui_fonts() -> UiFonts<'static> {
    UiFonts::new(&SCRIPTS).system_fonts(SystemFonts::Off)
}

fn install_with(ctx: &egui::Context, shell: ShellInfo, windows: Arc<dyn WindowSystem>) -> Result<(), String> {
    let spec = craft_ui::InstallSpec::new(shell, windows).app_id(crate::APP_ID);
    embed::install(ctx, spec, &ui_fonts()).map(drop).map_err(|error| format!("the UI runtime could not be installed: {error}"))
}

/// Installs the runtime on the desktop window's context, once, before the first pass.
pub fn install(ctx: &egui::Context) -> Result<(), String> {
    let shell = ShellInfo::default().backend(craft_host::target::Backend::from_env());
    install_with(ctx, shell, Arc::new(craft_window::system::SystemWindows))
}

/// Installs the runtime on a context with no native window of its own: tests and the kittest
/// harnesses. A context that has it already is left as it is.
pub fn install_headless(ctx: &egui::Context) {
    if let Err(error) = install_with(ctx, ShellInfo::default(), Arc::new(craft_window::system::NoWindows)) {
        log::debug!("{error}");
    }
}

/// Who ModelCraft is to the framework: its id names its section of a suite theme
/// (`apps.modelcraft`) and its name and icon show in the framework's dialogs.
fn host() -> Arc<Host> {
    static HOST: OnceLock<Arc<Host>> = OnceLock::new();
    HOST.get_or_init(|| {
        Arc::new(
            Host::builder(AppInfo { id: "modelcraft", name: "ModelCraft", version: env!("CARGO_PKG_VERSION") })
                .icon_png(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.modelcraft.png"))
                .build(),
        )
    })
    .clone()
}

/// ModelCraft's shortcut table binds F6 (Next Panel) and runs its own pane moves, so the
/// framework's F6 and Shift+F6 pane commands are unbound. Ctrl+Q stays the framework's Quit, which
/// asks the close path ([`ModelApp::close_path`]) and so the unsaved-changes prompt.
fn command_overrides() -> Arc<Overrides> {
    static OVERRIDES: OnceLock<Arc<Overrides>> = OnceLock::new();
    OVERRIDES
        .get_or_init(|| {
            let mut overrides = Overrides::new();
            for id in [NavCommand::NextPane.id(), NavCommand::PreviousPane.id()] {
                overrides.insert(id, Vec::new());
            }
            Arc::new(overrides)
        })
        .clone()
}

impl ModelApp {
    /// The framework's part of `App::raw_input_hook`, once per frame before the first pass.
    pub fn before_input(&mut self, ctx: &egui::Context) {
        let scale = ctx.zoom_factor();
        embed::before_input(ctx, |output| self.frame_input(output, scale));
    }

    /// The root values of this frame: the theme and mode ModelCraft shows, so the framework's
    /// components (the shortcuts dialog, menus, the appearance page) match ModelCraft's own widgets.
    pub(crate) fn frame_input(&mut self, _output: FrameOutput, scale: f32) -> FrameInput {
        let shown = &self.shown;
        let mut root = RootEnv::new().mode(shown.appearance.mode).scale(Scale::new(scale));
        // The definition ModelCraft resolves (a built-in with ModelCraft's section, or a library
        // theme), so the framework's components resolve the same colours.
        if let Some(theme) = &shown.theme {
            root = root.library_theme(Arc::new(theme.clone()));
        }
        root.tab_toggles_chrome = false;
        let modal = (self.pending.is_some() || self.shortcuts_state.is_some()).then_some(egui::ViewportId::ROOT);
        FrameInput::new(root).commands(CommandInput::new().overrides(command_overrides())).host(host()).app_modal(modal)
    }

    /// The framework's part of `App::logic`, after ModelCraft's own: the root window's close path.
    /// Unsaved changes hold the window open while the Unsaved Changes prompt asks.
    pub fn close_path(&mut self, ctx: &egui::Context) {
        embed::logic(ctx, || if self.wants_to_hold_close() { CloseDecision::Hold } else { CloseDecision::Close });
    }
}

/// Declares the viewport `id`, an egui widget drawn in this pass, as a document canvas of the
/// window: with it or nothing focused, the edit chords and clipboard events stay in egui's input
/// for ModelCraft's shortcuts, and Tab and Shift+Tab stop at it.
pub fn host_canvas(ctx: &egui::Context, id: egui::Id) {
    const KEYS: KeyUse = KeyUse::CANVAS.with_edits(EditSet::ALL);
    craft_ui::runtime::focus::host_canvas(ctx, id, KEYS);
}

/// The window's Escape (one nothing took: no framework component and no egui widget of ours had
/// the keyboard) put back into egui's input as an Escape press, so ModelCraft's handlers read it
/// as they did before the runtime. Call it once per pass, before the shortcuts run.
pub fn return_window_escape(ctx: &egui::Context) {
    let mut cancel = false;
    with_window_intents(ctx, false, |intents| {
        cancel = intents.take(Intent::Cancel);
        cancel
    });
    if cancel {
        ctx.input_mut(|i| {
            let modifiers = i.modifiers;
            i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: Some(egui::Key::Escape), pressed: true, repeat: false, modifiers });
            i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: Some(egui::Key::Escape), pressed: false, repeat: false, modifiers });
        });
    }
}
