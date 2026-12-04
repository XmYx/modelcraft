use proptest::prelude::*;

use super::*;
use modelcraft_anim::expr::Expr;

fn has(_: ObjectId, p: &str) -> bool {
    matches!(p, "translate.x" | "translate.y" | "rotate.z")
}

fn link(g: &mut AttrGraph, from: u64, to: u64, input: usize) {
    g.link(GraphLink { from, output: 0, to, input }).unwrap();
}

fn value(expr: &str, lookup: &dyn Fn(&str) -> Option<f64>) -> f64 {
    Expr::parse(expr).unwrap().eval(lookup).unwrap()
}

#[test]
fn a_chain_compiles_to_one_formula_that_computes_the_same() {
    let mut g = AttrGraph::default();
    let lever = g.add(NodeKind::Driver { object: Some(ObjectId(3)), path: "rotate.z".into() }).unwrap();
    let remap = g.add(NodeKind::Remap { in_min: 0.0, in_max: 90.0, out_min: 0.0, out_max: 2.0, clamp: true }).unwrap();
    let time = g.add(NodeKind::Time { frame: false }).unwrap();
    let add = g.add(NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 }).unwrap();
    let neg = g.add(NodeKind::Math { op: MathOp::Multiply, a: 0.0, b: -0.5 }).unwrap();
    let door = g.add(NodeKind::Driven { object: Some(ObjectId(4)), path: "translate.y".into() }).unwrap();
    link(&mut g, lever, remap, 0);
    link(&mut g, remap, add, 0);
    link(&mut g, time, neg, 0);
    link(&mut g, neg, add, 1);
    link(&mut g, add, door, 0);
    let out = g.compile(&has);
    let c = out.get(&door).unwrap().as_ref().unwrap();
    assert_eq!((c.object, c.path.as_str()), (ObjectId(4), "translate.y"));
    // Lever at 45°, 2 s: remap gives 1, minus 2 * 0.5.
    let v = value(&c.expr, &|n| match n {
        "@3.rotate.z" => Some(45.0),
        "time" => Some(2.0),
        _ => None,
    });
    assert!(v.abs() < 1e-12, "{} = {v}", c.expr);
    // Clamped: past 90° the remap stays at 2.
    let v = value(&c.expr, &|n| if n == "@3.rotate.z" { Some(400.0) } else { Some(0.0) });
    assert!((v - 2.0).abs() < 1e-12, "{}", c.expr);
    // Every op compiles and matches Rust.
    for (op, want) in [
        (MathOp::Add, 7.0),
        (MathOp::Subtract, 3.0),
        (MathOp::Multiply, 10.0),
        (MathOp::Divide, 2.5),
        (MathOp::Minimum, 2.0),
        (MathOp::Maximum, 5.0),
        (MathOp::Power, 25.0),
    ] {
        let mut g = AttrGraph::default();
        let m = g.add(NodeKind::Math { op, a: 5.0, b: 2.0 }).unwrap();
        let d = g.add(NodeKind::Driven { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
        link(&mut g, m, d, 0);
        let c = g.compile(&has).remove(&d).unwrap().unwrap();
        assert_eq!(value(&c.expr, &|_| None), want, "{op:?}: {}", c.expr);
    }
}

#[test]
fn bad_graphs_say_why_and_links_never_make_loops() {
    let mut g = AttrGraph::default();
    let a = g.add(NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 }).unwrap();
    let b = g.add(NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 }).unwrap();
    link(&mut g, a, b, 0);
    assert!(g.link(GraphLink { from: b, output: 0, to: a, input: 0 }).is_err(), "a loop");
    assert!(g.link(GraphLink { from: a, output: 0, to: a, input: 1 }).is_err(), "onto itself");
    assert!(g.link(GraphLink { from: a, output: 3, to: b, input: 1 }).is_err(), "no such output");
    assert!(g.link(GraphLink { from: a, output: 0, to: b, input: 2 }).is_err(), "no such input");
    // One link per input: a new one replaces the old.
    let c = g.add(NodeKind::Number { value: 2.0 }).unwrap();
    link(&mut g, c, b, 0);
    assert_eq!(g.links.len(), 1);
    assert!(g.unlink(b, 1).is_err());
    let d = g.add(NodeKind::Driven { object: None, path: "translate.x".into() }).unwrap();
    assert!(g.compile(&has)[&d].as_ref().is_err_and(|e| e.contains("object")));
    g.set(d, NodeKind::Driven { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
    assert!(g.compile(&has)[&d].as_ref().is_err_and(|e| e.contains("nothing")));
    g.set(d, NodeKind::Driven { object: Some(ObjectId(1)), path: "no.such".into() }).unwrap();
    assert!(g.compile(&has)[&d].as_ref().is_err_and(|e| e.contains("no attribute")));
    assert!(g.set(d, NodeKind::Number { value: 1.0 }).is_err(), "a node keeps its kind");
    let r = g.add(NodeKind::Remap { in_min: 1.0, in_max: 1.0, out_min: 0.0, out_max: 1.0, clamp: false }).unwrap();
    g.set(d, NodeKind::Driven { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
    link(&mut g, r, d, 0);
    assert!(g.compile(&has)[&d].as_ref().is_err_and(|e| e.contains("remap")));
    // Removing a node takes its links.
    g.remove(r).unwrap();
    assert!(g.links.iter().all(|l| l.from != r && l.to != r));
    // An object leaving the scene leaves its nodes without one.
    g.remove_object(ObjectId(1));
    assert!(matches!(g.node(d).unwrap().kind, NodeKind::Driven { object: None, .. }));
}

#[test]
fn a_fan_out_too_long_for_one_formula_is_refused_within_its_budget() {
    // Each layer doubles the text: a Math node fed by the same node twice, 12 layers deep.
    let mut g = AttrGraph::default();
    let mut prev = g.add(NodeKind::Driver { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
    for _ in 0..12 {
        let m = g.add(NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 }).unwrap();
        link(&mut g, prev, m, 0);
        link(&mut g, prev, m, 1);
        prev = m;
    }
    let d = g.add(NodeKind::Driven { object: Some(ObjectId(2)), path: "translate.x".into() }).unwrap();
    link(&mut g, prev, d, 0);
    let e = g.compile(&has)[&d].clone().unwrap_err();
    assert!(e.contains("longer than one formula"), "{e}");
    // The caps hold.
    let mut big = AttrGraph::default();
    for _ in 0..MAX_NODES {
        big.add(NodeKind::Number { value: 1.0 }).unwrap();
    }
    assert!(big.add(NodeKind::Number { value: 1.0 }).is_err());
}

#[test]
fn a_graph_from_a_file_is_repaired() {
    let json = r#"{"nodes":[
        {"id":1,"kind":"number","value":1e400},
        {"id":1,"kind":"number","value":2},
        {"id":2,"kind":"math","op":"add","a":"nan"},
        {"id":3,"kind":"driver","object":99,"path":"translate.x; rm"},
        {"id":4,"kind":"math","op":"add"},
        {"id":0,"kind":"time"}],
      "links":[{"from":2,"to":4},{"from":4,"to":2},{"from":1,"to":9},{"from":1,"to":4,"input":7},{"from":1,"to":4,"input":1},{"from":3,"to":4,"input":1}],
      "next_id":0}"#;
    // `1e400` and a string where a number goes fail to parse; a graph built field by field shows
    // the repair instead.
    assert!(serde_json::from_str::<AttrGraph>(json).is_err());
    let mut g = AttrGraph {
        nodes: vec![
            GraphNode { id: 1, kind: NodeKind::Number { value: f64::INFINITY }, colour: 0, collapsed: false, muted: false, pos: None },
            GraphNode { id: 1, kind: NodeKind::Number { value: 2.0 }, colour: 0, collapsed: false, muted: false, pos: None },
            GraphNode { id: 2, kind: NodeKind::Math { op: MathOp::Add, a: f64::NAN, b: 0.0 }, colour: 0, collapsed: false, muted: false, pos: None },
            GraphNode {
                id: 3,
                kind: NodeKind::Driver { object: Some(ObjectId(99)), path: "translate.x; rm".into() },
                colour: 0,
                collapsed: false,
                muted: false,
                pos: None,
            },
            GraphNode { id: 4, kind: NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 }, colour: 0, collapsed: false, muted: false, pos: None },
            GraphNode { id: 0, kind: NodeKind::Time { frame: false }, colour: 0, collapsed: false, muted: false, pos: None },
        ],
        links: vec![
            GraphLink { from: 2, output: 0, to: 4, input: 0 },
            GraphLink { from: 4, output: 0, to: 2, input: 0 },
            GraphLink { from: 1, output: 0, to: 9, input: 0 },
            GraphLink { from: 1, output: 0, to: 4, input: 7 },
            GraphLink { from: 1, output: 0, to: 4, input: 1 },
            GraphLink { from: 3, output: 0, to: 4, input: 1 },
        ],
        next_id: 0,
        groups: Vec::new(),
        notes: Vec::new(),
        reroutes: Vec::new(),
    };
    g.repair(|o| o.0 < 10);
    assert_eq!(g.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), vec![1, 2, 3, 4], "duplicates and id 0 go");
    assert_eq!(g.node(1).unwrap().kind, NodeKind::Number { value: 0.0 });
    assert_eq!(g.node(2).unwrap().kind, NodeKind::Math { op: MathOp::Add, a: 0.0, b: 0.0 });
    assert_eq!(g.node(3).unwrap().kind, NodeKind::Driver { object: None, path: String::new() });
    // The loop's second link, the missing node and the missing port go; the later link into
    // input 1 replaces the earlier one.
    assert_eq!(g.links, vec![GraphLink { from: 2, output: 0, to: 4, input: 0 }, GraphLink { from: 3, output: 0, to: 4, input: 1 }]);
    assert!(g.next_id >= 4);
}

proptest! {
    #[test]
    fn random_graphs_compile_to_formulas_that_parse_or_say_why(
        kinds in proptest::collection::vec(0usize..6, 1..24),
        links in proptest::collection::vec((0usize..24, 0usize..24, 0usize..3), 0..48),
        v in -1.0e12f64..1.0e12,
    ) {
        let mut g = AttrGraph::default();
        let mut ids = Vec::new();
        for k in kinds {
            let kind = match k {
                0 => NodeKind::Driver { object: Some(ObjectId(1)), path: "translate.x".into() },
                1 => NodeKind::Driven { object: Some(ObjectId(2)), path: "translate.y".into() },
                2 => NodeKind::Math { op: MathOp::ALL[(v.abs() as usize) % 7], a: v, b: -v },
                3 => NodeKind::Remap { in_min: v, in_max: v + 1.0, out_min: -v, out_max: v, clamp: v > 0.0 },
                4 => NodeKind::Number { value: v },
                _ => NodeKind::Time { frame: v > 0.0 },
            };
            ids.push(g.add(kind).unwrap());
        }
        for (a, b, input) in links {
            if let (Some(a), Some(b)) = (ids.get(a), ids.get(b)) {
                let _ = g.link(GraphLink { from: *a, output: 0, to: *b, input });
            }
        }
        prop_assert!(g.links.len() <= MAX_LINKS);
        for c in g.compile(&has).values().flatten() {
            prop_assert!(c.expr.len() <= MAX_SOURCE);
            prop_assert!(Expr::parse(&c.expr).is_ok(), "{}", c.expr);
        }
    }
}

/// The value a driven node fed by `node` (with `inputs` linked into it, in order) computes.
fn drive(node: NodeKind, inputs: &[NodeKind], lookup: &dyn Fn(&str) -> Option<f64>) -> f64 {
    let mut g = AttrGraph::default();
    let n = g.add(node).unwrap();
    for (k, i) in inputs.iter().enumerate() {
        let src = g.add(i.clone()).unwrap();
        link(&mut g, src, n, k);
    }
    let d = g.add(NodeKind::Driven { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
    link(&mut g, n, d, 0);
    let c = g.compile(&has).remove(&d).unwrap().unwrap();
    value(&c.expr, lookup)
}

#[test]
fn utility_nodes_compute_what_they_say() {
    let none = |_: &str| None;
    // Conditions, on their own numbers and on linked inputs.
    for (compare, want) in [
        (Compare::Less, 10.0),
        (Compare::LessOrEqual, 10.0),
        (Compare::Greater, -1.0),
        (Compare::GreaterOrEqual, -1.0),
        (Compare::Equal, -1.0),
        (Compare::NotEqual, 10.0),
    ] {
        let node = NodeKind::Condition { compare, a: 1.0, b: 2.0, then_value: 10.0, else_value: -1.0 };
        assert_eq!(drive(node, &[], &none), want, "{compare:?}");
    }
    let time = NodeKind::Time { frame: false };
    let half = NodeKind::Number { value: 0.5 };
    let cond = NodeKind::Condition { compare: Compare::Greater, a: 0.0, b: 0.0, then_value: 3.0, else_value: 4.0 };
    assert_eq!(drive(cond.clone(), &[time.clone(), half.clone()], &|n| (n == "time").then_some(1.0)), 3.0);
    assert_eq!(drive(cond, &[time.clone(), half], &|n| (n == "time").then_some(0.1)), 4.0);
    // Clamp keeps its ends in order even when they are given the wrong way round.
    assert_eq!(drive(NodeKind::Clamp { min: 2.0, max: -1.0 }, std::slice::from_ref(&time), &|_| Some(5.0)), 2.0);
    assert_eq!(drive(NodeKind::Clamp { min: 0.0, max: 1.0 }, std::slice::from_ref(&time), &|_| Some(-5.0)), 0.0);
    // Functions.
    for (func, x, want) in [
        (Func::Negate, 2.0, -2.0),
        (Func::Absolute, -3.0, 3.0),
        (Func::Sine, 0.0, 0.0),
        (Func::Cosine, 0.0, 1.0),
        (Func::SquareRoot, 9.0, 3.0),
        (Func::Floor, 1.7, 1.0),
        (Func::Round, 1.5, 2.0),
        (Func::Sign, -4.0, -1.0),
        (Func::Degrees, std::f64::consts::PI, 180.0),
        (Func::Radians, 180.0, std::f64::consts::PI),
    ] {
        let v = drive(NodeKind::Function { func }, std::slice::from_ref(&time), &|_| Some(x));
        assert!((v - want).abs() < 1e-9, "{func:?}({x}) = {v}");
    }
    // Distance between two objects' positions.
    let node = NodeKind::Distance { a: Some(ObjectId(7)), b: Some(ObjectId(8)) };
    let v = drive(node, &[], &|n| match n {
        "@7.translate.x" => Some(3.0),
        "@8.translate.y" => Some(4.0),
        _ => Some(0.0),
    });
    assert!((v - 5.0).abs() < 1e-12);
    // A distance with one object missing says so.
    let mut g = AttrGraph::default();
    let n = g.add(NodeKind::Distance { a: Some(ObjectId(7)), b: None }).unwrap();
    let d = g.add(NodeKind::Driven { object: Some(ObjectId(1)), path: "translate.x".into() }).unwrap();
    link(&mut g, n, d, 0);
    assert!(g.compile(&has).remove(&d).unwrap().unwrap_err().contains("both objects"));
    // Removing an object forgets it in a distance node.
    g.remove_object(ObjectId(7));
    assert_eq!(g.node(n).unwrap().kind, NodeKind::Distance { a: None, b: None });
    // A condition has four inputs, a clamp one, a distance none.
    assert_eq!(NodeKind::default_of("condition").unwrap().ports(), (4, 1));
    assert_eq!(NodeKind::default_of("clamp").unwrap().ports(), (1, 1));
    assert_eq!(NodeKind::default_of("distance").unwrap().ports(), (0, 1));
    for k in KINDS {
        assert_eq!(NodeKind::default_of(k).unwrap().id(), *k);
    }
}

#[test]
fn next_node_id_is_the_id_add_gives() {
    let mut g = AttrGraph::default();
    assert_eq!(g.next_node_id(), 1);
    let a = g.add(NodeKind::Number { value: 1.0 }).unwrap();
    assert_eq!(a, 1);
    let peek = g.next_node_id();
    assert_eq!(g.add(NodeKind::Number { value: 2.0 }).unwrap(), peek);
    // Removing the newest node does not hand its id out again.
    g.remove(peek).unwrap();
    let peek = g.next_node_id();
    assert_eq!(g.add(NodeKind::Number { value: 3.0 }).unwrap(), peek);
}
