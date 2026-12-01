//! USD composition, for reading: a layer's sublayers, references and payloads (to other layers
//! and to prims of the same layer), and variant sets with their selections.
//!
//! Written from the public USD documentation on composition ("LIVRPS" strength order, layer
//! stacks, references, payloads, variant sets and `defaultPrim`). Opinions are combined by
//! strength: the local layer stack, then the selected variants, then references, then payloads;
//! a stronger opinion of an attribute or relationship wins whole. Relationship targets inside a
//! referenced prim are moved to where it was referenced. Inherits and specializes are not composed
//! (a warning names them), nor are time samples beyond the first, value clips or instancing.
//!
//! Every step is bounded: layers read ([`MAX_LAYERS`]) and their bytes, prims parsed and composed
//! (`MAX_PRIMS`), numbers copied into the composed prims (`MAX_NUMBERS`), arc nesting
//! ([`MAX_COMPOSE_DEPTH`]) and variant bodies; cycles of sublayers or references are cut and
//! reported, never followed.

use std::collections::HashMap;
use std::rc::Rc;

use craft_mesh as cm;

use super::{FormatError, Lexer, MAX_NUMBERS, MAX_PRIMS, Parser, Prim, Result, Stage, Value, bad, build, find};

/// Most layers one read loads, the first included.
pub const MAX_LAYERS: usize = 64;
/// Deepest nesting of references and payloads.
pub const MAX_COMPOSE_DEPTH: usize = 32;
/// Most variant bodies one prim composes.
const MAX_VARIANT_BODIES: usize = 256;
/// Most entries a `.usdz` package may hold.
const MAX_PACKAGE_ENTRIES: u64 = 10_000;

/// One parsed layer: its prims (references anchored to layer ids) and the layers it stacks.
struct Layer {
    roots: Vec<Prim>,
    sublayers: Vec<String>,
    default_prim: Option<String>,
}

struct Composer<'r> {
    resolve: &'r mut dyn FnMut(&str) -> Option<Vec<u8>>,
    limits: &'r cm::Limits,
    /// Layers by id; `None` for one that could not be read.
    layers: HashMap<String, Option<Rc<Layer>>>,
    /// Layers being parsed, for sublayer cycles.
    loading: Vec<String>,
    /// References being composed, `layer<path>`, for reference cycles.
    arcs: Vec<String>,
    bytes: usize,
    prims: usize,
    composed: usize,
    numbers: usize,
    warnings: Vec<String>,
}

/// The layer `asset` names, written in layer `base`: a path relative to `base`'s folder, with
/// `.` and `..` resolved. Absolute paths, URLs and paths above the first layer's folder are refused.
pub fn join(base: &str, asset: &str) -> Option<String> {
    if asset.is_empty() || asset.starts_with('/') || asset.starts_with('\\') || asset.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for part in asset.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    parts.retain(|p| !p.is_empty());
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// How many numbers a value holds, for the copy budget.
fn size(v: &Value) -> usize {
    match v {
        Value::Nums(n) => n.len(),
        Value::Tuples { data, .. } => data.len(),
        Value::Tuple(items) | Value::List(items) => items.iter().map(size).sum::<usize>().max(1),
        Value::Dict(d) => d.iter().map(|(_, v)| size(v)).sum::<usize>().max(1),
        _ => 1,
    }
}

/// Moves relationship targets under `from` to the same place under `to`.
fn remap(p: &mut Prim, from: &str, to: &str) {
    fn path(v: &mut Value, from: &str, to: &str) {
        match v {
            Value::Path(s) => {
                if let Some(rest) = s.strip_prefix(from)
                    && (rest.is_empty() || rest.starts_with('/'))
                {
                    *s = format!("{to}{rest}");
                }
            }
            Value::List(items) => items.iter_mut().for_each(|i| path(i, from, to)),
            _ => {}
        }
    }
    for (_, v) in p.rels.iter_mut() {
        if let Some(v) = v {
            path(v, from, to);
        }
    }
    for c in p.children.iter_mut() {
        remap(c, from, to);
    }
}

/// Anchors a parsed prim's references to layer ids: `""` (this layer) becomes `id`, a file path
/// the id of the file. A path that cannot be anchored is dropped with a warning.
fn anchor(p: &mut Prim, id: &str, warnings: &mut Vec<String>) {
    p.arcs.retain_mut(|(layer, _)| {
        if layer.is_empty() {
            *layer = id.to_string();
            return true;
        }
        match join(id, layer) {
            Some(j) => {
                *layer = j;
                true
            }
            None => {
                if warnings.len() < 64 {
                    warnings.push(format!("layer `{layer}` is outside the folder of the first layer and was not read"));
                }
                false
            }
        }
    });
    for c in p.children.iter_mut() {
        anchor(c, id, warnings);
    }
    for (_, variants) in p.variant_sets.iter_mut() {
        for (_, body) in variants.iter_mut() {
            anchor(body, id, warnings);
        }
    }
}

impl Composer<'_> {
    fn warn(&mut self, m: String) {
        if self.warnings.len() < 64 && !self.warnings.contains(&m) {
            self.warnings.push(m);
        }
    }

    fn charge(&mut self, numbers: usize) -> Result<()> {
        self.numbers = self.numbers.saturating_add(numbers);
        if self.numbers > MAX_NUMBERS {
            return Err(FormatError::Unsupported(format!("USD: the composed stage holds more than {MAX_NUMBERS} numbers")));
        }
        Ok(())
    }

    /// Parses one layer's text, `id` naming it for the layers it refers to.
    fn parse(&mut self, bytes: &[u8], id: &str) -> Result<(Layer, Stage)> {
        if bytes.starts_with(super::crate_file::MAGIC) {
            let (mut roots, stage, mut warnings) = super::crate_file::read(bytes, id, self.limits.max_data_bytes, &mut self.prims)?;
            for r in roots.iter_mut() {
                anchor(r, id, &mut warnings);
            }
            for w in warnings {
                self.warn(w);
            }
            return Ok((Layer { roots, sublayers: Vec::new(), default_prim: None }, stage));
        }
        let head = String::from_utf8_lossy(bytes.get(..bytes.len().min(32)).unwrap_or_default()).to_ascii_lowercase();
        if !head.starts_with("#usda") {
            return bad(format!("`{id}` does not start with `#usda`"));
        }
        let mut p =
            Parser { lx: Lexer::new(bytes), prims: self.prims, warnings: Vec::new(), stage: Stage::default(), sublayers: Vec::new(), default_prim: None };
        let mut roots = p.layer()?;
        self.prims = p.prims;
        let mut warnings = std::mem::take(&mut p.warnings);
        for r in roots.iter_mut() {
            anchor(r, id, &mut warnings);
        }
        let mut sublayers = Vec::new();
        for s in &p.sublayers {
            match join(id, s) {
                Some(j) => sublayers.push(j),
                None => warnings.push(format!("layer `{s}` is outside the folder of the first layer and was not read")),
            }
        }
        for w in warnings {
            self.warn(w);
        }
        Ok((Layer { roots, sublayers, default_prim: p.default_prim }, p.stage))
    }

    /// The layer `id`, read once.
    fn load(&mut self, id: &str) -> Result<Option<Rc<Layer>>> {
        if let Some(l) = self.layers.get(id) {
            return Ok(l.clone());
        }
        if self.loading.iter().any(|l| l == id) {
            self.warn(format!("layer `{id}` includes itself; the loop was cut"));
            return Ok(None);
        }
        if self.layers.len() >= MAX_LAYERS {
            self.warn(format!("more than {MAX_LAYERS} layers; `{id}` and later ones were not read"));
            return Ok(None);
        }
        let Some(bytes) = (self.resolve)(id) else {
            self.warn(format!("layer `{id}` was not found"));
            self.layers.insert(id.to_string(), None);
            return Ok(None);
        };
        self.bytes = self.bytes.saturating_add(bytes.len());
        if self.bytes > self.limits.max_data_bytes {
            return Err(FormatError::Unsupported(format!("USD: the layers hold more than {} bytes", self.limits.max_data_bytes)));
        }
        self.loading.push(id.to_string());
        let parsed = self.parse(&bytes, id);
        let layer = match parsed {
            Ok((layer, _)) => Some(Rc::new(layer)),
            Err(e) => {
                self.loading.pop();
                return Err(e);
            }
        };
        // Sublayers are read while this layer still counts as loading, so a loop back is cut.
        if let Some(l) = &layer {
            for s in &l.sublayers {
                if let Err(e) = self.load(s) {
                    self.loading.pop();
                    return Err(e);
                }
            }
        }
        self.loading.pop();
        self.layers.insert(id.to_string(), layer.clone());
        Ok(layer)
    }

    /// The layer stack of `id`, strongest first: the layer, then each sublayer's stack in order.
    fn stack(&mut self, id: &str) -> Result<Vec<Rc<Layer>>> {
        let mut out: Vec<(String, Rc<Layer>)> = Vec::new();
        let mut todo = vec![id.to_string()];
        while let Some(next) = todo.pop() {
            if out.iter().any(|(i, _)| *i == next) || out.len() >= MAX_LAYERS {
                continue;
            }
            if let Some(l) = self.load(&next)? {
                // Depth first, in order: push the sublayers reversed.
                todo.extend(l.sublayers.iter().rev().cloned());
                out.push((next, l));
            }
        }
        Ok(out.into_iter().map(|(_, l)| l).collect())
    }

    /// Composes the opinions `specs` (strongest first) of the prim at `at`. `stronger` are
    /// variant selections from a prim that references this one.
    fn compose(&mut self, specs: &[&Prim], at: &str, stronger: &[(String, String)], depth: usize) -> Result<Prim> {
        if depth > MAX_COMPOSE_DEPTH {
            return Err(FormatError::Unsupported(format!("USD: references nest deeper than {MAX_COMPOSE_DEPTH}")));
        }
        self.composed += 1;
        if self.composed > MAX_PRIMS {
            return Err(FormatError::Unsupported(format!("USD: the composed stage holds more than {MAX_PRIMS} prims")));
        }
        let Some(first) = specs.first() else { return Ok(Prim::default()) };
        let mut selections: Vec<(String, String)> = stronger.to_vec();
        for s in specs {
            selections.extend(s.selections.iter().cloned());
        }
        // Each opinion is followed by the bodies of the variants selected in it.
        let mut opinions: Vec<&Prim> = Vec::new();
        let mut bodies = 0usize;
        for &s in specs {
            let mut queue = vec![s];
            while let Some(op) = queue.pop() {
                opinions.push(op);
                for (set, variants) in op.variant_sets.iter().rev() {
                    let Some(choice) = selections.iter().find(|(name, _)| name == set).map(|(_, c)| c.clone()) else { continue };
                    match variants.iter().find(|(name, _)| *name == choice) {
                        Some((_, body)) if bodies < MAX_VARIANT_BODIES => {
                            bodies += 1;
                            selections.extend(body.selections.iter().cloned());
                            queue.push(body);
                        }
                        Some(_) => {}
                        None => self.warn(format!("variant `{choice}` of set `{set}` on `{at}` does not exist")),
                    }
                }
            }
        }
        let mut out = Prim { name: first.name.clone(), ..Prim::default() };
        for op in &opinions {
            if out.kind.is_empty() {
                out.kind = op.kind.clone();
            }
            out.defined |= op.defined;
            for a in &op.attrs {
                if !out.attrs.iter().any(|o| o.name == a.name) {
                    self.charge(a.value.as_ref().map_or(1, size))?;
                    out.attrs.push(a.clone());
                }
            }
            for r in &op.rels {
                if !out.rels.iter().any(|o| o.0 == r.0) {
                    out.rels.push(r.clone());
                }
            }
        }
        // References and payloads, strongest first, composed where they point.
        let mut targets: Vec<Prim> = Vec::new();
        let arcs: Vec<(String, String)> = opinions.iter().flat_map(|op| op.arcs.iter().cloned()).take(super::MAX_ARCS).collect();
        for (layer, path) in arcs {
            if let Some(t) = self.arc(&layer, &path, at, &selections, depth)? {
                targets.push(t);
            }
        }
        for t in &mut targets {
            if out.kind.is_empty() {
                out.kind = t.kind.clone();
            }
            out.defined |= t.defined;
            // Already charged when the target was composed: moved, not copied.
            for a in std::mem::take(&mut t.attrs) {
                if !out.attrs.iter().any(|o| o.name == a.name) {
                    out.attrs.push(a);
                }
            }
            for r in std::mem::take(&mut t.rels) {
                if !out.rels.iter().any(|o| o.0 == r.0) {
                    out.rels.push(r);
                }
            }
        }
        // Children, by name in the order they first appear.
        let mut names: Vec<&str> = Vec::new();
        for c in opinions.iter().flat_map(|o| o.children.iter()).chain(targets.iter().flat_map(|t| t.children.iter())) {
            if !names.contains(&c.name.as_str()) {
                names.push(&c.name);
            }
        }
        for name in names {
            let child_specs: Vec<&Prim> =
                opinions.iter().flat_map(|o| o.children.iter()).chain(targets.iter().flat_map(|t| t.children.iter())).filter(|c| c.name == name).collect();
            let child = self.compose(&child_specs, &format!("{at}/{name}"), &[], depth)?;
            out.children.push(child);
        }
        Ok(out)
    }

    /// The prim a reference or payload points at, composed, with its relationship targets moved
    /// to `at`. `None` (with a warning) when the layer or prim is missing or the arc loops.
    fn arc(&mut self, layer: &str, path: &str, at: &str, selections: &[(String, String)], depth: usize) -> Result<Option<Prim>> {
        let key = format!("{layer}<{path}>");
        if self.arcs.contains(&key) {
            self.warn(format!("`{at}` refers to itself through `{key}`; the loop was cut"));
            return Ok(None);
        }
        let stack = self.stack(layer)?;
        if stack.is_empty() {
            return Ok(None);
        }
        let path = if path.is_empty() {
            match stack.iter().find_map(|l| l.default_prim.clone()).or_else(|| stack.iter().find_map(|l| l.roots.first().map(|r| r.name.clone()))) {
                Some(p) => format!("/{p}"),
                None => {
                    self.warn(format!("layer `{layer}` has no prim to refer to"));
                    return Ok(None);
                }
            }
        } else {
            path.to_string()
        };
        let specs: Vec<&Prim> = stack.iter().filter_map(|l| find(&l.roots, &path)).collect();
        if specs.is_empty() {
            self.warn(format!("`{at}` refers to `{path}` in `{layer}`, which does not exist"));
            return Ok(None);
        }
        self.arcs.push(key);
        let composed = self.compose(&specs, at, selections, depth + 1);
        self.arcs.pop();
        let mut composed = composed?;
        remap(&mut composed, &path, at);
        Ok(Some(composed))
    }
}

/// Reads the layer `bytes` (named `id`) with everything it composes.
pub fn read_root(bytes: &[u8], id: &str, limits: &cm::Limits, resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<(cm::Scene, Stage)> {
    let (roots, stage, warnings) = composed_roots(bytes, id, limits, resolve)?;
    build(&roots, stage, warnings, limits)
}

/// The composed root prims of the layer `bytes` (named `id`), the stage and the warnings of
/// composing it: what [`read_root`] builds its scene from, for readers of other prim types.
pub(crate) fn composed_roots(
    bytes: &[u8],
    id: &str,
    limits: &cm::Limits,
    resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<(Vec<Prim>, Stage, Vec<String>)> {
    let mut c = Composer {
        resolve,
        limits,
        layers: HashMap::new(),
        loading: Vec::new(),
        arcs: Vec::new(),
        bytes: bytes.len(),
        prims: 0,
        composed: 0,
        numbers: 0,
        warnings: Vec::new(),
    };
    let (root, stage) = c.parse(bytes, id)?;
    let root = Rc::new(root);
    c.loading.push(id.to_string());
    for s in &root.sublayers {
        c.load(s)?;
    }
    c.loading.clear();
    c.layers.insert(id.to_string(), Some(root.clone()));
    let stack = c.stack(id)?;
    let mut names: Vec<String> = Vec::new();
    for r in stack.iter().flat_map(|l| l.roots.iter()) {
        if !names.contains(&r.name) {
            names.push(r.name.clone());
        }
    }
    let mut roots = Vec::new();
    for name in names {
        let specs: Vec<&Prim> = stack.iter().flat_map(|l| l.roots.iter()).filter(|r| r.name == name).collect();
        roots.push(c.compose(&specs, &format!("/{name}"), &[], 0)?);
    }
    let warnings = std::mem::take(&mut c.warnings);
    Ok((roots, stage, warnings))
}

/// Reads a `.usdz` package: its first file is the stage's layer, and the layers it refers to
/// come from the package.
pub fn read_package(bytes: &[u8], limits: &cm::Limits) -> Result<(cm::Scene, Stage)> {
    open_package(bytes, limits, &mut |root, id, resolve| read_root(root, id, limits, resolve))
}

/// The composed root prims of a `.usdz` package (see [`composed_roots`]).
pub(crate) fn package_roots(bytes: &[u8], limits: &cm::Limits) -> Result<(Vec<Prim>, Stage, Vec<String>)> {
    open_package(bytes, limits, &mut |root, id, resolve| composed_roots(root, id, limits, resolve))
}

/// Open a `.usdz` package and hand its first layer, that layer's name and a reader of the
/// package's other files to `read`.
fn open_package<T>(bytes: &[u8], limits: &cm::Limits, read: &mut dyn FnMut(&[u8], &str, &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<T>) -> Result<T> {
    let zip_err = |e: craft_zip::Error| FormatError::Malformed(format!("USD package (.usdz): {e}"));
    let max = limits.max_data_bytes as u64;
    let mut zip = craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: MAX_PACKAGE_ENTRIES, max_total_bytes: max }).map_err(zip_err)?;
    if zip.has_duplicate_names() {
        return bad("the package names a file twice");
    }
    let Some(root) = zip.names().find(|n| !n.ends_with('/')).map(|n| n.into_owned()) else {
        return bad("the package is empty");
    };
    let lower = root.to_ascii_lowercase();
    if !(lower.ends_with(".usda") || lower.ends_with(".usd") || lower.ends_with(".usdc")) {
        return bad(format!("the package's first file `{root}` is not a USD layer"));
    }
    let Some(root_bytes) = zip.read(&root, max).map_err(zip_err)? else {
        return bad("the package's first file cannot be read");
    };
    let mut resolve = |name: &str| zip.read(name, max).ok().flatten();
    read(&root_bytes, &root, &mut resolve)
}
