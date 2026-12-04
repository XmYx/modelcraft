//! ModelCraft's own icon glyphs, for commands the suite's icon set has no picture for. Each is a
//! craft-ui `Glyph`, so it shows in the suite's icon buttons like an icon of the set, in the
//! button's colour for every state and theme.

use craft_ui::primitives::{Glyph, IconSpec};
use craft_ui::style::UiTokens;
use egui::{Color32, Painter, Rect, Stroke, pos2};

/// Play Backwards: the play triangle pointing to the start.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
pub struct PlayBackwards;

impl Glyph for PlayBackwards {
    fn paint(&self, painter: &Painter, _tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        // The same proportions as the set's play glyph: a triangle in the middle of the square.
        let r = rect.shrink(rect.width().min(rect.height()) * 0.2);
        let points = vec![pos2(r.right(), r.top()), pos2(r.left(), r.center().y), pos2(r.right(), r.bottom())];
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

static PLAY_BACKWARDS: PlayBackwards = PlayBackwards;

/// The Play Backwards glyph as an icon.
pub fn play_backwards() -> IconSpec<'static> {
    IconSpec::glyph(&PLAY_BACKWARDS)
}
