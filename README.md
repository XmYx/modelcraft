<p align="center">
  <img src="assets/app-icon/modelcraft.svg" width="160" alt="ModelCraft icon">
</p>

<h1 align="center">ModelCraft</h1>

<p align="center"><b>3D modeling, sculpting, animation and rendering, in pure Rust.</b></p>

<p align="center">
ModelCraft is an open-source 3D content-creation app, one of the Crafting Apps. Model with
parametric primitives and an editable build history, sculpt million-polygon meshes, unwrap them and
paint their vertices, rig and animate them, simulate cloth, particles, liquids, smoke and hair, and
render them with a path tracer that runs on the GPU. Every action is a command that scripts, the
command line and AI agents can drive.
</p>

<p align="center">
  <img alt="Status: preview" src="https://img.shields.io/badge/status-preview-orange">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue">
  <img alt="Rust 1.95+" src="https://img.shields.io/badge/rust-1.95%2B-orange">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20FreeBSD-lightgrey">
</p>

![The Model workspace: a smooth cage over a box built from history steps, a twisted torus and a cylinder, with the scene tree, the build history in Properties and the time bar](docs/images/guide-model.png)

![Sculpting a two-million-triangle head with symmetric brushes](docs/images/guide-sculpt.png)

[Install](#install) · [What it does](#what-it-does) · [Getting started](#getting-started) · [User guide](docs/user-guide.md) ·
[Scripting and agents](#scripting-and-agents) · [Building](#building-from-source) ·
[Roadmap](#roadmap) · [The Crafting Apps](#the-crafting-apps) · [License and credits](#license-and-credits)

## Install

Download the file for your system from the [latest release](../../releases/latest). Each release
lists its files with their SHA-256 sums in `SHA256SUMS.txt`.

| System | Files |
|---|---|
| Linux (x86_64, aarch64) | `.AppImage` (any distribution: make it executable and run it), `.deb`, `.rpm`, `.flatpak`, `.pkg.tar.zst` and a plain `.tar.gz`; riscv64 as `.deb`, `.rpm` and `.tar.gz` |
| Windows (x64, arm64) | `.msi` installer, or a portable `.zip` |
| macOS | A universal `.dmg` (Apple silicon and Intel): drag ModelCraft to Applications. The command line is a separate `.zip` |
| FreeBSD (x86_64, aarch64) | `.tar.gz` (needs `pkg install libxkbcommon libX11 mesa-libs vulkan-loader alsa-lib`) |

**The Windows and macOS builds of 0.1.0 are unsigned**, so the system warns the first time you
open them:

- **Windows:** SmartScreen may say it protected your PC. Choose **More info**, then **Run anyway**.
- **macOS:** the app is ad-hoc signed and not notarized, so Gatekeeper refuses it at first.
  Right-click (or Control-click) ModelCraft in Applications, choose **Open**, then **Open** again
  in the dialog; after that it opens normally. On macOS versions that show no Open button there,
  open System Settings ▸ Privacy & Security and click **Open Anyway** next to the message about
  ModelCraft.

## What it does

The [user guide](docs/user-guide.md) covers each area in full. In short:

- **Modeling.** Parametric primitives and generators; a build history whose steps you can edit or
  switch off later; smooth cages; vertex, edge and face editing with extrude (also along a spline),
  inset, bevel, loop cut, knife, bridge, fill, slide, creases, custom normals and cleanup; booleans
  on objects and on selected faces, open sheets included; arrays, symmetry and text; retopology
  over a surface and automatic Quad Remesh (with density by region and spline guides); volume
  modeling with voxel booleans, smoothing and meshing; NURBS surfaces with trims, blends and fillets.
- **Deformers, fields and cloners.** Bend, twist, taper, lattice, wire, wind, melt, wrinkle,
  formula and other deformers with falloff fields that can lag, trail or freeze over time; cloners
  of up to a million clones, along splines, by letter or by fracture piece, with effectors and
  clone dynamics.
- **Sculpting.** Brushes for drawing, clay, smoothing, grabbing, pinching, flattening, creasing and
  more, with stamps, falloff curves, mirror, radial and topological symmetry, masks, detail levels
  (rebuilt from imported subdivided meshes too), shape layers, live detail that adds and collapses
  triangles, inserted parts and tubes, live booleans between parts, even remesh and decimate, on
  meshes of millions of polygons.
- **UVs, painting and baking.** Unwrapping, packing (UDIM tiles too), the UV Editor, UVs kept
  through modeling edits, vertex colour painting, texture painting in layers of base colour,
  roughness, metallic, height and emission, projection painting from a picture, materials painted
  per region, and map baking.
- **Materials and nodes.** Physically based materials with subsurface scattering, a material node
  editor with a channels view and a material library, MaterialX import, scene and attribute node
  editors with node groups, formulas, driven keys, and tags (render, smoothing, selection and more).
- **Rigging and animation.** Joints, skinning, IK and constraints, biped and quadruped rig
  templates, controls and character sets, a face rig, corrective shapes and muscles; keys on any
  attribute, a time bar, Key Sheet and Curve Editor, animation layers, motion clips, editable
  motion paths, cached playback, a camera sequencer and BVH motion import.
- **Simulation and hair.** Rigid bodies, cloth, soft bodies, particles (colliding with each other,
  drawn as cards or with trails), liquids, smoke and fire, ropes and forces, baked to caches the
  timeline plays; hair and fur with guides, interpolation and grooming brushes.
- **Rendering.** A path tracer on the CPU and the GPU with the same picture on both: hair, smoke
  and fire, subsurface scattering, render-time displacement, instancing of shared meshes, fog
  volumes, motion blur, light linking and light groups, render tags (holdouts, visibility, object
  IDs), adaptive sampling, time limits and buckets, render regions, colour management (ACEScg,
  Display P3, filmic views, `.cube` looks), toon shading and contour lines, render passes (EXR),
  denoising, a render queue for frame ranges, and the Render View. The viewport
  shows roughness, metallic, normal and emission maps.
- **Files and exchange.** Crash-safe `.modelcraft` projects with a journal and autosave;
  glTF/GLB, OBJ, STL, FBX, 3MF, USD (`.usda`, `.usdz`; `.usdc` read) and Alembic (`.abc`, with
  animation, and point caches) in and out, PLY and MaterialX in; file references with proxies,
  live link between apps, and an asset library.
- **Scripting and automation.** A sandboxed scripting language with a Scripts window and macro
  recording, plugins as WebAssembly modules, the `modelcraft-cli` command line, and a control
  channel and MCP server for agents.
- **Accessible and yours.** Every command is in the command palette (Ctrl+K) and can be rebound;
  context menus on objects, rows, fields and the time bar, all also from the keyboard; radial menus
  for the view, the time bar and the node editors; the interface is in the accessibility tree and
  works from the keyboard; suite light and dark themes and icons.

0.1.0 is the first release and a preview: some features are partial and some are missing. The
user guide states each limit where it applies, and
[docs/target-app-parity.md](docs/target-app-parity.md) lists, feature by feature, what is done, what
is partial and what is missing.

### Measured

On the test machine (RTX 4090, 24 threads); the commands and the rest of the numbers are in
[docs/performance.md](docs/performance.md):

- The app keeps **283 fps** (3.54 ms a frame) while sculpting a 2-million-triangle mesh with X
  symmetry (`modelcraft --bench-viewport 600`, X11 session, vsync off).
- A brush dab plus its upload stays under **10 ms** on 12.6 million triangles
  (`modelcraft-cli bench --polys 10000000 --dabs 200`).
- Before pass 4, the GPU path tracer traced **35–54×** as many paths a second as the 24-thread
  CPU one (`modelcraft-cli render-bench`, four scenes). **In 0.1.0 the GPU path tracer is 6–9×
  slower than that** (a regression being tracked down; the CPU one is 3–6 % slower), so the GPU
  is now about 4–9× as fast as the CPU.

## Getting started

Install a build ([above](#install)) and start `modelcraft`, or build from source (below) and run:

```bash
cargo run --release -p modelcraft                       # an empty scene
cargo run --release -p modelcraft -- --demo model       # the modeling demo
cargo run --release -p modelcraft -- --demo sculpt      # the sculpting demo
cargo run --release -p modelcraft -- scene.modelcraft   # open a project (or a .glb, .obj, .stl, .ply)
```

| Keys | Action |
|---|---|
| Ctrl+K | command palette: every command, by name |
| Shift+Q | radial menu at the pointer |
| Shift+F10, Menu key | context menu of what has focus |
| Ctrl+1 … Ctrl+6 | Model, Sculpt, Paint, UV, Animate, Groom workspace |
| Q W E R | select, move, rotate, scale |
| Ctrl+T | Transform by Numbers |
| Ctrl+Z, Ctrl+Shift+Z | undo, redo |
| Ctrl+S, Ctrl+Alt+S | save, save incremental |
| Alt + left / middle / right drag | orbit, pan, zoom (other presets in View ▸ Navigation) |
| F, Space | frame the selection, four views |

The [user guide](docs/user-guide.md) has the rest, area by area, with the full shortcut tables.

## Scripting and agents

Every action is an engine command, so the app, scripts, the command line, the crash journal and the
tests all use the same ones. `modelcraft-cli` runs them in batches or over a JSON-lines channel, and
converts, renders, validates and benchmarks projects:

```bash
cargo run --release -p modelcraft-cli -- exec scene.modelcraft '{"cmd":"add_primitive","kind":"torus"}'
cargo run --release -p modelcraft-cli -- convert model.obj model.glb
cargo run --release -p modelcraft-cli -- render scene.modelcraft -o out.png --samples 128
cargo run --release -p modelcraft-cli -- mcp scene.modelcraft      # an MCP server for agents, on stdio
```

References: [docs/cli.md](docs/cli.md), [docs/scripting.md](docs/scripting.md),
[docs/scripting-api.md](docs/scripting-api.md), [docs/plugins.md](docs/plugins.md),
[docs/live-link.md](docs/live-link.md).

## Building from source

Rust 1.95 or newer (edition 2024). On Linux, install the development packages for the window
system, sound and the GPU loader first (Debian and Ubuntu names):

```bash
sudo apt install libxkbcommon-dev libwayland-dev libx11-dev libxrandr-dev libxi-dev \
  libgl1-mesa-dev libvulkan1 libasound2-dev libpipewire-0.3-dev
cargo build --release -p modelcraft -p modelcraft-cli
```

Optional build inputs, never Cargo dependencies, as in the other Craft apps: translations from
[craft-i18n](https://github.com/storytold/craft-i18n) and the suite's fonts from
[craft-fonts](https://github.com/storytold/craft-fonts):

```bash
CRAFT_I18N_DIR=$PWD/../craft-i18n CRAFT_FONTS_DIR=$PWD/../craft-fonts cargo run --release -p modelcraft
```

Checks before a pull request (see [AGENTS.md](AGENTS.md)):

```bash
cargo xtask ci     # fmt, clippy -D warnings, tests, layering, assets, licences, progress fragments
```

## Roadmap

[ROADMAP.md](ROADMAP.md) (stage and numbers), [docs/roadmap.md](docs/roadmap.md) (milestones),
[docs/gaps.md](docs/gaps.md) (ranked work list), [docs/target-app-parity.md](docs/target-app-parity.md)
(feature by feature).

## The Crafting Apps

ModelCraft makes the meshes the rest of the suite works on: paint them in TextureCraft, give them
node materials in MaterialCraft, stage them in ArtCraft. They share libraries through
[storytold/craft-libs](https://github.com/storytold/craft-libs).

## License and credits

MIT OR Apache-2.0 ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)); see
[NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md). ModelCraft is a clean-room project and is not
affiliated with the makers of any commercial 3D application.
