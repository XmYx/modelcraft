//! ModelCraft's colours, shapes and sizes come from the suite theme (craft-libs `craft-theme`), as in
//! the other ArtCraft apps: `craft.artcraft` by default, light or dark, Compact. The suite's choice
//! (the shared `ArtCraft/themes` folder, read through `craft-theme-store` in `appearance.rs`) and
//! ModelCraft's own override resolve to one [`craft_theme::Tokens`], which [`apply`] maps onto
//! egui's style for ModelCraft's own widgets and keeps as the [`Palette`] its painters read
//! ([`accent`], [`text_dim`] ...). The craft-ui components read the same theme from the runtime's
//! root env (`framework.rs`), so both agree.
//!
//! App colours that are not interface roles are tokens too: the gizmo axes are
//! `data.red`/`data.green`/`data.blue`, the viewport background is `surface.canvas`.

use craft_theme::{Appearance, ColorToken, Mode, Rgba, ThemeDef, ThemeId, Tokens};
use egui::{Color32, CornerRadius, Stroke, Visuals};
use std::sync::RwLock;

/// The colours ModelCraft's own painters read: the viewport overlays, the node editors, the
/// timeline and the panels' small marks. Built from the resolved tokens by [`apply`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub accent: Color32,
    /// Accent-coloured text (links, keywords): `accent.text`, readable on the panels.
    pub accent_text: Color32,
    pub select: Color32,
    pub panel: Color32,
    pub panel_deep: Color32,
    pub chrome: Color32,
    pub widget: Color32,
    pub widget_hover: Color32,
    pub divider: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub viewport_bg: [f32; 4],
    pub axis_x: Color32,
    pub axis_y: Color32,
    pub axis_z: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    /// The theme's six data colours (red, yellow, green, cyan, blue, magenta), for marks that
    /// tell kinds apart: node categories and socket types.
    pub data: [Color32; 6],
}

impl Palette {
    /// Until the first [`apply`] (unit tests that draw nothing through the app): ArtCraft-like dark
    /// neutrals and the suite blue.
    const FALLBACK: Palette = Palette {
        dark: true,
        accent: Color32::from_rgb(0x37, 0x8E, 0xF0),
        accent_text: Color32::from_rgb(0x78, 0xAD, 0xF6),
        select: Color32::from_rgb(0x5A, 0xA6, 0xF5),
        panel: Color32::from_rgb(0x32, 0x32, 0x32),
        panel_deep: Color32::from_rgb(0x26, 0x26, 0x26),
        chrome: Color32::from_rgb(0x2B, 0x2B, 0x2B),
        widget: Color32::from_rgb(0x3C, 0x3C, 0x3C),
        widget_hover: Color32::from_rgb(0x46, 0x46, 0x46),
        divider: Color32::from_rgb(0x1E, 0x1E, 0x1E),
        text: Color32::from_rgb(0xE6, 0xE6, 0xE6),
        text_dim: Color32::from_rgb(0xB4, 0xB4, 0xB4),
        viewport_bg: [0.16, 0.16, 0.16, 1.0],
        axis_x: Color32::from_rgb(0xE5, 0x5B, 0x5B),
        axis_y: Color32::from_rgb(0x7C, 0xD0, 0x5C),
        axis_z: Color32::from_rgb(0x58, 0x8E, 0xF0),
        good: Color32::from_rgb(0x85, 0xDC, 0x6A),
        warn: Color32::from_rgb(0xE8, 0xB0, 0x46),
        bad: Color32::from_rgb(0xFF, 0x80, 0x80),
        data: [
            Color32::from_rgb(0xE5, 0x5B, 0x5B),
            Color32::from_rgb(0xE8, 0xC8, 0x46),
            Color32::from_rgb(0x7C, 0xD0, 0x5C),
            Color32::from_rgb(0x4C, 0xC8, 0xD0),
            Color32::from_rgb(0x58, 0x8E, 0xF0),
            Color32::from_rgb(0xC8, 0x6C, 0xE0),
        ],
    };

    /// The palette of resolved `tokens`.
    pub fn of(tokens: &Tokens, dark: bool) -> Palette {
        let c = |t: ColorToken| color(tokens.color(t));
        let panel = c(ColorToken::SurfacePanel);
        let canvas = tokens.color(ColorToken::SurfaceCanvas).0;
        let f = |x: u8| f32::from(x) / 255.0;
        // Accent marks (a checked toggle, a selected key) need 3:1 on the panel; where the theme's
        // solid accent is lighter than that (ArtCraft's light mode), its strong step is used.
        let solid = tokens.color(ColorToken::AccentSolid);
        let accent = if craft_theme::contrast_ratio(solid, tokens.color(ColorToken::SurfacePanel)) >= 3.0 { color(solid) } else { c(ColorToken::AccentStrong) };
        Palette {
            dark,
            accent,
            accent_text: c(ColorToken::AccentText),
            select: c(ColorToken::AccentBorder),
            panel,
            panel_deep: c(ColorToken::SurfaceSunken),
            chrome: c(ColorToken::SurfaceChrome),
            widget: c(ColorToken::SurfaceControl),
            widget_hover: over(c(ColorToken::StateHover), c(ColorToken::SurfaceControl)),
            divider: over(c(ColorToken::LineDivider), panel),
            text: c(ColorToken::TextNormal),
            text_dim: c(ColorToken::TextMuted),
            viewport_bg: [f(canvas[0]), f(canvas[1]), f(canvas[2]), 1.0],
            axis_x: c(ColorToken::DataRed),
            axis_y: c(ColorToken::DataGreen),
            axis_z: c(ColorToken::DataBlue),
            good: c(ColorToken::StatusGoodFg),
            warn: c(ColorToken::StatusWarnFg),
            bad: c(ColorToken::StatusBadFg),
            data: [
                c(ColorToken::DataRed),
                c(ColorToken::DataYellow),
                c(ColorToken::DataGreen),
                c(ColorToken::DataCyan),
                c(ColorToken::DataBlue),
                c(ColorToken::DataMagenta),
            ],
        }
    }
}

static CURRENT: RwLock<Palette> = RwLock::new(Palette::FALLBACK);

/// The palette of the theme shown now.
pub fn palette() -> Palette {
    *CURRENT.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_palette(p: Palette) {
    *CURRENT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = p;
}

/// The accent: selection marks, active toggles, focus.
pub fn accent() -> Color32 {
    palette().accent
}
/// Accent-coloured text.
pub fn accent_text() -> Color32 {
    palette().accent_text
}
/// `c` with its lightness moved, where needed, until text in it reads at 4.5:1 on both the panel
/// and the sunken surface of the theme shown now (an editor's syntax colours, a status colour).
pub fn readable(c: Color32) -> Color32 {
    let p = palette();
    let key = (c, p.panel, p.panel_deep);
    if let Some(hit) = READABLE.with(|m| m.borrow().get(&key).copied()) {
        return hit;
    }
    let out = readable_uncached(c, p);
    READABLE.with(|m| {
        let mut m = m.borrow_mut();
        // A handful of colours per theme; the bound only guards against unbounded growth.
        if m.len() >= 512 {
            m.clear();
        }
        m.insert(key, out);
    });
    out
}

thread_local! {
    /// [`readable`]'s answers per colour and panel pair (painters ask every frame).
    static READABLE: std::cell::RefCell<std::collections::HashMap<(Color32, Color32, Color32), Color32>> = Default::default();
}

fn readable_uncached(c: Color32, p: Palette) -> Color32 {
    let rgba = |c: Color32| {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        Rgba([r, g, b, a])
    };
    let mut out = rgba(c);
    for _ in 0..3 {
        for bg in [p.panel, p.panel_deep] {
            out = craft_theme::ensure_contrast(out, rgba(bg), 4.5);
        }
    }
    color(out)
}
/// The selected outline in the viewport and the editors.
pub fn select() -> Color32 {
    palette().select
}
pub fn panel() -> Color32 {
    palette().panel
}
/// Wells, fields and the editors' backgrounds.
pub fn panel_deep() -> Color32 {
    palette().panel_deep
}
/// Bars over the viewport and other chrome strips.
pub fn chrome() -> Color32 {
    palette().chrome
}
pub fn widget() -> Color32 {
    palette().widget
}
pub fn widget_hover() -> Color32 {
    palette().widget_hover
}
/// Thin dividers between bars and items.
pub fn divider() -> Color32 {
    palette().divider
}
pub fn text() -> Color32 {
    palette().text
}
/// Secondary text: captions, hints, readouts.
pub fn text_dim() -> Color32 {
    palette().text_dim
}
pub fn viewport_bg() -> [f32; 4] {
    palette().viewport_bg
}
pub fn axis_x() -> Color32 {
    palette().axis_x
}
pub fn axis_y() -> Color32 {
    palette().axis_y
}
pub fn axis_z() -> Color32 {
    palette().axis_z
}

/// The X, Y and Z letters' colours for text beside number fields (Position, Rotation, Scale,
/// Size, Coordinates): the three axis colours made lighter on a dark panel or darker on a light
/// one until they read at 4.5:1 on the panel and its sunken surface. Every such letter takes its colour
/// from here; the raw axis colours stay for lines and strokes.
pub fn axis_letters() -> [Color32; 3] {
    axis_letters_on(&palette())
}

/// [`axis_letters`] for the palette `p`.
pub fn axis_letters_on(p: &Palette) -> [Color32; 3] {
    [p.axis_x, p.axis_y, p.axis_z].map(|c| axis_text_on(c, &[p.panel, p.panel_deep]))
}

/// An axis colour `c` as text on the fills `bgs`, keeping its hue: mixed step by step toward white (dark fills) or black
/// (light fills) until every fill gives 4.5:1, which white or black always reaches.
pub fn axis_text_on(c: Color32, bgs: &[Color32]) -> Color32 {
    let worst = |x: Color32| bgs.iter().map(|b| contrast(x, *b)).fold(f32::INFINITY, f32::min);
    if worst(c) >= 4.5 {
        return c;
    }
    let dark_fills = bgs.iter().map(|b| contrast(Color32::WHITE, *b)).fold(f32::INFINITY, f32::min)
        >= bgs.iter().map(|b| contrast(Color32::BLACK, *b)).fold(f32::INFINITY, f32::min);
    let to = if dark_fills { Color32::WHITE } else { Color32::BLACK };
    let mix = |t: f32| {
        let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round().clamp(0.0, 255.0) as u8;
        Color32::from_rgb(m(c.r(), to.r()), m(c.g(), to.g()), m(c.b(), to.b()))
    };
    for k in 1..=40 {
        let x = mix(k as f32 / 40.0);
        if worst(x) >= 4.5 {
            return x;
        }
    }
    to
}

/// One theme colour as egui's.
pub fn color(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// `top` laid over the opaque `under`.
fn over(top: Color32, under: Color32) -> Color32 {
    let a = u16::from(top.a());
    if a == 255 {
        return top;
    }
    let [tr, tg, tb, _] = top.to_srgba_unmultiplied();
    let mix = |t: u8, u: u8| ((u16::from(t) * a + u16::from(u) * (255 - a) + 127) / 255).min(255) as u8;
    Color32::from_rgb(mix(tr, under.r()), mix(tg, under.g()), mix(tb, under.b()))
}

fn radius(r: f32) -> CornerRadius {
    CornerRadius::same(r.clamp(0.0, 255.0).round() as u8)
}

/// What is shown: the theme and the appearance it resolves for.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// `None` only if no built-in theme could be found (never in practice): egui's own look then.
    pub theme: Option<ThemeDef>,
    pub appearance: Appearance,
}

/// The `i`th data colour of the theme shown now (wrapping round the six).
pub fn data(i: usize) -> Color32 {
    palette().data[i % 6]
}

/// The warning colour of the theme shown now.
pub fn warn() -> Color32 {
    palette().warn
}

/// `a` moved toward `b` by `t` (0 keeps `a`, 1 gives `b`), opaque, mixed per sRGB channel.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// How much of its kind's colour a node header takes over the node surface.
pub const HEADER_SHARE: f32 = 1.0 / 3.0;

/// How far a kind's data colour is moved toward the dim text before a node uses it: the theme's
/// data colours are saturated for charts, and a third of a raw one still shouts on a header.
pub const SOFTEN: f32 = 0.4;

/// `mark` softened toward the theme's `dim` text, as the scene tree's kind badges are softer than
/// the raw data colours.
pub fn soften(mark: Color32, dim: Color32) -> Color32 {
    mix(mark, dim, SOFTEN)
}

/// A node header's fill: the node `surface` with [`HEADER_SHARE`] of `mark` (its category's or
/// its own colour, [`soften`]ed) mixed in, so kinds stay told apart without shouting next to the
/// flat chrome.
/// Where text in any of `inks` would fall under 4.5:1 on it, less of `mark` is taken.
pub fn header_fill(surface: Color32, mark: Color32, inks: &[Color32]) -> Color32 {
    let mut t = HEADER_SHARE;
    for _ in 0..12 {
        let fill = mix(surface, mark, t);
        if inks.iter().all(|i| contrast(*i, fill) >= 4.5) {
            return fill;
        }
        t *= 0.75;
    }
    surface
}

/// A socket's colour on a node: `mark` [`soften`]ed, then kept at 3:1 against the `node` it sits on.
/// The socket's shape tells the type too, so nothing rests on colour alone.
pub fn socket_colour(mark: Color32, dim: Color32, node: Color32) -> Color32 {
    let rgba = |c: Color32| {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        Rgba([r, g, b, a])
    };
    color(craft_theme::ensure_contrast(rgba(soften(mark, dim)), rgba(node), 3.0))
}

/// [`socket_colour`] for the theme shown now.
pub fn socket(mark: Color32, node: Color32) -> Color32 {
    socket_colour(mark, palette().text_dim, node)
}

#[cfg(test)]
impl Shown {
    /// The suite default (`craft.artcraft`) in `mode`, Compact, standard contrast.
    pub fn suite_default(mode: Mode) -> Shown {
        Shown { theme: builtin(&ThemeId::suite_default()), appearance: appearance(mode) }
    }
}

/// The appearance ModelCraft starts with in `mode`.
#[cfg(test)]
pub fn appearance(mode: Mode) -> Appearance {
    use craft_theme::{Contrast, Size, TextSize};
    Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::default(), reduced_motion: false }
}

/// A built-in theme by id, with ModelCraft's section ([`with_app_section`]).
pub fn builtin(id: &ThemeId) -> Option<ThemeDef> {
    craft_theme::builtins().iter().find(|t| &t.id == id).cloned().map(with_app_section)
}

/// ModelCraft's `apps.modelcraft` pins for `craft.artcraft` in dark mode: the cool near-black
/// chrome, panels and controls of the suite's 3D apps (MaterialCraft, TextureCraft), as their
/// screenshots on getartcraft.com/apps show, under the suite's blue accent. Light mode keeps the
/// theme's own colours.
pub const ARTCRAFT_DARK_PINS: [(ColorToken, &str); 18] = [
    (ColorToken::SurfaceBackground, "#191c22"),
    (ColorToken::SurfaceChrome, "#1b1f26"),
    (ColorToken::SurfacePanel, "#272c35"),
    (ColorToken::SurfaceRaised, "#30363f"),
    (ColorToken::SurfaceSunken, "#1d2128"),
    (ColorToken::SurfaceControl, "#343a46"),
    (ColorToken::SurfaceCanvas, "#1f2227"),
    (ColorToken::LineBorder, "#15181d"),
    (ColorToken::LineDivider, "#1b1e24"),
    (ColorToken::LineControlEdge, "#4a5260"),
    (ColorToken::StateHover, "#3a414d"),
    (ColorToken::StatePressed, "#3f4653"),
    (ColorToken::StateSelected, "#2c4466"),
    (ColorToken::TextNormal, "#e8ebf0"),
    (ColorToken::TextMuted, "#cdd2da"),
    (ColorToken::TextFaint, "#b0b7c1"),
    (ColorToken::AccentSolid, "#378ef0"),
    (ColorToken::AccentSoft, "#2a3b55"),
];

/// `def` with ModelCraft's section when it is `craft.artcraft` and has none of its own yet. The
/// same section is proposed for the built-in theme in craft-libs; once the pinned craft-libs
/// carries it, the built-in's section is used and this adds nothing.
pub fn with_app_section(mut def: ThemeDef) -> ThemeDef {
    let Some(app) = app_id() else { return def };
    if def.id != ThemeId::suite_default() || def.apps.contains_key(&app) {
        return def;
    }
    let mut section = craft_theme::AppOverrides::default();
    for (token, hex) in ARTCRAFT_DARK_PINS {
        if let Some(c) = Rgba::from_hex(hex) {
            section.pins.dark.colors.insert(token, c);
        }
    }
    def.apps.insert(app, section);
    def
}

/// The app id of ModelCraft's section in a theme file (`apps.modelcraft`).
pub fn app_id() -> Option<craft_theme::AppId> {
    craft_theme::AppId::parse("modelcraft").ok()
}

/// The tokens of `shown`, and whether they are the dark variant.
pub fn resolve(shown: &Shown) -> Option<(Tokens, bool)> {
    let theme = shown.theme.as_ref()?;
    let resolved = craft_theme::resolve(theme, shown.appearance, app_id().as_ref());
    let dark = resolved.variant_used == Mode::Dark;
    Some((resolved.tokens, dark))
}

/// Resolves `shown` and applies it to `ctx`: egui's visuals and spacing for ModelCraft's own
/// widgets, and the [`Palette`].
pub fn apply(ctx: &egui::Context, shown: &Shown) {
    let Some((tokens, dark)) = resolve(shown) else { return };
    apply_style(ctx, &tokens, dark);
    set_palette(Palette::of(&tokens, dark));
}

/// egui's visuals and spacing for `tokens`, on `ctx` only.
fn apply_style(ctx: &egui::Context, tokens: &Tokens, dark: bool) {
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_visuals_of(theme, visuals(tokens, dark));
    ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
    ctx.global_style_mut(|s| spacing(s, tokens));
}

/// egui's visuals for `tokens`.
pub fn visuals(t: &Tokens, dark: bool) -> Visuals {
    let c = |k: ColorToken| color(t.color(k));
    let panel = c(ColorToken::SurfacePanel);
    let control = c(ColorToken::SurfaceControl);
    let text = c(ColorToken::TextNormal);
    let hover = over(c(ColorToken::StateHover), control);
    let pressed = over(c(ColorToken::StatePressed), control);
    let edge = over(c(ColorToken::LineControlEdge), panel);
    let divider = over(c(ColorToken::LineDivider), panel);
    let r = &t.shape.radius;
    let line = t.stroke.thin.clamp(1.0, 2.0);

    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.override_text_color = None;
    v.panel_fill = panel;
    v.window_fill = c(ColorToken::SurfaceRaised);
    v.extreme_bg_color = c(ColorToken::SurfaceSunken);
    v.text_edit_bg_color = Some(c(ColorToken::SurfaceSunken));
    v.code_bg_color = c(ColorToken::SurfaceSunken);
    v.faint_bg_color = over(c(ColorToken::StateStripe), panel);
    v.hyperlink_color = c(ColorToken::AccentText);
    v.error_fg_color = c(ColorToken::StatusBadFg);
    v.warn_fg_color = c(ColorToken::StatusWarnFg);
    v.selection.bg_fill = c(ColorToken::StateSelected);
    v.selection.stroke = Stroke::new(line, c(ColorToken::TextOnSelected));
    v.text_cursor.stroke = Stroke::new(2.0, c(ColorToken::OverlayCursor));
    v.window_stroke = Stroke::new(line, over(c(ColorToken::LineBorder), panel));
    v.window_corner_radius = radius(r.window);
    v.menu_corner_radius = radius(r.surface);
    v.window_shadow.color = c(ColorToken::SurfaceShadow);
    v.popup_shadow.color = c(ColorToken::SurfaceShadow);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = panel;
    w.noninteractive.weak_bg_fill = panel;
    w.noninteractive.bg_stroke = Stroke::new(line, divider);
    w.noninteractive.fg_stroke = Stroke::new(line, text);
    w.noninteractive.corner_radius = radius(r.control);
    w.inactive.bg_fill = control;
    w.inactive.weak_bg_fill = control;
    w.inactive.bg_stroke = Stroke::new(line, edge);
    w.inactive.fg_stroke = Stroke::new(line, text);
    w.inactive.corner_radius = radius(r.control);
    w.hovered.bg_fill = hover;
    w.hovered.weak_bg_fill = hover;
    w.hovered.bg_stroke = Stroke::new(line, edge);
    w.hovered.fg_stroke = Stroke::new(line.max(1.5), text);
    w.hovered.corner_radius = radius(r.control);
    w.hovered.expansion = 0.0;
    w.active.bg_fill = pressed;
    w.active.weak_bg_fill = pressed;
    w.active.bg_stroke = Stroke::new(line, c(ColorToken::LineFocus));
    w.active.fg_stroke = Stroke::new(line.max(1.5), text);
    w.active.corner_radius = radius(r.control);
    w.active.expansion = 0.0;
    w.open.bg_fill = hover;
    w.open.weak_bg_fill = hover;
    w.open.bg_stroke = Stroke::new(line, edge);
    w.open.fg_stroke = Stroke::new(line, text);
    w.open.corner_radius = radius(r.control);
    v
}

/// Spacing and text sizes for `tokens`. ModelCraft's own egui widgets are the dense rows of a 3D
/// inspector, so they stand a small control high (`size.control.sm`, 20 points at Compact) with
/// tight row gaps; the framework's own components keep the standard size.
fn spacing(s: &mut egui::Style, t: &Tokens) {
    s.spacing.interact_size.y = t.size.control.sm.clamp(14.0, 40.0);
    s.spacing.item_spacing = egui::vec2(t.space.gap.inline.clamp(2.0, 12.0), (t.space.gap.tight + 1.0).clamp(1.0, 10.0));
    s.spacing.button_padding = egui::vec2(t.space.pad.control.clamp(2.0, 12.0), 2.0);
    s.spacing.indent = 14.0;
    s.spacing.window_margin = egui::Margin::same(t.space.pad.regular.clamp(2.0, 16.0).round() as i8);
    s.spacing.menu_margin = egui::Margin::same(4);
    let ty = &t.typography;
    for (style, size) in [
        (egui::TextStyle::Body, ty.body.size),
        (egui::TextStyle::Button, ty.label.size),
        (egui::TextStyle::Small, ty.caption.size),
        (egui::TextStyle::Monospace, ty.mono.size),
        (egui::TextStyle::Heading, ty.title.size),
    ] {
        if let Some(f) = s.text_styles.get_mut(&style) {
            f.size = size.clamp(8.0, 32.0);
        }
    }
}

/// A collapsible section of a panel, drawn as the suite's apps draw theirs: a small, upper-case,
/// tracked title in the muted text colour beside its disclosure chevron. It takes the calls of
/// egui's `CollapsingHeader` that ModelCraft uses. Its accessible name stays the title as written,
/// so a screen reader reads words, not capitals.
pub struct Section {
    title: String,
    inner: egui::CollapsingHeader,
}

impl Section {
    pub fn new(title: impl Into<String>) -> Section {
        let title = title.into();
        Section { inner: egui::CollapsingHeader::new(Self::shown(&title)).id_salt(("modelcraft-section", title.clone())), title }
    }
    /// The title as a section draws it.
    fn shown(title: &str) -> egui::RichText {
        egui::RichText::new(title.to_uppercase()).small().strong().extra_letter_spacing(0.6).color(text_dim())
    }
    /// The width of a section's title as drawn, for a panel that sizes itself to its headings.
    pub fn title_width(ui: &egui::Ui, title: &str) -> f32 {
        egui::WidgetText::from(Self::shown(title)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button).size().x
    }
    pub fn default_open(mut self, open: bool) -> Section {
        self.inner = self.inner.default_open(open);
        self
    }
    pub fn id_salt(mut self, salt: impl egui::AsIdSalt) -> Section {
        self.inner = self.inner.id_salt(salt);
        self
    }
    pub fn open(mut self, open: Option<bool>) -> Section {
        self.inner = self.inner.open(open);
        self
    }
    pub fn show<R>(self, ui: &mut egui::Ui, add_body: impl FnOnce(&mut egui::Ui) -> R) -> egui::CollapsingResponse<R> {
        let response = self.inner.show(ui, add_body);
        let title = self.title;
        ui.ctx().accesskit_node_builder(response.header_response.id, |n| n.set_label(title));
        response
    }
}

/// WCAG relative-luminance contrast ratio (the viewport grid keeps its major lines at 3:1).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let ch = |x: u8| {
            let v = f32::from(x) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(mode: Mode) -> (Palette, Visuals) {
        let (tokens, dark) = resolve(&Shown::suite_default(mode)).expect("the suite default is built in");
        (Palette::of(&tokens, dark), visuals(&tokens, dark))
    }

    #[test]
    fn the_default_theme_is_the_suite_default() {
        let shown = Shown::suite_default(Mode::Dark);
        assert_eq!(shown.theme.map(|t| t.id), Some(ThemeId::suite_default()));
        assert_eq!(shown.appearance.size, craft_theme::Size::Compact);
    }

    #[test]
    fn text_contrast_meets_four_and_a_half_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            let (p, v) = resolved(mode);
            for bg in [p.panel, p.panel_deep, p.widget, p.widget_hover, v.widgets.active.bg_fill] {
                assert!(contrast(p.text, bg) >= 4.5, "{mode:?} text on {bg:?}: {}", contrast(p.text, bg));
            }
            for bg in [p.panel, p.panel_deep] {
                assert!(contrast(p.text_dim, bg) >= 4.5, "{mode:?} dim text on {bg:?}: {}", contrast(p.text_dim, bg));
                assert!(contrast(p.accent_text, bg) >= 4.5, "{mode:?} accent text on {bg:?}: {}", contrast(p.accent_text, bg));
            }
            assert!(contrast(p.accent, p.panel) >= 3.0, "{mode:?} accent mark on the panel: {}", contrast(p.accent, p.panel));
            assert!(contrast(v.selection.stroke.color, v.selection.bg_fill) >= 4.5, "{mode:?} selected text");
        }
    }

    #[test]
    fn light_and_dark_differ_and_the_accent_is_the_suite_blue() {
        let (dark, _) = resolved(Mode::Dark);
        let (light, _) = resolved(Mode::Light);
        assert!(dark.dark && !light.dark);
        assert_ne!(dark.panel, light.panel);
        // craft.artcraft's accent seed is #378EF0: a blue, in both modes.
        for p in [dark, light] {
            assert!(p.accent.b() > p.accent.r() && p.accent.b() > p.accent.g(), "{:?}", p.accent);
        }
    }

    #[test]
    fn modelcraft_dark_follows_the_suite_3d_apps() {
        let (dark, _) = resolved(Mode::Dark);
        // The pins take effect: near-black cool panels, the suite blue.
        assert_eq!(dark.panel, Color32::from_rgb(0x27, 0x2c, 0x35));
        assert_eq!(dark.accent, Color32::from_rgb(0x37, 0x8e, 0xf0));
        for (_, hex) in ARTCRAFT_DARK_PINS {
            assert!(Rgba::from_hex(hex).is_some(), "{hex}");
        }
        // Another theme is left alone.
        let graphite = builtin(&ThemeId::parse("craft.graphite").expect("id")).expect("built in");
        assert!(app_id().is_some_and(|a| !graphite.apps.contains_key(&a)));
    }

    #[test]
    fn apply_sets_the_egui_theme() {
        // On the context only: the palette is process-wide and other tests read it.
        let ctx = egui::Context::default();
        for (mode, dark) in [(Mode::Light, false), (Mode::Dark, true)] {
            let (tokens, d) = resolve(&Shown::suite_default(mode)).expect("built in");
            apply_style(&ctx, &tokens, d);
            assert_eq!(ctx.global_style().visuals.dark_mode, dark);
        }
    }

    /// The X, Y and Z letters beside the transform and size fields read at 4.5:1 on the panel and
    /// its sunken surface in both themes, keeping their hue.
    /// The rows that draw X, Y and Z letters take their colours from `axis_letters`, never the raw
    /// axis colours (those are for lines and strokes).
    #[test]
    fn number_rows_draw_their_axis_letters_in_the_readable_colours() {
        for (file, text) in [("panels.rs", include_str!("panels.rs")), ("coord_ui.rs", include_str!("coord_ui.rs"))] {
            for raw in ["(\"X\", theme::axis_x()", "(\"Y\", theme::axis_y()", "(\"Z\", theme::axis_z()"] {
                assert!(!text.contains(raw), "{file} draws a letter in a raw axis colour: {raw}");
            }
            assert!(text.contains("theme::axis_letters()"), "{file} uses axis_letters");
        }
    }

    #[test]
    fn axis_letters_read_at_four_and_a_half_to_one_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            let (p, _) = resolved(mode);
            let letters = axis_letters_on(&p);
            for (k, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                let shown = letters[k];
                for bg in [p.panel, p.panel_deep] {
                    assert!(contrast(shown, bg) >= 4.5, "{mode:?} {name}: {shown:?} on {bg:?}: {}", contrast(shown, bg));
                }
                // The hue stays: the axis's own channel still leads.
                let lead = |c: Color32| match name {
                    "X" => c.r() >= c.g() && c.r() >= c.b(),
                    "Y" => c.g() >= c.r() && c.g() >= c.b(),
                    _ => c.b() >= c.r() && c.b() >= c.g(),
                };
                assert!(lead(shown), "{mode:?} {name}: {shown:?} keeps the axis's hue");
            }
        }
    }

    #[test]
    fn node_colours_are_muted_and_keep_their_contrast_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            let (p, v) = resolved(mode);
            // What the node editor draws on: the node surface, its title and its kind line.
            let node = v.widgets.noninteractive.bg_fill;
            let inks = [v.strong_text_color(), p.text_dim];
            let own = (1..=8).filter_map(crate::node_editor::swatch);
            let mut heads = Vec::new();
            for (k, raw) in p.data.iter().copied().chain(own).enumerate() {
                let mark = soften(raw, p.text_dim);
                let head = header_fill(node, mark, &inks);
                for ink in inks {
                    assert!(contrast(ink, head) >= 4.5, "{mode:?} mark {k}: text {ink:?} on header {head:?}: {}", contrast(ink, head));
                }
                // Muted: each channel at most a third of the way from the surface to the mark.
                for (h, s, m) in [(head.r(), node.r(), mark.r()), (head.g(), node.g(), mark.g()), (head.b(), node.b(), mark.b())] {
                    let (h, s, m) = (f32::from(h), f32::from(s), f32::from(m));
                    assert!((h - s).abs() <= (m - s).abs() * HEADER_SHARE + 1.0, "{mode:?} mark {k}: header {head:?} is louder than a third of {mark:?}");
                }
                let socket = socket_colour(raw, p.text_dim, node);
                assert!(contrast(socket, node) >= 2.95, "{mode:?} mark {k}: socket {socket:?} on the node: {}", contrast(socket, node));
                if k < 6 {
                    heads.push(head);
                }
            }
            // The coding is kept: the six categories' headers differ from the surface and each other.
            for (i, a) in heads.iter().enumerate() {
                assert_ne!(*a, node, "{mode:?} category {i} header lost its colour");
                assert!(heads[..i].iter().all(|b| b != a), "{mode:?} category {i} header repeats another");
            }
        }
    }

    #[test]
    fn readable_colours_reach_four_and_a_half() {
        for c in [Color32::from_rgb(0x9C, 0xD6, 0x7A), Color32::from_rgb(0x20, 0x20, 0x60), accent()] {
            let r = readable(c);
            for bg in [panel(), panel_deep()] {
                assert!(contrast(r, bg) >= 4.4, "{c:?} -> {r:?} on {bg:?}: {}", contrast(r, bg));
            }
        }
    }
}
