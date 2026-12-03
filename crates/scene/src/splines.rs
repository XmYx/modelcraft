//! Spline objects: where a spline comes from ([`SplineSource`]: a parametric primitive or points
//! the user edits) and its evaluated form ([`SplineEval`]: the spline and its tessellation), cached
//! per object by the [`Evaluator`](crate::Evaluator).
//!
//! A spline object has no mesh. It is drawn as a curve, and generators (extrude, lathe, loft,
//! sweep: [`crate::spline_gen`]) take spline children as their input.

use std::sync::Arc;

use modelcraft_spline::{Polyline, Spline, SplinePrimitive, Tessellation};
use serde::{Deserialize, Serialize};

use crate::{Evaluator, ObjectId, ObjectKind, Scene};

/// Where a spline object's curve comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SplineSource {
    /// A circle, rectangle, star, arc, helix…: the numbers are kept and the curve rebuilt.
    Primitive { primitive: SplinePrimitive },
    /// Points and handles edited by hand.
    Curve { spline: Arc<Spline> },
    /// The outlines of the letters of a text in a font, rebuilt when the text or a number changes.
    Text { outline: TextOutline },
    /// A NURBS curve (degree, knots, weighted control points; checked when read), drawn and
    /// handed to generators as points within `tolerance` scene units of the exact curve.
    Nurbs {
        curve: crate::nurbs_object::NurbsCurve,
        #[serde(default = "nurbs_tolerance")]
        tolerance: f32,
    },
}

fn nurbs_tolerance() -> f32 {
    crate::nurbs_object::CURVE_TOLERANCE
}

/// A text outline: each letter's closed curves (holes included) in a registered font, on the XY
/// plane, the first line's baseline at y = 0. The numbers are in scene units, as in the Text
/// generator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextOutline {
    pub text: String,
    /// A registered font; empty for the default one.
    #[serde(default)]
    pub font: String,
    pub size: f32,
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(default = "one")]
    pub line_spacing: f32,
    #[serde(default)]
    pub align: crate::generator::TextAlign,
}

fn one() -> f32 {
    1.0
}

impl Default for TextOutline {
    fn default() -> Self {
        TextOutline { text: "Text".into(), font: String::new(), size: 1.0, letter_spacing: 0.0, line_spacing: 1.0, align: crate::generator::TextAlign::Center }
    }
}

impl TextOutline {
    /// The settings clamped to what layout accepts (text length, finite sizes).
    pub fn sanitized(&self) -> TextOutline {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        TextOutline {
            text: self.text.chars().take(crate::generator::MAX_TEXT).collect(),
            font: self.font.chars().take(256).collect(),
            size: fin(self.size, 1.0).abs().clamp(1e-3, 10_000.0),
            letter_spacing: fin(self.letter_spacing, 0.0).clamp(-10_000.0, 10_000.0),
            line_spacing: fin(self.line_spacing, 1.0).clamp(0.0, 100.0),
            align: self.align,
        }
    }

    /// The letters' curves as one spline. Layout bounds the characters and outline points;
    /// a missing font is an error, letters the font lacks are left out.
    pub fn build(&self) -> Result<Spline, String> {
        let o = self.sanitized();
        if o.text.trim().is_empty() {
            return Ok(Spline::default());
        }
        let name = if o.font.is_empty() { modelcraft_text::fonts::default_name().ok_or("no font is available for text")? } else { o.font.clone() };
        let style = modelcraft_text::TextStyle { size: o.size, letter_spacing: o.letter_spacing, line_spacing: o.line_spacing, align: o.align.layout() };
        let layout = modelcraft_text::layout(&name, &o.text, &style).map_err(|e| e.to_string())?;
        Ok(Spline { segments: layout.glyphs.into_iter().flat_map(|g| g.outline.segments).collect() })
    }
}

impl SplineSource {
    /// The curve (a primitive or a text is built; an edited curve is shared). A text that cannot
    /// be laid out gives no curve; [`evaluate_source`] reports why.
    pub fn spline(&self) -> Arc<Spline> {
        match self {
            SplineSource::Primitive { primitive } => Arc::new(primitive.build()),
            SplineSource::Curve { spline } => spline.clone(),
            SplineSource::Text { outline } => Arc::new(outline.build().unwrap_or_default()),
            SplineSource::Nurbs { curve, tolerance } => {
                let (points, closed) = crate::nurbs_object::curve_samples(curve, *tolerance);
                let points: Vec<glam::Vec3> = points.iter().map(|p| p.as_vec3()).collect();
                Arc::new(Spline::single(modelcraft_spline::Segment::polyline(&points, closed)))
            }
        }
    }

    pub fn heap_bytes(&self) -> usize {
        match self {
            SplineSource::Primitive { .. } => 0,
            SplineSource::Curve { spline } => spline.knot_count() * 40 + spline.segments.len() * 32,
            SplineSource::Text { outline } => outline.text.len() + outline.font.len(),
            SplineSource::Nurbs { curve, .. } => curve.points().len() * 32 + curve.knots().len() * 8,
        }
    }
}

/// A spline object's curve, tessellated for drawing and for generators.
#[derive(Clone, Debug, Default)]
pub struct SplineEval {
    pub spline: Arc<Spline>,
    /// One polyline per segment, in the object's own space. Empty when `error` is set.
    pub lines: Vec<Polyline>,
    /// Why the curve could not be tessellated (not finite, too many points, too fine a mode).
    pub error: Option<String>,
}

impl SplineEval {
    /// Points over all polylines.
    pub fn point_count(&self) -> usize {
        self.lines.iter().map(|l| l.points.len()).sum()
    }
}

/// The evaluation of a spline source under a tessellation mode.
pub fn evaluate_source(source: &SplineSource, tess: Tessellation) -> SplineEval {
    if let SplineSource::Text { outline } = source
        && let Err(e) = outline.build()
    {
        return SplineEval { spline: Arc::default(), lines: Vec::new(), error: Some(e) };
    }
    let spline = source.spline();
    match spline.tessellate(tess) {
        Ok(lines) => SplineEval { spline, lines, error: None },
        Err(e) => SplineEval { spline, lines: Vec::new(), error: Some(e.to_string()) },
    }
}

/// Cache of evaluated splines, by object and revision.
#[derive(Default)]
pub struct SplineCache {
    pub(crate) items: std::collections::HashMap<ObjectId, (u64, Arc<SplineEval>)>,
}

impl SplineCache {
    pub fn clear(&mut self) {
        self.items.clear();
    }
    pub fn retain(&mut self, scene: &Scene) {
        self.items.retain(|id, _| scene.get(*id).is_some());
    }
}

impl Evaluator {
    /// The evaluated spline of a spline object; `None` for another kind of object.
    pub fn spline(&mut self, scene: &Scene, id: ObjectId) -> Option<Arc<SplineEval>> {
        let obj = scene.get(id)?;
        let ObjectKind::Spline { source, tess } = &obj.kind else { return None };
        // A rope inside the spline moves its points by the scene frame.
        let rope = crate::sim::rope_of(scene, id);
        let key = obj.rev ^ rope.as_ref().map_or(0, |_| scene.anim.frame.to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        if let Some((rev, e)) = self.splines.items.get(&id)
            && *rev == key
        {
            return Some(e.clone());
        }
        let mut e = evaluate_source(source, *tess);
        if let Some(cache) = rope {
            crate::sim::apply_rope(scene, id, &cache, &mut e.lines);
        }
        let e = Arc::new(e);
        self.splines.items.insert(id, (key, e.clone()));
        Some(e)
    }
}

impl Scene {
    /// The spline objects directly inside `id`, in order (the inputs of a spline generator).
    pub fn spline_children(&self, id: ObjectId) -> Vec<ObjectId> {
        self.children(id).into_iter().filter(|c| self.get(*c).is_some_and(|o| matches!(o.kind, ObjectKind::Spline { .. }))).collect()
    }

    pub fn is_spline(&self, id: ObjectId) -> bool {
        self.get(id).is_some_and(|o| matches!(o.kind, ObjectKind::Spline { .. }))
    }
}
