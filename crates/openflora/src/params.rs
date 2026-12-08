//! Parameters in physical units, the species presets and sanitising.

use serde::{Deserialize, Serialize};

use crate::limits;

/// The kind of plant, which picks the generator and the preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Species {
    /// A decurrent, round-crowned deciduous tree with lobed leaves (oak or maple habit).
    #[default]
    Broadleaf,
    /// An excurrent evergreen with a single leader, whorled branches and needles (spruce habit).
    Conifer,
    /// A slender tree with ascending limbs and pendulous twigs.
    Birch,
    /// A weeping tree whose long twigs hang in curtains.
    Willow,
    /// A multi-stemmed woody plant 1 to 3 m tall without a trunk.
    Shrub,
    /// A single ringed trunk with a crown of arching pinnate fronds.
    Palm,
    /// A tuft of tapered, curved, twisted blades.
    Grass,
    /// A rosette of arching fronds with paired pinnae.
    Fern,
}

impl Species {
    /// Every species, in a fixed order.
    pub const ALL: [Species; 8] =
        [Species::Broadleaf, Species::Conifer, Species::Birch, Species::Willow, Species::Shrub, Species::Palm, Species::Grass, Species::Fern];

    /// A lower-case name for files and logs.
    pub fn name(self) -> &'static str {
        match self {
            Species::Broadleaf => "broadleaf",
            Species::Conifer => "conifer",
            Species::Birch => "birch",
            Species::Willow => "willow",
            Species::Shrub => "shrub",
            Species::Palm => "palm",
            Species::Grass => "grass",
            Species::Fern => "fern",
        }
    }

    /// True for the species grown by the self-organising woody model.
    pub fn is_woody(self) -> bool {
        matches!(self, Species::Broadleaf | Species::Conifer | Species::Birch | Species::Willow | Species::Shrub)
    }
}

/// The outline of the leaf mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LeafShape {
    /// Egg-shaped, widest below the middle.
    #[default]
    Ovate,
    /// Long and narrow, tapering to a point.
    Lanceolate,
    /// Ovate with four deep rounded lobes per side (oak-like sinuses).
    Lobed,
    /// A short shoot carrying two ranks of needles (conifer foliage).
    Needles,
    /// A strap-shaped leaflet (palm and fern pinnae).
    Linear,
}

/// How lateral buds are arranged around a shoot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Phyllotaxis {
    /// One bud per node, each turned by the divergence angle from the last (spiral).
    #[default]
    Alternate,
    /// Two buds per node facing each other, each pair turned 90° from the last (decussate).
    Opposite,
    /// Several buds per node on the trunk (whorls); branches use alternate buds.
    Whorled,
}

/// An optional volume that buds may not leave.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Envelope {
    /// No envelope.
    #[default]
    Free,
    /// An ellipsoid between `envelope_base` and `envelope_height`.
    Ellipsoid,
    /// A cone with its base at `envelope_base` and its tip at `envelope_height`.
    Cone,
}

/// Everything that shapes a plant. Lengths are metres, angles degrees, time years. Every field
/// has a default (the broadleaf preset), so partial JSON works; [`FloraParams::sanitize`] makes
/// any value safe, and [`crate::generate`] always sanitises a copy first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FloraParams {
    /// Which generator runs.
    pub species: Species,
    /// Age in years (one growth step per year), 1 to 120.
    pub age: f32,
    /// Most internodes the woody model may create (at most `limits::HARD_MAX_INTERNODES`).
    pub max_internodes: u32,

    // --- Woody growth ---
    /// Length of one internode in the first year, metres. It is also the shadow grid's voxel size
    /// (times `voxel_size`).
    pub internode_length: f32,
    /// Internodes shorten with age as `length / (1 + decay × year)`.
    pub internode_length_decay: f32,
    /// Vigour per unit of light at the base (α of the Borchert–Honda model).
    pub vigour: f32,
    /// Apical control λ in 0..1: above 0.5 favours main axes (excurrent), below favours laterals
    /// (decurrent).
    pub apical_control: f32,
    /// Most internodes one bud may produce in a year.
    pub max_shoot_internodes: u32,
    /// Angle between a lateral bud and its parent shoot, degrees.
    pub branch_angle: f32,
    /// Arrangement of lateral buds.
    pub phyllotaxis: Phyllotaxis,
    /// Turn between successive buds on the trunk, degrees (137.5 is the golden angle).
    pub divergence_angle: f32,
    /// Turn between successive buds on branches, degrees (180 gives flat two-ranked sprays).
    pub branch_divergence_angle: f32,
    /// Buds per whorl for [`Phyllotaxis::Whorled`].
    pub whorl_count: u32,
    /// With whorled phyllotaxis, put the trunk whorl only at the end of each year's shoot.
    pub annual_whorls: bool,
    /// Weight of a shoot's current direction when it extends.
    pub direction_weight: f32,
    /// Weight of the direction of most light.
    pub light_weight: f32,
    /// Gravitropism of the trunk (positive grows up, negative hangs).
    pub tropism_trunk: f32,
    /// Gravitropism of first-order branches.
    pub tropism_branch: f32,
    /// Gravitropism of twigs (second order and above); negative values hang.
    pub tropism_twig: f32,
    /// Weight of a random direction added to each new internode.
    pub jitter: f32,
    /// Years a lateral bud waits before it dies if it does not grow.
    pub bud_lifespan: u32,
    /// Shadow a bud casts on its own voxel (a).
    pub shadow_strength: f32,
    /// Shadow falls off as `a × decay^-q` with the layer `q` below the bud (b > 1).
    pub shadow_decay: f32,
    /// Layers of voxels a bud shadows below itself.
    pub shadow_depth: u32,
    /// Light reaching an unshaded bud (C).
    pub full_light: f32,
    /// Voxel size as a multiple of `internode_length`.
    pub voxel_size: f32,
    /// Branches whose light per internode stays below this for three years in a row are shed.
    pub shed_threshold: f32,
    /// Crown raising: branches on the trunk below this fraction of the plant's height are shed
    /// once they are three years old, leaving a clear bole (0 keeps every low branch).
    pub crown_base: f32,
    /// Optional crown envelope that clips buds.
    pub envelope: Envelope,
    /// Top of the envelope, metres.
    pub envelope_height: f32,
    /// Widest radius of the envelope, metres.
    pub envelope_radius: f32,
    /// Bottom of the envelope's crown, metres.
    pub envelope_base: f32,
    /// Stems rising from the ground (1 for a tree, several for a shrub).
    pub stems: u32,
    /// Lean of the stems from vertical, degrees.
    pub stem_spread: f32,
    /// Pipe-model exponent n in `r_parent^n = Σ r_child^n` (2 is da Vinci's rule).
    pub pipe_exponent: f32,
    /// Radius of a current-year twig, metres.
    pub tip_radius: f32,
    /// Extra trunk radius at the ground as a fraction of the trunk radius.
    pub flare: f32,
    /// Height of the flare in trunk radii.
    pub flare_height: f32,
    /// Multiplier on the elastic sag of branches under their weight (0 turns it off).
    pub sag: f32,

    // --- Geometry ---
    /// Mesh density, 0 to 1.
    pub quality: f32,
    /// Level of detail 0 (full) to 3 (coarsest).
    pub lod: u32,
    /// Depth of the bark relief as a fraction of the radius, 0 to 0.3.
    pub bark_displacement: f32,

    // --- Leaves ---
    /// Leaf outline.
    pub leaf_shape: LeafShape,
    /// Leaf length (for needles, the length of a needle-bearing shoot), metres.
    pub leaf_length: f32,
    /// Leaf width as a fraction of its length.
    pub leaf_width: f32,
    /// Fold along the midrib, degrees.
    pub leaf_fold: f32,
    /// Lengthwise curl of the blade, -1 to 1.
    pub leaf_curl: f32,
    /// Leaves per young internode.
    pub leaves_per_node: u32,
    /// Leaves sit on internodes younger than this many years.
    pub leaf_years: u32,
    /// Angle between a leaf and its twig, degrees.
    pub leaf_angle: f32,
    /// How much leaves droop on their petioles, 0 to 1.
    pub leaf_droop: f32,
    /// Most leaf instances (at most `limits::HARD_MAX_LEAVES`).
    pub max_leaves: u32,
    /// Season: 0 summer green to 1 full autumn colour.
    pub season: f32,
    /// Summer leaf colour, linear RGB.
    pub leaf_color: [f32; 3],
    /// Autumn leaf colour, linear RGB.
    pub autumn_color: [f32; 3],
    /// Random variation of leaf colour, 0 to 1.
    pub leaf_color_variation: f32,

    // --- Palm, grass and fern ---
    /// Palm trunk height, metres.
    pub trunk_height: f32,
    /// Palm trunk radius at the base, metres.
    pub trunk_radius: f32,
    /// Palm trunk lean, degrees.
    pub trunk_lean: f32,
    /// Fronds of a palm or fern.
    pub frond_count: u32,
    /// Frond length, metres.
    pub frond_length: f32,
    /// Leaflets (palm) or pinnae (fern) on each side of a frond.
    pub leaflets_per_side: u32,
    /// Grass blades in the tuft.
    pub blade_count: u32,
    /// Grass blade height, metres.
    pub blade_height: f32,
    /// Grass blade width at the base, metres.
    pub blade_width: f32,
    /// Total bend of a blade, radians.
    pub blade_curvature: f32,
    /// Most twist of a blade over its length, degrees.
    pub blade_twist: f32,
}

impl Default for FloraParams {
    fn default() -> Self {
        FloraParams::preset(Species::Broadleaf)
    }
}

fn fix(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    let v = if x.is_finite() { x } else { fallback };
    if v.is_finite() { v.max(lo).min(hi) } else { lo }
}

fn fixu(x: u32, lo: u32, hi: u32) -> u32 {
    x.max(lo).min(hi)
}

fn fix_color(c: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    [fix(c[0], 0.0, 1.0, fallback[0]), fix(c[1], 0.0, 1.0, fallback[1]), fix(c[2], 0.0, 1.0, fallback[2])]
}

impl FloraParams {
    fn broadleaf() -> FloraParams {
        FloraParams {
            species: Species::Broadleaf,
            age: 40.0,
            max_internodes: limits::DEFAULT_MAX_INTERNODES,
            internode_length: 0.30,
            internode_length_decay: 0.025,
            vigour: 2.0,
            apical_control: 0.52,
            max_shoot_internodes: 3,
            branch_angle: 45.0,
            phyllotaxis: Phyllotaxis::Alternate,
            divergence_angle: 137.5,
            branch_divergence_angle: 137.5,
            whorl_count: 3,
            annual_whorls: false,
            direction_weight: 1.0,
            light_weight: 0.35,
            tropism_trunk: 0.25,
            tropism_branch: 0.05,
            tropism_twig: -0.02,
            jitter: 0.12,
            bud_lifespan: 3,
            shadow_strength: 0.25,
            shadow_decay: 2.0,
            shadow_depth: 4,
            full_light: 1.0,
            voxel_size: 1.0,
            shed_threshold: 0.05,
            crown_base: 0.2,
            envelope: Envelope::Free,
            envelope_height: 18.0,
            envelope_radius: 8.0,
            envelope_base: 2.0,
            stems: 1,
            stem_spread: 15.0,
            pipe_exponent: 2.3,
            tip_radius: 0.004,
            flare: 0.7,
            flare_height: 1.5,
            sag: 6.0,
            quality: 0.7,
            lod: 0,
            bark_displacement: 0.08,
            leaf_shape: LeafShape::Lobed,
            leaf_length: 0.13,
            leaf_width: 0.62,
            leaf_fold: 15.0,
            leaf_curl: 0.12,
            leaves_per_node: 8,
            leaf_years: 2,
            leaf_angle: 55.0,
            leaf_droop: 0.3,
            max_leaves: limits::DEFAULT_MAX_LEAVES,
            season: 0.0,
            leaf_color: [0.065, 0.15, 0.035],
            autumn_color: [0.42, 0.17, 0.025],
            leaf_color_variation: 0.25,
            trunk_height: 7.0,
            trunk_radius: 0.18,
            trunk_lean: 8.0,
            frond_count: 22,
            frond_length: 3.0,
            leaflets_per_side: 40,
            blade_count: 80,
            blade_height: 0.5,
            blade_width: 0.008,
            blade_curvature: 0.8,
            blade_twist: 90.0,
        }
    }

    /// The preset for a species.
    pub fn preset(species: Species) -> FloraParams {
        let base = FloraParams::broadleaf();
        match species {
            Species::Broadleaf => base,
            Species::Conifer => FloraParams {
                species,
                age: 35.0,
                internode_length: 0.22,
                internode_length_decay: 0.015,
                vigour: 2.4,
                apical_control: 0.62,
                max_shoot_internodes: 3,
                branch_angle: 80.0,
                phyllotaxis: Phyllotaxis::Whorled,
                whorl_count: 5,
                annual_whorls: true,
                branch_divergence_angle: 180.0,
                light_weight: 0.15,
                tropism_trunk: 0.6,
                tropism_branch: 0.03,
                tropism_twig: 0.0,
                jitter: 0.06,
                bud_lifespan: 4,
                shed_threshold: 0.03,
                crown_base: 0.04,
                envelope: Envelope::Cone,
                envelope_height: 18.0,
                envelope_radius: 3.8,
                envelope_base: 0.0,
                tip_radius: 0.004,
                flare: 0.5,
                sag: 3.0,
                bark_displacement: 0.05,
                leaf_shape: LeafShape::Needles,
                leaf_length: 0.22,
                leaf_width: 0.5,
                leaf_fold: 0.0,
                leaf_curl: 0.05,
                leaves_per_node: 6,
                leaf_years: 5,
                leaf_angle: 20.0,
                leaf_droop: 0.1,
                leaf_color: [0.03, 0.075, 0.04],
                autumn_color: [0.03, 0.075, 0.04],
                leaf_color_variation: 0.15,
                ..base
            },
            Species::Birch => FloraParams {
                species,
                age: 30.0,
                internode_length: 0.22,
                internode_length_decay: 0.02,
                vigour: 2.2,
                apical_control: 0.56,
                branch_angle: 38.0,
                tropism_trunk: 0.3,
                tropism_branch: 0.12,
                tropism_twig: -0.18,
                jitter: 0.1,
                shed_threshold: 0.05,
                crown_base: 0.25,
                pipe_exponent: 2.3,
                tip_radius: 0.003,
                flare: 0.3,
                sag: 8.0,
                bark_displacement: 0.03,
                leaf_shape: LeafShape::Ovate,
                leaf_length: 0.065,
                leaf_width: 0.7,
                leaf_fold: 10.0,
                leaf_curl: 0.08,
                leaves_per_node: 7,
                leaf_angle: 60.0,
                leaf_droop: 0.45,
                leaf_color: [0.08, 0.18, 0.04],
                autumn_color: [0.5, 0.36, 0.03],
                ..base
            },
            Species::Willow => FloraParams {
                species,
                age: 30.0,
                internode_length: 0.35,
                internode_length_decay: 0.02,
                vigour: 2.4,
                apical_control: 0.5,
                max_shoot_internodes: 4,
                branch_angle: 40.0,
                tropism_trunk: 0.2,
                tropism_branch: 0.08,
                tropism_twig: -0.5,
                jitter: 0.1,
                shed_threshold: 0.02,
                crown_base: 0.15,
                tip_radius: 0.0035,
                flare: 0.6,
                sag: 12.0,
                bark_displacement: 0.1,
                leaf_shape: LeafShape::Lanceolate,
                leaf_length: 0.1,
                leaf_width: 0.18,
                leaf_fold: 20.0,
                leaf_curl: 0.1,
                leaves_per_node: 5,
                leaf_angle: 35.0,
                leaf_droop: 0.5,
                leaf_color: [0.08, 0.16, 0.045],
                autumn_color: [0.45, 0.38, 0.05],
                ..base
            },
            Species::Shrub => FloraParams {
                species,
                age: 10.0,
                max_internodes: 12_000,
                internode_length: 0.12,
                internode_length_decay: 0.0,
                vigour: 2.2,
                apical_control: 0.45,
                max_shoot_internodes: 3,
                branch_angle: 45.0,
                tropism_trunk: 0.15,
                tropism_branch: 0.05,
                tropism_twig: 0.0,
                jitter: 0.15,
                shed_threshold: 0.03,
                crown_base: 0.0,
                stems: 6,
                stem_spread: 18.0,
                pipe_exponent: 2.2,
                tip_radius: 0.002,
                flare: 0.0,
                sag: 2.0,
                bark_displacement: 0.0,
                leaf_shape: LeafShape::Ovate,
                leaf_length: 0.05,
                leaf_width: 0.55,
                leaves_per_node: 4,
                leaf_angle: 50.0,
                leaf_droop: 0.25,
                leaf_color: [0.05, 0.13, 0.035],
                autumn_color: [0.4, 0.08, 0.03],
                ..base
            },
            Species::Palm => FloraParams {
                species,
                age: 25.0,
                flare: 0.35,
                flare_height: 2.0,
                bark_displacement: 0.0,
                leaf_shape: LeafShape::Linear,
                leaf_length: 0.7,
                leaf_width: 0.07,
                leaf_fold: 25.0,
                leaf_curl: -0.1,
                leaf_color: [0.07, 0.15, 0.04],
                autumn_color: [0.3, 0.25, 0.06],
                trunk_height: 7.0,
                trunk_radius: 0.18,
                trunk_lean: 8.0,
                frond_count: 22,
                frond_length: 3.2,
                leaflets_per_side: 40,
                ..base
            },
            Species::Grass => FloraParams {
                species,
                age: 1.0,
                flare: 0.0,
                bark_displacement: 0.0,
                leaf_shape: LeafShape::Linear,
                leaf_length: 0.3,
                leaf_width: 0.05,
                leaf_color: [0.08, 0.17, 0.04],
                autumn_color: [0.35, 0.3, 0.12],
                blade_count: 80,
                blade_height: 0.5,
                blade_width: 0.008,
                blade_curvature: 0.8,
                blade_twist: 90.0,
                ..base
            },
            Species::Fern => FloraParams {
                species,
                age: 3.0,
                flare: 0.0,
                bark_displacement: 0.0,
                leaf_shape: LeafShape::Lanceolate,
                leaf_length: 0.13,
                leaf_width: 0.24,
                leaf_fold: 10.0,
                leaf_curl: -0.1,
                leaf_color: [0.06, 0.15, 0.035],
                autumn_color: [0.3, 0.18, 0.05],
                frond_count: 12,
                frond_length: 0.8,
                leaflets_per_side: 20,
                ..base
            },
        }
    }

    /// A sanitised copy.
    pub fn sanitized(&self) -> FloraParams {
        let mut p = self.clone();
        p.sanitize();
        p
    }

    /// Make every value finite and inside its documented range. A non-finite value falls back to
    /// the species preset.
    pub fn sanitize(&mut self) {
        let d = FloraParams::preset(self.species);
        self.age = fix(self.age, 1.0, limits::MAX_AGE_YEARS as f32, d.age);
        self.max_internodes = fixu(self.max_internodes, 16, limits::HARD_MAX_INTERNODES);
        self.internode_length = fix(self.internode_length, 0.02, 2.0, d.internode_length);
        self.internode_length_decay = fix(self.internode_length_decay, 0.0, 0.5, d.internode_length_decay);
        self.vigour = fix(self.vigour, 0.1, 10.0, d.vigour);
        self.apical_control = fix(self.apical_control, 0.05, 0.95, d.apical_control);
        self.max_shoot_internodes = fixu(self.max_shoot_internodes, 1, 12);
        self.branch_angle = fix(self.branch_angle, 5.0, 120.0, d.branch_angle);
        self.divergence_angle = fix(self.divergence_angle, 0.0, 360.0, d.divergence_angle);
        self.branch_divergence_angle = fix(self.branch_divergence_angle, 0.0, 360.0, d.branch_divergence_angle);
        self.whorl_count = fixu(self.whorl_count, 2, 8);
        self.direction_weight = fix(self.direction_weight, 0.0, 10.0, d.direction_weight);
        self.light_weight = fix(self.light_weight, 0.0, 10.0, d.light_weight);
        self.tropism_trunk = fix(self.tropism_trunk, -5.0, 5.0, d.tropism_trunk);
        self.tropism_branch = fix(self.tropism_branch, -5.0, 5.0, d.tropism_branch);
        self.tropism_twig = fix(self.tropism_twig, -5.0, 5.0, d.tropism_twig);
        self.jitter = fix(self.jitter, 0.0, 2.0, d.jitter);
        self.bud_lifespan = fixu(self.bud_lifespan, 1, 20);
        self.shadow_strength = fix(self.shadow_strength, 0.01, 10.0, d.shadow_strength);
        self.shadow_decay = fix(self.shadow_decay, 1.01, 10.0, d.shadow_decay);
        self.shadow_depth = fixu(self.shadow_depth, 1, 8);
        self.full_light = fix(self.full_light, 0.1, 10.0, d.full_light);
        self.voxel_size = fix(self.voxel_size, 0.25, 4.0, d.voxel_size);
        self.shed_threshold = fix(self.shed_threshold, 0.0, 2.0, d.shed_threshold);
        self.crown_base = fix(self.crown_base, 0.0, 0.8, d.crown_base);
        self.envelope_height = fix(self.envelope_height, 0.5, 200.0, d.envelope_height);
        self.envelope_radius = fix(self.envelope_radius, 0.2, 100.0, d.envelope_radius);
        self.envelope_base = fix(self.envelope_base, 0.0, 200.0, d.envelope_base);
        if self.envelope_base >= self.envelope_height * 0.9 {
            self.envelope_base = 0.0;
        }
        self.stems = fixu(self.stems, 1, 16);
        self.stem_spread = fix(self.stem_spread, 0.0, 60.0, d.stem_spread);
        self.pipe_exponent = fix(self.pipe_exponent, 1.5, 3.5, d.pipe_exponent);
        self.tip_radius = fix(self.tip_radius, 0.0005, 0.05, d.tip_radius);
        self.flare = fix(self.flare, 0.0, 3.0, d.flare);
        self.flare_height = fix(self.flare_height, 0.25, 5.0, d.flare_height);
        self.sag = fix(self.sag, 0.0, 50.0, d.sag);
        self.quality = fix(self.quality, 0.0, 1.0, d.quality);
        self.lod = fixu(self.lod, 0, 3);
        self.bark_displacement = fix(self.bark_displacement, 0.0, 0.3, d.bark_displacement);
        self.leaf_length = fix(self.leaf_length, 0.005, 3.0, d.leaf_length);
        self.leaf_width = fix(self.leaf_width, 0.02, 1.5, d.leaf_width);
        self.leaf_fold = fix(self.leaf_fold, 0.0, 80.0, d.leaf_fold);
        self.leaf_curl = fix(self.leaf_curl, -1.0, 1.0, d.leaf_curl);
        self.leaves_per_node = fixu(self.leaves_per_node, 0, 16);
        self.leaf_years = fixu(self.leaf_years, 1, 8);
        self.leaf_angle = fix(self.leaf_angle, 0.0, 120.0, d.leaf_angle);
        self.leaf_droop = fix(self.leaf_droop, 0.0, 1.0, d.leaf_droop);
        self.max_leaves = fixu(self.max_leaves, 0, limits::HARD_MAX_LEAVES);
        self.season = fix(self.season, 0.0, 1.0, d.season);
        self.leaf_color = fix_color(self.leaf_color, d.leaf_color);
        self.autumn_color = fix_color(self.autumn_color, d.autumn_color);
        self.leaf_color_variation = fix(self.leaf_color_variation, 0.0, 1.0, d.leaf_color_variation);
        self.trunk_height = fix(self.trunk_height, 0.3, 40.0, d.trunk_height);
        self.trunk_radius = fix(self.trunk_radius, 0.01, 2.0, d.trunk_radius);
        self.trunk_lean = fix(self.trunk_lean, 0.0, 45.0, d.trunk_lean);
        self.frond_count = fixu(self.frond_count, 1, limits::MAX_FRONDS);
        self.frond_length = fix(self.frond_length, 0.05, 8.0, d.frond_length);
        self.leaflets_per_side = fixu(self.leaflets_per_side, 1, limits::MAX_LEAFLETS_PER_SIDE);
        self.blade_count = fixu(self.blade_count, 1, limits::MAX_BLADES);
        self.blade_height = fix(self.blade_height, 0.02, 3.0, d.blade_height);
        self.blade_width = fix(self.blade_width, 0.001, 0.1, d.blade_width);
        self.blade_curvature = fix(self.blade_curvature, 0.0, 3.0, d.blade_curvature);
        self.blade_twist = fix(self.blade_twist, 0.0, 360.0, d.blade_twist);
    }
}
