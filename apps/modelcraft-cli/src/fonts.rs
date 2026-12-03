//! The faces the Text generator can use without a window: the ones the app registers
//! (`apps/modelcraft/src/text_ui.rs`), under the same names, so a project or script that names a
//! font finds it in both.

use craft_fonts_build::EmbeddedFace;
use modelcraft_engine::text::fonts;

/// The craft-fonts faces the build embedded (see `build.rs`).
static CRAFT_FONTS: &[EmbeddedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts.rs"));

/// egui's bundled faces, named as egui's default font definitions name them (the app registers
/// those definitions).
const EGUI_FACES: &[(&str, &[u8])] =
    &[("Hack", epaint_default_fonts::HACK_REGULAR), ("Ubuntu-Light", epaint_default_fonts::UBUNTU_LIGHT), ("egui-icons", epaint_default_fonts::EGUI_ICONS)];

/// Register every face, once. Faces that do not parse are skipped, as in the app.
pub fn register() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        for (name, bytes) in EGUI_FACES {
            let _ = fonts::register(name, *bytes, 0);
        }
        for face in CRAFT_FONTS {
            let _ = fonts::register(&face.name(), face.bytes, face.index);
        }
    });
}

#[cfg(test)]
mod tests {
    use modelcraft_engine::scene::generator::{Generator, TextAlign};
    use modelcraft_engine::{Command, Document, ProceduralCommand};

    #[test]
    fn text_is_made_and_baked_with_the_apps_default_face() {
        super::register();
        assert_eq!(super::fonts::default_name().as_deref(), Some("Ubuntu-Light"));
        let mut d = Document::new();
        let id = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "text".into(), inputs: vec![] })).unwrap().created[0];
        // An empty font name is the default face; a named one is found by the app's name.
        for font in ["", "Ubuntu-Light", "Hack"] {
            let generator = Generator::Text {
                text: "Ab".into(),
                font: font.into(),
                size: 1.0,
                depth: 0.2,
                letter_spacing: 0.0,
                line_spacing: 1.0,
                align: TextAlign::Left,
                bevel: Default::default(),
            };
            d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator })).unwrap();
            let e = d.eval.evaluate(&d.scene, id);
            assert!(e.errors.is_empty(), "{font:?}: {:?}", e.errors);
            assert!(e.mesh.face_count() > 0, "{font:?}");
        }
        // Baking (refused while the text has an error, such as a missing font) makes it a mesh.
        d.execute(Command::BakeToMesh { id }).unwrap();
        assert!(matches!(d.scene.get(id).map(|o| &o.kind), Some(modelcraft_engine::scene::ObjectKind::Mesh { .. })));
        assert!(d.eval.evaluate(&d.scene, id).mesh.face_count() > 0);
    }
}
