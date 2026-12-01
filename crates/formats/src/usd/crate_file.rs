//! Binary USD layers (`.usdc`, the "Crate" format), read through `craft-usd` from craft-libs and
//! turned into the same prims the text reader makes, so a binary layer composes like a text one:
//! as the stage's first layer, a sublayer, a referenced layer or the first file of a `.usdz`.
//!
//! `craft-usd` decodes the file under a byte budget (here the import's `max_data_bytes`) and
//! keeps prims, their properties and references to prims of the same layer. It reports
//! sublayers, references to other files, payloads and variant sets of a binary layer as
//! warnings, which are passed on. The conversion is bounded by the reader's own limits: prims
//! ([`MAX_PRIMS`]), nesting ([`MAX_DEPTH`]) and numbers ([`MAX_NUMBERS`]).

use craft_usd::scene as cu;

use super::{Attr, FormatError, MAX_DEPTH, MAX_NUMBERS, MAX_PRIMS, Prim, Result, Stage, Value};

/// The first bytes of a binary layer.
pub(super) const MAGIC: &[u8] = b"PXR-USDC";

/// One binary layer's root prims (references not yet anchored), its stage metadata and warnings.
/// `prims` counts prims across every layer of the read, and `max_bytes` caps what the layer may
/// decode to.
pub(super) fn read(bytes: &[u8], id: &str, max_bytes: usize, prims: &mut usize) -> Result<(Vec<Prim>, Stage, Vec<String>)> {
    let mut budget = cu::Budget::with_limit(max_bytes);
    let layer = cu::read_layer_with_budget(bytes, &mut budget).map_err(|e| match e {
        cu::SceneError::TooLarge(m) | cu::SceneError::Unsupported(m) => FormatError::Unsupported(format!("USD: `{id}`: {m}")),
        other => FormatError::Malformed(format!("USD: `{id}`: {other}")),
    })?;
    *prims = prims.saturating_add(layer.prims.len().saturating_sub(1));
    if *prims > MAX_PRIMS {
        return Err(FormatError::Unsupported(format!("USD: more than {MAX_PRIMS} prims")));
    }
    let stage = Stage {
        z_up: layer.up_axis.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("z")),
        metres_per_unit: layer.meters_per_unit.filter(|m| m.is_finite() && *m > 0.0),
    };
    let mut c = Convert { layer: &layer, numbers: 0, warnings: layer.warnings.iter().map(|w| format!("`{id}`: {w}")).collect() };
    let mut roots = Vec::new();
    for &child in layer.prims.first().map(|r| r.children.as_slice()).unwrap_or_default() {
        if let Some(p) = c.prim(child, 1)? {
            roots.push(p);
        }
    }
    Ok((roots, stage, c.warnings))
}

struct Convert<'a> {
    layer: &'a cu::Layer,
    numbers: usize,
    warnings: Vec<String>,
}

impl Convert<'_> {
    fn warn(&mut self, m: String) {
        if self.warnings.len() < 64 && !self.warnings.contains(&m) {
            self.warnings.push(m);
        }
    }

    fn prim(&mut self, index: usize, depth: usize) -> Result<Option<Prim>> {
        if depth > MAX_DEPTH {
            return Err(FormatError::Unsupported(format!("USD: prims nest deeper than {MAX_DEPTH}")));
        }
        let Some(spec) = self.layer.prims.get(index) else { return Ok(None) };
        if spec.active == Some(false) {
            return Ok(None);
        }
        let mut p = Prim { kind: spec.type_name.clone(), name: spec.name.clone(), defined: spec.specifier == cu::Specifier::Def, ..Prim::default() };
        // Properties in name order, so a read is the same every time.
        let mut names: Vec<&String> = spec.props.keys().collect();
        names.sort();
        for name in names {
            let Some(prop) = spec.props.get(name) else { continue };
            if prop.type_name == "rel" {
                let target = match &prop.value {
                    Some(cu::Val::Path(t)) => t.first().cloned().map(Value::Path),
                    _ => None,
                };
                p.rels.push((name.clone(), target));
                continue;
            }
            let value = match &prop.value {
                Some(v) => self.value(v, &prop.type_name, name, &spec.path)?,
                None => None,
            };
            let meta = prop.interpolation.iter().map(|i| ("interpolation".to_string(), Value::Text(i.clone()))).collect();
            p.attrs.push(Attr { name: name.clone(), value, meta });
        }
        p.arcs = spec.references.iter().map(|r| (String::new(), r.clone())).collect();
        for &child in &spec.children {
            if let Some(c) = self.prim(child, depth + 1)? {
                p.children.push(c);
            }
        }
        Ok(Some(p))
    }

    /// A decoded value in the shape the text reader gives it, from its declared type.
    fn value(&mut self, v: &cu::Val, type_name: &str, name: &str, at: &str) -> Result<Option<Value>> {
        let array = type_name.ends_with("[]");
        let base = type_name.trim_end_matches("[]");
        Ok(Some(match v {
            cu::Val::Num(n) => {
                self.numbers = self.numbers.saturating_add(n.len());
                if self.numbers > MAX_NUMBERS {
                    return Err(FormatError::Unsupported(format!("USD: more than {MAX_NUMBERS} numbers")));
                }
                let width = width(base);
                if width == 0 || n.len() % width != 0 {
                    self.warn(format!("attribute `{name}` of `{at}` has {} numbers, which do not fit its type `{type_name}`", n.len()));
                    return Ok(None);
                }
                match (array, width) {
                    (true, 1) => Value::Nums(n.clone()),
                    (true, w) => Value::Tuples { width: w, data: n.clone() },
                    (false, 1) => match n.first() {
                        Some(x) => Value::Num(*x),
                        None => return Ok(None),
                    },
                    // A matrix is a tuple of rows, as the text reader reads `( (…), (…) )`.
                    (false, w) if base.starts_with("matrix") || base.starts_with("frame") => {
                        let side = match w {
                            16 => 4,
                            9 => 3,
                            _ => 2,
                        };
                        Value::Tuple(n.chunks(side).map(|row| Value::Tuple(row.iter().map(|x| Value::Num(*x)).collect())).collect())
                    }
                    (false, _) => Value::Tuple(n.iter().map(|x| Value::Num(*x)).collect()),
                }
            }
            cu::Val::Tok(t) if array => Value::List(t.iter().map(|s| Value::Text(s.clone())).collect()),
            cu::Val::Tok(t) => match t.first() {
                Some(s) => Value::Text(s.clone()),
                None => return Ok(None),
            },
            cu::Val::Path(t) if array => Value::List(t.iter().map(|s| Value::Path(s.clone())).collect()),
            cu::Val::Path(t) => match t.first() {
                Some(s) => Value::Path(s.clone()),
                None => return Ok(None),
            },
        }))
    }
}

/// How many numbers one element of a USD value type holds (`point3f` 3, `matrix4d` 16,
/// `quatf` 4, `float` 1); 0 for a type that is not numeric.
fn width(base: &str) -> usize {
    match base {
        "bool" | "uchar" | "int" | "uint" | "int64" | "uint64" | "half" | "float" | "double" | "timecode" | "" => 1,
        "matrix2d" => 4,
        "matrix3d" => 9,
        "matrix4d" | "frame4d" => 16,
        b if b.starts_with("quat") => 4,
        b => {
            // `float3`, `point3f`, `texCoord2h`, `int4`, `color4d`: the digit before an optional
            // precision letter.
            match b.trim_end_matches(['f', 'd', 'h']).chars().last().and_then(|c| c.to_digit(10)) {
                Some(n @ 2..=4) => n as usize,
                _ => 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::width;

    #[test]
    fn widths_follow_the_value_type_names() {
        for (t, w) in [
            ("float", 1),
            ("int64", 1),
            ("point3f", 3),
            ("normal3f", 3),
            ("color3f", 3),
            ("texCoord2f", 2),
            ("float2", 2),
            ("double3", 3),
            ("half4", 4),
            ("quatf", 4),
            ("matrix4d", 16),
            ("token", 0),
        ] {
            assert_eq!(width(t), w, "{t}");
        }
    }
}
