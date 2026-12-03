//! Which theme ModelCraft shows: the suite's selection (the shared `ArtCraft/themes` folder, which
//! every Craft app reads and writes through `craft-theme-store`), filled in with ModelCraft's
//! defaults (`craft.artcraft`, dark, Compact) and overridden by ModelCraft's own choice in its
//! preferences (`AppChoice`: "use a different theme or mode in this app").
//!
//! A picture run and the tests keep the selection in memory, so they never read or write the
//! user's suite folder.

use craft_theme::{AppChoice, AppDefaults, ComponentSet, Mode, ModeChoice, Size, SystemAppearance, ThemeId, ThemePair};
use craft_theme_store::{StoreOptions, SuiteDir, SuiteWatch};

use crate::theme::Shown;

/// ModelCraft's defaults: the suite theme in both modes, dark (a creative app), Compact.
pub fn defaults() -> AppDefaults {
    AppDefaults {
        theme: ThemePair::same(ThemeId::suite_default()),
        mode: ModeChoice::Dark,
        size: Size::Compact,
        sizes: Default::default(),
        set: ComponentSet::Creative,
    }
}

/// No app override: follow the suite.
pub fn follow_suite() -> AppChoice {
    AppChoice::new(None, None, None)
}

/// The suite selection as it changes on disk, and the app's override.
pub struct Look {
    watch: SuiteWatch,
    seen: u64,
    /// ModelCraft's own choice over the suite's.
    pub app: AppChoice,
    /// The OS's light or dark mode, as egui's integration reports it.
    pub system: Option<Mode>,
    /// This run's choice from the command line (`--theme`, `--mode`), over the app's; never saved.
    pub run: AppChoice,
}

impl Look {
    /// The selection in memory only: tests and picture runs.
    pub fn memory() -> Look {
        Look { watch: SuiteWatch::memory(), seen: u64::MAX, app: follow_suite(), system: None, run: follow_suite() }
    }

    /// The user's suite folder, watched for changes other apps make; `wake` repaints.
    pub fn open(wake: impl Fn() + Send + Sync + 'static) -> Look {
        let dir = SuiteDir::resolve(false);
        let options = StoreOptions::new(format!("modelcraft {}", env!("CARGO_PKG_VERSION")));
        Look { watch: SuiteWatch::open(&dir, options, wake), seen: u64::MAX, app: follow_suite(), system: None, run: follow_suite() }
    }

    /// Whether the suite selection changed since the last call (the first call says yes).
    pub fn changed(&mut self) -> bool {
        let g = self.watch.generation();
        let changed = g != self.seen;
        self.seen = g;
        changed
    }

    /// What to show now.
    pub fn shown(&self) -> Shown {
        let snapshot = self.watch.snapshot();
        let defaults = defaults();
        let suite = snapshot.accepted.suite.with_defaults(&defaults);
        let selection = self.run.apply(&self.app.apply(&suite));
        let system = SystemAppearance { mode: self.system, contrast: None, reduced_motion: None };
        let mut lookup = |id: &ThemeId| snapshot.theme(id).map(crate::theme::with_app_section).or_else(|| crate::theme::builtin(id));
        let shown = craft_theme::resolve_selection(&selection, system, Mode::Dark, &defaults, crate::theme::app_id().as_ref(), &mut lookup);
        let theme = lookup(&shown.theme).or_else(|| crate::theme::builtin(&ThemeId::suite_default()));
        Shown { theme, appearance: shown.appearance }
    }

    /// The themes a user can pick in Preferences: the built-ins and the suite library's.
    pub fn themes(&self) -> Vec<(ThemeId, String)> {
        let mut out: Vec<(ThemeId, String)> = craft_theme::builtins().iter().map(|t| (t.id.clone(), t.name.clone())).collect();
        for entry in self.watch.snapshot().index.iter() {
            if !out.iter().any(|(id, _)| id == &entry.id) {
                out.push((entry.id.clone(), entry.name.clone()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_install_shows_artcraft_dark_compact() {
        let mut look = Look::memory();
        assert!(look.changed());
        let shown = look.shown();
        assert_eq!(shown.theme.map(|t| t.id), Some(ThemeId::suite_default()));
        assert_eq!(shown.appearance.mode, Mode::Dark);
        assert_eq!(shown.appearance.size, Size::Compact);
    }

    #[test]
    fn the_app_choice_overrides_the_suite() {
        let mut look = Look::memory();
        look.app.mode = Some(ModeChoice::Light);
        look.app.theme = Some(ThemePair::same(ThemeId::parse("craft.graphite").expect("built-in id")));
        let shown = look.shown();
        assert_eq!(shown.appearance.mode, Mode::Light);
        assert_eq!(shown.theme.map(|t| t.id.as_str().to_string()), Some("craft.graphite".to_string()));
        // System mode follows the OS, and falls back to dark when it says nothing.
        look.app.mode = Some(ModeChoice::System);
        look.system = Some(Mode::Light);
        assert_eq!(look.shown().appearance.mode, Mode::Light);
        look.system = None;
        assert_eq!(look.shown().appearance.mode, Mode::Dark);
    }
}
