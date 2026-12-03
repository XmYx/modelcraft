//! The project's render styles as the engine takes them: the cel-shading style
//! ([`modelcraft_scene::stage::ToonConfig`] to [`craft_render_core::ToonSettings`]) and contour
//! lines ([`modelcraft_scene::stage::ContourConfig`], drawn by [`craft_render_core::contour`]
//! over the finished picture, filtered or not).

use craft_render_core::contour::{ContourSettings, composite};
use craft_render_core::{Film, ToonSettings};
use modelcraft_scene::stage::{ContourConfig, ToonConfig};

/// The engine's cel-shading settings, when the style is on.
pub fn toon(c: &ToonConfig) -> Option<ToonSettings> {
    let c = c.sanitized();
    c.enabled.then_some(ToonSettings { bands: c.bands, softness: c.softness, shadow: c.shadow, rim: c.rim })
}

/// The engine's contour settings, when lines are on.
pub fn contour(c: &ContourConfig) -> Option<ContourSettings> {
    let c = c.sanitized();
    c.enabled.then_some(ContourSettings { width: c.width, color: c.color, depth: c.depth, normal_degrees: c.angle })
}

/// How much of each film pixel a contour line covers, when lines are on (and the film has samples).
pub fn coverage(film: &Film, c: &ContourConfig) -> Option<Vec<f32>> {
    let settings = contour(c)?;
    let lines = film.contours(&settings);
    (film.samples > 0 && lines.len() == film.sum.len()).then_some(lines)
}

/// The picture with `coverage` drawn into it in `c`'s colour: the filtered image when there is
/// one, else the film's mean.
pub fn draw(film: &Film, filtered: Option<&[[f32; 3]]>, coverage: &[f32], c: &ContourConfig) -> Vec<[f32; 3]> {
    let mut image = filtered.map_or_else(|| film.mean(), <[[f32; 3]]>::to_vec);
    composite(&mut image, coverage, c.sanitized().color);
    image
}

/// The picture a render shows and saves when its contour lines are drawn in: `None` when lines
/// are off (the film or `filtered` is the picture as it is).
pub fn with_contours(film: &Film, filtered: Option<&[[f32; 3]]>, c: &ContourConfig) -> Option<Vec<[f32; 3]>> {
    coverage(film, c).map(|lines| draw(film, filtered, &lines, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_off_until_asked_for_and_reach_the_engine_clamped() {
        assert_eq!(toon(&ToonConfig::default()), None);
        assert_eq!(contour(&ContourConfig::default()), None);
        let t = toon(&ToonConfig { enabled: true, bands: 99, ..ToonConfig::default() }).unwrap();
        assert_eq!(t.bands, modelcraft_scene::stage::MAX_TOON_BANDS);
        let c = contour(&ContourConfig { enabled: true, angle: 75.0, width: f32::NAN, ..ContourConfig::default() }).unwrap();
        assert_eq!((c.normal_degrees, c.width), (75.0, 1.5));
    }

    #[test]
    fn lines_are_drawn_into_the_picture_only_when_on() {
        let mut film = Film::new(8, 8).unwrap();
        film.samples = 1;
        for y in 0..8 {
            for x in 0..8 {
                let i = y * 8 + x;
                film.sum[i] = [1.0; 3];
                // A near square on the right half over the background on the left.
                if x >= 4 {
                    film.depth[i] = 2.0;
                    film.normal[i] = [0.0, 0.0, 1.0];
                }
            }
        }
        assert!(with_contours(&film, None, &ContourConfig::default()).is_none());
        let on = ContourConfig { enabled: true, width: 1.0, color: [1.0, 0.0, 0.0], ..ContourConfig::default() };
        let drawn = with_contours(&film, None, &on).unwrap();
        assert_eq!(drawn[4], [1.0, 0.0, 0.0], "the square's left column carries a red line");
        assert_eq!((drawn[3], drawn[6]), ([1.0; 3], [1.0; 3]));
        // Over a filtered picture too.
        let filtered = vec![[0.5f32; 3]; 64];
        assert_eq!(with_contours(&film, Some(&filtered), &on).unwrap()[0], [0.5; 3]);
        // An empty film draws nothing.
        assert!(coverage(&Film::new(8, 8).unwrap(), &on).is_none());
    }
}
