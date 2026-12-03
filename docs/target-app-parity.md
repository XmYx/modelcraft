# ModelCraft vs Cinema 4D, Maya, ZBrush, V-Ray and Arnold: parity map

> **Last reviewed:** 2026-11-17 · **Last updated:** 2026-11-17 · **Change:** major (full-product map) · **Target:** Maxon Cinema 4D 2026 (ease of use, procedural generators, motion graphics), Autodesk Maya 2026 (depth: graph, rigging, animation, dynamics, pipeline), Maxon ZBrush 2026 (sculpting and painting), Chaos V-Ray 7 and Autodesk Arnold 7 (production rendering)

This is the only file that names the reference products. Every row was written from their public
manuals, feature lists and release notes in our own words; no code, assets or file internals were
read (see [AGENTS.md](../AGENTS.md) §2). Labels inside ModelCraft are our own
([feature-names.md](feature-names.md)).

The program goal is **90 % parity, measured honestly**. Until this revision the map had 125
"first-year essentials" rows and scored 59 % while the full products were estimated at about 12 %.
That map could not measure a 90 % goal, so this revision lists the full products, area by area,
and the score below is counted from it.

## Headline

`cargo xtask parity` counts every table below and writes this block; `cargo xtask ci` validates the
rows strictly but only warns when the block is stale (feature PRs flip rows only; a maintainer
refreshes the block with `cargo xtask parity --write` in a separate PR). Numbers here and in [ROADMAP.md](../ROADMAP.md) are copied from its output,
never estimated by hand.

<!-- parity:start -->
| | Value | Kind |
|---|---|---|
| In-scope feature rows | 380 | counted |
| Done / exceeds / partial / missing | 240 / 7 / 79 / 54 | counted |
| Out of scope (not in any denominator) | 4 | counted |
| **Row parity**, (D + X + ½·P) / rows | **75.4 %** | counted |
| **Weighted parity**, area weights × size-weighted rows | **68.5 %** | counted |
| Size-weighted parity over all rows, no area weights | 65.8 % | counted |
| **UI parity**, rows of the reference-layout area | **64.1 %** | counted |

| Area | Weight | Rows | D | X | P | M | Out | Row parity | Effort parity |
|---|---|---|---|---|---|---|---|---|---|
| Viewport, navigation and display | 6 (4 %) | 25 | 17 | 0 | 4 | 4 | 0 | 76 % | 66 % |
| Scene graph, object manager and attributes | 5 (4 %) | 17 | 16 | 0 | 1 | 0 | 0 | 97 % | 92 % |
| Dependency graph, history and node editing | 5 (4 %) | 14 | 8 | 1 | 3 | 2 | 0 | 75 % | 52 % |
| Primitives and generators | 4 (3 %) | 12 | 11 | 0 | 0 | 1 | 0 | 92 % | 96 % |
| Splines, curves and NURBS | 4 (3 %) | 9 | 1 | 0 | 2 | 6 | 0 | 22 % | 12 % |
| Polygon modeling | 9 (7 %) | 36 | 28 | 1 | 4 | 3 | 0 | 86 % | 76 % |
| Subdivision surfaces | 2 (1 %) | 6 | 5 | 0 | 0 | 1 | 0 | 83 % | 64 % |
| Deformers and fields | 4 (3 %) | 13 | 10 | 0 | 2 | 1 | 0 | 85 % | 83 % |
| Procedural cloning and effectors | 5 (4 %) | 9 | 4 | 0 | 3 | 2 | 0 | 61 % | 65 % |
| UVs | 4 (3 %) | 12 | 11 | 0 | 1 | 0 | 0 | 96 % | 98 % |
| Sculpting: brushes, strokes and masks | 7 (5 %) | 22 | 15 | 1 | 2 | 4 | 0 | 77 % | 62 % |
| Sculpting: resolution and topology | 6 (4 %) | 9 | 6 | 0 | 1 | 2 | 0 | 72 % | 60 % |
| Painting, texturing and baking | 5 (4 %) | 9 | 4 | 0 | 2 | 3 | 0 | 56 % | 55 % |
| Materials and shading | 5 (4 %) | 10 | 2 | 0 | 6 | 2 | 0 | 50 % | 48 % |
| Render engine: core | 8 (6 %) | 17 | 8 | 0 | 5 | 4 | 2 | 62 % | 68 % |
| Render engine: lights, camera effects and output | 6 (4 %) | 19 | 7 | 0 | 5 | 7 | 0 | 50 % | 43 % |
| Rigging | 6 (4 %) | 15 | 9 | 0 | 1 | 5 | 0 | 63 % | 50 % |
| Animation | 8 (6 %) | 17 | 12 | 0 | 2 | 3 | 0 | 76 % | 69 % |
| Simulation | 6 (4 %) | 10 | 9 | 0 | 1 | 0 | 0 | 95 % | 90 % |
| Hair, fur and grooming | 4 (3 %) | 6 | 6 | 0 | 0 | 0 | 0 | 100 % | 100 % |
| Volumes | 2 (1 %) | 2 | 0 | 0 | 0 | 2 | 0 | 0 % | 0 % |
| Scripting and automation | 5 (4 %) | 10 | 9 | 1 | 0 | 0 | 1 | 100 % | 100 % |
| Pipeline formats and referencing | 6 (4 %) | 15 | 12 | 1 | 1 | 1 | 1 | 90 % | 75 % |
| UI and workspaces | 4 (3 %) | 14 | 12 | 1 | 1 | 0 | 0 | 96 % | 95 % |
| Stability and performance | 3 (2 %) | 6 | 4 | 1 | 1 | 0 | 0 | 92 % | 88 % |
| UI parity with the reference layout | 5 (4 %) | 46 | 14 | 0 | 31 | 1 | 0 | 64 % | 57 % |
<!-- parity:end -->

Measured outside the map (see [performance.md](performance.md)): viewport 296 fps orbiting and
283 fps sculpting at 2.0 M triangles (RTX 4090, 1600×1000, no vsync); a sculpt dab on 1.0 M quads
takes 0.2–0.4 ms in the engine and 1.2 ms in the app.

## How to read the map

**Status** per row, checked against the code on `main` (2026-11-17, commit `86e8e51`):

| Code | Meaning | Credit |
|---|---|---|
| D | Done: runs in ModelCraft today and a test covers it | 1 |
| X | Exceeds the references in a way we mean to keep | 1 |
| P | Partial: works with the limit given in the notes | ½ |
| M | Missing | 0 |
| O | Out of scope, with the reason in the notes; left out of every denominator | — |

**Refs** says which reference has the feature in a comparable form: **C** Cinema 4D (with its
bundled renderer), **M** Maya (with its bundled renderer), **Z** ZBrush, **R** the production
renderers V-Ray and Arnold.

**Size** is the effort to reach parity on that row, in Opus 5.5 agent hours, rough: **S** ≈ up to 4 h
(weight 1), **M** ≈ 4–12 h (2), **L** ≈ 12–40 h (4), **XL** ≈ 40 h or more (8). The calibration: the
vertical slice (seven crates, app, CLI, docs) took about 6 hours; bevel-sized tools 2–4 hours.

**Scores.** *Row parity* counts every in-scope row the same. *Effort parity* weights each row of an
area by its size, so a missing path tracer weighs eight times a missing camera bookmark. *Weighted
parity* averages the areas' effort parities with the area weights; an area's weight reflects how
much users of the references rely on it and how much of the products' depth sits in it. Weighted
parity is the number the 90 % goal is measured against; row parity is shown because it is the
simpler count.

**Out of scope.** A row is marked O only when matching it is impossible or meaningless for an open,
Rust-only, offline app: a vendor's cloud service, a vendor's proprietary native file format or
scripting dialect, or a closed SDK the house rules forbid. Everything a user would expect from a
full 3D suite stays in the denominator, however large.

## Readiness by audience

| Audience | Ready? | Why |
|---|---|---|
| Hobbyist blocking out a model for TextureCraft or ArtCraft | Preview | Primitives, history, smooth cage, glTF export work; no UV editing yet |
| Sculptor roughing forms on a dense mesh | Preview | Nine brushes, masks, symmetry, pressure, 1 M+ polys interactive; no detail levels, live detail or remeshing |
| Professional modeler | No | Missing knife, booleans, vertex snapping, UV tools, normals editing, splines |
| Motion designer | No | No cloners, effectors, fields or animation |
| Animator keying objects and parameters | Preview | Keys on any number, curves, timeline, auto-key, Key Sheet and Curve Editor; no layers, clips or motion paths |
| Rigging, character animation | No | Joints, automatic skin weights, both skinning methods, IK with FK blending, constraints, blend shapes and a weight brush work; no control shapes, rig templates or retargeting yet |
| Simulation | No | Not started |
| Look development and final rendering | No | Viewport shading only; no offline renderer |

## Viewport, navigation and display

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Orbit, pan, zoom with navigation presets | C M Z | D | S | Three presets (Alt + buttons, middle button, right button); arrows and ± keys; wheel |
| Frame selection and frame all | C M Z | D | S | F |
| Perspective and orthographic views with presets | C M Z | D | S | Front, Right, Top; Alt+1..4 |
| Single and four-view layouts | C M | D | S | Space; each view has a header with View (presets, frame), Display (shading mode, patches), Options (grid, axes, statistics) and Camera (editor camera, reset) menus that change only that view |
| Ground grid and axis triad | C M Z | D | S | |
| Shaded with wireframe on selection | C M Z | D | S | Auto-smoothed normals (40°) |
| Display modes: flat, smooth, wireframe, see-through, bounding box | C M Z | D | M | Organize ▸ Display Mode for the view, a Display tag per object; each mode drawn and read back on a real GPU adapter in a test |
| Move, rotate, scale gizmos | C M Z | D | M | Axis and free handles; numeric alternative |
| Gizmo step snapping (grid, angle, scale) | C M | D | S | Shift+S; Ctrl inverts per drag |
| Vertex, edge, face and surface snapping | C M Z | D | M | View ▸ Snapping and Axes: snap a gizmo move onto vertices, edge points and surface points of the other objects (vertex over edge over surface, marker shown, axis handles keep their axis); work is capped by a sampling budget |
| Gizmo orientation (world, local, normal, custom) and pivot editing | C M Z | P | M | World, local, parent and component-normal axes for move and rotate, and the gizmo sits on the object's pivot (typed or Pivot to Center in Properties); no custom orientation and no dragging of the pivot in the viewport |
| Isolate selection, hide and unhide | C M Z | D | S | View ▸ Isolate Selection (Alt+I) shows only the selection and what is under it in every view without changing the scene; Hide Selected (H), Hide Unselected (Shift+H) and Unhide All (Ctrl+Shift+H) are one undo step each (`view_extras_tests`) |
| Camera bookmarks and saved views | C M | D | S | Each view's View menu: Save View keeps the view's camera in the project as View N (palette too, one undo step), each saved view is an entry that takes the view there, Remove Saved View forgets one; at most 64, checked on load; `stage` `save_view` / `remove_view` (`saved_views_tests`, `views::tests`) |
| Reference images and image planes | C M Z | D | M | Create ▸ Reference Image…: a picture becomes a plane facing the front view at the picture's aspect, its material showing the picture, reference only (drawn, not picked) and out of renders, one undo step (`reference_image_tests`) |
| Viewport lighting: lights, image-based lighting, shadows | C M | P | L | Studio three-light rig with roughness; no image lighting, shadows or scene lights |
| Screen-space ambient occlusion, reflections, antialiasing options | C M | M | M | |
| Matcap library for sculpting | C M Z | D | S | Each view's Display ▸ Look: Studio Light (object colours) or a fixed look for judging form, Clay, Red Wax, Chrome, Toon or Normal Colours, drawn by the viewport shader; `viewport --look` too (`render::gpu` test that every look draws differently, `view_look_tests`) |
| Textures shown in the viewport | C M Z | D | M | A material graph's base colour is baked to a 256² texture (once per graph, at most 64 kept) and drawn through the mesh's UVs in the viewport (`render::gpu` texture test on a GPU adapter); other maps stay flat |
| Heads-up statistics (polygons, frame rate) | C M Z | D | S | Options ▸ Statistics in a view header overlays the selected object's (or the scene's) points and polygons, the sculpt detail level, an estimate of the mesh memory and the grid spacing, as a polite live region; frame rate stays in the status bar |
| Headless viewport renders for thumbnails and CI | M | D | S | `modelcraft-cli viewport <file> -o out.png [--width --height --view --no-grid]` draws the project with the viewport's GPU raster, light and grid, framed to fit, and prints one JSON line; it fails with a message when there is no adapter; draws and triangles are capped (`viewport_cmd` tests; the picture test skips without an adapter) |
| Large-scene drawing: culling, level of detail, proxies | C M | P | L | 2.0 M triangles at ~290 fps; no culling or proxies |
| Measure tool and scene units | C M | D | M | Measure (View ▸ Snapping and Axes, palette): two clicks on vertices, edge points or surfaces give the distance and its x, y, z parts in the preference's length unit, drawn in the view and announced in the status bar |
| Camera objects: create, look through, focal length, clipping | C M | P | M | Camera objects (focal length, sensor, focus distance, f-stop, orthographic) with a drawing in the viewport, picking, keys on every number, look-through where moving the view moves the camera, and a render camera the Render View and `render` use; the near and far planes are stored and drawn but the viewport and renders choose their own; no roll while looking through |
| Safe frames and resolution gate | C M | D | S | A view looking through a camera draws the render frame at the render size's aspect with 90 % and 80 % inner frames and dims what falls outside; each view's Options ▸ Safe Frames turns it on or off (`view_extras_tests`) |
| Colour-managed viewport (view transform from a colour config) | C M R | M | M | |

## Scene graph, object manager and attributes

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Object tree with nesting | C M | D | S | Scene panel; tree items with level and selection in the accessibility tree |
| Rename, duplicate, delete, reparent | C M | D | S | Reparent through the row menu |
| Groups and nulls | C M | D | S | |
| Attributes panel for the active object | C M Z | D | M | Transform, shape, cage, deformer, material, history |
| Numeric entry for every transform | C M Z | D | S | Properties fields, Transform by Numbers (Ctrl+T) and a dockable Coordinates panel (View ▸ Coordinates Panel, off by default): position, rotation and size or scale of the selected objects or components, object or world position, applied as one history step |
| Multi-object editing in the attributes panel | C M | D | M | Transform and material edits apply to every selected object as one undo step (`batch`); a move, turn or scale is applied as a change, so each keeps its placement |
| Drag-and-drop in the tree | C M | D | S | Drop a row on a row to put it under it, below the rows for the top level; Move Under in the row menu for the keyboard |
| Search and filter in the tree | C M | D | S | By name or type; matches keep their parents |
| Tags: per-object behaviours (display, render, protection, look-at) | C | D | M | Display (own draw mode), Render (viewport only), Protection (per channel, refused in the engine), Look At (an aim constraint kept by the tag); `organize` command |
| Render tags: visibility to the camera, reflections and shadows, object and material IDs, mattes | C M R | P | M | The Render tag keeps an object out of renders or puts it back (one switch in the object manager); no per-ray visibility, ID passes or matte and holdout objects |
| Smoothing tag: shading angle per object | C M | M | S | Every object is shaded with the same 40° auto-smoothing angle; hard edges and custom normals are per mesh |
| Vibrate tag: seeded jitter of position, rotation and scale | C | M | S | |
| Alignment and constraint tags: align to a spline, to a path, constraints shown as tags | C | P | M | Follow Spline and the constraints work (Rig menu), and Look At is a tag; the others are not shown or edited as tags |
| Selection tags: stored point, edge and face selections on an object | C M | M | S | Selection sets store objects only |
| Tags in the object manager: shown, edited, copied, reordered, on every context menu | C | P | M | A mark per tag in the row and an Organization section in Properties (add, remove, edit); user attributes are separate from tags; no tag entries on the row's context menu, no tag copy, move or reorder |
| Display and render layers | C M | D | M | Layers window: show, render (viewport only) and lock per layer; hidden layers leave the viewport, renders and exports |
| Instances that share a mesh | C M | D | M | Instance object shares the master's evaluated mesh (one allocation, one GPU upload); own transform and material; Make Unique; deleting a master keeps its instances as real meshes |
| Selection sets | C M | D | S | Saved in the scene, follow deletes, selected by name |
| Custom user attributes on objects | C M | D | M | Number, switch, text, colour, vector per object; numbers and vector parts are `user.<name>` attributes, so they key and script like any number |
| Scene overrides (takes, render setups) | C M | P | L | Scene variants: named sets of number overrides (transform, visibility, material, shape, any keyable number) over the main scene, switched by one undoable `variant` command and saved with the project; the Variants panel (View ▸ Variants Panel) lists, adds, renames, removes and overrides; `modelcraft-cli render --variant N`; a test renders two variants and the main scene again. No render-setting overrides, no override of animated attributes, no variant picker in the Render View yet |
| Lock and template objects (visible, not selectable) | C M | D | S | Locked objects refuse edits in the engine; reference-only objects are drawn but never picked |
| Copy and paste attributes; attribute presets | C M | D | S | Copy and paste onto many objects; named presets saved in the scene (material, tags, user attributes, optionally the placement) |
| Object pivot separate from the origin | C M Z | D | S | Pivot fields, Pivot to Center, Reset; objects and children stay in place; exports fold the pivot into the transform |

## Dependency graph, history and node editing

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Parametric primitives, editable after creation | C M Z | D | S | Seven generators |
| Construction history: edit an early step, later steps re-run | M | D | M | Build History; the evaluator re-runs from the first changed step |
| Toggle and remove a history step | M | D | S | |
| Collapse history into a mesh | C M | D | S | |
| Cached evaluation per step | M | D | S | `history_is_cached_and_reevaluated_from_the_change` |
| Stale steps degrade gracefully | M | X | S | A step whose selection no longer fits is skipped and flagged, never fatal |
| Generators as objects (cage of a child) | C | D | M | Smooth cage |
| Deformers as children | C M | D | M | Bend, twist, taper, ripple, round, shear, bulge, squash, smooth, delta smooth, displace, shrink-wrap and formula, in one stack order with blend shapes, lattices, clusters and skins |
| Node view of the dependency graph | M | P | L | Scene Nodes (`scene_nodes_ui`) shows every object as a node with its parent link, so a deformer, field or clone modifier is seen feeding the object it sits under; links are made and cut from the keyboard or by dragging, each one undo step (`scene_nodes_ui_tests`). Attribute Nodes shows the attribute graph (drivers, utility nodes, driven attributes) the same way (`attr_nodes_ui_tests`). Deformer targets, constraints and formulas typed into fields are not drawn as links yet |
| Connect any attribute to any other | M | D | M | Attribute Nodes wires any keyable number of any object into any other through utility nodes (each link one undo step, loops refused), and a formula typed into a field (`=@Lever.rotate.z`) or a driven key does the same in place; all are ordered and cycle-checked with the constraints. Vectors and colours connect channel by channel (`attr_nodes_ui_tests`, `attr_graph_tests`) |
| Utility nodes: math, conditions, remap, vector ops | C M | P | M | Math (add, subtract, multiply, divide, smaller, larger, power), function (negate, absolute, sine, cosine, square root, round, sign, degree and radian conversion), clamp, remap, condition (six comparisons choosing between two values), distance between two objects, number and time nodes; each graph compiles to one formula per driven attribute, capped in nodes, links and length (`utility_nodes_compute_what_they_say`). Sockets carry one number: no vector-valued sockets or vector maths beyond distance |
| Expressions and driven keys | C M | P | M | Formulas over the frame, time and any attribute of any object (a small safe language: arithmetic, comparisons, 24 functions; property-tested against hostile text) and driven keys through a curve, both ordered with the constraints; typed as `=` into any keyable field in Properties, with errors and cycles shown in the field; parsed once, solved once per change and capped in work per frame; the driven curve has no editor yet, formulas give one number (no vectors or strings) |
| Node editing in every node editor: undo, search-to-add, copy and paste, groups, context menus | C M | P | M | Scene, Attribute and Material Nodes share one canvas (`node_editor`): a searchable node browser (Shift+A), keyboard linking, a selection (Shift- or Ctrl-click, Shift+Enter, a Shift-drag box, Ctrl+A) that moves, deletes, copies, cuts, duplicates and pastes together, each action one undo step (the Attribute Nodes paste is one `attr_graph paste` command; Scene Nodes pastes by duplicating the objects); a context menu on every node, port and the background by right-click, Shift+F10 or the Menu key, holding only the entries that apply, with their shortcuts (`node_editor_tests`, `matgraph_canvas_ui_tests`); groups: Ctrl+G frames the selection under a title bar (Material and Attribute Nodes keep groups in the graph, Scene Nodes puts the objects under a new group object), Enter collapses a group to one box with links ending on its edges, F2 renames it, the arrows or a drag move it whole, Ctrl+Shift+G or the group's menu takes it apart, each one undo step |
| Procedural geometry node graph (scene nodes, graph-based effects) | C M | M | XL | |
| Parallel graph evaluation | C M | M | L | Single-threaded today |

## Primitives and generators

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Cube, plane, sphere, cylinder, cone, torus | C M Z | D | S | With UVs and segments |
| Rounded cube / quad sphere (cube-mapped) | C M Z | D | S | The sculpting base |
| Capsule, disc, tube, pyramid, platonic solids, helix | C M Z | D | S | Disc (with a hole), polygon, tube, capsule, pyramid, tetrahedron, octahedron, dodecahedron, icosahedron and Coil (a capped tube wound into a helix: radius, tube radius, height, turns, segments per turn, sides; the tube is thinned so coils never cut each other) are Create-menu primitives with editable parameters and UVs; a helix also exists as a spline |
| Extruded 3D text | C M | D | M | A live Text generator (Create menu, palette, `procedural add_generator text`): any registered font (egui's faces and the embedded craft-fonts faces), size, depth, letter and line spacing, left/centre/right lines; closed solid letters with holes, UVs and one patch per letter (so letters select as patches); characters a font lacks are left out and named; bevelled faces (see the row below). No kerning or ligatures (`crates/text`) |
| Terrain / landscape generator | C | D | M | Seeded fractal-noise height field: size, height, segments, feature scale, octaves and seed in Properties; no erosion or sculpt-in-place yet |
| Extrude, lathe, loft and sweep generators from splines | C M | D | L | Extrude (axis, steps, caps, holes from nested splines), revolve (any angle, caps, axis points shared), loft (aligned sections, smooth or straight, caps) and sweep (rotation-minimizing frame, end scale, twist, roll, caps) as live generators over spline children, with UVs, undo, commands, export and nesting inside other generators |
| Bevelled caps on extrude and text generators | C | D | M | The spline Extrude and the Text generator take a cap bevel: width, segments (1–64), chamfer or round, start, end or both caps (back, front or both for text), in Properties (keyboard and screen-reader named fields), `set_generator` JSON and scripts. Built from the 2D outline: each contour is offset along its miters into the solid (holes grow) per profile ring, so rings keep their point count, the bevel is quad strips and the innermost ring is filled by the generator's own cap fill; concave corners make no slivers. The width is clamped to 45 % of the depth per end, to 80 % of the inset at which an edge would vanish, and halved until no ring crosses itself or another (thin strokes between a hole and its outline), with a note when narrowed or left out. Chamfer rims are hard edges; a round bevel has custom normals tangent to side and cap. Zero width builds the old mesh exactly; old projects load unchanged. Tests: closed solids, the chamfered-square and the O volumes, concave L, star and holed plate, hostile widths and segments, a kittest. Not on Revolve or Sweep ends; no custom profile curve (`crates/ops/src/cap_bevel.rs`) |
| Array and symmetry generators (live) | C M | D | M | Array joins linear or radial copies into one mesh; Symmetry mirrors across one plane; both chain and follow their input; the destructive Mirror step remains |
| Boolean generator (live, nested) | C M Z | D | L | Union, subtract and intersect of the meshes inside a Boolean object, folded in order; closed manifold inputs only; exact edge-through-triangle decisions with symbolic perturbation, so shared planes and touching faces resolve; UVs and patches survive along the cut; a Connect or another Boolean inside works as an input; the editor's caps are interactive (300 thousand triangles per input) and an over-limit boolean is an error |
| Live polygon reduction generator | C | D | M | A Reduce object keeps a share of its input's triangles (quadric error metric, UV seams and patch lines held) and follows it when it changes |
| Volume mesher: combine shapes as distance fields, then mesh | C | D | L | A live Volume generator (Create menu, palette, `procedural add_generator volume`): the closed meshes inside it become signed-distance solids (nearest point plus ray-crossing parity), the first with the others added, subtracted or intersected, joined with a smooth (rounded) seam, and meshed by marching tetrahedra on a grid (cell automatic or set; capped at 2 million samples and coarsened with a note); the result is closed, triangles joined into quads (`crates/ops/src/implicit.rs`) |
| Metaballs | C M | D | M | A live Metaballs generator: every mesh inside is a ball of its bounding size, influences add with a soft-object falloff and flow together below a threshold; grid cell automatic or set; move a ball and the surface follows |
| Wireframe-to-geometry generator (atoms and bonds) | C | D | S | A Wireframe object (Create menu, palette, `add_generator` with `kind: wireframe`) puts a ball on every point of the mesh inside it and a tube along every edge, live: atom and bond radius, sides, atoms and bonds each on or off (tubes are capped without balls); balls and tubes are separate patches for their own materials; the face count is checked before anything is built; one undo step per setting |

## Splines, curves and NURBS

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Spline primitives: circle, rectangle, arc, star, helix, text outline | C M | D | M | Circle (ellipse), rectangle (rounded corners), star, n-side, arc (open, chord, pie) and helix (or spiral) on any of three planes, each with a Properties page and a choice of fixed, uniform or adaptive intermediate points; a Text spline gives the letters' outlines (holes included) in any font the app carries, with size, letter and line spacing and alignment, rebuilt live and editable as points (`spline set_text`, `a_text_outline_is_the_closed_curves_of_its_letters_and_follows_its_settings`) |
| Pen tool: Bézier and B-spline drawing and point editing | C M | P | M | A pen (click adds a point, drag pulls out a smooth handle, click the first point to close, Enter, Backspace, Escape), points and handles drawn on the selected spline and dragged in the view's plane, double-click inserts, Delete removes, a Properties list of points with numeric fields and handle modes; a curve's type switches between polyline, Bézier and B-spline; the pen draws Bézier curves; no snapping and no rectangle selection of points |
| Spline operations: chamfer, offset, outline, 2D booleans | C M | D | M | Chamfer and fillet of corners, reverse, close, convert to polygon and to a flat mesh (with holes); Offset Spline (sideways in the curve's own plane, mitred corners bevelled past a limit) and Outline Spline (an open curve becomes a closed band, a closed one a ring) by an offset distance in Properties; Spline Union, Difference and Intersection of two or more splines' closed curves in the first one's plane, through the exact mesh boolean, giving a new spline with holes kept. From the Spline menu, the command palette and Properties, one undo step each; results are straight-edged polylines, and offsets wider than a curve's radius keep their loops |
| Objects placed or bent along a spline | C M | D | M | The Along Spline deformer bends a mesh along a spline object, open or closed (a closed one is followed all the way round, the mesh's ends meeting at the seam), stretched or not, with a start and a roll; on a group with "Deform every mesh in the group" it bends all the meshes inside as one (`a_group_deformer_bends_every_mesh_in_the_group_as_one`); the Sweep generator moves profiles along a path |
| NURBS curves: degree, knots, weighted control points | M | D | L | NURBS splines (NURBS Circle, an exact rational circle; NURBS Curve, a free cubic) in the Create menu and palette: the degree (1 to 9, over the same points with evenly spaced knots), every control point and weight edited by number in Properties or from the CLI (`set_nurbs_point`, `set_nurbs_degree`), knots inserted without changing the shape (`insert_nurbs_knot`), a tolerance for how closely it is followed, the control polygon drawn on the selection, one undo step per edit; they feed the spline generators (extrude, lathe, loft, sweep) and Make Spline Editable turns one into ordinary points. Knot values change through insertion and the degree, not one by one |
| NURBS surfaces: loft, revolve, extrude, planar, birail | M | D | XL | NURBS objects (sphere, cylinder, torus, patch) with every control point, weight and knot editable; and exact surfaces from NURBS splines as spline generators: NURBS Loft (through any number of sections, any degrees, a chosen degree across), NURBS Extrude (distance, axis), NURBS Revolve (angle, axis), NURBS Planar (a closed flat outline star-shaped around its centre; other outlines need trimming, see the next row) and NURBS Birail (a profile along two rails, a number of sections). Each option is one undo step, the splines stay editable and the surface follows them; Bake to Mesh makes an editable mesh |
| Trimmed NURBS and surface editing (fillet, stitch, rebuild) | M | P | XL | Trims: Trim Surface with Curve keeps what is inside a closed NURBS spline projected onto a NURBS object, Cut Hole with Curve cuts it out (any number up to 64, outlines and holes nested), listed in Properties with Remove Trim; the mesh is cut exactly along each trim (marching triangles over the surface grid, as fine as the untrimmed mesh) and any outline shape works, including ones NURBS Planar refuses. Stitch Selected Surfaces (Properties, `procedural stitch_nurbs`) joins surfaces into one mesh with no cracks along their shared edges, even where they are meshed with different points along them, and hides the originals, one undo step. Rebuild Surface (Properties, `procedural rebuild_nurbs`) remakes a NURBS object as a plain B-spline surface of a chosen degree and point count through an even grid of its own points, its trims moved with it, one undo step. Blend NURBS Surfaces (palette, Properties "Blend to Selected", `procedural blend_nurbs`) makes a NURBS Blend between two NURBS objects' edges (the nearest pair, or chosen ones), tangent to both (G1) at every sample, with a tension, one undo step. Not yet: a rolling-ball fillet between intersecting surfaces |
| Curves on surfaces and curve projection | M | D | L | Curves on surfaces are trims: a closed NURBS spline projected onto a NURBS object (along the view or a direction, or to the nearest points) is kept as a curve in the surface's parameters, exactly on the surface, and follows it when its control points move; Project Curve onto Surface and Project Curve Along the View also make a new NURBS spline lying on the surface. Spline menu, palette, `spline project_onto`, `procedural trim_nurbs`; one undo step each. A projection across a closed surface's seam is refused |
| NURBS to polygons tessellation | M | D | M | A NURBS object is meshed live within its Tolerance (Properties, a chord distance in scene units; at least eight segments per degree, capped at about a million faces with a note), seams and poles joined, UVs from the parameters; Bake to Mesh turns it into an editable mesh |

## Polygon modeling

Weight: 9

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Vertex, edge, face modes; click and box select | C M | D | S | 1–4, Ctrl+A, Shift adds |
| Loop, ring, grow and shrink selection | C M | D | S | Alt+L / double-click, Alt+R, Ctrl+= / Ctrl+- |
| Soft selection (falloff around the selection) | C M Z | D | M | Move, rotate and scale (gizmo or Transform by Numbers) pull the vertices around the selection by a radius and a remap curve, recorded in the Move step; weights show as colour on the vertices; radius by field or Alt+[ / Alt+]. Euclidean distance (not along the surface) |
| Extrude faces (region) | C M Z | D | S | Options page with live preview: distance, offset, rows on the walls, seeded variation, caps on or off, region or each face on its own |
| Extrude edges and vertices; extrude along a curve | C M | D | M | Border edges of an open mesh extrude outwards and up (Extrude Edges step). Extrude in vertex mode pulls each vertex out into a spike: its edges are cut at Width, its faces give up the corner and a fan of triangles rises to the vertex moved Distance along its normal (Extrude Vertices step; a polygon mesh has no loose edges, so a lone-vertex "extrude to a new edge" is not offered). Extrude Along Spline (Mesh ▸ Add Geometry, palette, `extrude_along_spline`) sends the selected faces (as a region or each on its own) along a spline object's first curve, taken into the mesh's space and started at the faces' centre; it is stored as a path on an Extrude Along Spline step (replays without the spline), resampled evenly by length to Segments rings (up to 256) with rotation-minimizing frames, Twist and Scale at the end spread by length, caps optional; the options window picks the spline (the other selected one, the last used, else the first) (`ops::extrude_path`, `extrude_path_tests`, `extrude_path_ui_tests`). A path's sharp corners are rounded by the even resampling |
| Inset faces | C M | D | S | Per face |
| Bevel edges with segments and profile | C M Z | D | M | 1–16 segments; flat, round (circular) or custom (tension) profile; options page with live preview; skips border edges |
| Bevel / chamfer vertices | C M | D | S | Bevel Vertices step cuts the corner at interior vertices (flat); skips border vertices |
| Loop cut (edge ring) | C M | D | M | N cuts; slide, symmetric placement and a spacing curve on an options page with live preview; stops at non-quads, keeps neighbours conforming |
| Slide edges and vertices | C M | D | S | Slide… (Mesh menu, palette): selected edges run across the face on either side (−1 to 1), selected vertices along an edge chosen by number; positions stay on the surface and UVs follow; live options window, one undo step, editable in the history (`crates/ops/src/slide.rs`) |
| Connect vertices / split polygons | C M | D | S | Connect Vertices step (Shift+J): two corners of a face split it, three or more are joined in order; neighbours and single vertices say why nothing happens |
| Knife, slice and plane cut | C M | D | M | Slice by Plane (both halves kept, by numbers or limited to selected faces); Knife (C) drags a line, Knife by Numbers types its ends and view; visible-faces-only means faces turned away, not occlusion; a cut that ends inside a face leaves that face whole |
| Merge vertices, weld by distance | C M | D | S | |
| Collapse edges and faces to a point | C M | D | S | Collapse to Point (Mesh menu, palette): each connected run of selected edges, patch of selected faces or edge-joined group of selected vertices becomes one vertex at its centre; faces left with two corners go; a `CollapseToPoint` history step (`crates/ops/src/polyedit.rs`) |
| Delete vertices, edges, faces | C M Z | D | S | |
| Move, rotate, scale components | C M Z | D | S | Gizmo or numbers, recorded as a history step |
| Triangulate and flip normals | C M | D | S | |
| Quadrangulate (triangles to quads) | C M | D | S | Triangles to Quads (Mesh menu, palette): flattest, squarest convex pairs join first, within 40° of each other; patches, UV and colour seams stay apart; selected faces or the whole mesh; a `Quadrangulate` history step |
| Spin edges, poke faces | C M | D | S | Spin Edges turns each selected inner edge one corner on around its two faces (any polygons, corner counts kept; borders, seams and turns that already exist are skipped and reported); Poke Faces fans the selected faces (or all) to a centre vertex; both history steps with UVs and colours carried |
| Bridge two faces, fill a hole | C M Z | D | M | Both as history steps |
| Bridge edge loops, grid fill | C M Z | D | M | Bridge Edge Loops… joins two border runs (whole holes or open runs of the same length; one edge picks a whole hole) with rows of quads, matched for the least twist; Grid Fill… closes a hole with an even border with a Coons-patch grid of quads, the corners turnable; both live options windows, history steps, one undo step (`crates/ops/src/bridge.rs`) |
| Separate, combine, detach and duplicate faces | C M Z | D | S | Mesh ▸ Parts and Arrangement (and the palette): Detach Faces and Duplicate Faces make an object of the selected faces in place (UVs, colours, patches kept; detach adds a Delete Faces step), Separate Shells makes one object per connected shell, Combine Objects joins meshes in the active one's place; each one `parts` command and one undo step |
| Shell / solidify (give thickness) | C M Z | D | S | A Thicken object: both sides, outward or inward, an open sheet closing with a rim into a solid, a closed mesh becoming a hollow shell; live |
| Smooth and relax vertices | C M Z | D | S | Smooth Vertices… and Relax Vertices… (Mesh menu, palette) on the selected vertices or the whole mesh: iterations, strength, borders kept or not; relax moves only along the surface; live options window, one undo step; the work is planned, capped and counted in tests. The sculpt smooth brush stays |
| Mirror modeling with a welded seam | C M Z | D | S | Mirror X/Y/Z step, keeps UVs |
| Live symmetric component editing | C M Z | D | M | Mirrors move, rotate and scale across X, Y or Z (Shift+Y cycles), matching vertices by position within a tolerance; recorded in the Move step; works with soft selection. Meshes that are not symmetric keep the unmatched vertices as they are |
| Mesh booleans | C M Z | P | L | As a live Boolean object (Create menu, command `procedural add_generator boolean`); Bake to Mesh (Mesh menu, palette, `bake_to_mesh`) turns it, or any generator, into an editable mesh in one undo step; no per-face-selection booleans, no booleans of open meshes |
| Manual retopology: draw quads snapped to a surface | C M Z | M | L | |
| Edge creases and hard edges | C M Z | D | M | Set Crease… (live, 0–10), Clear Crease, Mark Hard / Soft Edges on the selected edges (Mesh menu, palette), each a history step; tags live on the mesh's edges, survive flips, mirrors, arrays and saving, and carry through subdivision; edits that rebuild faces (Collapse, Poke, Spin, Triangulate, Quadrangulate, Bridge Edge Loops, Grid Fill) keep the tags of the edges that remain, borders included, and make new edges plain; hard edges split the shading normals on top of the auto-smoothing angle |
| Custom normals: harden, average, weighted by face area | C M | D | M | Harden Normals, Average Normals, Average Normals by Face Area and Reset Normals (Mesh ▸ Polygons and Normals, palette) set per-corner shading normals on the selected vertices, edges or faces, or the whole mesh in object mode, as one history step; the viewport draws them in place of the auto-smoothed ones; they survive flips (turned round), arrays and symmetry (turned with the copy), moves and saving (the step is replayed); edits that rebuild faces drop them on the new faces (`normals_ui_tests`, `ops::normals`) |
| Polygon groups (patches) and grouping tools | C M Z | D | S | Group by crease angle or by shell, new patch from selection, select patch; history steps (`crates/ops/src/patches.rs`) |
| Mesh cleanup: non-manifold, lamina faces, n-gon finder | C M | D | S | `PolyMesh::build` repairs non-manifold and lamina faces on every result; Mesh ▸ Patches and Cleanup finds n-gons, triangles, open borders, faces with no area and poles, and Clean Up Mesh welds and removes no-area faces |
| Transfer attributes between meshes (positions, UVs, normals) | M | D | M | Mesh ▸ Transfer: Transfer Positions and Transfer Normals look each point up at the closest point of the source's surface in world space (any topology; normals interpolated from the source's custom or smooth normals), Copy Positions by Point Order copies a same-topology shape; Transfer UVs (UV menu) keeps faces inside one source island; each is one undo step stored as history steps (`transfer_attributes`, `transfer_uvs`; `transfer_ui_tests`, `ops::transfer`) |
| Align, distribute and snap objects together | C M | D | S | Align low sides, centres or high sides on X, Y or Z to the active object by world bounds, and Distribute (even centres between the outermost two) from Mesh ▸ Parts and Arrangement and the palette, one undo step each, correct under scaled parents; snapping to vertices, edges and surfaces while moving was already in |
| Polygon pen: draw polygons point by point | C M | P | M | Polygon Pen (P) clicks points snapped to vertices, edges (splitting both faces) and the surface, Enter makes one polygon; Polygon by Numbers types them. Single polygons only: no quad strips, no snapping to other objects |
| Topology validated after every operation | | X | S | Every result rebuilds through `PolyMesh::build`; property-tested |

## Subdivision surfaces

Weight: 2

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Live subdivision generator on a cage | C M | D | M | Smooth cage, 0–6 levels |
| Subdivide as a destructive history step | C M Z | D | S | |
| Boundary rules | C M Z | D | S | Border kept as a curve |
| Creases and semi-sharp edges | C M Z | D | M | Creased edges stay sharp for as many levels as their sharpness and fractional values blend the rules (semi-sharp creases after DeRose, Kass and Truong 1998), in the Subdivide step and the Smooth Cage; darts, creases and corners follow the crease count at each vertex |
| Separate viewport and render levels | C M | D | S | Smooth Cage ▸ Own render levels: final renders (the render view and `modelcraft-cli render`) subdivide with their own level count, 0–6, while the viewport keeps its own; one undo step each, saved in the project (`set_cage_render_levels`) |
| GPU subdivision | M | D | L | Smooth Cages in the viewport are subdivided on the GPU (Preferences ▸ Display ▸ Subdivide Smooth Cages on the GPU, on by default): `ops::subdivide_stencil` writes every refined point as a fixed weighted sum of cage points (the Catmull–Clark, border and semi-sharp crease rules, matched point for point against the CPU subdivision), built once per cage topology; each frame a moving cage only uploads its points and `render::subdiv_gpu` evaluates points and normals in two compute passes straight into the drawn vertex buffer; flat shading, a cage too big for the device and a machine without a GPU use the CPU; tests check the stencils and the app's cage against the CPU mesh everywhere, and the GPU output (kernel and the app's draw path) against it where there is an adapter (CI has none; checked on an RTX 4090); with the GPU path, the wireframe overlay shows the cage's edges |

## Deformers and fields

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Bend, twist, taper | C M Z | D | S | In the deformer's own frame; each works limited (held beyond the box), unlimited (carries on) or within the box only, over the box that fits the mesh or one of its own size |
| Ripple / wave, spherify | C M | D | S | Ripple, Round |
| Lattice / free-form deformation | C M | P | M | A lattice of up to 8 cells per axis around a mesh, as one Bézier volume (the 1986 paper) or cell by cell, with a deformer stack order shared with clusters, blend shapes and skins (reorder by command); control points are moved by number and are keyable; the cage is drawn but its points are not picked in the viewport; clusters (weighted points following an object, with a soft radius) live in the same stack |
| Wrap, shrink-wrap and surface deformers | C M | D | M | Shrink-wrap pulls the points onto a target object (nearest point, or along the deformer's Y axis) with an offset; Wrap binds each point to its nearest place on a target surface or cage (Bind Wrap, one undo step) and then follows that surface as it moves, turns, stretches or is deformed, by a keyable strength; both weighted by the falloff fields (`collide_wrap_tests`, `proc_ui_tests`) |
| Noise and texture displacement deformer | C M | D | S | Displace along the normals by seeded fractal noise or by the falloff fields' weight, so a picture field inside it displaces by a texture map; a formula deformer moves points by a formula of their place, index and the time along the normal, an axis or away from the Y axis (parsed once, capped at 67 108 864 steps, re-evaluated when the frame changes) (`image_field_ui_tests`) |
| Smooth, relax and delta-smoothing deformers | C M | D | M | Smooth (passes and strength, weighted by the fields); Relax, which smooths while keeping the volume (each pass draws the points in and pushes them back out a little further, after Taubin 1995); and delta smoothing, which smooths only what the deformers before it did (`relax_smooths_without_shrinking_as_smooth_does`, `proc_ui_tests`) |
| Spline-driven deformation (curve warp, spline wrap) | C M | D | M | Along Spline lays the mesh's X, Y or Z axis along a spline object's first segment, from a keyable start, fitted to the curve's length or at its own, with the cross-section carried by a turning frame that never flips (parallel transport) and a keyable roll; it follows the spline as it moves or is edited, weighted by the falloff fields (`a_mesh_follows_a_spline_along_its_axis`) |
| Wire, wrinkle and sculpt-object deformers | M | M | M | |
| Collision deformer | C | D | M | Keeps the points outside (or inside) a target object, an offset away from its surface (inside found by the even-odd ray rule), then relaxes the points around the dent for up to 50 passes without letting them cross back; weighted by the falloff fields (`collide_wrap_tests`, `proc_ui_tests`) |
| Explode / shatter deformer | C | D | S | Explode breaks the mesh into its faces (keeping their UVs, colours and patches) and sends them away from the deformer's origin by a keyable strength, with seeded spin and a fall, weighted per face by the falloff fields; it runs after the rest of the stack and caps the copied corners at 8,000,000 (`an_explosion_breaks_the_mesh_into_faces_that_fly_apart`) |
| Deformer weights painted per vertex | C M | D | M | Every parametric deformer can hold a weight per point of its mesh (how much of its move each point takes): painted with a brush in the viewport (add, or take away with the command key; a stroke is one undo step, the points drawn in the colour of their weight), or filled, set on the selected points, inverted, smoothed or cleared from Properties by keyboard; weights for another point count say so instead of guessing (`deformer_weights_tests`, `deformer_weights_ui_tests`) |
| Falloff fields: linear, spherical, radial, box, noise, shader | C | D | L | Sphere, box, linear, noise, radial, cylinder, cone, capsule, torus, random-cell, formula and picture fields with a remap curve; a picture field lays a loaded image (any format the image codecs read, resampled to 256 × 256 grey, saved with the project) across its plane, optionally repeated; they weight the deformers and clone modifiers they sit in (`an_image_field_reads_its_picture_across_the_xy_plane`, `image_field_ui_tests`) |
| Field layers: combine, remap, delay, freeze | C | P | M | Several fields per deformer or clone modifier, blended by multiply, add, subtract, smallest or largest at an opacity, then remapped; a list in Properties with a switch, blend, opacity and keyboard reordering for each; no delay or freeze |

## Procedural cloning and effectors

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Cloner: linear, radial, grid, honeycomb, on-object modes | C M | D | L | Clones object: linear, radial, grid, honeycomb (shifted rows packed for six neighbours, across any axis), scatter, surface and vertex layouts, seeded and capped at 10,000 clones (`honeycomb_rows_are_shifted_packed_and_centred`, `clone_weights_ui_tests`) |
| Effectors: plain, random, shader, step, delay, time, target, formula | C M | D | L | Clone modifiers: plain, random, noise (shader), step, delay (time based, follows the timeline) and target, formula (a factor from the clone's index, count, place and the time; capped at 2 097 152 steps) and time (the change grows by a set amount per second from a start time, for steady spins and drifts; capped at 86,400), each acting on position, rotation, scale and tint, stacked in order; a picture field inside a modifier weighs each clone by the image's brightness where it stands, a texture-driven effector (`a_picture_field_drives_a_clone_modifier_per_clone`, `time_grows_the_change_by_the_second_from_its_start`) |
| Fields drive effectors | C | D | M | Falloff fields placed inside a clone modifier weigh each clone; several combine as in deformers |
| Clone selections and weight maps | C | D | M | A clone modifier carries a weight per clone (0 to 1) that scales its change: clones picked in the viewport with Pick Clones (a click switches a clone in or out, each click one undo step, every clone drawn in its weight colour), or numbers and ranges typed with a weight in Properties ("0-4, 7, 10-20:2"); a selection is a map of ones and zeros (`a_weight_map_limits_which_clones_change_and_how_much`, `clone_weights_ui_tests`) |
| Instancing at scale (millions of points, render instances) | C M | P | M | Clones share one GPU mesh and one evaluated mesh; capped at 10,000 per generator, one draw call each |
| Voronoi fracture | C M | P | L | The Fracture generator breaks the closed mesh inside it into up to 256 closed pieces around seeded points inside it (each Voronoi cell cut out with capped bisecting planes), with an optional gap, each piece its own patch, live as the mesh changes; the work is capped before any cutting (`fracture::tests`, `fracture_ui_tests`). Pieces stay one mesh (not separate objects for clones or dynamics), and the seeds are random only (no point sources) |
| Animated text per letter / word / line | C | M | M | |
| Trace clone paths into splines | C | D | S | Trace Clone Paths steps the playback range and makes one spline per clone through where it went (up to 256 clones, 2,000 frames and 400,000 points, refused before any work beyond that), and Connect Clones makes one spline through the clones as they are; both in world space, one undo step, from the palette or Create › Clones (`trace_tests`, `proc_ui_tests`) |
| Dynamics on clones | C M | M | M | |

## UVs

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| UVs on primitives, kept through edits | C M Z | P | S | Every primitive has UVs; subdivide, bevel, inset, loop cut, cut, connect, decimate, mirror, triangulate, array and trim interpolate them. Extrude walls and bridges get simple strips; Even remesh drops UVs; fill hole, trim caps and thicken rims get zero UVs; a boolean keeps them only when both inputs have them; sculpting with live detail drops them |
| UV editor | C M | D | L | UV Editor window: select vertices, edges, faces and islands (click, box, keyboard), move, rotate, scale by dragging, keys or numbers, pin, weld, flip, undoable history steps |
| Seams and conformal unwrap | C M Z | D | L | `modelcraft-uv`: seams by edge, angle and path, automatic cuts into discs, conformal (LSCM) unwrap with pins, as history steps, the UV menu and the UV Editor; seams show red in the viewport |
| Angle-based unwrap (ABF) | C M Z | D | M | `modelcraft-uv`: ABF with the reduced Newton system of ABF++ (Sheffer et al. 2001, 2005) as a second solver beside LSCM; chosen with the Unwrap solver box in the UV Editor, `Unwrap UVs (Angle-Based)` in the UV menu and the palette, `method` on the Unwrap step, or `uv-bench --method abf`; an island that does not converge falls back to LSCM and the report says so. Compared with LSCM in `docs/performance.md` |
| Packing | C M | D | M | `modelcraft-uvpack`: MaxRects with margin, rotation and even texel density (a work bound and a shelf fallback above 500 islands); Pack UV Islands in the UV Editor and menu, history step, CLI |
| UDIM tiles | C M Z | D | M | `modelcraft-uvpack`: tiles numbered 1001 to 1100 (ten columns, rows going up; stored v is down), packing into N tiles or as many as a texel density needs, with one density across tiles, as the Pack UV Islands step (`tiles`, `texel_density`) and the UDIM tiles box in the UV Editor; the editor draws every tile the UVs reach with its number; layout pictures export one file per tile (`name.1001.png`, `export-uv --udim`); `udim_tiles` lists the tiles a mesh uses. Materials do not sample UDIM sets of images yet |
| Projections: planar, box, cylindrical, spherical, camera | C M Z | D | M | Planar, box, cylindrical and spherical from the UV Editor and menu (selected faces in face mode), and Project UVs: From View, which projects as the active 3D view sees the mesh (its camera and the object's transform); all as history steps and through the CLI; the Pack Options popover holds margin, rotation, island sizes, a texel density and the tile count |
| Relax, straighten, align and stitch tools | C M | D | M | `modelcraft-uv`: Relax UVs (local/global flattening of Liu et al. 2008, keep lengths or keep angles, on the selection with the rest held), Straighten UVs (selected chains of UV edges on the line between their ends, keeping edge-length ratios), Stitch UV Islands (moves one island onto its neighbour along the shared edges with a least-squares similarity, optionally matching scale, then welds), Weld, flip and numeric align; history steps, the UV Editor, menu and palette, `add_step` |
| Checker display, texel density, distortion heat map | C M Z | D | S | Checker background and angle, area and stretch heat maps in the UV Editor, with texel density and distortion numbers; `Checker in the 3D view` draws the checker from the UVs on every mesh that has them (the viewport vertex carries a UV per corner; sculpt meshes have none yet) |
| Automatic UVs from polygon groups | Z | D | M | `Unwrap UVs by Polygon Groups`: the Unwrap step cuts along every border between two patches (polygon groups) so each group is an island, solved with LSCM or ABF, then Pack UV Islands (with tiles) lays them out; step field `from_patches`, UV menu and palette |
| Transfer UVs between meshes | M Z | D | S | `modelcraft-uv` `transfer_uvs`: each corner takes the UV at the closest point of the other mesh's surface (grid search; per island, so a face never straddles a source seam, and a seam vertex keeps the side its face is on); the `transfer_uvs` command (world space, distance limit, one undo step as a `Set UVs` step) with Transfer UVs in the UV Editor, menu and palette (select the source, then the target) |
| UV layout export as an image | C M Z | D | S | `modelcraft-formats`: SVG and PNG of a mesh's UV outlines from the UV Editor, the UV menu and `modelcraft-cli export-uv`. UVs round-trip exactly through GLB and OBJ (tested) |

## Sculpting: brushes, strokes and masks

Weight: 7

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Draw, clay, smooth, inflate, grab, pinch | C M Z | D | M | |
| Flatten, crease | C M Z | D | S | |
| Broader brush set: snake hook, layer, clay build-up, trim, scrape, fill, blob, nudge, rotate, elastic move | C M Z | D | L | Thirteen more, twenty-two in all: Pull, Plateau, Trim, Fill, Polish, Buildup, Surface grab, Gouge, Slide, Bulge, Rotate, Elastic move (a regularized Kelvinlet; keeps the volume), Scrape |
| Mask brush; clear, invert, fill; mask by patch | C M Z | D | S | |
| Masks by cavity, curvature, occlusion; blur, sharpen, grow mask | C Z | D | M | Mask hollows, mask ridges, mask occlusion (4 to 24 rays per vertex), blur, sharpen, grow, shrink |
| Lasso and rectangle masks; clip, trim and slice brushes | Z | D | M | Rectangle and lasso tools that mask or hide, with Region by Numbers as their keyboard path. Clip Line, Trim Line and Split Line tools: drag a line across the object and the plane through it and the view direction clips the side to its right (left with Ctrl), cuts it away, or splits the mesh there keeping both sides (joined, the far side in patches of its own, or apart as two shells, capped). Clip, Trim or Split by Plane is the keyboard path, with an object axis, the view direction or a typed normal. Trim and split are history steps (`trim_plane`, `split_plane`) and undo in one step while sculpting goes on |
| X, Y, Z symmetry | C M Z | D | S | |
| Radial and topological symmetry | C Z | P | M | Radial copies: 2 to 64 around an object axis, together with the mirrors. No topological symmetry |
| Pen pressure to strength and size | C M Z | P | S | Sculpt brushes and the vertex colour brush ("Pressure sets strength", stored per stamp in the paint step): through egui touch force (1 when a device reports none); not verified on every tablet driver |
| Falloff curves and procedural stamps | C M Z | D | S | Seven curves and a hardness control; noise, rings, square stamps |
| Image alphas and an alpha library | C M Z | D | M | Eight built-in pictures (drawn in code) and your own: Import Stamp Picture (Sculpt menu, palette, the Stamp box) reads PNG, JPEG, EXR and other images as grey (times their alpha), fitted into 128 × 128 in proportion, kept with the project (`add_stamp_picture`, up to 64) and listed in the Stamp box; strokes name a picture by a hash of its values, so they replay exactly; a turn angle for every picture |
| Stroke types: lazy / stabilized, dots, spray, rectangle drag, curve strokes | C M Z | D | M | Spaced (with a spacing control), Dots, Spray, Trail (stabilized), Drag out (one dab sized by the drag; its turn comes from the Stamp turn control, not the drag direction) and Curve: the line is drawn first (shown in the view), and on release dabs go at even steps along a Catmull–Rom spline through it, put back on the surface, with the pressure along the line; one undo step, replayed exactly |
| Brush presets and saved brushes | C M Z | D | S | Ten built-in presets; save and remove your own (kept in the preferences) |
| Polygon-group visibility: hide, show, isolate | Z | D | M | Patches by angle, UV island, part and from the mask while sculpting; hide, show and isolate a patch (under the pointer, in the middle of the view, or in the patch list), invert, hide masked. Hidden faces are skipped by picking and brushes and saved with the sculpt. Live detail waits until everything shows |
| Sculpt layers with blend strength | C Z | D | L | "Shape layers": named offsets with a strength of −1..1; record, merge, remove. No per-layer mask; stepping down a detail level needs them merged |
| Morph target and restore brush | C Z | D | M | Store Morph Target keeps the current shape (shared until it changes, saved with the project); the Restore brush brings the surface back to it, inverted pushes away from it; Switch with Morph Target swaps the two; Clear forgets it. Sculpt panel, palette and `sculpt_morph`; undoable; a detail level change drops the target (other vertices) |
| Gizmo deformers in sculpt mode (bend, twist, stretch with a handle) | Z | D | M | The Deform tool: a sideways drag in the view bends, twists, tapers, shears, bulges or squashes and stretches the whole mesh being sculpted along X, Y, Z or the view's up direction, previewing as it goes; letting go makes one undo step and Esc puts it back. The mask holds vertices and hidden parts stay put. Deform by Numbers does the same with a typed amount; `sculpt_deform` in the CLI |
| Insert-mesh brushes and curve brushes | Z | M | L | |
| Live booleans between sculpted parts | Z | M | L | |
| 1 M+ polygons interactive | C M Z | D | M | 2.0 M triangles at ~280 fps while sculpting (measured) |
| 20 M+ polygons interactive | Z | M | XL | Not reached: at 12.6 M triangles the app window sculpts at 16.8 ms a frame (59.5 fps mean, p95 23.8 ms, a large brush) and orbits at 161 fps (measured); 20 M is not measured, and a session takes 6–10 s to start at 12.6 M |
| Strokes are data: per-stroke undo, bit-exact replay after a crash | C M Z | X | S | Journaled |

## Sculpting: resolution and topology

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Multiresolution subdivision levels | C M Z | D | L | "Detail levels": step up and down, a displacement per level in a surface frame, detail follows coarse edits; the object shows the level being worked on |
| Reconstruct lower levels from a dense mesh | Z | M | M | |
| Dynamic topology | Z | P | L | "Live detail": strokes split the triangles under the brush down to a detail size, with exact undo and journal replay. Splits only (no collapsing or edge flips yet); base detail level only; each split re-uploads the whole mesh to the GPU |
| Voxel / even remesh | Z | D | L | "Even remesh": a history step that rebuilds a closed mesh as even quads; volume kept within 0.05 % (measured). Closed meshes only; loses UVs and patches |
| Automatic quad retopology with guides and density | C M Z | M | XL | |
| Decimation that keeps UVs and vertex colour | Z | D | L | "Decimate": a history step that keeps a share of the triangles by quadric error (Garland and Heckbert), holding open edges, UV seams and patch lines in place; where both ends of an edge are free (one patch, one UV, one colour, no open edge) the merged vertex goes to the best place on the edge (the quadric's minimum along it) with its UV and colour taken there, elsewhere it collapses onto an end; density painting: Keep detail where masked turns the sculpt mask into keep weights stored on the step (`keep`), so masked areas keep more triangles |
| Project detail from one mesh to another | M Z | D | M | "Project Detail": the mesh being sculpted moves onto the surface of another object, along its normals first and to the closest point otherwise, within a reach; the mask protects, one undo step. Works at any detail level |
| Extract a shell from a mask | Z | D | S | A new object from the fully masked faces, thickened along the normals with a closed rim; the rim is not smoothed |
| Close holes and make watertight | Z | D | S | Close Holes (Sculpt panel, palette, `close_holes` step) fills every hole at once, or those up to a number of edges: small holes as one polygon, others as a fan around their centre, continuing the neighbouring UVs and colours, in a patch of their own; the result is closed (a half-edge mesh has no non-manifold edges to repair). Fill Hole closes one hole by an edge |

## Painting, texturing and baking

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Paint workspace | C M Z | P | S | Colour fields, swatches, hex, brush settings, fills and the vertex colour brush; patch view and GLB export; no texture painting or layers (hand-off to TextureCraft) |
| Vertex colour painting | C M Z | D | M | Colour per face corner (`PolyMesh` keeps it through edits; new faces are white); brush with the sculpt falloffs, paint or erase, one history step per stroke that replays exactly; fills from the keyboard; shown tinting the object colour in the viewport; glTF `COLOR_0` written and read (one colour per vertex, so corners at one vertex are averaged); Decimate keeps each triangle's corner colours; pen pressure scales each stamp. No picture stamps yet |
| Texture and PBR channel painting | C M Z | M | L | Hand-off to TextureCraft (GLB export) instead |
| Projection painting from images and stencils | Z | M | M | |
| Paint materials per region (material capture painting) | Z | M | M | |
| Vertex colour to texture and back | Z | D | M | Vertex Colours to Texture lays the selected mesh's corner colours out on its UVs as a PNG (the Bake Maps size and padding); Texture to Vertex Colours reads a picture through the UVs into the corner colours as one `corner_colors` history step (RGBA8, so it replays without the file and undoes in one go); both in the Bake Maps window, the menu and the palette, and they round-trip within 8-bit sRGB |
| Bake normal maps from high to low resolution | C M Z | D | L | `modelcraft-bake` (which also bakes a colour map from each source object's base colour): for every texel of the target's UV layout a ray from a cage distance above the surface finds the dense mesh in the render BVH, and its normal is written in the tangent frame the path tracer reads normal maps with (or the other green convention); Bake Maps window (UV menu), `modelcraft-cli bake-maps`, PNG or EXR, cancel, bounded memory; a sphere baked onto itself is flat in a test; Attach the maps to the target's material (a Bake Maps option) links the normal map into the material graph's surface normal, the colour map into its base colour and the occlusion map multiplied over it, in one undo step (data maps are then written as EXR so their values stay as baked) |
| Bake displacement maps (scalar and vector) | M Z | D | M | Scalar: the height of the dense mesh above or below the target within the ray distance (0.5 is level), as a PNG or float EXR; tested on a dome over a plane. Vector: Bake Vector Displacement writes what was sculpted on a sculpt layer as full 3D offsets from the smooth surface of its detail level (so overhangs survive), laid out on that surface's UVs in tangent or object space as a 32-bit float EXR; tested with a sideways-and-up offset and from a sculpted detail level |
| Bake occlusion, curvature and cavity maps | C M Z | D | M | Cosine-weighted occlusion rays up to a distance (checked in an open box against the closed-form form factor), mean curvature from the dense mesh's normals, and its concave part as a cavity map; one window, one worker thread; a thickness map (rays sent inwards from the dense surface, white where they leave it again soon) and an edges map (the convex part of the curvature, for wear) |

## Materials and shading

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Per-object PBR material (base colour, metallic, roughness) | C M Z | D | S | glTF metallic-roughness core, exported to GLB |
| Link a MaterialCraft `.mcmat` | | D | M | Stored and saved; the path tracer reads the material's maps: a version 3 archive's SBS graph is evaluated to base colour, roughness, metallic, normal, height and opacity maps (see SBS graph materials below), and version 1 and 2 archives' finished maps are read as before; base colour is turned into linear light; the viewport still shows the flat colour, counted under viewport textures; a sample, `assets/materials/tile-floor.mcmat`, ships with the app and is rendered by a test |
| SBS graph materials (MCMAT v3 source graphs) | C M R | P | L | `craft-sbs-eval`: the entry graph of a v3 archive is read with craft-sbs and evaluated on craft-libs' shared node-graph evaluator (craft-material-graph), on the CPU, with the result cached per file; the atomic filters MaterialCraft writes are read (uniform colour, bitmap, blend in 16 modes, levels, HSL, normal from height, blur, transformation, greyscale conversion, channel shuffle, gradient map, pass-through) and each is tested; node, size and resource limits, and loops, unknown nodes and bad links are refused with a reason; not yet: library instances (noises and other graphs copied into the package), curves, function-driven parameters, FX-maps, pixel and value processors, per-node output sizes, pictures other than PNG; a material that uses them renders with its plain colour |
| Full layered surface model (OpenPBR-class: coat, sheen, transmission, thin film) | C M R | P | L | The engine evaluates fuzz, coat, anisotropic metal with edge tint, dielectric with thin film, rough diffuse, rough transmission with absorption, emission and opacity on the CPU and the GPU (the same model in both, held together by tests), energy-checked by a furnace test; Properties exposes coat, sheen, transmission, index of refraction, emission and the tint light takes inside (colour and distance, so water and tinted glass darken with depth); no nested dielectrics or dispersion |
| Texture inputs: images, procedural noise, ramps, triplanar | C M R | P | L | Image maps for base colour, roughness, metalness, normal, height and opacity, bilinear, through a linked `.mcmat`; procedural noise, ramps, mixes and picture nodes come from a material graph (see the node editor); no mip filtering or triplanar, and no per-map controls in the app |
| Bump, normal and displacement inputs | C M R | P | M | Tangent-space normal maps and height bump in the path tracer (a test checks the lit result against the tilted normal); no displacement |
| Node material editor | C M R | P | XL | `modelcraft-matgraph` and the Material Nodes window: a breadcrumb, a node picker with search, and a card per node with a thumbnail of what it makes, its settings and a list for each input that chooses the node feeding it (so linking needs no dragging); number, colour, noise (tiling fractal), ramp, mix, math, image and normal-map nodes into one surface node (base colour, metallic, roughness, emission, normal); the graph compiles to maps the path tracer reads on the CPU and the GPU (a test checks the two agree on a noise-driven roughness); loops, too many nodes and too deep a chain are refused. The window's Canvas view (the default) puts the graph on the shared node canvas: wires, links by dragging or port to port from the keyboard, the searchable node browser (Shift+A), the selected node's card above the canvas, each edit one undo step, where a node sits saved in the graph without changing what it makes (`matgraph_canvas_ui_tests`); the Cards view stays. No node groups, copy and paste, custom node kinds or MaterialX |
| Per-face / per-patch material assignment | C M Z | M | M | |
| Material library and preset browser | C M R | P | M | Save Material to Library (Material Nodes, the Materials menus, palette) writes the active object's material, graph included, as a `.mcmaterial` file into the first Asset Library folder (kept in the preferences, so in every project); the Asset Library panel lists those and MaterialCraft `.mcmat` files with a rendered ball for each, searches and filters them, and applies one to the selection as one undo step (a ModelCraft material whole, a MaterialCraft one linked) (`matlib_ui_tests`, `material_file` tests); ready-made materials (water, sea water, clear glass) and Copy Material to Selection as before; not yet checked with a screenshot |
| MaterialX import and export | M R | M | M | |

## Render engine: core

Weight: 8

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Real-time viewport PBR | C M Z | P | M | Rasterized studio lighting: a key, fill and rim set that turns with the view and a highlight sharpened by roughness; metalness, maps and scene lights are not shown, no shadows or image lighting |
| Path tracing on the CPU | C M R | D | XL | `craft-render-core`: unidirectional, all cores, deterministic per seed; checked against analytic lights and a furnace test. Which surface, light and output features it carries is counted in their own rows |
| Path tracing on the GPU | C R | D | XL | `craft-render-gpu`: everything the CPU path renders, as one wgpu compute pipeline (Vulkan, Metal, DX12): the full layered surface model, textures, normal and bump maps, cut-outs, absorbing glass, every light type, panorama lighting with importance sampling, the light tree, hair fibres and the feature images; 30–50× the 24-thread CPU on an RTX 4090 ([performance.md](performance.md)); software BVH traversal by default, with optional hardware ray queries (feature `hw-ray-query`, `--hardware-rays`; about 8× on a 2 M triangle scene, Vulkan only); a scene too large for the device's buffers falls back to the CPU |
| One scene, matching CPU and GPU results | R | D | L | Same samples, same estimator: tests hold the two images to a relative MSE under 0.002 on the Cornell box, the layered-material showcase, a panorama-lit studio, a many-light street, an interior and a scene of cut-outs and maps (measured: 0.0001 or less), and the feature images to matching means |
| Multiple importance sampling and next-event estimation | R | D | L | Power heuristic over light and BSDF sampling; a test checks that light-only, BSDF-only and combined estimators agree. For many lights the first bounce can be resampled from the light tree's candidates (`--restir`, unbiased for finals and with temporal reuse for the viewport, CPU and GPU agreeing; 3.5× lower error at equal samples, about even at equal time on the benchmark street, [performance.md](performance.md)) |
| Ray-tracing acceleration structure for the whole scene | R | D | L | `craft-render-bvh`: binned-SAH BVH built in parallel (2.0 M triangles in 0.56 s), one flat layout for CPU and GPU, an optional compressed 8-wide form (1.25 to 1.8× the rays per second on the CPU for large scenes, slower on the GPU) and a PLOC builder, both in [performance.md](performance.md); no instancing or motion yet (their own rows) |
| Adaptive sampling with a noise threshold | R | D | M | Render Settings ▸ Sampling (saved with the project; the Render View and the frame queue use it) and `render --adaptive --noise-threshold --min-samples`, CPU and GPU: after the minimum, a pixel whose estimated relative error (the larger of the variance estimate and the even/odd halves' gap) is below the threshold takes no more samples, and the render ends when every pixel has stopped or the sample cap is reached; films count samples per pixel, which every mean, the denoisers, EXR layers and farm merges use; uniform renders stay bit-identical (golden test); resampled direct light samples every pixel. It saves samples (the studio at a 1024 cap takes 130 on average at threshold 0.05) but, measured on a loaded machine, gives no clear equal-time gain in relative MSE on the benchmark scenes, and on the GPU it saves no time (a stopped pixel idles beside its neighbours) |
| Progressive mode | R | D | M | Passes accumulate on one film; any number of passes equals one render of the same sample count |
| Bucket mode | R | D | M | Render Settings ▸ Sampling (Buckets, size, spiral from the centre or rows) and `render --buckets SIZE --bucket-order`, CPU and GPU, the frame queue and the Render View, which shows each finished bucket and counts them; tests hold the bucket film bit-equal to one progressive pass of the same seed and samples. Learned sampling and resampled direct light need whole-image passes and render without buckets |
| Interactive preview render with live edits | C M R | P | L | Render View (F9) restarts on scene, material and camera changes and on its own lighting choice (studio, daylight with sun height and direction, or a panorama with its turn); not during a sculpt stroke, no region and no exposure control in the view |
| Denoiser | C R | P | L | `craft-render-denoise`: the variance-guided filter for the Render View while passes arrive and a first-order regression filter on the two half renderings for finished pictures and `--denoise` (2.6 to 125× lower error from 4 spp on the benchmark scenes, [performance.md](performance.md)); CPU only, fireflies in one half rendering are turned down to the other half's neighbourhood before filtering, so they leave no bright squares (tested), history under camera motion blurs, no learned denoiser |
| Path controls: bounces per type, clamping, sample limits | R | D | S | Total bounces, bounces by kind (diffuse, glossy, transmission: a path whose next direction goes over its kind's limit keeps the light it finds and ends), the brightest indirect sample and the sample count, in Render Settings (Quality) and `modelcraft-cli render` (`--diffuse-bounces`, `--glossy-bounces`, `--transmission-bounces`, `--clamp`), on the CPU and the GPU (tests: k diffuse bounces equal k + 1 total in a diffuse room; GPU and CPU agree under each limit); the guided estimator counts the total only |
| Instanced geometry at render time | C M R | M | L | |
| Render region | C M R | P | S | The project keeps a region; saved pictures are cut to it (the whole picture is still rendered) |
| Batch and command-line renders | C M Z R | D | M | `modelcraft-cli render` writes PNG or EXR (`--passes`), one picture per call or a range of frames to numbered files (`--frames 1-24:2`), through the project's camera object (`--camera`), on CPU or GPU |
| Distributed rendering over the network | C M R | P | L | `craft-render-farm`: `modelcraft-cli render --nodes` hands ranges of the sample sequence to machines running `render-node` (CPU or GPU) and adds their films up; the picture is the one a single machine renders (tests on the loopback interface; a failed machine costs only its piece; a machine whose scene differs is refused; a shared token). No window for it in the app, the connection is not encrypted, linked files outside the project do not travel ([render-engine.md](render-engine.md)) |
| Render queue | C M | P | M | The Render Settings window renders the project's frame range to numbered files on a worker thread from a copy of the scene, with progress, cancel (button, palette, Esc), and each frame handed to the Picture Viewer; one queue at a time, no network or multi-job list |
| Vendor cloud rendering services | C R | O | L | A paid hosted service, not a feature of the app; distributed rendering above covers the user need |
| Vendor-SDK denoisers and GPU back ends shipped as closed or C++ libraries | R | O | L | House rules: Rust only, allowlisted licences; the in-house denoiser row counts instead |

## Render engine: lights, camera effects and output

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Point, spot and directional lights | C M R | D | M | Point, spot (cone angle and edge softness), and sun (apparent size) light objects with colour, intensity and keys, drawn in the viewport, picked, rendered on CPU and GPU and checked against the Lambert formula by a test; a project with lights is lit by them alone |
| Area lights: rectangle, disk, sphere, mesh | C M R | D | M | Area light objects are a glowing rectangle (width, height), disk or sphere (diameter), with colour, radiance and keys, drawn in the viewport by shape; any object with emission is a light of its own shape (any mesh); all are sampled through a light tree (and optionally resampled, `--restir`) on the CPU and the GPU; tests check a rectangle against its closed-form irradiance and a disk and a sphere against theirs; no switch to hide a light from the camera |
| Dome / image-based lighting with importance sampling | C M R | D | M | Radiance `.hdr` panoramas, sampled in proportion to brightness and solid angle with MIS (a test compares its variance with BSDF sampling), rotation; Render View (Panorama image), `modelcraft-cli render --env`, and dome light objects (colour or panorama, turning with the object about the vertical axis); on the CPU and the GPU; no EXR panoramas yet |
| Physical sun and sky | C M R | D | M | Daylight: single-scattering Rayleigh and Mie atmosphere baked per render plus a sun disk attenuated by the same air, which paths find by themselves as well as by aiming (so mirrors show it cleanly, on CPU and GPU); sun height and direction in the Render View and `--sun`, and as a Physical sky light object (Create menu, command palette, `add_light` kind `sky`) whose sun follows the object's rotation, so it is keyed like any rotation, with keyable haze and strength (tested); no multiple scattering, ozone or night sky |
| Light linking (include / exclude) | C M R | M | M | |
| Light groups and per-light outputs | R | M | M | |
| Subsurface scattering (random walk) | C M R | M | L | |
| Hair and fibre shading | C M R | D | L | Hair objects render in the CPU and the GPU path tracer (`modelcraft-cli render`, the Render View): strands are round-cone curves in their own BVH, scattered by the Chiang 2016 fibre model (R, TT, TRT and a residual lobe, longitudinal and azimuthal roughness, cuticle tilt, absorption from the hair colour) with next-event estimation, shadows both ways and bounces among the fibres; a white-furnace test (hair that absorbs nothing is invisible in uniform light), energy and sampling-density checks of the model, and agreement of the three estimators; the object's colour and roughness are the controls; the GPU path tracer traces the same curves and fibre model (tests on the built-in `fur` scene: the same means, direct light and one bounce to a relative MSE under 0.0002, deeper paths among the fibres at a small fraction of the difference between two CPU seeds, and the feature images together); no melanin or eccentricity controls, no per-strand colour |
| Volumes: homogeneous, heterogeneous, sparse grids | C M R | P | L | In the engine on the CPU (`craft-render-core::medium`): boxes of smoke, fog and fire with one density or a grid stored in sparse blocks, absorption, scattering and its direction by colour, emission coloured by a temperature field as a black body; null-collision tracking checked against Beer–Lambert, a furnace test and emission along a ray; built-in scenes `campfire` and `mist`. No volume objects in the app, no simulation caches or volume files read, not on the GPU, and flames are not sampled as lights ([render-engine.md](render-engine.md)) |
| Render-time displacement with adaptive subdivision | C M R | M | L | |
| Motion blur: transform and deformation | C M R | M | L | |
| Depth of field and bokeh | C M R | P | M | Thin-lens camera in the engine (tested); camera objects set the f-stop, focus distance and the aperture's blades (3 to 16 sides, turned by an angle, so out-of-focus highlights are polygons; tested to sample the polygon evenly and to keep the focus plane) and renders use them, on CPU and GPU; no focus picking |
| Physical camera: exposure, white balance, lens distortion | C M R | D | S | Exposure in stops for the project (Render Settings, the frame queue and `modelcraft-cli render --exposure`); camera objects set a white balance in kelvin (gains from black-body colours through the CIE 1931 matching functions, so light of the set temperature renders neutral; tested) and radial lens distortion (barrel or pincushion), both on the CPU and the GPU (tested to agree), in Properties by keyboard |
| Caustics and path guiding | R | P | L | Path guiding on the CPU: a hash grid over the scene learns, per cell, where light arrives from and a radiance cache; paths sample from it mixed with the BSDF, and are ended or split by their expected contribution (`--guiding --splitting`, "Learn where light comes from" in the Render View); same expected image, tested. Fixed 16×16 directions per cell, so sharp caustics from a small sun on a near-mirror are still noisy ([performance.md](performance.md)); no GPU port, no caustics-specific method (photon mapping, manifold walks) |
| Render passes (AOVs) and ID mattes | C M R | P | M | First-hit albedo, world normal, depth, screen motion (the camera's and, under a still camera too, each moving object's) and per-pixel variance accumulate with the image on the CPU and the GPU path and are written into the `.exr`; the project chooses which layers an `.exr` holds (Render Settings, Passes, and `--passes`); light passes split the picture by how light left the first surface (diffuse, specular, emission), adding up to it exactly, on the CPU and the GPU, in every integrator (path guiding, resampled lighting), written as `diffuse`, `specular` and `emission` layers (tested); no ID mattes or per-light passes |
| OpenEXR output: multi-layer, half and float | C M R | D | M | Linear radiance plus the feature layers (albedo, normal, depth, motion, variance; the noisy original beside a filtered picture), written by `modelcraft-cli render -o file.exr`, the frame queue (Render Settings, Save: EXR) and the Render View's Save Image, cut to the project's region: in one part by layer names, or one part per layer (Render Settings, One part per layer; `--multipart`); 16-bit half or 32-bit float colour layers (depth always 32-bit); every file carries Rec. 709 chromaticities and text metadata (renderer, samples, and render time and device from the CLI), through craft-exr's streaming writer; tested by decoding both layouts |
| Colour management: colour config files and an ACES pipeline | C M R | P | M | Renders work in linear Rec. 709 light; a project chooses how 8-bit pictures turn it into colours: Standard (the sRGB curve, highlights clip) or Film curve (the ACES filmic tone curve, as Narkowicz's published fit: highlights roll off into white), in Render Settings, the Render View, the frame queue and `modelcraft-cli render --view`; EXR keeps the linear light; no colour config files, no ACEScg working or file space yet (labelled EXR primaries wait for the craft-libs writer) |
| Toon and contour rendering | C M R | M | M | |
| Render statistics and time limits | R | P | S | Every CLI render prints its time, samples per second and triangle count as JSON, and `render-bench` reports error against time with a converged reference (relative MSE, and with `--flip` the FLIP perceptual difference, written from the paper and not checked against the reference implementation); a time limit (Render Settings ▸ Sampling, `--time-limit`) stops the Render View, each queued frame or a CLI render at the next pass or bucket and the JSON reports whether it was hit, the mean samples per pixel and adaptive convergence; no per-ray statistics (rays per second, rays by kind) |

## Rigging

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Joints: create, mirror, orient | C M | D | M | Joints are objects in the tree (keyable, parented), drawn as bones; add by key (chains by one key) or by clicking in the viewport (Place Joints by Clicking), pick by clicking a joint or its bone, aim at the child with children kept in place, mirror across a plane with renaming; no separate orientation channel |
| Skinning with linear blend and weight painting | C M | D | L | A skin under a mesh binds it to joints and evaluates through the graph (only the skin re-runs when a joint moves); a viewport brush paints a joint's weight on the posed mesh with radius, strength and subtract, shows the weight as marks, previews live and commits one undo step per stroke; the same dab as a command; weights are saved as JSON |
| Dual-quaternion skinning | C M | D | S | Per skin switch (keyable); a half twist keeps the radius where linear blending collapses (tests) |
| Weight tools: normalize, mirror, copy, prune, automatic binding | C M | D | M | Automatic binding by heat equilibrium over the surface (from the 2007 paper, without its visibility test) or by distance; normalize, prune, limit, mirror with joint renaming, set by number; Copy Skin Weights to Selected (Rig menu, `rig copy_weights`) gives another mesh the weights at the closest point of the bound mesh's surface (barycentric blend, a bounded grid search), binding it to the same joints at the source's bind pose or adding the missing joints to its skin (tests: an identical mesh gets the same weights and bends the same way) |
| IK solvers: two-bone, multi-chain, spline IK | C M | P | L | Closed-form two-bone with a pole, FABRIK and CCD for longer chains (a pole turns the solved chain), solved in dependency order after the goal's own constraints; bone lengths kept (property tests); Stretch to Reach lengthens every bone by one factor when the goal is out of reach and gives the lengths back when it is not; joint limits hold a turned joint's X, Y and Z angles between bounds (Properties, `rig set_ik`); Add Spline IK to Joint Chain (Rig menu, palette, `rig add_spline_ik`) lays a chain along a spline by bone length from a start point, stretched to the curve's end or not, with a twist spread from root to end and a keyable blend (tests: joints on the curve at their bone lengths, stretched to the end, twist leaves the joints in place); lengths along a spline under a non-uniform scale are measured with its largest axis (P until the rig and animation context-menu entries land; the feature itself is complete) |
| FK / IK switching and blending | C M | D | M | An IK constraint's weight blends from the joints' own rotations to the solved ones and is keyable (`constraint.<id>.weight`); Match FK to IK and Match IK to FK switch without a jump (tests) |
| Constraints: parent, point, orient, aim, scale, pole vector | C M | D | M | Position, rotation, scale, as-child and look-at constraints with several weighted sources, kept offsets and a keyable weight; the pole is part of the IK constraint; evaluated in dependency order with cycles reported and skipped (tests); no per-axis skipping |
| Blend shapes with in-betweens | C M Z | D | M | A blend-shape deformer under a mesh holds named targets made from another mesh with the same points (sparse offsets), each with in-between shapes at chosen weights and a keyable weight; runs first in the deformer stack, before skins (tests); targets are not edited in place and there are no per-target weight maps |
| Corrective shapes driven by pose | C M | M | M | |
| Control shapes and character sets | C M | M | M | |
| Rig templates: biped, quadruped | C M | M | L | |
| Retargeting between skeletons | C M | D | L | Retarget Motion to Selected Skeleton (Rig menu, `rig retarget`): joints pair by name (case, namespaces and punctuation ignored) or by a map; both skeletons stand in one rest pose at a chosen frame; each source joint's world turn from its rest is given to its target on top of the target's own rest orientation, parents first, and the top joint's movement is scaled by the roots' height ratio; keyed over a range from the solved scene (layers and constraints count), angles continuous, one undo step (tests: knees turn alike under different proportions, a target's rest orientation is kept) |
| Pose library | C M | D | S | Pose Library window (Animate menu, palette): save the selected objects' local transforms under a name, apply to all of them or only the selected ones, blend part of the way (rotations along the shorter arc), key on apply, rename, remove; poses are saved with the project and shared as a `.mcposes` file, matched by id or by name in another project (`pose` command, tests); no thumbnails, no mirrored apply |
| Facial rigging tools | C M | M | L | |
| Muscle and skin-sliding systems | C M | M | XL | |

## Animation

Weight: 8

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Keyframe any attribute; auto key | C M | D | M | Every number an object stores has a path (transform, visibility, material, primitive, history-step and deformer parameters); stepped, linear and Bézier keys; auto-key keys changed transform channels and already-animated attributes in the same undo step; the Properties fields of the transform, material, primitive shape, deformer, clone and array parameters carry a key marker (not animated, animated, key on this frame; Enter or Space keys or un-keys, Shift shows the curve), with no marker yet on field, clone-modifier or physics fields, and none on material layers whose value is the default, which have no attribute path until they change |
| Timeline: scrub, play, range | C M | D | M | Scene frame rate and range, whole-frame playback (once, loop, back and forth), next/previous key; the ruler is a keyboard slider |
| Graph editor: curves, tangents, Bézier handles | C M | D | L | Curve Editor: automatic clamped, flat, free and split tangents, weighted handles, five extrapolation modes, numeric fields for every drag, box selection, copy and paste with tangents, a value axis fitted or set by hand (numbers, zoom in / out); no normalised view |
| Dope sheet | C M | D | M | Key Sheet: select (click, box, all), move, scale, delete, copy and paste keys (at the current frame, onto another object) by pointer, keyboard or number; no summary rows |
| Non-linear clips: blend, loop, offset | C M | M | L | |
| Animation layers | C M | D | M | Adding and replacing layers with weight, mute, solo and lock; the weight can be keyed and fades the layer over time; layers move up and down the stack; keys go to the active layer and keying a pose solves for the layer's value; flatten to the base |
| Motion paths and ghosting | C M | P | M | Paths of selected moving objects in the viewport with a tick per frame and a mark per key, following animated parents; ghosts three steps before and after the current frame (joints as bones, other objects as axis crosses, from the curves); no mesh ghosts, paths are not editable |
| Viewport preview capture (playblast) | C M | D | S | Capture Preview (Animate menu, palette): steps through a frame range and records the active view as drawn (below its header) to numbered PNG pictures or an H.264 MP4 movie (craft-video's encoder in craft-media's muxer, written as a part file and renamed when done); progress in the window, Esc or Stop ends it early and removes a half-written movie, the scene returns to its frame and the history is untouched (tests read the movie back with the MP4 demuxer); no sound track |
| Bake constraints and simulations to keys | C M | D | S | Bake Constraints to Keys samples the solved transforms over a range into curves (angles kept continuous) and switches the constraints off, in one undo step; Keys from Simulation (Rig menu, `rig bake_simulation`) turns a baked rigid body's cache into transform keys in its parent's space (the rigid move recovered from the centre and two spanning points per frame; tests match the simulated points within 2 mm on every checked frame) and switches the simulation off; cloth and particles change shape, so they stay point caches |
| Curve cleanup: Euler filter, simplify | C M | D | S | Smooth Rotation Keys removes whole-turn and flip jumps (property test: every rotation kept); simplify within a tolerance; bake to linear keys |
| Follow a spline | C M | D | S | Follow Spline (Rig menu, palette): a path constraint puts an object at a point along a spline measured by length, turned along the curve (chosen aim and up axes) or not, looping or stopping at the ends, with a keyable position and weight; the action keys the position from start to end over the playback range in straight lines, and Bake Constraints to Keys turns it into transform keys (`rig follow_spline`, `set_path`; tests); no banking |
| Audio in the timeline | C M | D | S | One linked sound file per scene (Animation panel: Add Sound, Mute Sound, start frame, Remove Sound; `anim set_sound` / `remove_sound`): decoded by craft-audio on a worker thread (WAV, AIFF, MP3, AAC, Opus and Ogg Vorbis; bounded size and length), drawn as a waveform under the ruler, played through the system output in step with playback (moved back when it drifts) and one frame at a time when stepping while stopped; the sound is linked, not stored in the project |
| Motion-capture import (BVH) and mapping | C M | D | M | Import Motion Capture (Rig menu, `rig import_motion`): a BVH file becomes joints (with a joint at each end site) keyed every frame on rotation (any channel order, Euler kept continuous) and on the position of joints with position channels, scaled (centimetres by default in the app) and placed from the playback start at the scene's frame rate; hostile files are bounded (joints, depth, frames, values, keys); mapping onto another skeleton is Retarget Motion to Selected Skeleton (`rig retarget`: joints paired by name, ignoring case, namespaces and punctuation, or by an explicit map; tests); the importer itself has no channel-to-joint remapping dialog and does not resample to the scene rate (keys land at fractional frames when the rates differ) |
| Cached playback | M | M | M | |
| Camera sequencer / shot list | C M | P | M | Camera Sequencer window (Animate menu, palette; `anim add_shot`, `set_shot`, `remove_shot`): shots name a camera object over a range of frames, placed one after another by default and kept in order; while the frame is in a shot the scene's render camera is that shot's camera, so frame renders, the render view and the motion pass cut as the list says (outside the shots, the render settings' camera); View Follows Shots makes the active view look through the current shot's camera, so playback and Capture Preview cut too; per shot: name, camera, first and last frame, Look Through, Remove; shots go with their camera and are saved with the project (tests); no transitions between shots (P until the rig and animation context-menu entries land; the feature itself is complete) |
| Point cache of deformed meshes | C M | P | M | `modelcraft-cli bake` writes an object's vertices per frame to a documented `.mcpc` file (local or world space); `sim attach_cache` plays such a file on a mesh through the timeline (see Simulation); no Alembic |
| Turntable and simple timeline for sculpts | Z | D | S | Turntable command (one linear turn that repeats, Animate menu) and the timeline; Capture Preview records the turn as an MP4 movie or numbered pictures |

## Simulation

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Rigid bodies with collisions and constraints | C M | D | L | Active and passive bodies (a passive one follows its keyed animation) with box, sphere, hull and triangle-mesh colliders, gravity, friction, bounciness, damping, sleeping, continuous collision detection and 16 collision groups; fixed, hinge, ball, slider and spring joints to another body or the world, with angle or distance limits and a motor or a spring on hinges and sliders; baked together as one world (Rapier, deterministic) from the Simulation panel in the background or `sim bake`; the panel edits every body setting, the joint list (add, remove, kind, joined body, anchor, axis, limits, motor, spring) and the groups by name, and the viewport draws each joint; tests bound energy gain and penetration depth and cover motors, slider limits, springs and groups; joints are placed by typing, not by dragging in the viewport |
| Soft bodies | C M | D | L | Add Soft Body turns a closed mesh into a soft body: the cloth solver (stretch, shear, bend, collisions, pins, wind, force objects) plus a volume constraint (XPBD, with an inflate factor) and shape matching that springs it back to its rest shape; edited and baked in the Simulation panel like cloth (Keep volume, Keep shape, Inflate), `sim add kind=soft`; tests cover the volume and rotation maths, a ball that lands and keeps its volume where a cloth ball folds, inflation and determinism; no tetrahedral interior (the surface carries the volume) |
| Cloth | C M | D | L | XPBD on any mesh: stretch, shear and dihedral bend with a stiffness each, pins by vertex list, by sculpt mask or following an object, collisions with every other mesh or a chosen list (moving, deformed and baked colliders included) with friction, self collision, wind with turbulence, and tearing (an edge stretched past a set multiple of its rest length tears and the faces on both sides of it go, baked frame by frame and saved with the cache); baked through `sim bake` and played from the cache; edited in the Simulation panel (stiffnesses, damping, thickness, friction, iterations, collisions, wind, gravity, pins from the vertex selection or the sculpt mask, tearing); tests cover hanging, draping on a sphere and a box without penetration, moving floors, friction carrying, pins, wind, tearing, grabs and determinism; and pushing (Pushes rigid bodies: the cloth bakes together with the rigid world, step by step, and its weight and knocks move and turn the active bodies it touches; tests check that a cloth landing on a floating box hands it the momentum gravity gave the cloth, within 5 %, and that an off-centre landing turns it), and grabbing (Grab Cloth drags cloth vertices in the viewport, with a falloff radius, recording one offset per frame while the timeline plays; Shift at release holds them there; Move Cloth Vertices pulls the selected vertices by typed numbers; each is one undo step, `sim grab`, replayed by every bake at a capped speed, and the cloth is baked again); and pin editing in the viewport (Paint Pin Weights paints soft-pin strength with a brush, Cmd or Ctrl erasing, with the weights drawn on the cloth; the Cloth Pins window sets the selected vertices' weight by typing; pins come from the vertex selection or the sculpt mask and are released the same way; each is one undo step: `sim pin_weights`, `sim paint_pins` (a stroke is a batch of dabs), `sim pin_masked`); the cloth is not solved live during a drag (the drag is recorded, then baked), cloths do not push one another, and a tear removes whole faces rather than splitting vertices |
| Particles: emitters, birth and death, per-particle attributes | C M | D | L | Point, surface (along the normal) and volume emitters with rate, burst, lifetime, speed and cone spread with variations, inherited emitter speed, a pool of up to a million slots cached per frame with each particle's age, life and speed beside it, colour by age or speed and size over life on the instances (in the viewport and the path-traced render), swept collisions with bounce and friction against any mesh, force objects, drawn as instances (sphere or any mesh inside the system) in the viewport, the export and the render; edited in the Simulation panel (attractors by command); the cache and its attributes are saved with the project; no particle-particle collision, sprites or trails |
| Forces: gravity, wind, turbulence, vortex, attract | C M | D | M | Force objects in the scene (gravity, wind with gusts, turbulence, vortex, attractor that also repels, drag) act from where they are and which way they point, with a smooth falloff radius, on particles, cloth, hair dynamics and rigid bodies (each can be left out per force); a keyed force moves through the bake, and its strength can be keyed too (a gust, a ramp: the key marker by the field, the timeline, `anim set_key` with `force.strength`, sampled at every frame of a bake); added from the Simulate menu, the palette, the Simulation panel or `sim add_force`, edited in the panel, drawn in the viewport, and a cache is marked out of date when a force on it changes; the per-system gravity, wind, noise and attractor settings remain; tests cover each kind, falloff, motion between frames, determinism and every solver |
| Smoke and fire | C M | P | XL | Add Smoke or Add Fire on a mesh: a gas on a grid around it (stable fluids: semi-Lagrangian advection, buoyancy against the smoke's weight, vorticity confinement, a Jacobi pressure solve with closed sides and an open top), fuel that burns into heat, smoke and flame, force objects, a capped grid, deterministic, baked in the background and played from the cache; shown in the viewport as cells tinted grey for smoke and orange to yellow for flame, and in the path-traced render as a participating medium (the smoke scatters by its density, the flame glows as a black body by its heat; Render density and Glow in the panel); Simulation panel, menu, palette and `sim add kind=smoke|fire`; the volume renders on the CPU path only (the GPU path falls back), and there are no colliders inside the gas and no context-menu entries yet |
| Liquids | C M | D | XL | Add Liquid fills a mesh with liquid or pours it from its surface: position-based fluids (density constraints with the SPH kernels, artificial pressure, XSPH viscosity, vorticity confinement) colliding with the scene's meshes and a ground, pushed by force objects, capped particle count and fill lattice, deterministic, baked in the background and played from the cache; shown, rendered and exported as a surface mesh (surface nets around the particles) or as drops; Simulation panel, Simulate menu, palette and `sim add kind=liquid`; tests cover the fill, settling without compression, a container, pouring rate, the domain and determinism; no foam or spray, and the surface is rebuilt from the cached particles at each shown frame |
| Simulation cache and playback | C M | D | M | A fixed-step, seeded, bounded solver loop caches every frame to a `.mcpc`-shaped cache that is saved in the project and plays by scene frame (linear between frames); the Simulation panel bakes on a worker thread with a progress bar, cancels from the button, Escape or the palette, clears the cache, plays it from its first frame, and marks a cache out of date when its settings change; a `.mcpc` from another tool attaches with `sim attach_cache`; tests cover determinism, bounds, cancel, undo, save and recovery; no Alembic, no per-frame playback of a whole scene |
| Ropes and hair dynamics | C M | D | L | Hair guides bake as Verlet strands pinned to the emitter with gravity, wind, force objects, damping, a shape spring, length constraints and collision with the emitter, and trail behind a keyed emitter as it moves; deterministic by seed, cached per frame, saved with the project and played by the timeline, in the viewport, in renders and in exports (a bake of 5,000 guides takes 7 ms a frame); Add Rope turns a spline into a rope (stretch and bend stiffness, pinned start or end that can follow an object, collisions with friction, force objects), whose drawn curve and every sweep along it follow the cache; Simulation panel, menu, palette and `sim add kind=rope`; strands do not collide with each other, and a skinned emitter's deformation is not followed while baking |
| Cloth-like sculpt brushes | Z | D | M | A Cloth brush: the surface under it is pushed along the stroke (or gathered on a still dab) while every edge within twice the radius keeps its length (position-based constraints, eight passes per dab, the rim and the mask pinned), so it folds and wrinkles instead of stretching; deterministic, so strokes replay exactly; at most 50 000 vertices per dab |

## Hair, fur and grooming

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Guide curves on a surface; comb, cut, length brushes | C M Z | D | L | Add Hair grows seeded guides on a mesh (count, length, jitter, density map); comb, cut, length, puff, smooth, clump and frizz brushes by pointer (Shift smooths, Ctrl inverts), by typing (Properties and the palette) and as `hair` commands; symmetry on X, Y, Z, a per-vertex mask, one undo step per stroke, saved with the project; guides drawn as lines in the viewport; no hair cards or per-guide selection yet |
| Render hair interpolated from guides: density, clumping, frizz | C M | D | L | `modelcraft-hair` blends up to millions of strands from the guides (barycentric or nearest-k) with density map, clump, frizz, width taper and hard memory caps, editable in Properties; the viewport draws them on the GPU as one call with a display percentage and a 100,000-strand edit limit (1,000,000 strands at 821 fps, 10 % at 3,443 fps on an RTX 4090, 1920x1080, `docs/performance.md`); guides show for selected hair; no strand shading in the viewport, and the path tracer does not see strands yet (see Hair and fibre shading) |
| Sculpted fibre meshes | Z | D | M | Grow Fibres (palette, Hair menu, `hair fibres`) grows seeded tube fibres on the selected mesh as one new mesh object: count, length, length variation, droop, sides, root and tip width, and optionally only where the sculpt mask is; a keyboard-driven window (focus on the first field, Escape closes, Shift+Enter grows), one undo step, capped at 4,000,000 faces; tests cover face counts, the mask, determinism and the window by keyboard; the fibres are ordinary polygons, so they are sculpted and edited like any mesh, but they are not a live fibre object |
| Hair to cards / geometry | C M | D | M | Hair to Cards and Hair to Tubes (Hair menu, palette, Properties, `hair to_mesh`) turn the guides or up to 100,000 render hairs into a new mesh object of flat ribbons or tubes (3 to 16 sides) with parallel-transport framing, root-to-tip width taper and UVs along each strand, placed at the hair's world transform; sizes follow the groom unless typed; capped at 4,000,000 faces and rebuilt through the validating mesh builder; tests cover face counts, UVs, orientation, the caps and the UI by keyboard and accessibility tree; the result is a one-off copy, not kept in sync with the groom |
| Import and export of curve grooms | C M | D | S | Import: Import Hair Curves (Hair menu, palette, `hair import_curves`) reads the `BasisCurves` of a USD groom (`.usda`, `.usdz`, with its sublayers, references, payloads and variants composed; linear, Bézier, B-spline and Catmull–Rom curves; the stage's up axis and units; constant, per-curve and per-point widths) as the guides of new hair on the selected mesh, resampled by arc length and rooted at the nearest point of the mesh, curves too far from it left out and counted; tests cover every basis, both axes and units, packages, invisible prims, hostile files, undo, save and reload. Export: render hairs or guides as glTF line segments (with a `_WIDTH` attribute and the strand counts in `extras`, checked against the glTF container rules and read back by the project's glTF reader) and guides as a `.mcpc` point cache with every baked frame, from the Hair menu and `modelcraft-cli hair-export` |
| Instanced fur and feathers | C M | D | M | Fur Copies (Hair menu, palette, `hair set_fur`) places a copy of the hair's child object, or a built-in feather card, on each guide or render hair, aligned to the strand or the surface normal, with size, scaling by strand length, seeded size variation and roll, and at most 1,000,000 copies; the copies are instances drawn by the viewport and the path tracer and follow baked hair dynamics frame by frame; every setting is typed in Properties and undoable; tests cover placement, determinism, the cap and the UI by keyboard |

## Volumes

Weight: 2

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Read and write sparse volume grids (OpenVDB) | C M R | M | L | |
| Volume modeling: mesh to volume, volume booleans, smoothing, back to mesh | C | M | L | |

## Scripting and automation

Weight: 5

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Embedded scripting language | C M Z | D | L | Rhai in `modelcraft-script`, sandboxed with limits and file access only by grant; runs in the app's Scripts window and from `modelcraft-cli run-script` ([scripting.md](scripting.md)) |
| Object-model API over every command | C M Z | D | M | `cmd::<name>` for every registry command, scene queries, dependency graph, history-node evaluation, mesh handles, undo groups |
| Command line: batch run, convert, export, validate | C M | D | S | `modelcraft-cli` run/exec/convert/export/info/validate/recover/bench |
| Headless scene API (batch interpreter) | C M | D | S | `modelcraft-cli run-script`: queries, control flow and commands over a project |
| Machine control channel and MCP server | M | D | M | stdio, a token-authenticated loopback socket in the window and in `modelcraft-cli serve` (craft-control), `modelcraft-cli call`, and an MCP server (`modelcraft-cli mcp`, `--app` drives the window) |
| Every UI action is a serializable command | M | X | S | The same `Command`s drive UI, CLI, journal and tests |
| Script editor with a console | C M | D | M | The Scripts window: highlighting, run script or selection, output with errors linked to their line, files on disk, startup script ([scripting.md](scripting.md)) |
| User tools, shelves and recorded macros | C M Z | D | M | Record Macro (Scripts menu, command palette, Scripts window) turns what the user does into a script that replays as one undo step; Save as Tool puts it in the Scripts menu or the Quick Scripts strip; scripts can also register menu commands (`register_tool`); any command can sit on the Quick Bar; `modelcraft-cli macro-script` writes a macro from a command file or journal ([scripting.md](scripting.md#recorded-macros)) |
| Event callbacks (scene changed, selection changed) | C M | D | M | `on_selection_changed`, `on_scene_changed`, `on_scene_loaded` and `on_frame_changed` in scripts; the app reports them once per frame, never during a drag or stroke ([scripting.md](scripting.md)) |
| Plugin SDK for native extensions | C M Z | D | L | Compiled extensions as sandboxed WebAssembly (wasmi, pure Rust): a plugin ships `.wasm` modules beside its scripts and calls them from its menu tools (`wasm_load`, `invoke`, mesh `deform`); a module reads a scene snapshot and queues commands through capability-checked host functions, run under the plugin's permissions as one undo step (`plugin_ui_tests` `a_plugin_tool_runs_its_compiled_module_through_the_host`); no other imports, an instruction budget per call and capped memory (`wasm.rs` tests); no dynamic native libraries, by design. Script plugins: a folder with `plugin.json` (id, version, plugin API, entry, permissions), installed from the Plugins window, a permission prompt before anything runs, a remembered grant (new permissions on update ask again), a per-plugin sandbox (scene editing, menu tools, event callbacks, project file read and write, own library folder) over the scripting limits; no archives, signing, registry or native extensions ([plugins.md](plugins.md)) |
| Running scripts written for the references' own APIs (MEL, ZScript, vendor Python modules) | C M Z | O | XL | Proprietary scripting dialects and object models; our own scripting rows count instead |

## Pipeline formats and referencing

Weight: 6

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| glTF 2.0 / GLB import | C M Z | D | S | Through craft-mesh; welded, parts become patches. Files with skins, morph targets or animations come in as joints, skins, blend shapes and curves (first clip) through `craft-gltf-anim` |
| GLB export | C M Z | D | S | Hierarchy, TRS, materials, UVs, normals; triangulated (glTF has no quads). A rigged or animated scene is written with its skins, morph targets and one clip baked from the solved scene; round-trip tested |
| OBJ import and export | C M Z | D | S | Quads kept |
| STL export, STL and PLY import | C M Z | D | S | |
| FBX import and export | C M Z | D | M | Import binary and ASCII 6.x/7.x through craft-mesh; export FBX 7.4 ASCII (meshes with quads, UVs, normals, material colour, hierarchy, TRS); round-trip tested |
| USD: layers, references, variants, import and export | C M | P | XL | Text `.usda` and `.usdz` packages read and written, and binary `.usdc` layers read (through craft-usd; as the file, a sublayer, a referenced layer or a package's first file; truncated and damaged files are errors, `usdc_tests.rs`), for the prim hierarchy, transforms, meshes with UVs and preview-surface materials (`convert`, File ▸ Export USD, Import); reading composes sublayers, references and payloads (other layers in the folder or package, and prims of the same layer) and selected variants, bounded and loop-safe (`usd_tests.rs`); export writes the scene variants as a variant set (`Main` selected; varying values authored only inside the variants, as USD strength order needs), and a file reference to another USD file as a `references` arc to it (relative to the exported file) instead of a copy, where axes and units already match and nothing is converted, with a note on each one copied instead (`usd_refs_tests.rs`); not yet: writing `.usdc`, variant sets, payloads and other-file references inside a `.usdc` layer (craft-usd reports them as warnings), writing payloads, inherits and specializes |
| Alembic caches: import and export | C M | P | L | Import (File ▸ Import, the Asset Library, `import`, file references) through craft-mesh's Ogawa reader at craft-libs 83fa9a5: the transform hierarchy and poly meshes with normals, UVs and face sets at their first sample; HDF5-era files are refused by name (`alembic_is_routed_read_only_and_hostile_files_are_errors`); export (File ▸ Export Alembic…, `export`/`convert` to `.abc`) through `craft-abc`, a clean-room Ogawa writer and reader meant for craft-libs: each object an `Xform` with its mesh as a `PolyMesh` (UVs kept), a scene with keys or simulations sampled at every frame of the playback range (transforms and points per frame, polygons fixed), a still one as one sample (`abc_tests.rs`, `craft-abc` tests, read back by craft-mesh's reader); not checked against Alembic's own library (none was available); not yet: time samples on import (animated caches come in at their first frame) |
| File references and proxies | C M | D | L | File ▸ Reference File… (`link` command): a mesh file in any format ModelCraft reads, or another `.modelcraft` project as its evaluated objects, comes in as a group of locked objects, read again when the file changed (size and content hash; Reload References, Ctrl+Alt+R); opening a project says which referenced files changed or are missing; proxies show the contents as boxes in the viewport or unload them to one never-rendered box; change file, edit the referenced project, follow a file as it changes (live link) and make local; the contents are kept in the project, so a missing file loses nothing (`links_tests.rs`, `links_ui_tests.rs`); exports write a reference as its contents, except USD text, which keeps a reference to another USD file as a reference |
| Asset browser / content library | C M | D | M | The Asset Library panel (File ▸ Asset Library, Ctrl+Shift+L): the scenes, models, materials and panoramas in the folders the user adds (kept in the preferences), with search, a kind filter and pictures made off the UI thread; Enter imports a model, opens a scene, applies a material to the selection (one undo step) or lights the Render View with a panorama; scans are bounded and do not follow links (`library.rs` tests, `assets_ui_tests.rs`) |
| Live link with other apps (send and receive meshes) | C M Z | D | M | File ▸ Live Link: send the selection as GLB with a manifest into a folder shared by running applications, and receive what others sent as a file reference that follows the file and reloads when it is sent again; a plain-files protocol any app can implement ([live-link.md](live-link.md); `live_link.rs`, `links_ui_tests.rs`) |
| EXR and HDR images as textures and lighting | C M R | D | M | Material graph image nodes and `.mcmat` maps read OpenEXR and Radiance HDR textures as linear float (through craft-image-codecs); an `.hdr` or `.exr` panorama lights the scene from a Dome light, the Render View and `modelcraft-cli render --env`; EXR reads are bounded before allocating (`exr_panorama_is_read_and_hostile_ones_are_refused`, `float_textures_are_read_linear`) |
| 3MF export for printing | C Z | D | S | File ▸ Export 3MF and `convert`/`export` to .3mf: one object per mesh, world transform per build item, sRGB base colours, Z up and a named unit from Exchange Settings; round-tripped through craft-mesh's reader |
| Up-axis and unit conversion on import and export | C M Z | D | S | FBX axes and unit read from the file; Y/Z up and metres/cm/mm/inches for any format (File ▸ Exchange Settings, `--up`, `--scale`) |
| Native project, atomic saves | C M Z | D | S | `.modelcraft` ZIP |
| Crash journal with exact replay | | X | S | Every command, sculpt strokes included |
| Reading and writing the references' native files (.c4d, .ma/.mb, .ztl/.zpr) | C M Z | O | XL | Undocumented proprietary formats; the open exchange formats above cover interchange |

## UI and workspaces

Weight: 4

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Dense dark theme, light theme from the system | C M Z | D | S | Text ≥ 4.5:1 (tested) |
| Workspace layouts (model, sculpt, paint, UV, animate, groom) | C M Z | D | S | Ctrl+1..6; the UV, Animate and Groom layouts open the UV Editor window or the Animation panel and keep the Model modes and tools, with an action strip each; the UV Editor is still a floating window, not a dockable pane, and Groom has no hair tool palette of its own |
| Grouped Create menu and icon palettes | C M | D | M | Create has submenus for primitives, generators, clones, deformers, fields, rig and simulation (lights and cameras when those objects exist); View ▸ Icon Palettes (off by default) adds an icon column of workspaces, modes and tools on the left and the same groups as fold-outs of icon buttons on the right, drawn with the painter, each named and keyboard reachable |
| Dockable panels | C M | D | M | craft-ui docking: tab groups, splits, floating, per-workspace layouts saved in the preferences; moves by drag, tab menu, panel options menu or View ▸ Panels |
| Tool options bar | C M Z | D | S | |
| Command palette, shortcut for every action | C M | D | S | Ctrl+K |
| Customisable shortcuts | C M Z | D | S | Suite Keyboard Shortcuts dialog (craft-keymap): conflicts, saved sets, per-workspace contexts |
| Radial and marking menus | C M Z | D | M | Radial Menu (Shift+Q): eight context actions (add objects, component tools, brushes); numbers 1–8, Tab and Enter, or the pointer |
| User palettes and shelves | C M Z | D | M | Quick Bar: any command as a button, edited in Preferences or from its context menu, saved in the preferences |
| Undo history panel (jump to any step) | M Z | D | S | |
| Open Recent, incremental save | C M Z | D | S | |
| Preferences | C M Z | D | S | Preferences window (Ctrl+,): language, navigation, length units, display (grid, axis triad, wireframe, patches), snapping steps, brush size, Quick Bar, shortcuts |
| Translated interface | C M Z | P | M | Strings go through craft-i18n; no shipped translations |
| Accessibility: keyboard paths, screen-reader tree | | X | S | Tree items, viewport object nodes, numeric gizmo path, kittest tests |

## Stability and performance

Weight: 3

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Autosave | C M Z | D | S | Journal plus snapshots for untitled scenes |
| Prompt before discarding unsaved changes | C M Z | D | S | New, Open, Open Recent and Quit ask Save / Don't Save / Cancel |
| Never-panic policy, hostile-input tests | | X | S | Lints deny panics; proptests for mesh ops and formats |
| Bounded undo memory | | D | S | 1 GiB budget, oldest dropped |
| Undo history kept across sessions | M Z | D | M | Saves store a base scene and the history's commands; open replays and checks them (`undo_history_survives_save_and_open`) |
| Multithreaded dabs, evaluation and BVH build | C M Z | P | M | Skinning and the viewport's mesh data run on several cores (bit-identical to one core, tested; measured in performance.md) and the render BVH is built in parallel; the step chains of different objects are evaluated on several threads before a scene is drawn, rendered or listed (`Evaluator::prepare`, the same results as one at a time, 1.6–1.7× on the showcase gallery project); sculpt dabs and the steps inside one object's chain are single-threaded |

## UI parity with the reference layout

Weight: 5

How close ModelCraft's screens come to the reference modeller's layout, compared screen by screen
with reference captures kept outside the repository. The rows follow its screens, in our own
words; each status was checked in the code and a test on `staging` (re-checked 2026-11-30, commit `b2b0cad`).
`--screenshot-state` shows many of these states for a side-by-side comparison. `cargo xtask parity`
reports this area's row parity as the UI parity.

| Feature | Refs | Status | Size | Notes |
|---|---|---|---|---|
| Default layout: view in the centre, object tree over attributes at the side, transport always under the view | C | D | M | A time bar sits under the view in every workspace (start, keys, play, end, a frame slider with key ticks, the frame, Auto-Key, Key Transform, the Animation panel), hidden from View ▸ Time Bar and while the Animation panel is open (`time_bar_tests`); the default keeps the tree and Undo History on the left and Properties on the right at full height (user decision 2026-12-01: the default stays), and View ▸ Panels ▸ Tree over Properties Layout (palette too) stacks the tree (Undo History as its tab) over Properties on the right with Coordinates under them; Reset Panels goes back (`stacked_layout_tests`) |
| Layout switcher with a layout per task (nine in the reference) | C | P | L | Six workspaces (Model, Sculpt, Paint, UV, Animate, Groom; Ctrl+1..6); UV, Animate and Groom are the Model layout plus a window or panel and an action strip; no node or script layout |
| Modelling layout with four views and a coordinate panel | C | P | S | Coordinate panel (position, rotation, size, world or local, components too, one undo step per apply) and four views exist; the Tree over Properties Layout preset shows the Coordinates panel, four views stay one key away (Toggle Four Views), and both are off in the default layout (`coord_ui_tests`, `stacked_layout_tests`) |
| Sculpt layout: brush palette, sculpt-layer manager, statistics in the view | C Z | P | M | The in-view statistics overlay exists; brushes are text buttons, shape layers and detail levels a radio list at the bottom of the panel, not a manager with columns |
| UV layout: 3D view and UV view side by side | C | P | M | The UV workspace opens the UV Editor as a floating window, not docked beside the view |
| Paint layout: colour picker, brushes, swatches, paint tools | C Z | P | L | Paint panel with a vertex-colour brush, colour and hex fields, swatches and fills (`paint_ui_tests`); no visual colour picker, texture painting, brush presets or tool palette |
| Groom layout with a hair tool palette | C | P | M | Groom workspace with an action strip (add, groom, regrow, bake); the hair tools stay in Properties |
| Node layout with a node editor and console | C | P | XL | A node editor exists (the Scene Nodes and Material Nodes windows) and the Scripts window has an output console, but there is no node workspace that lays them out together |
| Docking, floating windows and tabs | C | D | S | craft-ui docking: tab groups, splits, float, hide, a saved layout per workspace, keyboard paths (`panels_dock_tab_and_hide_without_dragging`) |
| Top menu bar covering every area, with a menu listing every window | C | D | M | File, Edit, Select, Create, Mesh, Sculpt, Scripts, View, UV, Animate, Rig, Simulate, Rendering, Spline, Organize, Hair, Window and Help; Window lists every window (Scene Nodes, Material Nodes, Render View, Render Settings, Picture Viewer, UV Editor, Animation panel, Layers, Coordinates, Variants, Scripts, Plug-ins, Preferences, Keyboard Shortcuts, Command Palette) and ticks every dockable panel (`menus_tests`); volumes join when they exist |
| Create menu grouped by kind | C | D | S | Submenus for primitives, generators, clones, deformers, fields, lights and cameras, rig, materials (material graph, copy to selection, Material Nodes), tags (display, render, protection, look at) and simulation (`create_menu_tests`, `menus_tests`) |
| Mesh menu with tool submenus | C | D | S | Submenus: Add Geometry, Cut, Merge and Remove, Mirror, Polygons and Normals, More Edits, Patches and Cleanup; every tool kept (`menus_tests`) |
| Animation menu: playback, recording, preview, non-linear editing | C | P | M | Playback, keys, auto-key, motion paths, ghosts, turntable, rotation cleanup; no preview capture and nothing non-linear |
| Character menu | C | P | M | Joints, binding, weights, IK, constraints, FK/IK match, blend shapes, lattice, cluster, deformer stack; no templates, muscles or weight manager |
| Simulation menu with forces, connectors, particles and hair | C | P | M | Rigid body, collider, cloth, particles, bake and pin; wind and gravity are per-object fields, no force objects or connectors |
| Vertical icon tool palette on the left | C | P | S | View ▸ Icon Palettes (off by default) adds an icon column of workspaces, modes and the four transform tools |
| Vertical create palette with fold-outs on the right | C | P | S | The same palette setting adds Create groups as fold-outs of icon buttons; off by default, most icons are a letter |
| Searchable command palette | | D | S | Ctrl+K (`command_palette_adds_a_cube_and_the_tree_shows_it`) |
| Tool options before applying, with live update and Apply | C | D | S | Extrude, bevel and loop cut open an options window that previews live; Apply or Enter is one undo step, Esc cancels (`modeling_ui_tests`); bevel shapes are Flat, Round and a tension, no drawn profile curve |
| Tree row: icon, name, view and render visibility, enabled tick, tag icons | C | P | M | Visibility, lock, reference-only and in-renders switches (the last sets or removes a Render tag, one undo step), type badge and name, then a mark per tag and a material swatch that copies the material when dragged onto another row (`tree_row_tests`); no enabled tick for generators and deformers |
| Tree menu row, search and filters | C | P | M | Search with clear, a row menu and selection sets; no menu row, filters or bookmarks |
| Attribute pages split into tabs | C | D | L | A tab row at the top of Properties: All (every section in one scroll, the default), Basic, Coordinates, Object, Material, Rig, Tags, History; a click shows one page, Shift+click adds or removes one, every tab keyboard reachable (`properties_pages_tests`) |
| Key marker beside each attribute | C | P | S | Markers (not animated, animated, keyed here) on transform, material, primitive, deformer and count fields, keyed by Enter or Space (`key_marker_tests`); not on falloff, clone-modifier or physics fields |
| Attribute page navigation: back, forward, lock to object, search | C | D | M | A row at the top of Properties: Back and Forward through the objects it showed (64 kept), Lock to keep it on one object while the selection moves on (edits go to that object, one undo step each), and Search attributes, which lists the object's numeric attributes whose path matches, each editable (`properties_nav_tests`) |
| Number fields with a slider beside them | C | D | S | Every keyed Properties number with a natural range (at most 100 wide: roughness, metallic, strengths, weights) has a short slider beside its field, named after it and keyboard driven, one undo step per change; positions and sizes stay typed or dragged; brush radius and strength have their own sliders (`properties_nav_tests`) |
| Object link fields: drop an object in, pick it in the view, clear | C | P | M | Drop-down lists for clone and modifier targets, selection order for constraints; no drop-to-link, picker or clear |
| Field and modifier layer list with blend and opacity | C | P | M | Falloff layers list in clone modifiers and deformers: on/off, blend, opacity, reorder, edit (`field_layers_ui_tests`); clone modifiers themselves have no such stack |
| Basic page: name, layer, visibility, display colour, see-through | C | D | S | The Basic page: name, layer, visible, in renders, see-through and a display colour (eight swatches or the material's) that the viewport draws instead of the material, renders keep the material; one undo step each; `organize` `set_display_color` (`properties_pages_tests`) |
| Key sheet docked under the view | C | P | M | Rows per curve with key diamonds, ruler and transport; no summary row, hierarchy folding or interpolation toolbar |
| Curve editor | C | D | S | Coloured curves, value axis, zoom, curve list, tangent and interpolation editing by number (`curve_editor_edits_interpolation_and_tangents_by_number`); shares the bottom panel with the key sheet, which docks like any panel |
| Key properties page | C | P | S | Key fields (frame, value, interpolation, tangents, extrapolation) inside the animation panel, not a page of their own |
| Material editor with a channel list and preview | C | P | L | The Material Nodes window (Rendering menu, palette) has a Channels view: Colour, Reflectance, Coat, Sheen, Transmission, Emission and Nodes as a list walked with the arrow keys, switches that turn coat, sheen, transmission and emission on or off, the chosen channel's settings beside it (each change one undo step), and a preview ball path traced on a worker thread whenever the material changes (`material_editor_tests`, `preview` tests); the Canvas and Cards views edit the graph; not yet checked with a screenshot |
| Node editor for materials and scene nodes, with a node browser | C M | P | XL | A reusable node editor (`node_editor`): nodes and ports in the accessibility tree, links made and removed from the keyboard or by dragging, pan and zoom, a searchable node browser (Shift+A), node and link caps checked before an edit, every edit through the host's undo (`node_editor_tests`). Scene Nodes shows the objects with parent links, adds primitives and groups from the browser and removes objects (`scene_nodes_ui_tests`). Material Nodes draws the material graph on the same canvas (`matgraph_canvas_ui_tests`) and Attribute Nodes the attribute graph (`attr_nodes_ui_tests`). No copy and paste or groups yet, and no scene nodes beyond the hierarchy (no transform, math or effect nodes) |
| Attribute node graph: driver and driven objects, math and remap nodes | M | P | L | Attribute Nodes (Window menu, palette): Read Attribute and Drive Attribute nodes for any keyable number of any object, math, function, clamp, remap, condition, distance, number and time nodes on the node canvas, each edit one undo step, loops refused (`attr_nodes_ui_tests`, `attr_graph_tests`); one number per socket (no vectors), no copy and paste or groups, not yet on a context menu |
| Render settings window with categories | C | D | S | Render Settings: Output, Save, Passes, Region, Quality, Frame Queue pages, each edit one undo step saved with the project (`render_ui_tests`); fewer pages than the reference and one setup per project |
| Progressive render window with pass picker, region and snapshots | C | P | M | The Render View refines progressively; Render, Stop, Save Image, Settings and Pictures; finished pictures go to the Picture Viewer; no pass picker, region render or mid-render snapshot |
| Picture viewer and render queue windows | C | P | M | Picture Viewer with a bounded history, histogram and split, difference and number comparison; the frame queue is a Render Settings page running one job, not a window listing jobs |
| Script manager | C | D | S | Editor, run, run selection, output, macro recording, script library (`script_run_ui_tests`, `script_macro_ui_tests`) |
| Preferences with a category tree and per-format pages | C | P | M | One window of sections plus the Keyboard Shortcuts dialog; no category tree, hardware page or per-format pages |
| Scene variants, asset browser, point table and profiler windows | C | P | XL | The Variants panel (`variants_ui_tests`); point list for spline points only; no asset browser or profiler |
| Layers window | C | D | S | Layers from the selection, show, render and lock per layer (`layers_are_made_from_the_selection_and_switched_in_the_layers_window`) |
| Simulation settings in tabbed pages per body | C | P | S | One scroll with collapsing sections per body |
| Per-view header menus and camera picker | C | D | M | View, Display, Options, Camera, Filter and Panel menus per view (`view_header_tests`, `view_filter_tests`): the Camera menu lists the editor camera and every camera object to look through (`view_extras_tests`); Filter hides meshes, splines, lights and cameras, bones, motion paths, hair guides or wireframes in that view only, drawing and picking; Panel switches between one view and four or shows this view alone |
| In-view statistics, grid-spacing and view-transform readouts | C Z | P | S | Statistics overlay: object, points, polygons, detail level, memory, grid spacing, announced politely; no view-transform readout |
| Axis triad, gizmos, field and deformer outlines with handles | C | P | M | Triad, move, rotate and scale gizmos; field outlines and the lattice cage are drawn but have no handles to drag |
| Tool hints in the status line, tooltips with descriptions | C | D | M | The status line says what the current tool or brush does and which keys change it (Shift, Ctrl, the transform-by-numbers and brush-size shortcuts as bound), next to the last result; the tool buttons' tooltips carry the same description (`menus_tests`) |

## What works today (evidence)

- Mesh: `crates/mesh/src/tests.rs` (`arbitrary_soups_build_valid_meshes` proptest, repair, round trips).
- Ops: `crates/ops/src/edit.rs` tests (`bevel_all_cube_edges_stays_closed`, `loop_cut_around_a_cube`, `random_edit_sequences_stay_valid` proptest), `subdivide.rs`, `deform.rs`, `primitives.rs`.
- History: `crates/scene/src/tests.rs` (`history_is_cached_and_reevaluated_from_the_change`, `smooth_cage_and_deformers_follow_their_children`).
- Sculpt: `crates/sculpt/src/tests.rs` (every brush, mask protection, symmetry, deterministic replay, dirty chunks).
- Files: `crates/formats` (project round trip with blobs, corrupted-project proptest, GLB/OBJ/STL round trips, torn journal).
- Engine: `crates/engine/src/tests.rs` (`journal_recovers_unsaved_work_after_a_crash`, `undo_memory_is_bounded`).
- GPU: `crates/render/src/gpu.rs` `renders_a_quad_when_a_gpu_is_present` (renders and reads back).
- Render engine: `crates/craft-render-bvh` (`matches_brute_force` proptest), `crates/craft-render-core/src/tests.rs` (`white_furnace_is_invisible`, `analytic_lights_match_their_formulas`, `area_light_matches_the_form_factor`, `the_three_estimators_agree_on_the_cornell_box`, `rendering_is_deterministic_progressive_and_cancellable`), `bsdf.rs` (`never_creates_energy` proptest), `crates/craft-render-denoise` (`regression_removes_most_of_the_noise_and_keeps_edges_and_texture`), `crates/craft-render-core/src/denoise_tests.rs` (`both_filters_lower_the_error_of_a_noisy_render`), `crates/craft-render-core/src/restir_tests.rs` (`the_unbiased_mode_has_the_expected_image_of_plain_sampling`, `resampling_lowers_the_error_of_a_many_light_scene_at_equal_samples`), `crates/craft-render-gpu/src/restir_tests.rs` (`gpu_resampling_matches_the_cpu_reference`), `crates/craft-render-gpu` (`gpu_matches_the_cpu_reference_on_the_cornell_box`, `gpu_matches_the_cpu_on_layered_materials_and_textures`, `gpu_matches_the_cpu_under_a_panorama`, `gpu_matches_the_cpu_with_the_light_tree_and_by_power`, `gpu_matches_the_cpu_on_cutouts_and_normal_maps`, `gpu_fills_the_feature_images_like_the_cpu`), `crates/craft-render-guide` (`a_cell_learns_where_light_comes_from`, `recording_from_many_threads_gives_the_same_tables`), the guided tests `guiding_and_adaptive_splitting_keep_the_image_and_lower_its_noise`, `guided_rendering_is_deterministic_and_progressive`, `crates/render/src/trace.rs` (`material_layers_uvs_and_linked_maps_reach_the_render`), `apps/modelcraft-cli/src/render_cmd.rs`, `apps/modelcraft/src/material_ui.rs`, the output tests `feature_images_describe_the_first_surface`, `z_curve_pixel_order_moves_error_to_high_frequencies`, `mis_compensation_lowers_the_noise_of_image_lighting`, `apps/modelcraft-cli/src/bench_cmd.rs`, the light tests `spot_sun_and_image_lighting_match_their_formulas`, `the_light_tree_is_unbiased_and_beats_power_sampling_with_many_lights`, `sky.rs` (`the_sky_is_blue_at_noon_and_red_at_sunset`), the material tests `layers_conserve_energy_and_glass_passes_light`, `fresnel_and_thin_film_follow_optics`, `glass_is_invisible_in_a_furnace_and_absorbs_by_distance`, `cutouts_textures_and_normal_maps_change_the_picture`, `apps/modelcraft/src/render_view.rs` (two keyboard-driven kittest flows).
- UI: `apps/modelcraft/src/ui_tests.rs`, keyboard-driven kittest flows with the accessibility check on (save prompt, undo history, loop/grow selection, mirror, snapping, shortcuts dialog among them).
- Selection and mesh tools: `crates/ops/src/select.rs` (`loops_rings_and_borders`, `grow_and_shrink_faces`), `edit.rs` (`bridge_fill_and_mirror`, mirror/bridge/fill in the random-sequence proptest).
- Animation: `crates/anim/src/curve.rs` (`passes_through_every_key`, `automatic_tangents_never_overshoot`, `edits_keep_the_invariants` proptests), `crates/scene/src/anim.rs` (`every_number_of_an_object_is_an_attribute`, `frames_pose_the_scene_and_only_changed_objects_are_re_evaluated`, `hostile_animation_is_repaired`), `crates/engine/src/anim_tests.rs` (`auto_key_turns_edits_into_keys`, `animation_survives_save_and_crash_recovery`), `apps/modelcraft/src/anim_ui_tests.rs` (keying, scrubbing, Key Sheet and Curve Editor by keyboard and number).
- Simulation panel: `apps/modelcraft/src/sim_ui_tests.rs` (`add_edit_bake_and_play_a_rigid_body_by_keyboard`, `a_long_bake_shows_progress_and_escape_cancels_it`, `a_mesh_without_a_simulation_offers_to_add_one_and_nothing_selected_says_so`).
- Particles: `crates/sim/src/particles_tests.rs` (`gravity_drag_and_wind_move_a_particle_as_physics_says`, `a_fast_particle_does_not_tunnel_a_single_triangle`, `emitter_shapes_birth_where_they_should_and_leave_the_right_way`, `random_systems_stay_finite_within_their_pool` proptest), `crates/scene/src/sim.rs` (`a_particle_system_evaluates_to_instances_at_the_current_frame`), `crates/render/src/trace.rs` (`particles_and_clones_render_as_instances_of_their_source`), `crates/engine/src/sim_particle_tests.rs`.
- Cloth: `crates/sim/src/cloth_tests.rs` (`cloth_drapes_over_a_sphere_without_going_into_it`, `a_sheet_dropped_on_a_box_never_goes_into_it`, `self_collision_keeps_a_falling_layer_on_top_of_another`, `random_settings_never_blow_up` proptest), `crates/sim/src/cloth.rs` (`the_hinge_gradient_matches_finite_differences`), `crates/engine/src/sim_cloth_tests.rs`; tearing: `crates/sim/src/cloth_tests.rs` (`an_overstretched_sheet_tears_from_its_pins_and_the_torn_part_falls`), `crates/engine/src/sim_tear_tests.rs`.
- Rigid bodies: `crates/sim/src/rigid_tests.rs` (`energy_is_never_gained_and_a_bounce_keeps_only_its_share`, `a_stack_of_boxes_does_not_sink_into_itself`, `a_fast_ball_does_not_tunnel_through_a_thin_wall`, `a_hinge_to_the_world_swings_on_a_circle_and_gains_no_energy`, `random_stacks_never_produce_non_finite_points_or_sink_through_the_ground` proptest), `crates/engine/src/sim_rigid_tests.rs` (`a_baked_rigid_body_falls_lands_and_plays_back_on_the_timeline`, `a_bake_is_repeatable_survives_save_and_is_rebuilt_by_crash_recovery`).
- Simulation framework: `crates/sim/src/tests.rs` (`the_same_seed_gives_the_same_cache_and_another_seed_does_not`, `memory_and_step_counts_are_bounded`, `cancelling_at_any_frame_reports_how_far_it_got` and `random_runs_stay_within_budget_and_sample_without_panicking` proptests), `crates/scene/src/sim.rs` (`the_timeline_plays_the_cache_and_only_then`), `crates/engine/src/sim_tests.rs` (`a_baked_point_cache_plays_on_the_timeline_and_survives_undo_and_save`), `crates/formats/src/project.rs` (`a_simulation_cache_is_saved_as_a_point_cache_blob_and_comes_back`).
- Constraints and IK: `crates/anim/src/ik.rs` (`two_bone_keeps_lengths_and_reaches_when_it_can`, `chains_stay_finite_and_keep_their_bones` proptests), `crates/anim/src/expr.rs` (`any_text_parses_or_fails_cleanly` proptest), `crates/scene/src/constraint_tests.rs` (`constraints_run_in_dependency_order_whatever_their_list_order`, `cycles_are_reported_and_skipped_and_the_rest_still_runs`, `any_constraints_solve_finitely_and_repeatably` proptest), `crates/engine/src/constraint_tests.rs`, `apps/modelcraft/src/constraint_ui_tests.rs`.
- Deformer stack: `crates/anim/src/deform.rs` (`ffd_is_a_convex_combination`, `frame_shares_are_continuous_and_exact_at_the_frames` proptests), `crates/engine/src/deformer_tests.rs` (`blend_shapes_with_in_betweens_and_keyed_weights`, `lattices_clusters_and_the_order_of_the_stack`, `shapes_run_before_the_skin_and_everything_survives_a_save`), `apps/modelcraft/src/deform_ui_tests.rs`.
- Rigged glTF: `crates/craft-gltf-anim/src/tests.rs` (`a_rigged_animated_document_round_trips_exactly`, `hostile_files_are_refused_or_trimmed_never_trusted`, `corrupted_files_never_panic` proptest), `crates/engine/src/gltf_tests.rs` (`skins_shapes_and_clips_round_trip_through_glb`, `constraints_are_baked_into_the_clip_and_limits_are_said`).
- Finishing pass: `crates/engine/src/anim_tests.rs` (`layers_solo_lock_keyed_weights_and_order`, `keys_are_pasted_with_their_shape_at_an_offset_or_onto_another_object`), `apps/modelcraft/src/anim_ui_tests.rs` (`copy_paste_select_all_and_box_select_keys`, `layer_solo_lock_keyed_weight_value_zoom_and_ghosts`), `apps/modelcraft/src/rig_tools_tests.rs`.
- Rigging: `crates/anim/src/skin.rs` (`dual_quaternions_keep_the_radius_where_linear_blending_collapses`, `heat_weights_follow_the_surface_and_blend_at_the_joint`, `skinning_is_finite_and_bounded_by_the_joint_motions` proptest), `crates/anim/src/skeleton.rs`, `crates/scene/src/rig.rs` (`posing_a_joint_deforms_the_skinned_mesh_and_only_then`, `hostile_rigs_are_repaired`), `crates/engine/src/rig_tests.rs`, `apps/modelcraft/src/rig_ui_tests.rs`.
- Screenshots: [modeling with history](images/modelcraft-model.png), [sculpting 2 M triangles](images/modelcraft-sculpt.png).

## Where we mean to exceed the references

1. **One app for all three jobs**: parametric modeling with history, generators and deformers, and
   high-resolution sculpting share one scene; a sculpt layer is just another history step.
2. **Crash-proof by construction**: atomic saves plus a journal of every command (sculpt strokes
   included) that replays bit-exactly; no panics anywhere (lint-enforced).
3. **Agent and CLI control**: every action is a serializable command; the CLI, a JSON-lines channel
   and the tests drive the same engine.
4. **GPU-first with a CPU fallback**: chunked vertex uploads keep sculpting interactive at millions of
   polygons; machines without a GPU still get a wireframe view and full test coverage.
5. **Accessible 3D**: keyboard paths and screen-reader nodes for a domain where the references offer few.

## What 90 % means in hours

Summing the sizes of the rows that are not done gives about 3,425 agent hours to 100 % and about
2,760 hours to 90 % weighted parity along the ranked plan in [gaps.md](gaps.md). Reaching 90 % weighted parity needs most rows of every heavy area, including
an offline renderer, rigging, animation and simulation; no subset of modeling and sculpting alone
can get there.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-11-23 | minor | UI parity area: 46 rows comparing the screens with the reference layout, statuses checked in code; `cargo xtask parity` reports it as UI parity |
| 2026-11-18 | minor | In-app performance: multithreading partial (skinning, viewport mesh data); playback of the benchmark character measured |
| 2026-11-18 | minor | Finishing pass: joints, skinning with weight painting, Curve Editor, Key Sheet, and animation layers done; ghosts added to motion paths (partial) |
| 2026-11-18 | minor | Deformation: blend shapes with in-betweens done; lattice partial |
| 2026-11-18 | minor | IK and constraints: constraints and FK/IK blending done; IK solvers, baking constraints, expressions and driven keys partial |
| 2026-11-17 | minor | Rigging: dual-quaternion skinning done; joints, linear-blend skinning and weight tools partial |
| 2026-11-17 | minor | Animation tools: rotation cleanup done; animation layers, motion paths, point cache and turntable partial |
| 2026-11-17 | minor | Animation core: keys on any attribute, timeline, auto-key done; Curve Editor, Key Sheet and curve cleanup partial |
| 2026-11-17 | major | Full-product map: 25 areas with weights, per-row sizes, out-of-scope rows; scored by `cargo xtask parity` |
| 2026-11-17 | minor | Polish pass: snapping, loop/ring/grow, bridge, fill, mirror, rebindable shortcuts, undo history, recent files, incremental save, save prompt; 6 rows added |
| 2026-11-17 | major | First assessment with the vertical slice |
