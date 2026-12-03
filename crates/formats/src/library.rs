//! The asset library: the files in the folders a user keeps assets in, by kind — scenes
//! (`.modelcraft`), models (every mesh format ModelCraft reads), materials (`.mcmat` and
//! ModelCraft's own `.mcmaterial`) and
//! panoramas (`.hdr`, `.exr`).
//!
//! Scanning is bounded: folders are walked at most [`MAX_DEPTH`] deep, at most [`MAX_VISITS`]
//! directory entries are looked at and at most [`MAX_ASSETS`] assets kept; symbolic links are not
//! followed, so a link loop cannot trap the walk. What a scan left out is reported, never silent.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Most assets one scan keeps.
pub const MAX_ASSETS: usize = 20_000;
/// Most directory entries one scan looks at.
pub const MAX_VISITS: usize = 200_000;
/// Deepest folder a scan enters below a library folder.
pub const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AssetKind {
    Scene,
    Model,
    Material,
    Panorama,
}

impl AssetKind {
    pub const ALL: [AssetKind; 4] = [AssetKind::Scene, AssetKind::Model, AssetKind::Material, AssetKind::Panorama];

    /// The kind of asset a file is, by its extension.
    pub fn of(path: &Path) -> Option<AssetKind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "modelcraft" => AssetKind::Scene,
            "glb" | "gltf" | "obj" | "stl" | "ply" | "fbx" | "3mf" | "usda" | "usd" | "usdz" | "usdc" | "abc" => AssetKind::Model,
            "mcmat" | "mcmaterial" | "mtlx" => AssetKind::Material,
            "hdr" | "exr" => AssetKind::Panorama,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub path: PathBuf,
    /// The file name without its extension.
    pub name: String,
    pub kind: AssetKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// What a scan found, and what it had to leave out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub assets: Vec<Asset>,
    /// Directory entries looked at (the work done).
    pub visited: usize,
    /// A limit stopped the walk early.
    pub truncated: bool,
    /// Folders that could not be read.
    pub unreadable: Vec<PathBuf>,
}

/// Walks the library folders and lists their assets, sorted by kind then name.
pub fn scan(roots: &[PathBuf]) -> Scan {
    let mut out = Scan::default();
    let mut todo: Vec<(PathBuf, usize)> = roots.iter().rev().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            if out.unreadable.len() < 64 {
                out.unreadable.push(dir);
            }
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            if out.visited >= MAX_VISITS || out.assets.len() >= MAX_ASSETS {
                out.truncated = true;
                break;
            }
            out.visited += 1;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            // `file_type` does not follow symbolic links: a link is neither a folder nor a file here.
            let Ok(ft) = entry.file_type() else { continue };
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    subdirs.push(path);
                } else {
                    out.truncated = true;
                }
            } else if ft.is_file()
                && let Some(kind) = AssetKind::of(&path)
            {
                let meta = entry.metadata().ok();
                out.assets.push(Asset {
                    name: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    kind,
                    size: meta.as_ref().map_or(0, |m| m.len()),
                    modified: meta.and_then(|m| m.modified().ok()),
                    path,
                });
            }
        }
        if out.truncated && (out.visited >= MAX_VISITS || out.assets.len() >= MAX_ASSETS) {
            break;
        }
        subdirs.sort();
        todo.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
    }
    out.assets.sort_by(|a, b| (a.kind, a.name.to_lowercase(), &a.path).cmp(&(b.kind, b.name.to_lowercase(), &b.path)));
    out
}

/// The assets whose name holds every word of `query` (ignoring case), of `kind` if given.
pub fn filter<'a>(assets: &'a [Asset], query: &str, kind: Option<AssetKind>) -> Vec<&'a Asset> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).take(16).collect();
    assets
        .iter()
        .filter(|a| kind.is_none_or(|k| a.kind == k))
        .filter(|a| {
            let n = a.name.to_lowercase();
            words.iter().all(|w| n.contains(w.as_str()))
        })
        .collect()
}

/// Longest side of a thumbnail.
pub const MAX_THUMB_SIZE: u32 = 512;
/// Most triangles a thumbnail draws; larger meshes draw an even sample of them.
pub const MAX_THUMB_TRIANGLES: usize = 2_000_000;

/// A small shaded picture of triangles seen from the front, above and to the right, fitted to
/// their bounds: `size × size` RGBA, a transparent background. The work is at most
/// [`MAX_THUMB_TRIANGLES`] triangles, each filling at most the picture.
pub fn thumbnail(positions: &[glam::Vec3], triangles: &[[u32; 3]], size: u32) -> Vec<u8> {
    use glam::{Mat3, Vec3};
    let size = size.clamp(1, MAX_THUMB_SIZE);
    let n = size as usize;
    let mut rgba = vec![0u8; n * n * 4];
    let mut depth = vec![f32::INFINITY; n * n];
    let finite: Vec<Vec3> = positions.iter().copied().filter(|p| p.is_finite()).collect();
    let Some((lo, hi)) = finite.iter().fold(None, |acc: Option<(Vec3, Vec3)>, p| Some(acc.map_or((*p, *p), |(l, h)| (l.min(*p), h.max(*p))))) else {
        return rgba;
    };
    let centre = (lo + hi) * 0.5;
    let view = Mat3::from_rotation_x(0.45) * Mat3::from_rotation_y(-0.6);
    let radius = ((hi - lo).length() * 0.5).max(1e-6);
    let scale = (n as f32) * 0.46 / radius;
    let project = |p: Vec3| {
        let v = view * (p - centre);
        Vec3::new(n as f32 * 0.5 + v.x * scale, n as f32 * 0.5 - v.y * scale, -v.z)
    };
    let light = (view.transpose() * Vec3::new(-0.4, 0.6, 0.7)).normalize();
    let stride = triangles.len().div_ceil(MAX_THUMB_TRIANGLES).max(1);
    for t in triangles.iter().step_by(stride) {
        let (Some(a), Some(b), Some(c)) = (positions.get(t[0] as usize), positions.get(t[1] as usize), positions.get(t[2] as usize)) else { continue };
        if !(a.is_finite() && b.is_finite() && c.is_finite()) {
            continue;
        }
        let normal = (*b - *a).cross(*c - *a).normalize_or_zero();
        let shade = 0.25 + 0.75 * normal.dot(light).abs();
        let (pa, pb, pc) = (project(*a), project(*b), project(*c));
        let area = (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x);
        if area.abs() < 1e-12 {
            continue;
        }
        let x0 = pa.x.min(pb.x).min(pc.x).floor().max(0.0) as usize;
        let x1 = (pa.x.max(pb.x).max(pc.x).ceil().max(0.0) as usize).min(n);
        let y0 = pa.y.min(pb.y).min(pc.y).floor().max(0.0) as usize;
        let y1 = (pa.y.max(pb.y).max(pc.y).ceil().max(0.0) as usize).min(n);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((pb.x - px) * (pc.y - py) - (pb.y - py) * (pc.x - px)) / area;
                let w1 = ((pc.x - px) * (pa.y - py) - (pc.y - py) * (pa.x - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * pa.z + w1 * pb.z + w2 * pc.z;
                let i = y * n + x;
                if z < depth[i] {
                    depth[i] = z;
                    let v = (shade * 220.0) as u8;
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[v, v, (v as f32 * 1.04).min(255.0) as u8, 255]);
                }
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("modelcraft-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("props/chairs")).unwrap();
        for f in ["props/chairs/Oak Chair.glb", "props/table.obj", "studio.hdr", "sky.EXR", "shot.modelcraft", "steel.mcmat", "notes.txt", ".hidden.obj"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    }

    #[test]
    fn a_scan_finds_assets_by_kind_and_leaves_other_files_out() {
        let d = tree("kinds");
        let s = scan(std::slice::from_ref(&d));
        assert!(!s.truncated);
        let names: Vec<(AssetKind, &str)> = s.assets.iter().map(|a| (a.kind, a.name.as_str())).collect();
        assert_eq!(
            names,
            vec![
                (AssetKind::Scene, "shot"),
                (AssetKind::Model, "Oak Chair"),
                (AssetKind::Model, "table"),
                (AssetKind::Material, "steel"),
                (AssetKind::Panorama, "sky"),
                (AssetKind::Panorama, "studio"),
            ]
        );
        assert_eq!(filter(&s.assets, "oak ch", None).len(), 1);
        assert_eq!(filter(&s.assets, "", Some(AssetKind::Panorama)).len(), 2);
        assert!(filter(&s.assets, "oak", Some(AssetKind::Scene)).is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn deep_folders_and_missing_roots_are_reported_not_followed() {
        let d = tree("deep");
        let mut p = d.clone();
        for i in 0..(MAX_DEPTH + 3) {
            p = p.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("deep.obj"), b"x").unwrap();
        let s = scan(&[d.clone(), d.join("nope")]);
        assert!(s.truncated);
        assert!(s.assets.iter().all(|a| a.name != "deep"));
        assert_eq!(s.unreadable, vec![d.join("nope")]);
        // The work is bounded by the entries there are, each looked at once.
        assert!(s.visited < 40, "{}", s.visited);
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_loop_is_not_followed() {
        let d = tree("loop");
        std::os::unix::fs::symlink(&d, d.join("props/back")).unwrap();
        let s = scan(std::slice::from_ref(&d));
        assert_eq!(s.assets.len(), 6);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_thumbnail_shows_the_mesh_and_survives_bad_input() {
        let p = [glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z];
        let tris = [[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];
        let img = thumbnail(&p, &tris, 32);
        assert_eq!(img.len(), 32 * 32 * 4);
        let covered = img.chunks(4).filter(|px| px[3] == 255).count();
        assert!(covered > 100 && covered < 32 * 32, "{covered}");
        // Indices out of range, NaN positions and no geometry draw nothing, never panic.
        let bad = [glam::Vec3::NAN, glam::Vec3::X, glam::Vec3::Y];
        assert!(thumbnail(&bad, &[[0, 1, 2], [7, 8, 9]], 16).chunks(4).all(|px| px[3] == 0));
        assert!(thumbnail(&[], &[], 16).iter().all(|b| *b == 0));
        // The size is capped.
        assert_eq!(thumbnail(&p, &tris, 100_000).len(), (MAX_THUMB_SIZE * MAX_THUMB_SIZE * 4) as usize);
    }
}
