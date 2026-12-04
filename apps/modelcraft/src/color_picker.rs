//! A visual colour picker for the panels: craft-color-ui's saturation and brightness square and
//! its hue strip (the suite's colour widgets, `craft_color_ui::ui`), over an 8-bit sRGB colour.
//!
//! The picker keeps its hue, saturation and brightness between passes, so a grey or black keeps
//! the hue it had; when the colour is changed elsewhere (a field, the hex text, a swatch) the
//! values are taken again from it.

use craft_color_ui::AreaMode;
use craft_color_ui::ui::{ColorArea, ColorStrip};
use craft_theme::{ModelValues, Srgba};
use craft_ui::contract::{Bind, Show as _};

/// The 8-bit sRGB channels of `c`.
fn to_rgb8(c: Srgba) -> [u8; 3] {
    let q = |v: f32| if v.is_finite() { (v.clamp(0.0, 1.0) * 255.0).round() as u8 } else { 0 };
    [q(c.r), q(c.g), q(c.b)]
}

fn from_rgb8(rgb: [u8; 3]) -> Srgba {
    Srgba::rgb(f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0)
}

/// The picker's values for `rgb`: `held` while it still gives the same colour, else new ones.
pub fn values_for(rgb: [u8; 3], held: Option<ModelValues>) -> ModelValues {
    let model = AreaMode::Hue.model();
    match held {
        Some(v) if v.model == model.id() && to_rgb8(model.to_srgb(&v.values)) == rgb => v,
        _ => model.from_srgb(from_rgb8(rgb)),
    }
}

/// Shows the square and the strip side by side, editing `rgb`; `held` keeps the picker's values
/// between passes. `salt` names the picker (its widgets' ids hang on it).
pub fn show(ui: &mut egui::Ui, salt: &'static str, rgb: &mut [u8; 3], held: &mut Option<ModelValues>) {
    let model = AreaMode::Hue.model();
    let mut values = values_for(*rgb, *held);
    ui.push_id(salt, |ui| {
        ui.horizontal(|ui| {
            let side = (ui.available_width() - 40.0).clamp(80.0, 200.0);
            ui.allocate_ui(egui::vec2(side, side * 0.75), |ui| {
                let _ = ColorArea::new(tl!("Saturation and brightness"), AreaMode::Hue, Bind::bound(&mut values)).show(ui);
            });
            let _ = ColorStrip::new(tl!("Hue"), AreaMode::Hue, Bind::bound(&mut values)).show(ui);
        });
    });
    *held = Some(values);
    let picked = to_rgb8(model.to_srgb(&values.values));
    if picked != *rgb {
        *rgb = picked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_round_trip_and_a_grey_keeps_its_hue() {
        for rgb in [[0, 0, 0], [255, 255, 255], [229, 91, 91], [12, 200, 77], [128, 128, 128]] {
            let v = values_for(rgb, None);
            assert_eq!(to_rgb8(AreaMode::Hue.model().to_srgb(&v.values)), rgb, "{rgb:?}");
        }
        // A grey reached from a red keeps the red's hue while it is the same grey.
        let red = values_for([200, 40, 40], None);
        let mut grey = red;
        grey.values[1] = 0.0;
        let shown = to_rgb8(AreaMode::Hue.model().to_srgb(&grey.values));
        assert_eq!(values_for(shown, Some(grey)), grey);
        // A colour set elsewhere takes new values; a damaged one is clamped.
        assert_ne!(values_for([10, 20, 250], Some(grey)), grey);
        assert_eq!(to_rgb8(Srgba::rgb(f32::NAN, 2.0, -1.0)), [0, 255, 0]);
    }
}
