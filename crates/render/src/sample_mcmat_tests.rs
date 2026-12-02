//! The sample MaterialCraft material `assets/materials/tile-floor.mcmat`: made here, in code, so
//! the file in the repository is checked against the code that made it, and read the way a linked
//! material is read when a project renders.
//!
//! To write the file again after changing the generator:
//! `MODELCRAFT_WRITE_SAMPLES=1 cargo test -p modelcraft-render sample_mcmat`.

use super::*;

const SAMPLE: &str = "assets/materials/tile-floor.mcmat";
const SIDE: usize = 64;

/// A 64² picture of 4 × 4 terracotta tiles, each a slightly different shade, with 2-pixel grout.
fn tile_picture() -> Vec<u8> {
    let tile = SIDE / 4;
    let mut px = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let grout = x % tile < 2 || y % tile < 2;
            let rgb = if grout {
                [196u8, 190, 178]
            } else {
                // A repeatable shade per tile, from its position.
                let k = ((x / tile) * 7 + (y / tile) * 13) % 5;
                let d = k as u8 * 9;
                [168 + d, 86 + d / 2, 58 + d / 3]
            };
            px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    px
}

fn param(name: &str, kind: &str, v: &str) -> String {
    format!(r#"<parameter><name v="{name}"/><relativeTo v="0"/><paramValue><constantValue{kind} v="{v}"/></paramValue></parameter>"#)
}

fn node(uid: &str, filter: &str, params: &[String], input: Option<(&str, &str)>) -> String {
    let links = input.map_or(String::new(), |(slot, from)| {
        format!(r#"<connections><connection><identifier v="{slot}"/><connRef v="{from}"/><connRefOutput v="{from}0"/></connection></connections>"#)
    });
    format!(
        r#"<compNode><uid v="{uid}"/>{links}<compImplementation><compFilter><filter v="{filter}"/><parameters>{}</parameters></compFilter></compImplementation></compNode>"#,
        params.concat()
    )
}

fn output(uid: &str, from: &str, out: &str) -> String {
    format!(
        r#"<compNode><uid v="{uid}"/><connections><connection><identifier v="inputNodeOutput"/><connRef v="{from}"/><connRefOutput v="{from}0"/></connection></connections><compImplementation><compOutputBridge><output v="{out}"/></compOutputBridge></compImplementation></compNode>"#
    )
}

/// The SBS graph: the tile picture is the base colour; its grey value, levelled so the grout is
/// rough and the glazed tiles shiny, is the roughness; the same grey, inverted so the grout sits
/// lower, makes the normal map.
fn tile_source() -> String {
    let outputs = [("90", "baseColor"), ("91", "roughness"), ("92", "normal")]
        .map(|(uid, usage)| {
            format!(r#"<graphoutput><identifier v="{usage}"/><uid v="{uid}"/><usages><usage><components v="RGBA"/><name v="{usage}"/></usage></usages></graphoutput>"#)
        })
        .concat();
    let nodes = [
        node("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/tiles?dependency=1")], None),
        node("11", "grayscaleconversion", &[], Some(("input1", "10"))),
        // Tiles are darker than grout: map the tiles' grey to low roughness, the grout's to high.
        node(
            "12",
            "levels",
            &[
                param("levelinlow", "Float1", "0.35"),
                param("levelinhigh", "Float1", "0.75"),
                param("leveloutlow", "Float1", "0.18"),
                param("levelouthigh", "Float1", "0.85"),
            ],
            Some(("input1", "11")),
        ),
        // Height: tiles up, grout down.
        node("13", "levels", &[param("leveloutlow", "Float1", "1"), param("levelouthigh", "Float1", "0")], Some(("input1", "11"))),
        node("14", "normal", &[param("intensity", "Float1", "3")], Some(("input1", "13"))),
        output("20", "10", "90"),
        output("21", "12", "91"),
        output("22", "14", "92"),
    ]
    .concat();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><package><identifier v="tile_floor"/><formatVersion v="1.1.0.202201"/><content><graph><identifier v="tile_floor"/><uid v="1"/><graphtype v="material"/><options><option><name v="defaultParentSize"/><value v="9x9"/></option></options><graphOutputs>{outputs}</graphOutputs><compNodes>{nodes}</compNodes></graph><group><identifier v="Resources"/><content><resource><identifier v="tiles"/><type v="bitmap"/><format v="png"/><filepath v=""/><source><externalcopy><filename v="resources/tiles.png"/></externalcopy></source></resource></content></group></content></package>"#
    )
}

fn tile_png() -> Vec<u8> {
    let image = craft_image_codecs::Image::from_raw(
        SIDE as u32,
        SIDE as u32,
        craft_image_codecs::ChannelLayout::Rgba,
        craft_image_codecs::SampleType::U8,
        tile_picture(),
    )
    .unwrap();
    craft_image_codecs::encode(&image, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default()).unwrap()
}

fn sample_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(SAMPLE)
}

#[test]
fn the_sample_mcmat_matches_its_generator_and_fills_three_maps() {
    let source = tile_source();
    let png = tile_png();
    let path = sample_path();
    if std::env::var_os("MODELCRAFT_WRITE_SAMPLES").is_some() {
        let bytes = craft_mcmat::write(source.as_bytes(), [("resources/tiles.png", png.as_slice())]).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let m = craft_mcmat::Material::open(&bytes, craft_mcmat::Limits::default()).unwrap();
    assert_eq!(String::from_utf8_lossy(&m.source), source, "the file is the generator's graph (MODELCRAFT_WRITE_SAMPLES=1 rewrites it)");
    assert_eq!(m.resources.keys().collect::<Vec<_>>(), ["resources/tiles.png"]);
    assert_eq!(m.resources["resources/tiles.png"], png);

    // Linked to a material, it gives the path tracer three maps.
    let mut builder = SceneBuilder::new();
    let mut material = TraceMaterial::default();
    apply_linked(&path.display().to_string(), &mut builder, &mut material).unwrap();
    let (base, rough, normal) = (material.base_color_texture.unwrap(), material.roughness_texture.unwrap(), material.normal_texture.unwrap());
    let scene = builder.build();
    let mean = |id: u32| {
        let t = &scene.textures[id as usize];
        let (w, h) = (i64::from(t.width()), i64::from(t.height()));
        let mut sum = [0.0f32; 3];
        for y in 0..h {
            for x in 0..w {
                let p = t.get(x, y, false);
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += v / (w * h) as f32;
                }
            }
        }
        sum
    };
    let b = mean(base);
    assert!(b[0] > b[1] && b[1] > b[2], "terracotta: red over green over blue, {b:?}");
    let r = mean(rough);
    assert!(r[0] > 0.15 && r[0] < 0.6, "mostly glazed tiles with rough grout: {r:?}");
    let n = mean(normal);
    assert!(n[2] > 0.8 && (n[0] - 0.5).abs() < 0.1, "a mostly upright normal map: {n:?}");
}
