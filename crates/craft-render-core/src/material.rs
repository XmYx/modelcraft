//! Surface description. The parameters follow the OpenPBR Surface specification (Academy
//! Software Foundation, v1.1): a fuzz layer over a coat over a base that mixes metal with a
//! dielectric, which in turn is opaque (diffuse), scatters light inside the object (subsurface) or
//! is transmissive.

use craft_texture::Image;
use craft_texture::mip::{MipChain, MipMinFilter, MipSampler, TexelFilter};
use glam::{Vec2, Vec3, Vec3A};

/// An index into [`crate::Scene::textures`].
pub type TextureId = u32;

/// How a material's image maps are placed on the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapProjection {
    /// The mesh's texture coordinates.
    #[default]
    Uv,
    /// Three planar projections along the world axes, blended by how much the surface faces
    /// each axis (`|n|` to the power of the sharpness). Needs no texture coordinates.
    Triplanar,
}

/// How an image map is filtered when the surface shows it smaller than its texels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapFilter {
    /// Trilinear: bilinear in the two mip levels nearest the ray's footprint, blended
    /// (Williams 1983, "Pyramidal Parametrics"). A magnified map reads level 0 only.
    #[default]
    Mipmapped,
    /// Bilinear in the full-size image only.
    Bilinear,
}

/// Smallest and largest triplanar scale (world units per repeat of the image).
pub const MIN_TRIPLANAR_SCALE: f32 = 1e-4;
pub const MAX_TRIPLANAR_SCALE: f32 = 1e4;
/// Smallest and largest triplanar blend sharpness (the exponent on `|n|`).
pub const MIN_TRIPLANAR_SHARPNESS: f32 = 1.0;
pub const MAX_TRIPLANAR_SHARPNESS: f32 = 64.0;

/// How every image map of a material is projected and filtered. Normal and bump maps always use
/// the texture coordinates and the full-size image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapSampling {
    pub projection: MapProjection,
    /// World units one repeat of the image covers, for [`MapProjection::Triplanar`].
    pub triplanar_scale: f32,
    /// Exponent on `|n|` per axis for the triplanar blend: higher gives narrower seams.
    pub triplanar_sharpness: f32,
    pub filter: MapFilter,
}

impl Default for MapSampling {
    fn default() -> Self {
        MapSampling { projection: MapProjection::Uv, triplanar_scale: 1.0, triplanar_sharpness: 4.0, filter: MapFilter::Mipmapped }
    }
}

impl MapSampling {
    /// Scale and sharpness clamped to their ranges; non-finite values become the defaults.
    pub fn sanitized(self) -> MapSampling {
        let d = MapSampling::default();
        MapSampling {
            triplanar_scale: if self.triplanar_scale.is_finite() {
                self.triplanar_scale.clamp(MIN_TRIPLANAR_SCALE, MAX_TRIPLANAR_SCALE)
            } else {
                d.triplanar_scale
            },
            triplanar_sharpness: if self.triplanar_sharpness.is_finite() {
                self.triplanar_sharpness.clamp(MIN_TRIPLANAR_SHARPNESS, MAX_TRIPLANAR_SHARPNESS)
            } else {
                d.triplanar_sharpness
            },
            ..self
        }
    }
}

/// Where a map is read: the texture coordinate, the world position and normal (triplanar), and
/// the width of the ray's footprint there (mip level).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapPoint {
    pub uv: Vec2,
    /// World position.
    pub p: Vec3A,
    /// Interpolated normal before normal or bump maps (either side; only `|n|` is read).
    pub n: Vec3A,
    /// Width of the ray cone on the surface, in world units (0: the sharpest level).
    pub footprint: f32,
    /// Texture-coordinate units per world unit along the triangle (see [`crate::Scene::surface`]).
    pub uv_density: f32,
}

impl MapPoint {
    /// A point known only by its texture coordinate: full-size image, texture coordinates.
    pub fn uv(uv: Vec2) -> MapPoint {
        MapPoint { uv, ..MapPoint::default() }
    }
}

/// Level of detail of a footprint `width` (world units) on a `w` × `h` image read at `density`
/// texture-coordinate units per world unit: `log2` of the texels across the footprint, the
/// isotropic estimate of ray cones (Akenine-Möller, Nilsson, Andersson, Barré-Brisebois, Toth and
/// Karras, "Texture Level of Detail Strategies for Real-Time Ray Tracing", Ray Tracing Gems,
/// 2019): `λ = log2(width × density × sqrt(w × h))`. Not finite or at most 0: level 0.
#[inline]
pub fn map_lod(width: f32, density: f32, w: u32, h: u32) -> f32 {
    (width * density * ((w as f32) * (h as f32)).sqrt()).log2()
}

/// Image `id` at `uv` (repeating) and level of detail `lod`: trilinear in its mip chain when
/// `filter` asks for it, the chain exists and `lod` is above 0; else bilinear in the image.
#[inline]
fn sample_level(id: TextureId, uv: Vec2, lod: f32, filter: MapFilter, textures: &[Image], mips: &[Option<MipChain>]) -> Option<[f32; 4]> {
    let img = textures.get(id as usize)?;
    if filter == MapFilter::Mipmapped
        && lod.is_finite()
        && lod > 0.0
        && let Some(Some(chain)) = mips.get(id as usize)
    {
        let sampler = MipSampler::new(MipMinFilter::LinearMipmapLinear, TexelFilter::Linear, [true, true]);
        if let Ok(s) = chain.sample_lod(uv.x, uv.y, lod, &sampler) {
            return Some(s);
        }
    }
    Some(img.sample(uv.x, uv.y, true))
}

/// The triplanar texture coordinates of `p` along x, y and z (before the scale): the image's
/// up is world up on the side faces.
#[inline]
pub fn triplanar_uvs(p: Vec3A) -> [Vec2; 3] {
    [Vec2::new(p.z, -p.y), Vec2::new(p.x, p.z), Vec2::new(p.x, -p.y)]
}

/// The triplanar blend weights of a normal, summing to 1; `None` for a zero or non-finite normal.
#[inline]
pub fn triplanar_weights(n: Vec3A, sharpness: f32) -> Option<[f32; 3]> {
    let a = n.abs();
    let w = [a.x, a.y, a.z].map(|c| if c > 0.0 { c.powf(sharpness) } else { 0.0 });
    let sum = w[0] + w[1] + w[2];
    (sum > 0.0 && sum.is_finite()).then(|| w.map(|c| c / sum))
}

/// A surface material. Colours are linear; textures multiply the value they belong to.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// Diffuse reflectance of the dielectric base and reflectance at normal incidence of the metal.
    pub base_color: Vec3,
    pub base_weight: f32,
    /// Roughness of the diffuse base (0 is Lambert; higher flattens it as Oren–Nayar does).
    pub base_diffuse_roughness: f32,
    /// 0 = dielectric, 1 = metal.
    pub base_metalness: f32,
    pub specular_weight: f32,
    /// Tints the dielectric reflection; for metal, the colour towards grazing angles.
    pub specular_color: Vec3,
    /// Perceptual roughness of the specular lobe; the microfacet width is its square.
    pub specular_roughness: f32,
    /// 0 is isotropic; 1 stretches highlights fully along the tangent.
    pub specular_roughness_anisotropy: f32,
    /// Index of refraction of the dielectric base.
    pub specular_ior: f32,
    /// 0 = opaque (diffuse) base, 1 = light passes through the dielectric base.
    pub transmission_weight: f32,
    pub transmission_color: Vec3,
    /// Distance at which light inside has `transmission_color`; 0 tints at the surface instead.
    pub transmission_depth: f32,
    /// Share of the light under an opaque dielectric base that scatters inside the object (a random
    /// walk, [`crate::subsurface`]) instead of being reflected diffusely.
    pub subsurface_weight: f32,
    /// The colour the object shows from light scattered inside it, under even light.
    pub subsurface_color: Vec3,
    /// Mean free path inside, in scene units: how far light goes before it scatters.
    pub subsurface_radius: f32,
    /// Multiplies `subsurface_radius` per colour channel (red usually travels furthest).
    pub subsurface_radius_scale: Vec3,
    /// Mean cosine of the scattering angle inside: below 0 backwards, 0 even, above 0 forwards.
    pub subsurface_anisotropy: f32,
    pub coat_weight: f32,
    pub coat_color: Vec3,
    pub coat_roughness: f32,
    pub coat_ior: f32,
    /// A layer of fibres standing on the surface (cloth, dust, peach fuzz).
    pub fuzz_weight: f32,
    pub fuzz_color: Vec3,
    pub fuzz_roughness: f32,
    /// A thin transparent film on the dielectric base that colours its reflection by interference.
    pub thin_film_weight: f32,
    /// Film thickness in micrometres.
    pub thin_film_thickness: f32,
    pub thin_film_ior: f32,
    pub emission_color: Vec3,
    /// Emitted luminance scale (radiance = colour × luminance, in scene units).
    pub emission_luminance: f32,
    /// Emit from both faces instead of the front (counter-clockwise) face only.
    pub emission_two_sided: bool,
    /// 1 is solid; lower values let rays pass straight through (cut-outs).
    pub geometry_opacity: f32,

    pub base_color_texture: Option<TextureId>,
    /// Multiplies the roughness (reads the green channel, as glTF packs it).
    pub roughness_texture: Option<TextureId>,
    /// Multiplies the metalness (reads the blue channel, as glTF packs it).
    pub metalness_texture: Option<TextureId>,
    /// Tangent-space normal map (red and green are x and y in 0..1, blue is z).
    pub normal_texture: Option<TextureId>,
    pub normal_scale: f32,
    /// Multiplies the opacity (reads alpha for colour images, the value for grey ones).
    pub opacity_texture: Option<TextureId>,
    /// Height map for bump mapping (grey value), in units of `bump_scale`.
    pub bump_texture: Option<TextureId>,
    pub bump_scale: f32,
    /// Projection and filtering of the base colour, roughness, metalness and opacity maps.
    pub map_sampling: MapSampling,
}

impl Default for Material {
    fn default() -> Self {
        Material {
            base_color: Vec3::splat(0.8),
            base_weight: 1.0,
            base_diffuse_roughness: 0.0,
            base_metalness: 0.0,
            specular_weight: 1.0,
            specular_color: Vec3::ONE,
            specular_roughness: 0.3,
            specular_roughness_anisotropy: 0.0,
            specular_ior: 1.5,
            transmission_weight: 0.0,
            transmission_color: Vec3::ONE,
            transmission_depth: 0.0,
            subsurface_weight: 0.0,
            subsurface_color: Vec3::splat(0.8),
            subsurface_radius: 1.0,
            subsurface_radius_scale: Vec3::new(1.0, 0.5, 0.25),
            subsurface_anisotropy: 0.0,
            coat_weight: 0.0,
            coat_color: Vec3::ONE,
            coat_roughness: 0.0,
            coat_ior: 1.6,
            fuzz_weight: 0.0,
            fuzz_color: Vec3::ONE,
            fuzz_roughness: 0.5,
            thin_film_weight: 0.0,
            thin_film_thickness: 0.5,
            thin_film_ior: 1.4,
            emission_color: Vec3::ONE,
            emission_luminance: 0.0,
            emission_two_sided: false,
            geometry_opacity: 1.0,
            base_color_texture: None,
            roughness_texture: None,
            metalness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            opacity_texture: None,
            bump_texture: None,
            bump_scale: 1.0,
            map_sampling: MapSampling::default(),
        }
    }
}

fn unit(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { fallback }
}

fn color(c: Vec3) -> Vec3 {
    if c.is_finite() { c.clamp(Vec3::ZERO, Vec3::ONE) } else { Vec3::ZERO }
}

fn ior(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(1.0, 5.0) } else { fallback }
}

/// The numbers the scattering model reads at one point, after textures.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceParams {
    pub base: Vec3A,
    pub diffuse_roughness: f32,
    pub metalness: f32,
    pub specular_weight: f32,
    pub specular_color: Vec3A,
    pub roughness: f32,
    pub anisotropy: f32,
    pub ior: f32,
    pub transmission: f32,
    pub transmission_tint: Vec3A,
    /// Share of the light under the interface that takes a subsurface walk (already zero where the
    /// base is metal or fully transmissive).
    pub subsurface: f32,
    pub coat: f32,
    pub coat_color: Vec3A,
    pub coat_roughness: f32,
    pub coat_ior: f32,
    pub fuzz: f32,
    pub fuzz_color: Vec3A,
    pub fuzz_roughness: f32,
    pub thin_film: f32,
    pub thin_film_thickness: f32,
    pub thin_film_ior: f32,
}

impl Material {
    /// A matte surface.
    pub fn diffuse(color: Vec3) -> Material {
        Material { base_color: color, specular_weight: 0.0, ..Material::default() }
    }
    /// A metal.
    pub fn metal(color: Vec3, roughness: f32) -> Material {
        Material { base_color: color, base_metalness: 1.0, specular_roughness: roughness, ..Material::default() }
    }
    /// Clear glass (or any dielectric you can see through).
    pub fn glass(ior: f32, roughness: f32) -> Material {
        Material { base_color: Vec3::ONE, transmission_weight: 1.0, specular_ior: ior, specular_roughness: roughness, ..Material::default() }
    }
    /// A black surface that emits `radiance` from its front face.
    pub fn emitter(radiance: Vec3) -> Material {
        let scale = radiance.max_element().max(0.0);
        let color = if scale > 0.0 { radiance / scale } else { Vec3::ZERO };
        Material { base_color: Vec3::ZERO, specular_weight: 0.0, emission_color: color, emission_luminance: scale, ..Material::default() }
    }

    /// Clamp every parameter to its physical range; non-finite values become safe defaults.
    pub fn sanitized(&self) -> Material {
        Material {
            base_color: color(self.base_color),
            base_weight: unit(self.base_weight, 1.0),
            base_diffuse_roughness: unit(self.base_diffuse_roughness, 0.0),
            base_metalness: unit(self.base_metalness, 0.0),
            specular_weight: unit(self.specular_weight, 1.0),
            specular_color: color(self.specular_color),
            specular_roughness: unit(self.specular_roughness, 0.5),
            specular_roughness_anisotropy: unit(self.specular_roughness_anisotropy, 0.0),
            specular_ior: ior(self.specular_ior, 1.5),
            transmission_weight: unit(self.transmission_weight, 0.0),
            transmission_color: color(self.transmission_color),
            transmission_depth: if self.transmission_depth.is_finite() { self.transmission_depth.clamp(0.0, 1e9) } else { 0.0 },
            subsurface_weight: unit(self.subsurface_weight, 0.0),
            subsurface_color: color(self.subsurface_color),
            subsurface_radius: if self.subsurface_radius.is_finite() {
                self.subsurface_radius.clamp(crate::subsurface::MIN_RADIUS, crate::subsurface::MAX_RADIUS)
            } else {
                1.0
            },
            subsurface_radius_scale: if self.subsurface_radius_scale.is_finite() {
                self.subsurface_radius_scale.clamp(Vec3::ZERO, Vec3::splat(crate::subsurface::MAX_RADIUS))
            } else {
                Vec3::ONE
            },
            subsurface_anisotropy: if self.subsurface_anisotropy.is_finite() {
                self.subsurface_anisotropy.clamp(-crate::subsurface::MAX_ANISOTROPY, crate::subsurface::MAX_ANISOTROPY)
            } else {
                0.0
            },
            coat_weight: unit(self.coat_weight, 0.0),
            coat_color: color(self.coat_color),
            coat_roughness: unit(self.coat_roughness, 0.0),
            coat_ior: ior(self.coat_ior, 1.6),
            fuzz_weight: unit(self.fuzz_weight, 0.0),
            fuzz_color: color(self.fuzz_color),
            fuzz_roughness: unit(self.fuzz_roughness, 0.5),
            thin_film_weight: unit(self.thin_film_weight, 0.0),
            thin_film_thickness: if self.thin_film_thickness.is_finite() { self.thin_film_thickness.clamp(0.0, 100.0) } else { 0.5 },
            thin_film_ior: ior(self.thin_film_ior, 1.4),
            emission_color: if self.emission_color.is_finite() { self.emission_color.max(Vec3::ZERO) } else { Vec3::ZERO },
            emission_luminance: if self.emission_luminance.is_finite() { self.emission_luminance.clamp(0.0, 1e9) } else { 0.0 },
            emission_two_sided: self.emission_two_sided,
            geometry_opacity: unit(self.geometry_opacity, 1.0),
            normal_scale: if self.normal_scale.is_finite() { self.normal_scale.clamp(-16.0, 16.0) } else { 1.0 },
            bump_scale: if self.bump_scale.is_finite() { self.bump_scale.clamp(-1e3, 1e3) } else { 1.0 },
            map_sampling: self.map_sampling.sanitized(),
            ..self.clone()
        }
    }

    /// Emitted radiance (before the sidedness test).
    pub fn emission(&self) -> Vec3 {
        self.emission_color * self.emission_luminance
    }

    pub fn is_emissive(&self) -> bool {
        self.emission().max_element() > 0.0
    }

    /// Whether light can pass through the surface into the object.
    pub fn is_transmissive(&self) -> bool {
        self.transmission_weight > 0.0 && self.base_metalness < 1.0
    }

    /// The medium inside the object when part of its light takes a subsurface walk: none for a
    /// metal or a fully transmissive base, or a zero weight.
    pub fn subsurface(&self) -> Option<crate::subsurface::Coefficients> {
        (self.subsurface_weight > 0.0 && self.base_metalness < 1.0 && self.transmission_weight < 1.0).then(|| {
            crate::subsurface::Coefficients::from_color(self.subsurface_color, self.subsurface_radius, self.subsurface_radius_scale, self.subsurface_anisotropy)
        })
    }

    /// Whether the surface has cut-outs.
    pub fn has_cutouts(&self) -> bool {
        self.geometry_opacity < 1.0 || self.opacity_texture.is_some()
    }

    /// Absorption per unit length inside the object (Beer–Lambert), zero when the tint applies
    /// at the surface.
    pub fn absorption(&self) -> Vec3A {
        if self.transmission_depth <= 0.0 {
            return Vec3A::ZERO;
        }
        let c = Vec3A::from(self.transmission_color).max(Vec3A::splat(1e-6));
        Vec3A::new(-c.x.ln(), -c.y.ln(), -c.z.ln()) / self.transmission_depth
    }

    /// Opacity at a texture coordinate (full-size image, texture coordinates).
    #[inline]
    pub fn opacity(&self, uv: Vec2, textures: &[Image]) -> f32 {
        self.opacity_at(&MapPoint::uv(uv), textures, &[])
    }

    /// Opacity at a map point, with the material's projection and filtering.
    #[inline]
    pub fn opacity_at(&self, at: &MapPoint, textures: &[Image], mips: &[Option<MipChain>]) -> f32 {
        let Some(id) = self.opacity_texture else { return self.geometry_opacity };
        let (Some(img), Some(s)) = (textures.get(id as usize), self.sample_map(id, at, textures, mips)) else { return self.geometry_opacity };
        self.geometry_opacity * if img.is_gray() { s[0] } else { s[3] }.clamp(0.0, 1.0)
    }

    /// Image `id` at a map point, projected and filtered as [`Material::map_sampling`] says.
    #[inline]
    pub fn sample_map(&self, id: TextureId, at: &MapPoint, textures: &[Image], mips: &[Option<MipChain>]) -> Option<[f32; 4]> {
        let img = textures.get(id as usize)?;
        let s = self.map_sampling;
        if s.projection == MapProjection::Triplanar
            && at.p.is_finite()
            && let Some(w) = triplanar_weights(at.n, s.triplanar_sharpness)
        {
            let density = 1.0 / s.triplanar_scale;
            let lod = map_lod(at.footprint, density, img.width(), img.height());
            let mut o = [0.0f32; 4];
            for (weight, uv) in w.into_iter().zip(triplanar_uvs(at.p)) {
                if weight > 0.0 {
                    let t = sample_level(id, uv * density, lod, s.filter, textures, mips)?;
                    for (o, t) in o.iter_mut().zip(t) {
                        *o += t * weight;
                    }
                }
            }
            return Some(o);
        }
        let lod = map_lod(at.footprint, at.uv_density, img.width(), img.height());
        sample_level(id, at.uv, lod, s.filter, textures, mips)
    }

    /// The parameters at a texture coordinate (full-size image, texture coordinates). The
    /// material must be [`Material::sanitized`].
    #[inline]
    pub fn params(&self, uv: Vec2, textures: &[Image]) -> SurfaceParams {
        self.params_at(&MapPoint::uv(uv), textures, &[])
    }

    /// The parameters at a map point, with the material's projection and filtering. The material
    /// must be [`Material::sanitized`].
    #[inline]
    pub fn params_at(&self, at: &MapPoint, textures: &[Image], mips: &[Option<MipChain>]) -> SurfaceParams {
        let tex = |id: Option<TextureId>| id.and_then(|t| self.sample_map(t, at, textures, mips));
        let mut base = Vec3A::from(self.base_color) * self.base_weight;
        if let Some(t) = tex(self.base_color_texture) {
            base *= Vec3A::new(t[0], t[1], t[2]).clamp(Vec3A::ZERO, Vec3A::ONE);
        }
        let roughness = tex(self.roughness_texture).map_or(self.specular_roughness, |t| (self.specular_roughness * t[1]).clamp(0.0, 1.0));
        let metalness = tex(self.metalness_texture).map_or(self.base_metalness, |t| (self.base_metalness * t[2]).clamp(0.0, 1.0));
        SurfaceParams {
            base,
            diffuse_roughness: self.base_diffuse_roughness,
            metalness,
            specular_weight: self.specular_weight,
            specular_color: self.specular_color.into(),
            roughness,
            anisotropy: self.specular_roughness_anisotropy,
            ior: self.specular_ior,
            transmission: self.transmission_weight,
            transmission_tint: if self.transmission_depth > 0.0 { Vec3A::ONE } else { self.transmission_color.into() },
            subsurface: if self.subsurface_weight > 0.0 && self.transmission_weight < 1.0 { self.subsurface_weight } else { 0.0 },
            coat: self.coat_weight,
            coat_color: self.coat_color.into(),
            coat_roughness: self.coat_roughness,
            coat_ior: self.coat_ior,
            fuzz: self.fuzz_weight,
            fuzz_color: self.fuzz_color.into(),
            fuzz_roughness: self.fuzz_roughness,
            thin_film: self.thin_film_weight,
            thin_film_thickness: self.thin_film_thickness,
            thin_film_ior: self.thin_film_ior,
        }
    }
}
