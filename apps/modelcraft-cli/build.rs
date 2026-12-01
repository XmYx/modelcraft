//! Optional build input, never a Cargo dependency: `CRAFT_FONTS_DIR`, a craft-fonts checkout,
//! embedded through `craft-fonts-build` as `OUT_DIR/craft_fonts.rs` (`CRAFT_FONTS_REQUIRED=1` for
//! releases). The app embeds the same faces (`apps/modelcraft/build.rs`), so text made in the CLI
//! finds the fonts it finds in the window. Unset: egui's bundled faces only.

fn main() {
    if let Err(e) = craft_fonts_build::Embed::new().write("craft_fonts.rs") {
        println!("cargo::error={e}");
    }
}
