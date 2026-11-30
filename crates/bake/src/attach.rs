//! Put baked maps on the target's material: the colour map drives the base colour, the
//! occlusion map darkens it (multiplied in), and the normal map drives the surface normal, all
//! through the material's node graph (one is made, from the material's own numbers, when it has
//! none). A map already in the graph under the same file is not added twice.

use std::sync::Arc;

use modelcraft_scene::Material;
use modelcraft_scene::matgraph::{Blend, Graph, GraphError, NodeId, NodeKind};

/// Files of the maps to attach (any may be missing). The normal and occlusion files should hold
/// their values as they are (EXR): pictures with 8-bit samples are read as sRGB colour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attach {
    pub colour: Option<String>,
    pub occlusion: Option<String>,
    pub normal: Option<String>,
}

/// The surface node's input ports.
const BASE: usize = 0;
const NORMAL: usize = 4;

/// `material` with the maps linked in. Nothing to attach returns it unchanged.
pub fn attach(material: &Material, maps: &Attach) -> Result<Material, GraphError> {
    if maps.colour.is_none() && maps.occlusion.is_none() && maps.normal.is_none() {
        return Ok(material.clone());
    }
    let mut g: Graph = match &material.graph {
        Some(g) => (**g).clone(),
        None => {
            let mut g = Graph::new();
            let c = material.base_color;
            g.add(NodeKind::Surface {
                base_color: [c[0], c[1], c[2]],
                metallic: material.metallic,
                roughness: material.roughness,
                emission: material.emission,
            })?;
            g
        }
    };
    let surface = g.surface().map(|n| n.id).ok_or(GraphError::NoSurface)?;
    let image = |g: &mut Graph, path: &str| -> Result<NodeId, GraphError> {
        if let Some(n) = g.nodes.iter().find(|n| matches!(&n.kind, NodeKind::Image { path: p } if p == path)) {
            return Ok(n.id);
        }
        g.add(NodeKind::Image { path: path.to_string() })
    };
    let input = |g: &Graph, port: usize| g.surface().and_then(|n| n.inputs.get(port).copied().flatten());
    // The multiply an earlier attach put between the base colour and the occlusion map.
    let occlusion_mix = |g: &Graph| {
        input(g, BASE).filter(|m| {
            g.get(*m).is_some_and(|n| {
                matches!(n.kind, NodeKind::Mix { blend: Blend::Multiply })
                    && n.inputs.get(2).copied().flatten().and_then(|i| g.get(i)).is_some_and(|i| matches!(i.kind, NodeKind::Image { .. }))
            })
        })
    };
    if let Some(path) = &maps.colour {
        let img = image(&mut g, path)?;
        match occlusion_mix(&g) {
            // Keep the occlusion over the new colour.
            Some(mix) => g.link(mix, 1, Some(img))?,
            None => g.link(surface, BASE, Some(img))?,
        }
    }
    if let Some(path) = &maps.occlusion {
        let img = image(&mut g, path)?;
        if let Some(mix) = occlusion_mix(&g) {
            // An earlier occlusion map: this one takes its place.
            g.link(mix, 2, Some(img))?;
        } else {
            // Base colour × occlusion: whatever drives the base colour now (or its flat colour).
            let base = match input(&g, BASE) {
                Some(n) if n != img => n,
                _ => {
                    let flat = match g.surface().map(|n| &n.kind) {
                        Some(NodeKind::Surface { base_color, .. }) => *base_color,
                        _ => [0.8; 3],
                    };
                    g.add(NodeKind::Colour { color: flat })?
                }
            };
            let full = g.add(NodeKind::Value { value: 1.0 })?;
            let mix = g.add(NodeKind::Mix { blend: Blend::Multiply })?;
            g.link(mix, 0, Some(full))?;
            g.link(mix, 1, Some(base))?;
            g.link(mix, 2, Some(img))?;
            g.link(surface, BASE, Some(mix))?;
        }
    }
    if let Some(path) = &maps.normal {
        let img = image(&mut g, path)?;
        g.link(surface, NORMAL, Some(img))?;
    }
    g.validate()?;
    Ok(Material { graph: Some(Arc::new(g)), ..material.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_scene::matgraph::{Picture, Resolver};

    /// Pictures by name: "n" a tilted normal, "c" red, "o" half grey.
    struct Files;
    impl Resolver for Files {
        fn picture(&self, path: &str) -> Option<Arc<Picture>> {
            let rgb = match path {
                "n" => [0.7, 0.5, 0.9],
                "c" => [1.0, 0.0, 0.0],
                "o" => [0.5, 0.5, 0.5],
                _ => return None,
            };
            Some(Arc::new(Picture { width: 1, height: 1, rgb: vec![rgb] }))
        }
    }

    fn texel(m: &Option<modelcraft_scene::matgraph::Map>) -> [f32; 3] {
        let m = m.as_ref().expect("a map");
        m.rgb.first().copied().unwrap_or([f32::NAN; 3])
    }

    #[test]
    fn the_maps_drive_the_surface_and_the_material_keeps_its_numbers() {
        let mat = Material { base_color: [0.2, 0.4, 0.6, 1.0], roughness: 0.3, metallic: 0.1, ..Material::default() };
        let out = attach(&mat, &Attach { colour: Some("c".into()), occlusion: Some("o".into()), normal: Some("n".into()) }).unwrap();
        let g = out.graph.as_ref().unwrap();
        let c = g.compile(4, &Files).unwrap();
        let n = texel(&c.normal);
        assert!((n[0] - 0.7).abs() < 1e-4 && (n[2] - 0.9).abs() < 1e-4, "{n:?}");
        let b = texel(&c.base_color);
        assert!((b[0] - 0.5).abs() < 1e-4 && b[1].abs() < 1e-4, "red times half grey: {b:?}");
        assert!((c.flat_roughness - 0.3).abs() < 1e-6 && (c.flat_metallic - 0.1).abs() < 1e-6);
        // Attaching the same files again adds nothing.
        let again = attach(&out, &Attach { colour: Some("c".into()), occlusion: Some("o".into()), normal: Some("n".into()) }).unwrap();
        assert_eq!(again.graph.as_ref().unwrap().nodes.len(), g.nodes.len());
    }

    #[test]
    fn occlusion_alone_darkens_the_flat_colour_and_nothing_changes_nothing() {
        let mat = Material { base_color: [0.8, 0.8, 0.8, 1.0], ..Material::default() };
        let out = attach(&mat, &Attach { occlusion: Some("o".into()), ..Attach::default() }).unwrap();
        let c = out.graph.as_ref().unwrap().compile(4, &Files).unwrap();
        let b = texel(&c.base_color);
        assert!((b[0] - 0.4).abs() < 1e-4, "{b:?}");
        assert_eq!(attach(&mat, &Attach::default()).unwrap(), mat);
        // An existing graph keeps its nodes and gains the normal.
        let with = attach(&mat, &Attach { normal: Some("n".into()), ..Attach::default() }).unwrap();
        let more = attach(&with, &Attach { colour: Some("c".into()), ..Attach::default() }).unwrap();
        assert!(more.graph.as_ref().unwrap().compile(4, &Files).unwrap().normal.is_some());
    }
}
