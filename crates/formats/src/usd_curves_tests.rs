//! Reading `BasisCurves` from USD: linear and cubic curves with their transforms and widths,
//! composed layers and packages, invisible prims, and hostile files.

use glam::Vec3;

use super::curves::{Basis, MAX_SAMPLES, read_curves_with};
use super::*;

const GROOM: &str = r#"#usda 1.0
(
    upAxis = "Y"
)

def Xform "Groom" (
    kind = "component"
)
{
    double3 xformOp:translate = (0, 1, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def BasisCurves "Guides"
    {
        uniform token type = "linear"
        int[] curveVertexCounts = [3, 2]
        point3f[] points = [(0, 0, 0), (0, 0.5, 0), (0, 1, 0), (1, 0, 0), (1, 1, 0)]
        float[] widths = [0.02, 0.015, 0.01, 0.03, 0.01] (
            interpolation = "vertex"
        )
    }

    def BasisCurves "Curls"
    {
        uniform token basis = "bezier"
        int[] curveVertexCounts = [4]
        point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)]
        float[] widths = [0.05] (
            interpolation = "constant"
        )
    }

    def BasisCurves "Hidden"
    {
        token visibility = "invisible"
        uniform token type = "linear"
        int[] curveVertexCounts = [2]
        point3f[] points = [(0, 0, 0), (0, 1, 0)]
    }
}
"#;

fn read(text: &str) -> crate::Result<super::curves::CurveStage> {
    read_curves_with(text.as_bytes(), &cm::Limits::default(), &mut |_| None)
}

#[test]
fn linear_and_cubic_curves_are_read_with_their_transform_and_widths() {
    let stage = read(GROOM).unwrap();
    let names: Vec<&str> = stage.curves.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(names, ["/Groom/Guides", "/Groom/Curls"], "the invisible prim is left out");
    let guides = &stage.curves[0];
    assert_eq!((guides.basis, guides.counts.clone()), (Basis::Linear, vec![3, 2]));
    assert_eq!(guides.curve(1), &[Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)]);
    assert_eq!(guides.world.transform_point3(Vec3::ZERO), Vec3::new(0.0, 1.0, 0.0));
    assert_eq!(guides.widths, vec![[0.02, 0.01], [0.03, 0.01]]);
    assert_eq!(guides.polyline(0, 8).len(), 3, "a linear curve is its points");
    // A cubic Bézier passes through its ends, and its middle is where the formula puts it.
    let curls = &stage.curves[1];
    assert_eq!((curls.basis, curls.widths.clone()), (Basis::Bezier, vec![[0.05, 0.05]]));
    let line = curls.polyline(0, 8);
    assert_eq!(line.len(), 9);
    assert!(line[0].distance(Vec3::ZERO) < 1e-6 && line[8].distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-6);
    assert!(line[4].distance(Vec3::new(0.5, 0.75, 0.0)) < 1e-5, "{}", line[4]);
}

#[test]
fn every_cubic_basis_evaluates_and_a_package_reads_the_same() {
    for (basis, kind, at_mid) in [("bspline", Basis::Bspline, Vec3::new(0.5, 23.0 / 24.0, 0.0)), ("catmullRom", Basis::CatmullRom, Vec3::new(0.5, 1.125, 0.0))]
    {
        let text = format!(
            "#usda 1.0\ndef BasisCurves \"C\"\n{{\n    uniform token basis = \"{basis}\"\n    int[] curveVertexCounts = [4]\n    point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)]\n}}\n"
        );
        let stage = read(&text).unwrap();
        assert_eq!(stage.curves[0].basis, kind);
        let line = stage.curves[0].polyline(0, 2);
        assert!(line[1].distance(at_mid) < 1e-5, "{basis}: {}", line[1]);
        // The same layer in a package.
        let pkg = package(text.as_bytes()).unwrap();
        let again = read_curves_with(&pkg, &cm::Limits::default(), &mut |_| None).unwrap();
        assert_eq!(again.curves, stage.curves);
    }
    // A long Bézier chain is capped.
    let n = 3 * 3000 + 1;
    let pts: Vec<String> = (0..n).map(|i| format!("({i}, 0, 0)")).collect();
    let text = format!("#usda 1.0\ndef BasisCurves \"Long\"\n{{\n    int[] curveVertexCounts = [{n}]\n    point3f[] points = [{}]\n}}\n", pts.join(", "));
    let stage = read(&text).unwrap();
    assert_eq!(stage.curves[0].polyline(0, 8).len(), MAX_SAMPLES);
}

#[test]
fn malformed_curves_are_errors_and_a_file_without_curves_says_so() {
    let curve = |body: &str| format!("#usda 1.0\ndef BasisCurves \"C\"\n{{\n{body}\n}}\n");
    for body in [
        // Counts that do not add up, a negative count, too few points, a Bézier not 3n + 1, and an
        // unknown basis.
        "    uniform token type = \"linear\"\n    int[] curveVertexCounts = [3]\n    point3f[] points = [(0, 0, 0), (0, 1, 0)]",
        "    uniform token type = \"linear\"\n    int[] curveVertexCounts = [-2]\n    point3f[] points = [(0, 0, 0), (0, 1, 0)]",
        "    uniform token type = \"linear\"\n    int[] curveVertexCounts = [1]\n    point3f[] points = [(0, 0, 0)]",
        "    int[] curveVertexCounts = [5]\n    point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0), (2, 0, 0)]",
        "    uniform token basis = \"hermite\"\n    int[] curveVertexCounts = [4]\n    point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)]",
    ] {
        assert!(read(&curve(body)).is_err(), "{body}");
    }
    // Widths that do not fit are ignored with a warning; a mesh-only file has no curves.
    let odd = read(&curve(
        "    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2]\n    point3f[] points = [(0, 0, 0), (0, 1, 0)]\n    float[] widths = [1, 2, 3]",
    ))
    .unwrap();
    assert!(odd.curves[0].widths.is_empty() && odd.warnings.iter().any(|w| w.contains("widths")));
    let none = read("#usda 1.0\ndef Mesh \"M\"\n{\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n}\n").unwrap();
    assert!(none.curves.is_empty() && none.warnings.iter().any(|w| w.contains("no curves")));
    // Truncated files never panic.
    for cut in 0..GROOM.len() {
        let _ = read(GROOM.get(..cut).unwrap_or_default());
    }
}
