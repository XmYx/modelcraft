//! Plants as a primitive: a tree, a palm, a grass tuft or a fern grown by the plant generator
//! (`openflora`) and turned into polygons.
//!
//! The wood is one welded mesh (patch [`PATCH_WOOD`]); every leaf and blade is its own small
//! sheet (patch [`PATCH_LEAVES`]), placed where the generator put it. Faces carry the bark's
//! texture coordinates, each leaf's own, and a colour per corner (bark brown, the leaf's tint).
//! The same species, age and seed always give the same mesh.

use glam::{Mat4, Vec2, Vec3};
use openflora::{FloraParams, MeshData, Species};
use serde::{Deserialize, Serialize};

use crate::Polygon;
use crate::primitives_more::Parts;

/// The plants the primitive grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantSpecies {
    /// A round-crowned deciduous tree.
    #[default]
    Broadleaf,
    /// An evergreen with a single leader and whorled branches.
    Conifer,
    /// A slender tree with hanging twig tips.
    Birch,
    /// A weeping tree whose twigs hang in curtains.
    Willow,
    /// A woody plant of several stems and no trunk.
    Shrub,
    /// A ringed trunk with a crown of fronds.
    Palm,
    /// A tuft of blades.
    Grass,
    /// A rosette of fronds.
    Fern,
}

impl PlantSpecies {
    pub const ALL: [PlantSpecies; 8] = [
        PlantSpecies::Broadleaf,
        PlantSpecies::Conifer,
        PlantSpecies::Birch,
        PlantSpecies::Willow,
        PlantSpecies::Shrub,
        PlantSpecies::Palm,
        PlantSpecies::Grass,
        PlantSpecies::Fern,
    ];

    fn species(self) -> Species {
        match self {
            PlantSpecies::Broadleaf => Species::Broadleaf,
            PlantSpecies::Conifer => Species::Conifer,
            PlantSpecies::Birch => Species::Birch,
            PlantSpecies::Willow => Species::Willow,
            PlantSpecies::Shrub => Species::Shrub,
            PlantSpecies::Palm => Species::Palm,
            PlantSpecies::Grass => Species::Grass,
            PlantSpecies::Fern => Species::Fern,
        }
    }
}

/// Oldest plant the primitive grows, years.
pub const MAX_PLANT_AGE: f32 = 80.0;
/// Finest detail level (0 is the lightest mesh).
pub const MAX_PLANT_DETAIL: u32 = 3;
/// Most leaves at each detail level.
const LEAVES_AT_DETAIL: [u32; 4] = [1_500, 6_000, 20_000, 60_000];
/// The patch of the trunk and branches, and of the leaves and blades.
pub const PATCH_WOOD: u32 = 0;
pub const PATCH_LEAVES: u32 = 1;

const BARK: [f32; 4] = [0.33, 0.26, 0.2, 1.0];

/// Add the triangles of `mesh`, placed by `place`, to the polygon list.
fn append(positions: &mut Vec<Vec3>, polygons: &mut Vec<Polygon>, mesh: &MeshData, place: Option<Mat4>, patch: u32, color: [f32; 4]) {
    if !mesh.is_consistent() || mesh.positions.iter().any(|p| !p.is_finite()) {
        return;
    }
    let Ok(base) = u32::try_from(positions.len()) else { return };
    if base.checked_add(mesh.positions.len() as u32).is_none() {
        return;
    }
    match place {
        Some(m) if m.is_finite() => positions.extend(mesh.positions.iter().map(|p| m.transform_point3(*p))),
        Some(_) => return,
        None => positions.extend_from_slice(&mesh.positions),
    }
    for t in mesh.indices.as_chunks::<3>().0 {
        // A triangle that names a vertex twice has no area: the mesh builder would refuse it.
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            continue;
        }
        let uv = |i: u32| mesh.uvs.get(i as usize).copied().filter(|u| u.is_finite()).unwrap_or(Vec2::ZERO);
        polygons.push(Polygon {
            verts: vec![base + t[0], base + t[1], base + t[2]],
            uvs: Some(vec![uv(t[0]), uv(t[1]), uv(t[2])]),
            patch,
            colors: Some(vec![color; 3]),
            edges: None,
            normals: None,
            material: 0,
        });
    }
}

/// The positions and polygons of a plant, or `None` when nothing grew.
pub(crate) fn plant(species: PlantSpecies, age: f32, seed: u32, detail: u32, season: f32) -> Option<Parts> {
    let detail = detail.min(MAX_PLANT_DETAIL);
    let mut params = FloraParams::preset(species.species());
    params.age = if age.is_finite() { age.clamp(1.0, MAX_PLANT_AGE) } else { 10.0 };
    params.lod = MAX_PLANT_DETAIL - detail;
    params.max_leaves = LEAVES_AT_DETAIL.get(detail as usize).copied().unwrap_or(LEAVES_AT_DETAIL[0]);
    params.season = if season.is_finite() { season.clamp(0.0, 1.0) } else { 0.0 };
    let plant = openflora::generate(&params, u64::from(seed)).ok()?;
    let (mut positions, mut polygons) = (Vec::new(), Vec::new());
    append(&mut positions, &mut polygons, &plant.wood, None, PATCH_WOOD, BARK);
    append(&mut positions, &mut polygons, &plant.blades, None, PATCH_LEAVES, [0.25, 0.42, 0.12, 1.0]);
    for leaf in &plant.leaves {
        let tint = [leaf.tint[0], leaf.tint[1], leaf.tint[2], 1.0].map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.5 });
        append(&mut positions, &mut polygons, &plant.leaf_shape, Some(leaf.matrix), PATCH_LEAVES, tint);
    }
    if polygons.is_empty() { None } else { Some((positions, polygons)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn young(species: PlantSpecies, seed: u32) -> Primitive {
        Primitive::Plant { species, age: 6.0, seed, detail: 0, season: 0.0 }
    }

    #[test]
    fn every_species_builds_a_valid_mesh_with_wood_or_blades_and_leaves() {
        for species in PlantSpecies::ALL {
            let mesh = young(species, 3).build().unwrap_or_else(|e| panic!("{species:?}: {e}"));
            mesh.validate().unwrap_or_else(|e| panic!("{species:?}: {e:?}"));
            assert!(mesh.face_count() > 20, "{species:?} has {} faces", mesh.face_count());
            assert!(mesh.has_uvs(), "{species:?} lost its UVs");
            let (lo, hi) = mesh.bounds();
            assert!(lo.is_finite() && hi.is_finite() && hi.y > 0.05, "{species:?} stands up: {lo} to {hi}");
            assert!(lo.y > -1.0, "{species:?} grows from the ground: {lo}");
        }
    }

    #[test]
    fn a_branch_is_a_closed_tube_with_a_seam_in_its_uvs() {
        // Welded along its texture seam, the wood has edges whose two faces disagree on the UVs
        // there; left as open strips it would have none, and an export would create them.
        let mesh = young(PlantSpecies::Palm, 2).build().unwrap();
        let seams = (0..mesh.edge_count() as u32)
            .filter(|e| {
                let h = mesh.edge_half_edge(*e);
                let t = mesh.twin(h);
                if mesh.face_of(h) == modelcraft_mesh::NONE || mesh.face_of(t) == modelcraft_mesh::NONE {
                    return false;
                }
                let same = |a: u32, b: u32| (mesh.uv(a) - mesh.uv(b)).abs().max_element() <= 1e-5;
                !(same(h, mesh.next(t)) && same(mesh.next(h), t))
            })
            .count();
        assert!(seams > 0, "the trunk's seam is in its UVs");
    }

    #[test]
    fn the_same_seed_gives_the_same_plant_and_another_seed_another() {
        let a = young(PlantSpecies::Broadleaf, 5).build().unwrap();
        let b = young(PlantSpecies::Broadleaf, 5).build().unwrap();
        let c = young(PlantSpecies::Broadleaf, 6).build().unwrap();
        assert_eq!(a.positions(), b.positions());
        assert_ne!(a.positions(), c.positions());
    }

    #[test]
    fn detail_changes_the_face_count_and_hostile_numbers_are_put_in_range() {
        let light = Primitive::Plant { species: PlantSpecies::Broadleaf, age: 10.0, seed: 1, detail: 0, season: 0.0 }.build().unwrap();
        let fine = Primitive::Plant { species: PlantSpecies::Broadleaf, age: 10.0, seed: 1, detail: 2, season: 0.0 }.build().unwrap();
        assert!(fine.face_count() > light.face_count(), "{} against {}", fine.face_count(), light.face_count());
        let odd = Primitive::Plant { species: PlantSpecies::Shrub, age: f32::NAN, seed: u32::MAX, detail: u32::MAX, season: f32::INFINITY }.build().unwrap();
        odd.validate().unwrap();
        let json = serde_json::to_string(&young(PlantSpecies::Willow, 9)).unwrap();
        assert!(json.contains("\"kind\":\"plant\"") && json.contains("\"species\":\"willow\""), "{json}");
        assert_eq!(serde_json::from_str::<Primitive>(&json).unwrap(), young(PlantSpecies::Willow, 9));
    }
}
