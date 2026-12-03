//! `modelcraft-cli viewport`: draw a project the way the viewport does (the GPU raster, its studio
//! light and grid) into a PNG, without a window: thumbnails, previews and checks in CI.
//!
//! It needs a GPU adapter (software adapters count); without one it says so and fails, so a
//! caller can fall back to `render`. The work is bounded: at most [`MAX_DRAWS`] meshes and
//! [`MAX_TRIANGLES`] triangles are drawn, and the size is capped at [`MAX_SIDE`].

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3};
use modelcraft_engine::Document;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_render::gpu::Look;
use modelcraft_render::{Camera, ViewPreset};

pub const USAGE: &str =
    "  viewport <file> -o <out.png> [--width N] [--height N] [--view perspective|front|right|top] [--look studio|clay|wax|chrome|toon|normals] [--no-grid]
                                  draw the project as the viewport shows it (needs a GPU adapter)";

/// Most meshes (objects and clones) one picture draws: a full clone generator. Clones of one source
/// share one upload and go out as one instanced draw call.
pub const MAX_DRAWS: usize = modelcraft_engine::scene::MAX_CLONES;
/// Most points the framing looks at, over all the draws together.
const MAX_FRAMING_POINTS: usize = 4_000_000;
/// Most triangles one picture draws; further meshes are left out and counted.
pub const MAX_TRIANGLES: usize = 50_000_000;
/// Largest width or height.
pub const MAX_SIDE: u32 = 8192;

#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub width: u32,
    pub height: u32,
    pub view: ViewPreset,
    pub grid: bool,
    pub look: Look,
}

fn flag<'a>(a: &'a [String], name: &str) -> Option<&'a str> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).map(String::as_str)
}

pub fn parse(a: &[String]) -> Result<Args, String> {
    let side = |name: &str, default: u32| -> Result<u32, String> {
        match flag(a, name) {
            None => Ok(default),
            Some(v) => v
                .parse::<u32>()
                .map_err(|e| format!("{name}: {e}"))
                .and_then(|n| if (16..=MAX_SIDE).contains(&n) { Ok(n) } else { Err(format!("{name} must be from 16 to {MAX_SIDE}")) }),
        }
    };
    let view = match flag(a, "--view").unwrap_or("perspective") {
        "perspective" | "persp" => ViewPreset::Perspective,
        "front" => ViewPreset::Front,
        "right" => ViewPreset::Right,
        "top" => ViewPreset::Top,
        other => return Err(format!("--view {other:?}: perspective, front, right or top")),
    };
    let look = match flag(a, "--look").unwrap_or("studio") {
        "studio" => Look::Studio,
        "clay" => Look::Clay,
        "wax" => Look::Wax,
        "chrome" => Look::Chrome,
        "toon" => Look::Toon,
        "normals" => Look::Normals,
        other => return Err(format!("--look {other:?}: studio, clay, wax, chrome, toon or normals")),
    };
    Ok(Args { width: side("--width", 960)?, height: side("--height", 540)?, view, grid: !a.iter().any(|x| x == "--no-grid"), look })
}

/// What was drawn, as one JSON line.
pub struct Report {
    pub device: String,
    pub objects: usize,
    pub triangles: usize,
    pub left_out: usize,
    pub ms: f64,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{{\"device\":{:?},\"objects\":{},\"triangles\":{},\"left_out\":{},\"ms\":{:.1}}}",
            self.device, self.objects, self.triangles, self.left_out, self.ms
        )
    }
}

/// One mesh to draw: the mesh, its world matrix, its colour and roughness.
type Draw = (Arc<PolyMesh>, Mat4, [f32; 4], f32);

/// Every visible object with geometry (clones as one mesh each), capped by [`MAX_DRAWS`] and
/// [`MAX_TRIANGLES`]; returns the draws, their triangles and how many meshes were left out.
fn collect(doc: &mut Document) -> (Vec<Draw>, usize, usize) {
    let mut out: Vec<Draw> = Vec::new();
    let (mut tris, mut left_out) = (0usize, 0usize);
    let ids: Vec<_> = doc.scene.tree_order().into_iter().map(|(id, _)| id).filter(|id| doc.scene.visible(*id) && !doc.scene.is_cage_input(*id)).collect();
    for id in ids {
        let Some(o) = doc.scene.get(id) else { continue };
        let colour = o.material.base_color;
        let rough = o.material.roughness;
        let w = doc.scene.world_matrix(id);
        let e = doc.eval.evaluate(&doc.scene, id);
        let meshes: Vec<(Arc<PolyMesh>, Mat4, [f32; 4])> = match e.instances {
            Some(inst) => inst
                .clones
                .instances
                .iter()
                .map(|c| (inst.source.clone(), w * c.matrix, [colour[0] * c.color[0], colour[1] * c.color[1], colour[2] * c.color[2], 1.0]))
                .collect(),
            None => vec![(e.mesh, w, colour)],
        };
        for (m, mw, c) in meshes {
            let t = m.triangle_count();
            if t == 0 {
                continue;
            }
            if out.len() >= MAX_DRAWS || tris + t > MAX_TRIANGLES {
                left_out += 1;
                continue;
            }
            tris += t;
            out.push((m, mw, c, rough));
        }
    }
    (out, tris, left_out)
}

/// The camera that shows every drawn mesh from `view`.
fn framing(draws: &[Draw], view: ViewPreset) -> Camera {
    let mut cam = Camera::preset(view);
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    // Every draw counts (a clone far out still widens the frame), but a draw with many points
    // only up to its share of the budget.
    let share = (MAX_FRAMING_POINTS / draws.len().max(1)).clamp(8, 200_000);
    for (m, w, _, _) in draws {
        for p in m.positions().iter().take(share) {
            let q = w.transform_point3(*p);
            if q.is_finite() {
                lo = lo.min(q);
                hi = hi.max(q);
            }
        }
    }
    if lo.x <= hi.x {
        cam.frame(lo, hi);
    }
    cam
}

pub fn run(file: &str, out: &str, args: &Args, load: impl Fn(&str) -> Result<Document, String>) -> Result<Report, String> {
    if !out.to_lowercase().ends_with(".png") {
        return Err(format!("{out}: the output must be a .png file"));
    }
    let start = Instant::now();
    let mut doc = load(file)?;
    let (device, queue, name) = modelcraft_render::gpu::headless().ok_or("no GPU adapter: viewport pictures need one (`render` path-traces on the CPU)")?;
    let (draws, triangles, left_out) = collect(&mut doc);
    let cam = framing(&draws, args.view);
    // One upload per distinct mesh: the clones of a source share theirs.
    let mut uploads: Vec<modelcraft_render::gpu::GpuMesh> = Vec::new();
    let mut slot: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut which: Vec<usize> = Vec::with_capacity(draws.len());
    for (m, ..) in &draws {
        let i = *slot.entry(Arc::as_ptr(m) as usize).or_insert_with(|| {
            uploads.push(modelcraft_render::gpu::GpuMesh::new(&device, &modelcraft_render::buffers::mesh_data(m)));
            uploads.len() - 1
        });
        which.push(i);
    }
    let target = modelcraft_render::gpu::Target::new(&device, [args.width, args.height]);
    let mut renderer = modelcraft_render::gpu::Renderer::new(&device);
    renderer.set_look(args.look);
    let grid = if args.grid { modelcraft_render::buffers::grid(10, 0.5, [0.25, 0.25, 0.27, 1.0], [0.35, 0.35, 0.38, 1.0]) } else { Vec::new() };
    let frame = modelcraft_render::gpu::Frame {
        view_proj: cam.view_proj(args.width as f32 / args.height as f32),
        eye: cam.eye(),
        clear: [0.11, 0.115, 0.125, 1.0],
        draws: draws
            .iter()
            .zip(&which)
            .filter_map(|((_, w, c, rough), i)| Some((w, c, rough, uploads.get(*i)?)))
            .map(|(w, c, rough, g)| modelcraft_render::gpu::DrawItem {
                mesh: g,
                model: *w,
                color: *c,
                selected: false,
                show_mask: false,
                patch_tint: false,
                uv_checker: false,
                roughness: *rough,
                metallic: 0.0,
                emission: [0.0; 3],
                // Headless renders draw material colours; maps are the app viewport's.
                texture: None,
            })
            .collect(),
        lines: &grid,
        overlay: &[],
        hair: Vec::new(),
    };
    renderer.render(&device, &queue, &target, &frame);
    let pixels = modelcraft_render::gpu::Renderer::readback(&device, &queue, &target).ok_or("the GPU did not hand the picture back")?;
    write_png(Path::new(out), args.width, args.height, pixels)?;
    Ok(Report { device: name, objects: draws.len(), triangles, left_out, ms: start.elapsed().as_secs_f64() * 1000.0 })
}

fn write_png(path: &Path, w: u32, h: u32, rgba: Vec<u8>) -> Result<(), String> {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let image = Image::from_raw(w, h, ChannelLayout::Rgba, SampleType::U8, rgba).map_err(|e| e.to_string())?;
    let bytes = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn options_are_checked() {
        let a = parse(&s(&["scene.modelcraft", "-o", "x.png", "--width", "320", "--view", "top", "--no-grid"])).unwrap();
        assert_eq!((a.width, a.height, a.view, a.grid, a.look), (320, 540, ViewPreset::Top, false, Look::Studio));
        assert!(parse(&s(&["--width", "99999"])).is_err());
        assert!(parse(&s(&["--width", "0"])).is_err());
        assert!(parse(&s(&["--view", "sideways"])).is_err());
        assert_eq!(parse(&s(&["--look", "clay"])).unwrap().look, Look::Clay);
        assert!(parse(&s(&["--look", "plastic"])).is_err());
    }

    #[test]
    fn a_scene_is_drawn_to_a_png_when_there_is_a_gpu() {
        if modelcraft_render::gpu::headless().is_none() {
            eprintln!("skipped: no GPU adapter");
            return;
        }
        let dir = std::env::temp_dir().join(format!("mc-viewport-cmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("v.png");
        let load = |_: &str| -> Result<Document, String> {
            let mut d = Document::new();
            d.execute(modelcraft_engine::Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).map_err(|e| e.to_string())?;
            Ok(d)
        };
        let args = Args { width: 64, height: 48, view: ViewPreset::Perspective, grid: true, look: Look::Studio };
        let report = run("cube", out.to_str().unwrap(), &args, load).unwrap();
        assert_eq!(report.objects, 1);
        assert_eq!(report.triangles, 12);
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_output_must_be_a_png() {
        let args = Args { width: 64, height: 48, view: ViewPreset::Perspective, grid: true, look: Look::Studio };
        assert!(run("x", "out.jpg", &args, |_| Err("unused".into())).is_err());
    }
}
