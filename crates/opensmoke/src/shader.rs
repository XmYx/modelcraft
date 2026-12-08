//! Cutting `gas.wgsl` into kernels.
//!
//! WGSL has no includes and cannot pass a storage buffer to a function, so the file is cut into
//! sections by lines that start with `//#`:
//!
//! - the text before the first marker goes in front of every kernel;
//! - `//# lib NAME` starts a piece that kernels pull in with `//# use NAME`;
//! - `//# kernel NAME` starts a kernel, compiled on its own with the bindings it declares;
//! - `//# sampler FN BUFFER` writes a function `FN(at)` that reads `BUFFER` trilinearly at a
//!   position in cells, and `//# ranged FN BUFFER` one that also returns the smallest and the
//!   largest of the eight values it read.
//!
//! A reaction stage from another crate (fire) is a kernel section of its own, put together
//! with this file's shared text by [`compose_stage`].

const GAS: &str = include_str!("gas.wgsl");

struct Section<'a> {
    library: bool,
    name: &'a str,
    body: String,
}

fn sections(file: &str) -> (String, Vec<Section<'_>>) {
    let mut shared = String::new();
    let mut out: Vec<Section<'_>> = Vec::new();
    for line in file.lines() {
        let mut words = line.trim_start().strip_prefix("//#").map(str::split_whitespace);
        let head = words.as_mut().and_then(|w| w.next());
        if let (Some(kind @ ("lib" | "kernel")), Some(name)) = (head, words.as_mut().and_then(|w| w.next())) {
            out.push(Section { library: kind == "lib", name, body: String::new() });
            continue;
        }
        let body = match out.last_mut() {
            Some(section) => &mut section.body,
            None => &mut shared,
        };
        body.push_str(line);
        body.push('\n');
    }
    (shared, out)
}

fn is_name(word: &str) -> bool {
    !word.is_empty() && word.len() <= 64 && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A function that reads `buffer` at a position in cells (sample points at whole numbers),
/// blending the eight values around it. With `ranged` it returns `(value, smallest, largest)`.
fn sampler(function: &str, buffer: &str, ranged: bool) -> String {
    let corners = [
        ("v000", "0, 0, 0"),
        ("v100", "1, 0, 0"),
        ("v010", "0, 1, 0"),
        ("v110", "1, 1, 0"),
        ("v001", "0, 0, 1"),
        ("v101", "1, 0, 1"),
        ("v011", "0, 1, 1"),
        ("v111", "1, 1, 1"),
    ];
    let mut text = format!("fn {function}(at: vec3<f32>) -> {} {{\n", if ranged { "vec3<f32>" } else { "f32" });
    text.push_str("    let top = vec3<f32>(params.dims.xyz) - vec3<f32>(1.0);\n");
    text.push_str("    let c = clamp(at, vec3<f32>(0.0), top);\n");
    text.push_str("    let low = floor(c);\n");
    text.push_str("    let b = vec3<i32>(low);\n");
    text.push_str("    let t = c - low;\n");
    for (name, offset) in corners {
        text.push_str(&format!("    let {name} = {buffer}[cell_index(b + vec3<i32>({offset}))];\n"));
    }
    text.push_str("    let blended = mix(mix(mix(v000, v100, t.x), mix(v010, v110, t.x), t.y), mix(mix(v001, v101, t.x), mix(v011, v111, t.x), t.y), t.z);\n");
    if ranged {
        text.push_str("    let smallest = min(min(min(v000, v100), min(v010, v110)), min(min(v001, v101), min(v011, v111)));\n");
        text.push_str("    let largest = max(max(max(v000, v100), max(v010, v110)), max(max(v001, v101), max(v011, v111)));\n");
        text.push_str("    return vec3<f32>(blended, smallest, largest);\n}\n");
    } else {
        text.push_str("    return blended;\n}\n");
    }
    text
}

/// `body` with its `use`, `sampler` and `ranged` lines replaced by what they ask for. A library
/// is added once, however often it is asked for.
fn expand<'a>(body: &str, libraries: &'a [Section<'a>], used: &mut Vec<&'a str>, out: &mut String) {
    for line in body.lines() {
        let Some(rest) = line.trim_start().strip_prefix("//#") else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        match words.as_slice() {
            ["use", name] => {
                if let Some(library) = libraries.iter().find(|s| s.library && s.name == *name)
                    && !used.contains(&library.name)
                {
                    used.push(library.name);
                    expand(&library.body, libraries, used, out);
                }
            }
            ["sampler", function, buffer] if is_name(function) && is_name(buffer) => out.push_str(&sampler(function, buffer, false)),
            ["ranged", function, buffer] if is_name(function) && is_name(buffer) => out.push_str(&sampler(function, buffer, true)),
            _ => {}
        }
    }
}

/// The complete WGSL of the kernel `name` of `gas.wgsl`.
pub(crate) fn compose(name: &str) -> Option<String> {
    let (shared, all) = sections(GAS);
    let kernel = all.iter().find(|s| !s.library && s.name == name)?;
    let mut out = shared;
    expand(&kernel.body, &all, &mut Vec::new(), &mut out);
    Some(out)
}

/// The complete WGSL of a reaction stage: the gas solver's shared text (its parameters at
/// binding 0, the cell index, the noise) followed by `body`, which may `use` the gas solver's
/// libraries and ask for samplers like any kernel.
pub fn compose_stage(body: &str) -> String {
    let (shared, all) = sections(GAS);
    let mut out = shared;
    expand(body, &all, &mut Vec::new(), &mut out);
    out
}

/// The names of the kernels in `gas.wgsl`.
#[cfg(test)]
pub(crate) fn kernel_names() -> Vec<String> {
    sections(GAS).1.iter().filter(|s| !s.library).map(|s| s.name.to_string()).collect()
}
