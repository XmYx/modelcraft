use std::sync::OnceLock;

use glam::Vec3;
use proptest::prelude::*;
use rayon::prelude::*;

use crate::*;

fn fnv(h: &mut u64, bits: u32) {
    for b in bits.to_le_bytes() {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

fn hash_mesh(h: &mut u64, m: &MeshData) {
    for p in &m.positions {
        p.to_array().iter().for_each(|x| fnv(h, x.to_bits()));
    }
    for n in &m.normals {
        n.to_array().iter().for_each(|x| fnv(h, x.to_bits()));
    }
    for uv in &m.uvs {
        uv.to_array().iter().for_each(|x| fnv(h, x.to_bits()));
    }
    for w in &m.wind {
        w.iter().for_each(|x| fnv(h, x.to_bits()));
    }
    m.indices.iter().for_each(|&i| fnv(h, i));
}

fn hash_plant(p: &Plant) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    hash_mesh(&mut h, &p.wood);
    hash_mesh(&mut h, &p.blades);
    hash_mesh(&mut h, &p.leaf_shape);
    for l in &p.leaves {
        l.matrix.to_cols_array().iter().for_each(|x| fnv(&mut h, x.to_bits()));
        l.tint.iter().chain(l.wind.iter()).for_each(|x| fnv(&mut h, x.to_bits()));
    }
    for n in &p.skeleton.nodes {
        n.position.to_array().iter().for_each(|x| fnv(&mut h, x.to_bits()));
        fnv(&mut h, n.radius.to_bits());
    }
    h
}

/// Every preset at its default parameters, generated once for all tests.
fn presets() -> &'static Vec<(Species, Plant)> {
    static CELL: OnceLock<Vec<(Species, Plant)>> = OnceLock::new();
    CELL.get_or_init(|| Species::ALL.par_iter().map(|&s| (s, generate(&FloraParams::preset(s), 7).unwrap())).collect())
}

fn preset(s: Species) -> &'static Plant {
    presets().iter().find(|(k, _)| *k == s).map(|(_, p)| p).unwrap()
}

fn with_age(s: Species, age: f32) -> FloraParams {
    let mut p = FloraParams::preset(s);
    p.age = age;
    p
}

fn check_mesh(name: &str, m: &MeshData) {
    assert!(m.is_consistent(), "{name}: inconsistent buffers");
    for p in &m.positions {
        assert!(p.is_finite(), "{name}: position {p}");
    }
    for n in &m.normals {
        assert!((n.length() - 1.0).abs() < 1e-3, "{name}: normal {n} not unit");
    }
    for uv in &m.uvs {
        assert!(uv.is_finite(), "{name}: uv {uv}");
    }
    for w in &m.wind {
        assert!(w.iter().all(|x| (0.0..=1.0).contains(x)), "{name}: wind {w:?}");
    }
    for t in m.indices.as_chunks::<3>().0 {
        let (a, b, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
        let area = 0.5 * (b - a).cross(c - a).length();
        assert!(area > 1e-12, "{name}: degenerate triangle {t:?} ({a} {b} {c})");
    }
}

#[test]
fn same_seed_gives_identical_output_and_seeds_differ() {
    for s in [Species::Broadleaf, Species::Conifer, Species::Shrub, Species::Palm, Species::Grass, Species::Fern] {
        let p = with_age(s, FloraParams::preset(s).age.min(12.0));
        let a = generate(&p, 11).unwrap();
        let b = generate(&p, 11).unwrap();
        let c = generate(&p, 12).unwrap();
        assert_eq!(hash_plant(&a), hash_plant(&b), "{}: same seed differs", s.name());
        assert_ne!(hash_plant(&a), hash_plant(&c), "{}: seeds 11 and 12 agree", s.name());
    }
}

#[test]
fn every_preset_generates_valid_geometry() {
    for (s, plant) in presets() {
        let name = s.name();
        check_mesh(&format!("{name} wood"), &plant.wood);
        check_mesh(&format!("{name} blades"), &plant.blades);
        check_mesh(&format!("{name} leaf"), &plant.leaf_shape);
        if *s == Species::Grass {
            assert!(plant.wood.is_empty() && !plant.blades.is_empty(), "grass has blades and no wood");
        } else {
            assert!(!plant.wood.is_empty(), "{name}: no wood");
            assert!(!plant.leaves.is_empty(), "{name}: no leaves");
        }
        for l in &plant.leaves {
            assert!(l.matrix.is_finite(), "{name}: leaf matrix");
            assert!(l.matrix.y_axis.truncate().length() > 1e-5, "{name}: zero leaf");
            assert!(l.tint.iter().chain(l.wind.iter()).all(|x| (0.0..=1.0).contains(x)), "{name}: leaf tint/wind");
        }
        for n in &plant.skeleton.nodes {
            assert!(n.position.is_finite() && n.radius.is_finite() && n.radius > 0.0, "{name}: skeleton node");
        }
        let st = plant.stats;
        assert!(st.height.is_finite() && st.height > 0.0 && st.crown_radius.is_finite(), "{name}: stats {st:?}");
        assert!(plant.leaves.len() <= limits::DEFAULT_MAX_LEAVES as usize, "{name}: too many leaves");
    }
}

fn hostile() -> impl Strategy<Value = f32> {
    prop_oneof![Just(f32::NAN), Just(f32::INFINITY), Just(f32::NEG_INFINITY), Just(1.0e30f32), Just(-1.0e30f32), Just(0.0f32), -1.0e6f32..1.0e6f32,]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3))]
    #[test]
    fn caps_hold_for_hostile_parameters(
        species in 0usize..8,
        a in hostile(),
        b in hostile(),
        c in hostile(),
        d in hostile(),
        big in any::<u32>(),
    ) {
        let mut p = FloraParams::preset(Species::ALL[species]);
        p.age = a;
        p.internode_length = b;
        p.vigour = c;
        p.apical_control = d;
        p.leaf_length = a;
        p.sag = b;
        p.shadow_decay = c;
        p.tip_radius = d;
        p.pipe_exponent = a;
        p.branch_angle = b;
        p.light_weight = c;
        p.tropism_trunk = d;
        p.quality = a;
        p.bark_displacement = b;
        p.season = c;
        p.frond_length = d;
        p.blade_height = a;
        p.trunk_height = b;
        p.max_internodes = big;
        p.max_leaves = big;
        p.leaves_per_node = big;
        p.max_shoot_internodes = big;
        p.blade_count = big;
        p.frond_count = big;
        p.leaflets_per_side = big;
        let q = p.sanitized();
        match generate(&p, 3) {
            Ok(plant) => {
                prop_assert!(plant.skeleton.nodes.len() <= limits::HARD_MAX_INTERNODES as usize + 1 + 20_000);
                prop_assert!(plant.leaves.len() <= q.max_leaves as usize);
                prop_assert!(plant.leaves.len() <= limits::HARD_MAX_LEAVES as usize);
                prop_assert!(plant.wood.vertex_count() <= limits::MAX_WOOD_VERTICES);
                prop_assert!(plant.wood.is_consistent() && plant.blades.is_consistent());
                prop_assert!(plant.wood.positions.iter().all(|v| v.is_finite()));
                prop_assert!(plant.leaves.iter().all(|l| l.matrix.is_finite()));
                prop_assert!(plant.stats.height.is_finite());
            }
            Err(FloraError::Empty) => {}
        }
    }
}

#[test]
fn sanitize_makes_everything_finite_and_presets_are_in_range() {
    for s in Species::ALL {
        let p = FloraParams::preset(s);
        assert_eq!(p.sanitized(), p, "{}: preset outside its ranges", s.name());
        let mut bad = FloraParams::preset(s);
        bad.age = f32::NAN;
        bad.internode_length = f32::INFINITY;
        bad.leaf_color = [f32::NAN, -3.0, 9.0];
        bad.envelope_base = 1.0e9;
        bad.sanitize();
        assert!(bad.age.is_finite() && bad.internode_length.is_finite());
        assert!(bad.leaf_color.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(bad.envelope_base < bad.envelope_height);
    }
}

#[test]
fn pipe_model_holds_at_every_fork() {
    let p = with_age(Species::Broadleaf, 15.0);
    let plant = generate(&p, 5).unwrap();
    let skel = &plant.skeleton;
    let e = f64::from(p.pipe_exponent);
    let children = skel.children();
    let mut forks = 0;
    for (i, ch) in children.iter().enumerate() {
        if ch.is_empty() {
            continue;
        }
        let sum: f64 = ch.iter().map(|&j| f64::from(skel.nodes[j].radius).powf(e)).sum();
        let lhs = f64::from(skel.nodes[i].radius).powf(e);
        assert!((lhs - sum).abs() <= 1e-3 * lhs, "node {i}: {lhs} vs {sum}");
        if ch.len() > 1 {
            forks += 1;
        }
    }
    assert!(forks > 10, "only {forks} forks");
}

#[test]
fn allometry_of_presets() {
    let b = preset(Species::Broadleaf).stats;
    // An open-grown oak or maple of forty years stands 12 to 24 m tall.
    assert!((12.0..=24.0).contains(&b.height), "broadleaf height {b:?}");
    assert!((3.0..=12.0).contains(&b.crown_radius), "broadleaf crown {b:?}");

    let conifer = preset(Species::Conifer);
    let c = conifer.stats;
    assert!(c.height > 2.0 * c.crown_radius, "conifer not slender {c:?}");
    assert!((8.0..=25.0).contains(&c.height), "conifer height {c:?}");
    let top = conifer.skeleton.nodes.iter().max_by(|x, y| x.position.y.total_cmp(&y.position.y)).unwrap();
    assert_eq!(top.order, 0, "conifer's highest node is not on the leader");

    let birch = preset(Species::Birch).stats;
    assert!((9.0..=22.0).contains(&birch.height), "birch height {birch:?}");

    let willow = &preset(Species::Willow).skeleton;
    let tips = willow.tips();
    let drops: Vec<f32> = tips
        .iter()
        .filter(|&&t| willow.nodes[t].order >= 2)
        .filter_map(|&t| willow.axis_origin(t).map(|o| willow.nodes[t].position.y - willow.nodes[o].position.y))
        .collect();
    assert!(drops.len() > 20, "willow has few twigs");
    let mean = drops.iter().sum::<f32>() / drops.len() as f32;
    assert!(mean < 0.0, "willow twigs do not hang: mean rise {mean}");

    let shrub = preset(Species::Shrub).stats;
    assert!(shrub.stems >= 3, "shrub stems {shrub:?}");
    assert!((1.0..=3.0).contains(&shrub.height), "shrub height {shrub:?}");

    let palm = preset(Species::Palm).stats;
    assert!((5.0..=14.0).contains(&palm.height), "palm height {palm:?}");
    let grass = preset(Species::Grass).stats;
    assert!((0.2..=1.2).contains(&grass.height), "grass height {grass:?}");
    let fern = preset(Species::Fern).stats;
    assert!((0.3..=1.6).contains(&fern.height), "fern height {fern:?}");
}

#[test]
fn shedding_raises_the_lowest_live_branch_with_age() {
    let young = generate(&with_age(Species::Broadleaf, 12.0), 7).unwrap().stats;
    let old = preset(Species::Broadleaf).stats;
    assert!(old.lowest_branch > young.lowest_branch, "young {young:?} old {old:?}");

    let mut unshed = with_age(Species::Broadleaf, 22.0);
    unshed.shed_threshold = 0.0;
    unshed.crown_base = 0.0;
    let kept = generate(&unshed, 7).unwrap().stats;
    let shed = generate(&with_age(Species::Broadleaf, 22.0), 7).unwrap().stats;
    assert!(shed.lowest_branch >= kept.lowest_branch, "shed {shed:?} kept {kept:?}");
}

#[test]
fn lod_lowers_the_triangle_count() {
    let mut last = usize::MAX;
    for lod in 0..4 {
        let mut p = with_age(Species::Broadleaf, 15.0);
        p.lod = lod;
        let t = generate(&p, 9).unwrap().stats.triangles;
        assert!(t < last, "lod {lod}: {t} triangles, previous {last}");
        last = t;
    }
}

#[test]
fn sag_lowers_branch_tips() {
    let mut stiff = with_age(Species::Broadleaf, 20.0);
    stiff.sag = 0.0;
    let mut soft = stiff.clone();
    soft.sag = 20.0;
    let a = generate(&stiff, 4).unwrap();
    let b = generate(&soft, 4).unwrap();
    assert_eq!(a.skeleton.nodes.len(), b.skeleton.nodes.len());
    let tips: Vec<usize> = a.skeleton.tips().into_iter().filter(|&t| a.skeleton.nodes[t].order >= 1).collect();
    assert!(!tips.is_empty());
    let mean = |s: &Skeleton| tips.iter().map(|&t| s.nodes[t].position.y).sum::<f32>() / tips.len() as f32;
    let (ya, yb) = (mean(&a.skeleton), mean(&b.skeleton));
    assert!(yb < ya - 0.01, "sag did not lower tips: {ya} -> {yb}");
}

#[test]
fn leaf_shapes_are_small_valid_meshes() {
    for shape in [LeafShape::Ovate, LeafShape::Lanceolate, LeafShape::Lobed, LeafShape::Needles, LeafShape::Linear] {
        let m = leaf::shape_mesh(shape, 0.5, 20.0, 0.2);
        check_mesh(&format!("{shape:?}"), &m);
        assert!(m.triangle_count() <= 64 && m.triangle_count() >= 8, "{shape:?}: {}", m.triangle_count());
        assert!(m.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.x)));
        let top = m.positions.iter().fold(0.0f32, |a, p| a.max(p.y));
        assert!((top - 1.0).abs() < 0.35, "{shape:?}: length {top}");
    }
}

#[test]
fn deterministic_maths_matches_the_standard_library() {
    for i in -400..400 {
        let x = i as f64 * 0.037;
        assert!((dmath::sin64(x) - x.sin()).abs() < 1e-12, "sin {x}");
        assert!((dmath::cos64(x) - x.cos()).abs() < 1e-12, "cos {x}");
        assert!((dmath::exp64(x) - x.exp()).abs() <= 1e-12 * x.exp().max(1.0), "exp {x}");
        assert!((dmath::atan2_64(x, 0.7) - x.atan2(0.7)).abs() < 1e-12, "atan2 {x}");
        assert!((dmath::atan2_64(-0.3, x) - (-0.3f64).atan2(x)).abs() < 1e-12, "atan2 x {x}");
        let y = 0.001 + (i + 400) as f64 * 0.5;
        assert!((dmath::ln64(y) - y.ln()).abs() < 1e-12, "ln {y}");
    }
    assert!((dmath::acos64(0.3) - 0.3f64.acos()).abs() < 1e-12);
    assert!((dmath::powf64(2.5, 1.7) - 2.5f64.powf(1.7)).abs() < 1e-12);
}

#[test]
fn shadow_darkens_below_a_bud() {
    let grid = shadow::ShadowGrid::build(&[Vec3::new(0.0, 2.0, 0.0)], 0.25, 4, 0.5, 2.0);
    let open = grid.exposure(Vec3::new(0.0, 2.5, 0.0), 1.0, 0.5);
    let under = grid.exposure(Vec3::new(0.0, 1.5, 0.0), 1.0, 0.5);
    assert!(under < open, "{under} !< {open}");
    let dir = grid.optimal_direction(Vec3::new(0.0, 1.5, 0.0)).unwrap();
    assert!(dir.y > 0.5, "light direction {dir}");
}
