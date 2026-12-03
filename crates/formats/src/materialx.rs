//! MaterialX surfaces (`.mtlx`) read into a ModelCraft material.
//!
//! The document is parsed by the shared `craft-materialx` crate (bounded: size, nesting and
//! element count), which resolves the surface shader's inputs for OpenPBR Surface, Standard
//! Surface and glTF PBR. This module maps them to [`Material`]: numbers become the material's own
//! values, and pictures become Image nodes of its material graph linked to the surface. What the
//! material cannot hold yet (subsurface, anisotropy, a coat normal, pictures on layers other than
//! base colour, metallic, roughness, emission and normal) is skipped and listed in the warnings.
//!
//! Writing MaterialX is not here: the shared crate writes texture inputs only, not numbers (see
//! `docs/architecture.md`, gaps).

use std::path::Path;
use std::sync::Arc;

use craft_materialx::{Document, Shader, Value};
use modelcraft_scene::Material;
use modelcraft_scene::matgraph::{Graph, NodeKind};

use crate::{FormatError, Result};

/// The file name extension.
pub const EXTENSION: &str = "mtlx";
/// Largest MaterialX file read (the shared parser's own cap).
pub const MAX_FILE: u64 = craft_materialx::MAX_BYTES as u64;

/// A material read from MaterialX, and what was left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub name: String,
    pub material: Material,
    pub warnings: Vec<String>,
}

/// What a shader input sets on a ModelCraft material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    BaseColor,
    Metallic,
    Roughness,
    Normal,
    Opacity,
    Emission,
    Coat,
    CoatRoughness,
    Sheen,
    SheenColor,
    Transmission,
}

impl Slot {
    /// The surface node's input a picture links to, where the graph has one.
    fn surface_port(self) -> Option<usize> {
        match self {
            Slot::BaseColor => Some(0),
            Slot::Metallic => Some(1),
            Slot::Roughness => Some(2),
            Slot::Emission => Some(3),
            Slot::Normal => Some(4),
            _ => None,
        }
    }
}

/// The slot each shader's input fills; inputs not listed are skipped with a warning.
fn slot(shader: Shader, input: &str) -> Option<Slot> {
    Some(match (shader, input) {
        (_, "base_color") => Slot::BaseColor,
        (Shader::OpenPbr, "base_metalness") | (Shader::StandardSurface, "metalness") | (Shader::GltfPbr, "metallic") => Slot::Metallic,
        (Shader::OpenPbr | Shader::StandardSurface, "specular_roughness") | (Shader::GltfPbr, "roughness") => Slot::Roughness,
        (Shader::OpenPbr, "geometry_normal") | (Shader::StandardSurface | Shader::GltfPbr, "normal") => Slot::Normal,
        (Shader::OpenPbr, "geometry_opacity") | (Shader::StandardSurface, "opacity") | (Shader::GltfPbr, "alpha") => Slot::Opacity,
        (Shader::OpenPbr | Shader::StandardSurface, "emission_color") | (Shader::GltfPbr, "emission") => Slot::Emission,
        (Shader::OpenPbr, "coat_weight") | (Shader::StandardSurface, "coat") | (Shader::GltfPbr, "clearcoat") => Slot::Coat,
        (Shader::OpenPbr | Shader::StandardSurface, "coat_roughness") | (Shader::GltfPbr, "clearcoat_roughness") => Slot::CoatRoughness,
        (Shader::OpenPbr, "fuzz_weight") | (Shader::StandardSurface, "sheen") => Slot::Sheen,
        (Shader::GltfPbr, "sheen_color") => Slot::SheenColor,
        (Shader::OpenPbr, "transmission_weight") | (Shader::StandardSurface | Shader::GltfPbr, "transmission") => Slot::Transmission,
        _ => return None,
    })
}

/// sRGB-encoded to linear, for a constant tagged as sRGB.
fn linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// A constant's first three channels (a single number is grey), linear.
fn colour(values: &[f32], colorspace: Option<&str>) -> [f32; 3] {
    let at = |i: usize| values.get(i).or(values.first()).copied().unwrap_or(0.0);
    let srgb = colorspace.is_some_and(|s| s.to_ascii_lowercase().contains("srgb"));
    [0, 1, 2].map(|i| {
        let v = at(i);
        let v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        if srgb { linear(v) } else { v }
    })
}

/// Read the MaterialX file at `path` (its first surface material, or the one named).
pub fn open(path: &Path, material: Option<&str>) -> Result<Imported> {
    let len = std::fs::metadata(path).map_err(|e| FormatError::io(path, e))?.len();
    if len > MAX_FILE {
        return Err(FormatError::Malformed(format!("a MaterialX file is at most {MAX_FILE} bytes")));
    }
    let bytes = std::fs::read(path).map_err(|e| FormatError::io(path, e))?;
    read(&bytes, path.parent(), material)
}

/// Read a MaterialX document; picture paths are taken relative to `dir` when they are relative.
pub fn read(bytes: &[u8], dir: Option<&Path>, material: Option<&str>) -> Result<Imported> {
    let doc = Document::parse(bytes).map_err(|e| FormatError::Malformed(e.to_string()))?;
    let found = doc.read_material(material).map_err(|e| FormatError::Malformed(e.to_string()))?;
    let mut warnings = found.warnings.clone();
    let mut m = Material { base_color: [0.8, 0.8, 0.8, 1.0], metallic: 0.0, roughness: 0.5, ..Material::default() };
    let mut graph = Graph::with_surface();
    let surface = graph.surface().map(|n| n.id);
    let mut pictures = 0usize;
    let mut sheen_color: Option<[f32; 3]> = None;
    for (input, value) in &found.inputs {
        let Some(s) = slot(found.shader, input) else {
            warnings.push(format!("{input} is not supported yet and was skipped"));
            continue;
        };
        match value {
            Value::Constant { values, colorspace } => {
                let c = colour(values, colorspace.as_deref());
                let first = values.first().copied().unwrap_or(0.0);
                match s {
                    Slot::BaseColor => m.base_color = [c[0].min(1.0), c[1].min(1.0), c[2].min(1.0), m.base_color[3]],
                    Slot::Metallic => m.metallic = unit(first),
                    Slot::Roughness => m.roughness = unit(first),
                    Slot::Opacity => m.base_color[3] = unit(first),
                    Slot::Emission => {
                        // Brighter than white becomes strength; the colour keeps its hue.
                        let peak = c[0].max(c[1]).max(c[2]);
                        if peak > 0.0 {
                            m.emission = c.map(|x| x / peak);
                            m.emission_strength = peak.min(1e4);
                        }
                    }
                    Slot::Coat => m.coat = unit(first),
                    Slot::CoatRoughness => m.coat_roughness = unit(first),
                    Slot::Sheen => m.sheen = unit(first),
                    Slot::SheenColor => sheen_color = Some(c),
                    Slot::Transmission => m.transmission = unit(first),
                    Slot::Normal => warnings.push(format!("{input} holds a number, not a normal map; it was skipped")),
                }
            }
            Value::Image(file) => {
                let (Some(port), Some(surface)) = (s.surface_port(), surface) else {
                    warnings.push(format!("a picture on {input} is not supported yet; it was skipped"));
                    continue;
                };
                let p = Path::new(file);
                let resolved = match dir {
                    Some(d) if p.is_relative() => d.join(p),
                    _ => p.to_path_buf(),
                };
                let node = graph.add(NodeKind::Image { path: resolved.display().to_string() }).map_err(|e| FormatError::Malformed(e.to_string()))?;
                let _ = graph.rename(node, input);
                graph.link(surface, port, Some(node)).map_err(|e| FormatError::Malformed(e.to_string()))?;
                pictures += 1;
                if s == Slot::Emission && m.emission_strength == 0.0 {
                    m.emission_strength = 1.0;
                }
            }
        }
    }
    // glTF's sheen is a colour: its brightness is the amount.
    if let Some(c) = sheen_color {
        m.sheen = unit(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]);
    }
    if found.displacement.is_some() {
        warnings.push("displacement is not supported yet and was skipped".into());
    }
    if found.uv_tiling != [1.0, 1.0] && pictures > 0 {
        warnings.push(format!("pictures repeat {} by {} times in the file; they are used once across the surface", found.uv_tiling[0], found.uv_tiling[1]));
    }
    if pictures > 0 {
        // The surface node's own numbers are the material's, for inputs without a picture.
        if let Some(surface) = surface {
            let kind = NodeKind::Surface {
                base_color: [m.base_color[0], m.base_color[1], m.base_color[2]],
                metallic: m.metallic,
                roughness: m.roughness,
                emission: m.emission.map(|c| c * m.emission_strength),
            };
            graph.set(surface, kind).map_err(|e| FormatError::Malformed(e.to_string()))?;
        }
        m.graph = Some(Arc::new(graph));
    }
    Ok(Imported { name: found.name, material: m, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(body: &str) -> Vec<u8> {
        format!(r#"<?xml version="1.0"?><materialx version="1.39" colorspace="lin_rec709">{body}</materialx>"#).into_bytes()
    }

    #[test]
    fn an_open_pbr_surface_maps_its_numbers_and_says_what_it_skipped() {
        let bytes = doc(r#"
            <open_pbr_surface name="SR_gold" type="surfaceshader">
              <input name="base_color" type="color3" value="0.9, 0.6, 0.2" />
              <input name="base_metalness" type="float" value="1" />
              <input name="specular_roughness" type="float" value="0.25" />
              <input name="coat_weight" type="float" value="0.5" />
              <input name="transmission_weight" type="float" value="2" />
              <input name="subsurface_weight" type="float" value="0.3" />
            </open_pbr_surface>
            <surfacematerial name="Gold" type="material">
              <input name="surfaceshader" type="surfaceshader" nodename="SR_gold" />
            </surfacematerial>"#);
        let got = read(&bytes, None, None).unwrap();
        assert_eq!(got.name, "Gold");
        let m = &got.material;
        assert_eq!(m.base_color, [0.9, 0.6, 0.2, 1.0]);
        assert_eq!((m.metallic, m.roughness, m.coat), (1.0, 0.25, 0.5));
        assert_eq!(m.transmission, 1.0, "clamped to 0..1");
        assert!(m.graph.is_none(), "no pictures, no graph");
        assert!(got.warnings.iter().any(|w| w.contains("subsurface_weight")), "{:?}", got.warnings);
    }

    #[test]
    fn standard_surface_pictures_become_image_nodes_linked_to_the_surface() {
        let bytes = doc(r#"
            <nodegraph name="NG">
              <image name="albedo" type="color3"><input name="file" type="filename" value="tex/albedo.png" /></image>
              <output name="out" type="color3" nodename="albedo" />
            </nodegraph>
            <standard_surface name="SR" type="surfaceshader">
              <input name="base_color" type="color3" nodegraph="NG" output="out" />
              <input name="specular_roughness" type="float" value="0.4" />
              <input name="emission_color" type="color3" value="2, 1, 0" />
              <input name="emission" type="float" value="1" />
            </standard_surface>
            <surfacematerial name="Painted" type="material">
              <input name="surfaceshader" type="surfaceshader" nodename="SR" />
            </surfacematerial>"#);
        let got = read(&bytes, Some(Path::new("/lib/mats")), None).unwrap();
        let m = &got.material;
        assert_eq!(m.roughness, 0.4);
        assert_eq!((m.emission, m.emission_strength), ([1.0, 0.5, 0.0], 2.0), "brighter than white is strength");
        let g = m.graph.as_ref().expect("a graph for the picture");
        let image = g.nodes.iter().find(|n| matches!(n.kind, NodeKind::Image { .. })).expect("an image node");
        assert!(matches!(&image.kind, NodeKind::Image { path } if Path::new(path) == Path::new("/lib/mats/tex/albedo.png")), "{:?}", image.kind);
        let surface = g.surface().unwrap();
        assert_eq!(surface.inputs[0], Some(image.id), "linked to base colour");
        assert!(matches!(surface.kind, NodeKind::Surface { roughness, .. } if roughness == 0.4), "the surface keeps the numbers");
    }

    #[test]
    fn srgb_constants_are_made_linear_and_hostile_documents_are_refused() {
        let bytes = doc(r#"
            <gltf_pbr name="SR" type="surfaceshader">
              <input name="base_color" type="color3" value="0.5, 0.5, 0.5" colorspace="srgb_texture" />
              <input name="alpha" type="float" value="0.25" />
              <input name="sheen_color" type="color3" value="1, 1, 1" />
            </gltf_pbr>
            <surfacematerial name="Grey" type="material">
              <input name="surfaceshader" type="surfaceshader" nodename="SR" />
            </surfacematerial>"#);
        let m = read(&bytes, None, None).unwrap().material;
        assert!((m.base_color[0] - 0.214).abs() < 1e-3, "{:?}", m.base_color);
        assert_eq!(m.base_color[3], 0.25);
        assert!((m.sheen - 1.0).abs() < 1e-4);
        for bad in [&b"not xml"[..], b"<other/>", b"<materialx version=\"1.39\"></materialx>"] {
            assert!(read(bad, None, None).is_err());
        }
        let deep = format!("<materialx>{}{}</materialx>", "<a>".repeat(10_000), "</a>".repeat(10_000));
        assert!(read(deep.as_bytes(), None, None).is_err(), "nesting is bounded");
    }
}
