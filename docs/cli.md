# `modelcraft-cli` and the command reference

```
modelcraft-cli commands                       # list engine commands
modelcraft-cli new scene.modelcraft
modelcraft-cli exec scene.modelcraft '{"cmd":"add_primitive","kind":"cube"}'
modelcraft-cli run scene.modelcraft script.jsonl -o out.modelcraft
modelcraft-cli info scene.modelcraft          # object tree with counts
modelcraft-cli validate model.glb             # evaluate and check every mesh
modelcraft-cli export scene.modelcraft out.glb
modelcraft-cli export-uv scene.modelcraft layout.png --size 2048   # UV layout as SVG or PNG (--udim: one file per tile)
modelcraft-cli convert in.obj out.glb
modelcraft-cli recover scene.modelcraft       # replay the crash journal and save
modelcraft-cli control [scene.modelcraft]     # JSON-lines channel on stdin/stdout
modelcraft-cli bake scene.modelcraft Cube out.mcpc --start 0 --end 48 --step 1 --world
modelcraft-cli bake scene.modelcraft Cube out.abc --world   # the same as an Alembic point cache
                                              # an object's vertices per frame (point cache)
modelcraft-cli cache-info out.mcpc            # a point cache's header and bounds
modelcraft-cli run-script scene.modelcraft tool.rhai -o out.modelcraft   # a script over a project

modelcraft-cli bench-skin --verts 100000 --joints 60 --frames 120
                                              # bind, pose and skin a procedural tube
modelcraft-cli bench --polys 1000000          # sculpt and GPU timings
modelcraft-cli bench --groups --polys 1000000 # patch, visibility, region, shell, trim and occlusion timings
modelcraft-cli render scene.modelcraft -o out.png --samples 128   # path-traced image
modelcraft-cli viewport scene.modelcraft -o view.png --width 640 --height 360 --view front --look clay
                                              # the viewport's raster picture, without a window (needs a GPU adapter)
modelcraft-cli uv scene.modelcraft            # UV islands and distortion of every mesh object
modelcraft-cli uv-bench --segments 64         # unwrap a sphere: time and distortion
modelcraft-cli uv-bench --method both --cut meridian --relax 15   # LSCM against ABF, then relax
modelcraft-cli hair-bench --strands 1000000 [--gpu]   # grow guides, interpolate hairs, draw them: time, memory, frame times
modelcraft-cli uv-pack-bench --islands 200    # pack random islands: time and utilisation
```

Commands that only read a project (`render`, `viewport`, `info`, `validate`, `uv`, `export-uv`,
`export` to another format, `bake`, `bake-maps`, `hair-export`) open it as saved and do not replay
the undo history stored in it, so a script-made project with thousands of steps (bakes included)
opens as fast as one without. Commands that can save a project (`exec`, `run`, `run-script`,
`batch-script`, `convert` and `export` to `.modelcraft`, `control`, `serve`, `mcp`, `recover`)
rebuild the history and save it again, as the app does, so the app can still undo every step.
`--no-history`, anywhere on the command line, makes them skip the replay and save without a history
(for script-built projects whose history nobody will undo).

`export` to `.usda` keeps a file reference to another USD file as a `references` arc to it (written
relative to the exported file) instead of copying what it holds, where that file is Y up in metres,
the reference converts nothing and neither does the export (`--up`, `--scale`); every other
reference is copied and named in a `warning:` line on stderr. A `.usdz` package copies everything.

`export` to `.abc` writes an Alembic archive. A scene with keys or simulations is sampled at every
frame of the playback range (each object's transform, and the points of meshes that move; their
polygons must stay the same), a still scene as one sample.
`import` of an animated `.abc` keeps the animation: points that move become a Cache simulation on
their mesh and transforms that move are keyed at every sample (only without `up`/`scale`
conversions, which would apply to the first sample alone).

## Commands

Every command is JSON with a `cmd` tag; the same values drive the app, the journal and the tests.
Object ids are numbers (`info` prints them).

| `cmd` | Fields |
|---|---|
| `add_primitive` | `kind` (cube, plane, sphere, round_cube, cylinder, cone, torus, disc, polygon, tube, capsule, pyramid, tetrahedron, octahedron, dodecahedron, icosahedron, landscape), `name?`, `parent?` |
| `add_group` | `name?` |
| `add_smooth_cage` | `input?`, `levels` (default 2) |
| `add_deformer` | `kind` (bend, twist, taper, ripple, round, shear, bulge, squash, smooth, delta_smooth, relax, displace, shrink_wrap, collide, wrap, along_spline, explode, formula), `target` |
| | An along-spline deformer is `{"kind":"along_spline","axis":"y","offset":0,"stretch":true,"roll":0}` with a spline object as its `target`: the mesh's `axis` (x, y or z of the deformer's frame) is laid along the spline's first segment from `offset` (0 to 1), fitted to its length with `stretch`, the cross-section turned by `roll` degrees. An explosion is `{"kind":"explode","strength":0.5,"distance":1,"spin":90,"gravity":0,"seed":1}`: the faces move apart from the deformer's origin; it runs after the rest of the stack and caps the copied corners at 8,000,000. |
| `add_deformer` | `kind` (bend, twist, taper, ripple, round, shear, bulge, squash, smooth, delta_smooth, relax, displace, shrink_wrap, collide, wrap, formula), `target` |
| `trace_clones` | `cloner`, `mode`: `paths` (`start`, `end`, `step?`: one spline per clone through its places over those frames, in a new group; the frame is put back) or `connect` (`closed?`: one spline through the clones now). World space; at most 256 clones, 2,000 frames and 400,000 points |
| `delete` | `ids` |
| `duplicate`, `collapse`, `bake_to_mesh`, `begin_sculpt` | `id` (`bake_to_mesh`: a generator, spline generator, array, symmetry, smooth cage or clone generator becomes a mesh of what it shows; its inputs are removed. `duplicate` copies the object and everything inside it; references among the copies point to the copies: a duplicated group holding a rigged character gets its own joints, skins bound to them and copies of its IK, constraints and driven keys, while goals or sources outside the group stay shared) |
| `rename` | `id`, `name` |
| `reparent` | `id`, `parent` (null for top level) |
| `place_in_tree` | `id`, `parent` (null for top level), `index` among the parent's children without the object (past the end: last) |
| `set_transform` | `id`, `transform` {translation, rotation [x,y,z,w], scale} |
| `set_visible` | `id`, `visible` |
| `set_material` | `id`, `material` {base_color, metallic, roughness, linked?, emission?, emission_strength?, coat?, coat_roughness?, sheen?, transmission?, ior?, displacement? {on, scale, midlevel, max_level, edge_pixels}} |
| `set_primitive` | `id`, `primitive` {kind, …parameters} |
| `set_cage_levels` | `id`, `levels` |
| `set_deformer` | `id`, `deformer` {kind, …}, `limits?` {mode: limited / unlimited / within_box, fit_to_parent, size}, `target?`, `clear_target?` |
| | A formula deformer is `{"kind":"formula","expr":"sin(y * 4 + time * 3) * 0.1","along":"normal","amount":1}`: `along` is normal, x, y, z or radial; the formula reads `x y z` (the point in the deformer's frame), `r`, `t` (height through the box, 0 to 1), `i`, `n`, `time`, `frame`. A clone modifier in formula mode is `{"mode":"formula","expr":"sin(t * tau + time * 2) * 0.5 + 0.5", …}` over `i n t x y z time`; `set_clone_modifier` sets it. Both parse their formula once per evaluation and stop (with an evaluation error) when it does not parse, reads another name, or needs more than their step cap (points or clones times formula nodes). |
| | A collision deformer is `{"kind":"collide","side":"outside","offset":0,"passes":3}`: it keeps the points on one side (outside or inside) of its target's surface, `offset` away, then relaxes the points around the dent `passes` times. A wrap deformer is `{"kind":"wrap","strength":1}`; `bind_wrap` binds it. |
| `deformer_weights` | `id`, `op`: `paint` (`center`, `radius`, `strength`, negative takes away) · `fill` (`value`) · `set` (`points`, `value`) · `invert` · `smooth` (`passes`, at most 50) · `clear`: each point's share of a deformer's move, measured on the mesh before its deformers; at most 8,000,000 points |
| `bind_wrap` | `id`: binds a wrap deformer to its target as both are now (each point keeps its place from the target surface) |
| `add_step` | `id`, `op`: {op: extrude, faces, distance, offset?, subdivisions?, variation?, seed?, caps?, individual?} · {op: extrude_edges, edges, distance, lift?} (border edges of an open mesh) · {op: inset, faces, amount} · {op: bevel, edges, width, segments? (1–16), profile? (flat, round, custom), tension?} · {op: bevel_vertices, verts, width} · {op: extrude_vertices, verts, width, distance} (each vertex pulled out into a spike) · {op: extrude_along_path, faces, path [[x, y, z]…] (mesh space, from its first point), segments?, twist? (degrees), taper? (end scale), caps?, individual?} · {op: loop_cut, edge, cuts, offset?, symmetric?, profile?} · {op: slice_plane, point, normal, faces?} · {op: cut_line, a, b, view, front_only?} (a knife line between two points, along the direction looked in) · {op: connect, verts} · {op: add_polygon, points [{at: vertex, v} / {at: position, p} / {at: edge, a, b, t}], toward?} · {op: add_quad_strip, points (in pairs, at least two pairs: each pair after the first adds a quad joined to the pair before), toward?} · {op: add_faces, faces [[{at: vertex, v} / {at: point, p}]…]} (faces of 3 or 4 corners; equal points become one vertex) · {op: place_points, verts, positions} · {op: merge, verts} · {op: weld, distance} · {op: delete_faces/delete_edges/delete_vertices, …} · {op: move_vertices, verts, translate, rotate, scale, soft? {radius, curve {points}}, symmetry? {axis (0 X, 1 Y, 2 Z), tolerance}} · {op: flip, faces} · {op: triangulate} · {op: subdivide, levels} · {op: set_patch, faces, patch} · {op: bridge, a, b} · {op: fill_hole, edge} · {op: mirror, axis (0 X, 1 Y, 2 Z), weld} · {op: even_remesh, cell} (closed meshes; even quads of about `cell` size) · {op: close_holes, max_edges?} (fills every hole with up to `max_edges` border edges, 0 for all; the fills continue the colours and get a planar UV island each) · {op: close_holes, max_edges?} (fills every hole with up to `max_edges` border edges, 0 for all; the fills continue the UVs and colours) · {op: unwrap, seams [[v, v]…], angle?, pins [{corner, uv}]…, auto_cut, margin, method (lscm, abf), from_patches?} · {op: stitch_uvs, edges, align?, scale?} · {op: relax_uvs, corners, iterations, mode (rigid, conformal)} · {op: straighten_uvs, corners, strength} · {op: group_patches, grouping: {by: angle, degrees} or {by: shells}} · {op: clean_up, distance} · {op: pack_uvs, margin, rotation (none, quarter, fit), density (keep, uniform), tiles?, texel_density?} · {op: project_uvs, projection {kind: planar/box/cylindrical/spherical/camera, from/axis/view_proj}, fit (none, uniform, stretch), faces} · {op: corner_colors, rgba} (every corner's colour as eight hex digits, RGBA8 sRGB, in corner order) · {op: trim_plane, point, normal, cap} (cuts away the side the normal points to; `cap` closes the cut) · {op: split_plane, point, normal, apart?, cap?} (keeps both sides: joined along the cut with the normal's side in new patches, or `apart` as two shells, capped with `cap`) · {op: decimate, ratio} (keeps about `ratio` of the triangles, 0..1, with UVs and patches; the result is triangles) |
| `add_step` | `id`, `op`: {op: extrude, faces, distance, offset?, subdivisions?, variation?, seed?, caps?, individual?} · {op: extrude_edges, edges, distance, lift?} (border edges of an open mesh) · {op: inset, faces, amount} · {op: bevel, edges, width, segments? (1–16), profile? (flat, round, custom), tension?} · {op: bevel_vertices, verts, width} · {op: extrude_vertices, verts, width, distance} (each vertex pulled out into a spike) · {op: extrude_along_path, faces, path [[x, y, z]…] (mesh space, from its first point), segments?, twist? (degrees), taper? (end scale), caps?, individual?} · {op: loop_cut, edge, cuts, offset?, symmetric?, profile?} · {op: slice_plane, point, normal, faces?} · {op: cut_line, a, b, view, front_only?} (a knife line between two points, along the direction looked in) · {op: connect, verts} · {op: add_polygon, points [{at: vertex, v} / {at: position, p} / {at: edge, a, b, t}], toward?} · {op: add_quad_strip, points (in pairs, at least two pairs: each pair after the first adds a quad joined to the pair before), toward?} · {op: add_faces, faces [[{at: vertex, v} / {at: point, p}]…]} (faces of 3 or 4 corners; equal points become one vertex) · {op: place_points, verts, positions} · {op: merge, verts} · {op: weld, distance} · {op: delete_faces/delete_edges/delete_vertices, …} · {op: move_vertices, verts, translate, rotate, scale, soft? {radius, curve {points}}, symmetry? {axis (0 X, 1 Y, 2 Z), tolerance}} · {op: flip, faces} · {op: triangulate} · {op: subdivide, levels} · {op: set_patch, faces, patch} · {op: bridge, a, b} · {op: fill_hole, edge} · {op: mirror, axis (0 X, 1 Y, 2 Z), weld} · {op: even_remesh, cell} (closed meshes; even quads of about `cell` size) · {op: close_holes, max_edges?} (fills every hole with up to `max_edges` border edges, 0 for all; the fills continue the colours and get a planar UV island each) · {op: close_holes, max_edges?} (fills every hole with up to `max_edges` border edges, 0 for all; the fills continue the UVs and colours) · {op: unwrap, seams [[v, v]…], angle?, pins [{corner, uv}]…, auto_cut, margin, method (lscm, abf), from_patches?} · {op: stitch_uvs, edges, align?, scale?} · {op: relax_uvs, corners, iterations, mode (rigid, conformal)} · {op: straighten_uvs, corners, strength} · {op: group_patches, grouping: {by: angle, degrees} or {by: shells}} · {op: clean_up, distance} · {op: pack_uvs, margin, rotation (none, quarter, fit), density (keep, uniform), tiles?, texel_density?} · {op: project_uvs, projection {kind: planar/box/cylindrical/spherical/camera, from/axis/view_proj}, fit (none, uniform, stretch), faces} · {op: trim_plane, point, normal, cap} (cuts away the side the normal points to; `cap` closes the cut) · {op: split_plane, point, normal, apart?, cap?} (keeps both sides: joined along the cut with the normal's side in new patches, or `apart` as two shells, capped with `cap`) · {op: decimate, ratio, keep?} (keeps about `ratio` of the triangles, 0..1, with UVs and patches; the result is triangles; free vertices move to the best place on the collapsed edge; `keep` is two hex digits a vertex, higher keeping more detail there) · {op: set_normals, mode (harden, average, area_weighted, reset), elements (vertices, edges, faces), ids?} (custom shading normals of the corners at the selection, the whole mesh when `ids` is empty) |
| `set_step` | `id`, `index`, `op` |
| `enable_step` | `id`, `index`, `enabled` |
| `remove_step` | `id`, `index` |
| `set_locked` | `ids`, `locked` (a locked object refuses edits) |
| `set_template` | `ids`, `template` (drawn, never picked) |
| `add_selection_set` | `name`, `ids` |
| `remove_selection_set` | `index` |
| `add_stamp_picture` | `name`, `side` (4 to 256), `pixels` (side × side grey values 0 to 255, rows from the top); strokes name it with `"stamp": {"kind": "picture", "id": …, "turn": …}` |
| `remove_stamp_picture` | `id` |
| `import` | `path` (.glb, .gltf, .obj, .stl, .ply, .fbx, .3mf, .usda, .usdc, .usdz, .abc), `up?` (auto, y, z), `scale?` (metres per file unit) |
| `link` | File references, `op`: `add` (`path`, a mesh file or a `.modelcraft` project; `parent?`, `up?`, `scale?`), `reload` (`ids?`, every reference without; `force?`), `proxy` (`id`, `proxy`: full, boxes, unloaded), `repath` (`id`, `path`), `make_local` (`id`) |
| `end_sculpt` | — |
| `live_bool` | Boolean parts, `op`: `set_role` (`ids`, `role`: union, subtract, intersect or null: what each object does inside a boolean; a boolean folds its parts in order from the first one that adds) · `group` (`ids`: 2 to 16 closed objects of one group go inside a new boolean that shows the result live; a part with no role adds) · `ungroup` (`id`: the boolean or a part; the parts come out where they are and the boolean goes) · `make_real` (`id`: a new mesh of the result; the boolean and its parts are kept, hidden). A sculpt session on a part writes back into the scene when each stroke ends, so the boolean re-runs then; one undo step each |
| `volume` | Volume modeling, `op`: `from_mesh` (`id`: a closed object; `voxel`: size in object units; `mode?`: sdf (signed distance, default) or fog; `band?`: voxels each side of the surface, 1 to 32, default 3; `fill?`: fog filled (default) or a shell; a new volume object in the object's place, the object hidden) · `boolean` (`a`, `b`: volumes of one kind; `blend`: union, subtract, intersect; `smooth?`: join radius for signed distances; a new volume on `a`'s voxels, both hidden) · `smooth` (`id`, `filter?`: gaussian or mean, `iterations?`: 1 to 32) · `offset` (`id`: a signed distance; `distance`: out, negative erodes, less than the band less half a voxel; the band narrows by it) · `noise` (`id`, `amplitude`, `frequency?`, `octaves?`, `seed?`: fractal noise added to a distance or scaling fog) · `to_mesh` (`id`, `iso?`, `adaptivity?` 0 to 1: a new mesh of the surface, the volume hidden) · `set` (`id`, `iso?`, `density?`, `color?`, `adaptivity?`, `anisotropy?`, `detail?`: `{amount, size, octaves, roughness, sharpness, swirl, stretch, seed}`, folds finer than the voxels carved into fog as it renders, `voxel?`: resamples, `mode?`: converts). A volume covers at most 16.7 million voxels (in blocks of 8 × 8 × 8); a larger request is refused with a reason. One undo step each |
| `sculpt_stroke` | `id`, `stroke` {brush {kind, radius, strength, falloff, stamp, invert, symmetry {x,y,z}, hardness? (0..1), stroke? ({mode: spaced, dots, spray {scatter}, trail {leash}, drag}), spacing? (brush radii), live_detail? (edge length: split the triangles under the brush down to it), live_collapse? (true: with live_detail, also collapse edges shorter than 0.4 of it and flip edges towards even valences; strokes without it never collapse)}, dabs [{center, view_dir, pressure, grab_delta, scale?}]}. Kinds: draw, clay, smooth, inflate, grab, pinch, flatten, crease, mask, pull, plateau, trim, fill, polish, buildup, surface_grab, gouge, slide, bulge, rotate, elastic_move, scrape. `symmetry` also takes radial (copies around an axis, 2 to 64) and radial_axis (0 X, 1 Y, 2 Z). Stamps: {kind: none, noise {scale}, rings {count}, square, image {alpha: dots, scales, cracks, weave, pores, star, stripes, hex; turn}} |
| `sculpt_mask` | `id`, `op`: clear, fill, invert, blur, sharpen, grow, shrink, hollows, ridges, occlusion, {patch: {triangle}} |
| `sculpt_groups` | `id`, `op`: {by_normal: {angle}} (degrees) · by_uv_island · by_part · from_mask. Makes patches on the mesh being sculpted |
| `sculpt_visibility` | `id`, `op`: show_all · invert · hide_masked · hide_unmasked · {hide_patch: {triangle}} · {show_patch: {triangle}} · {isolate: {triangle}}. Hidden faces stay in the mesh; picking and brushes skip them |
| `sculpt_region` | `id`, `region` {view_proj (16 numbers, column-major, object space to clip space), points [[x, y]…] (3 to 4096 corners, each −1..1, y up), front_only?, eye? (object space)}, `action`: mask, unmask, hide, isolate |
| `sculpt_clip` | `id`, `point`, `normal` (object space): what lies on the normal's side moves onto the plane, as far as the mask allows |
| `sculpt_extract` | `id`, `thickness`: a new object from the fully masked faces, as a closed shell |
| `quad_remesh` | `id`, `target_faces?` (2000, at most 50,000; 0 uses `edge_length`), `edge_length?`, `crease_angle?` (35 degrees; 180 for none), `guides?` (edge numbers the edge loops follow), `symmetry?` (mirror-symmetric across X = 0), `density?` (`{source: mask \| vertex_color \| weights, weights? (one per vertex of the evaluated mesh, 0..1), strength? (0..1, 1), invert?, range? (1..4, 2)}`: where the value is 1 the edges are `range^-strength` times the base length, where it is 0 `range^strength` times; a missing mask or colours, or weights of the wrong count, are refused; values that are not numbers count as 0), `guide_splines?` (spline object ids, at most 64: their curves, projected onto the surface within two edge lengths, become edge loops): a new mesh object of quads rebuilt from the evaluated surface; the source stays. Example: `{"cmd":"quad_remesh","id":1,"target_faces":1500,"density":{"source":"mask","range":3},"guide_splines":[4]}` |
| `sculpt_project` | `id`, `source` (another object), `reach?` (how far a vertex may move, in the sculpted object's units; a tenth of its size when left out): the mesh being sculpted moves onto the source's surface, as far as the mask allows |
| `boolean_faces` | `id` (the mesh to change), `faces` (selected face ids), `mode` (`union`, `difference` (default), `intersect`, `slice`: both sides as separate shells), `caps?` (default true: close the cut with the cutting faces), `cutter?` (another object, where it is in the world; without it the selected faces act on the rest of the mesh). An open cutter stands for the side its normals point to; an open target is trimmed and keeps its open edges. Stored as a `boolean_faces` history step, one undo step; a boolean that cannot be made (a sheet that does not reach across, a result with holes, a union with an open sheet) is refused and adds nothing. The outcome's `edges` are the new edges along the cut |
| `extrude_along_spline` | `id` (a mesh), `faces`, `spline` (a spline object), `segments?` (8, up to 256), `twist?` (degrees), `taper?` (end scale, 1), `caps?`, `individual?`. The spline's first curve as placed in the scene is taken into the mesh's space, its start goes on the centre of the faces, and it is stored on an `extrude_along_path` history step (so the step replays without the spline), one undo step |
| `transfer_attributes` | `id` (the mesh to change), `source` (another mesh), `positions?`, `normals?`, `sample?` (`closest`: the closest point of the source's surface in world space, the default; `order`: point by point and corner by corner, same topology), `max_distance?` (world units; points further keep their values). Stored as `set_positions` and `set_corner_normals` history steps, one undo step |
| `sculpt_deform` | `id`, `deformer` (`{"kind": "bend", "angle": 45}`; also `twist {angle}`, `taper {amount}`, `shear {x, z}`, `bulge {amount}`, `squash {amount}`), `axis?` ([x, y, z], the object's Y when left out), `center?` (the middle of the mesh when left out): deforms the mesh being sculpted, as far as the mask allows, over the box that fits it; one undo step |
| `sculpt_insert` | `id`, `part` (`"sphere"`, `"cube"`, `"cylinder"`, `"torus"`, `"ring"`, or `{"object": id}` for a copy of a mesh object, brought to a box of side 1), `place` `{point, normal, size, turn?, lift?}` (object space; the part's +Y follows the normal, `turn` in degrees about it, `lift` in sizes above the surface; the size is capped at ten times the object), `symmetry?` (as a brush's): new shells in a new patch, one undo step |
| `sculpt_tube` | `id`, `tube` `{points [[x,y,z]…] (up to 4096, object space), pressure? (one per point, 0..1), radius, segments? (3 to 64, 12), caps? (true)}`, `symmetry?`: a tube along the smoothed stroke as a new shell in a new patch, one undo step |
| `sculpt_detail` | `id`, `op`: up, down (one detail level; the sculpted detail is kept as a displacement per level), flatten (keep the level shown as the mesh being sculpted and drop the others, so live detail can work), reconstruct (a dense quad mesh that came from subdividing becomes the top level over the lower levels found under it; refused, with the number of quads that do not fit, when it is no subdivision) |
| `sculpt_topo_pairs` | `id`, `edge?` ([a, b], two vertex ids of an edge on the mirror line or across it), `axis?` (0 X, 1 Y, 2 Z; without an edge an edge on that plane through the origin is searched): finds each vertex's mirror partner from the mesh's connectivity; changes nothing, and fails with the count of unmatched vertices when the topology is not symmetric. Strokes then name the seed in `brush.symmetry.topo` (`{"a", "b", "across"?}`) |
| `sculpt_morph` | `id`, `op`: `store` (keep the current shape as the morph target) · `clear` · `switch` (swap the shape and the target); the `restore` brush brings the surface back to the target |
| `sculpt_shape` | `id`, `op`: {add: {name?}} · {remove: {index}} · {merge: {index}} · {strength: {index, strength −1..1}} · {select: {index or null}} · {rename: {index, name}} |
| `add_mesh` | `positions` [[x,y,z]…], `faces` [[i,j,k…]…], `name?`, `parent?` (a mesh from raw geometry; faces that do not fit are dropped with a warning) |
| `set_positions` | `id`, `positions` [[x,y,z]…] (objects that store their own mesh; one per vertex) |
| `batch` | `commands` [{cmd…}…], `label?` (scene commands as one undo step, all or none) |
| `undo`, `redo` | — |

### Simulation

One command, `sim`, with the operation in `op`: `{"cmd":"sim","op":"attach_cache","mesh":3,"path":"fall.mcpc"}`.
A simulation object sits under the mesh it drives and plays the points of its cache for the scene's
current frame (linear between frames; the first or last frame holds outside the cache).
`attach_cache` reads a `.mcpc` file whose point count is the mesh's vertex count, so any tool that
writes the format (or `modelcraft-cli bake`) can drive a mesh. `set` changes `start_frame`,
`end_frame`, `fps`, `substeps` (1 to 64), `seed` and `max_cache_mib`; `clear_cache` throws a baked
cache away.

`add` gives a mesh a simulation (`rigid_active` falls and collides, `rigid_passive` is a collider
that follows its keyed animation); `set_kind` replaces its settings; `bake` simulates from the start
frame to the end frame and caches every frame, in one undo step; `bake_all` bakes every simulation
of the scene in scene order (the rigid world once; force objects and caches read from files are
skipped), in one undo step, naming the simulation if one fails. A rigid body's settings (`kind`
with `type: "rigid"`): `role`, `shape` (auto, box, sphere, hull, mesh; a mesh shape is for
colliders), `mass` (kg), `friction`, `bounciness`, `linear_damping`, `angular_damping`,
`velocity` and `spin` at the start, `can_sleep`, `gravity` and `ground` (a floor at that height),
and `joints`: `{kind: fixed|hinge|point, other: <mesh object id, or none for the world>, anchor:
[x,y,z] (world, at the start frame), axis, limit: [min, max] degrees}`. All rigid bodies of a
scene are one world: baking any of them bakes every one, with the timing, seed, gravity and ground
of the one you baked. The same scene and seed give the same cache bit for bit. A body's own
animation is ignored while it is simulated; a collider's keys move it and push the bodies on it.
Each cache is stored in its mesh's own space under the object's own transform, so the object does
not move: the mesh does.

`cloth` (`add` with `kind: "cloth"`) simulates the mesh as a cloth with extended position-based
dynamics. Its settings (`kind` with `type: "cloth"`): `mass` (kg), `stretch`, `shear`, `bend`
(0 to 1; 1 is inextensible for stretch), `damping`, `thickness` (the radius of a vertex in
collisions, metres), `friction`, `iterations` per substep, `gravity`, `wind` (`direction`,
`strength` in metres per second, `turbulence` 0 to 1, `scale` and `speed` of the gusts, seeded by
the simulation's `seed`), `collide` (with other visible meshes, or only the ids in `collide_with`),
`self_collision`, and the pins: `pinned` (vertex indices; `sim pin_vertices` adds or releases
some), `pin_mask` (also hold the vertices whose sculpt mask is above one half) and `pin_follow`
(a mesh or group id: the pins move as that object does), and `tear` (0 is off; otherwise an
edge stretched past that many times its rest length, 1.05 to 100, tears and the faces on both sides
of it are removed; the torn faces are baked beside the points; soft bodies do not tear), and
`push` (with `collide` on and an active rigid body in the scene: the cloth bakes together with the
rigid world and its weight and knocks move the active bodies it touches; `bake` on the cloth or on
any body bakes them all, and changing either makes both stale). Colliders are read from the scene at every
frame, so moving objects, deformed meshes and baked rigid bodies all work; without `push` a cloth
does not push its colliders back. Without `push` a cloth is baked on its own (`bake` on it), and a cloth baked earlier is a
collider for the next. Edits to the colliders do not mark a cloth's cache stale.

A cloth or soft body can be grabbed: `sim grab` (`id`, `grab`) adds a hand on it that every later
bake replays. `grab` has `vertices` (held at full strength), `radius` (vertices that close to a held
one, where they are when the grab takes hold, are pulled part of the way and held less firmly; 0 to
100 m, default 0), `start` (the frame it takes hold at), `path` (one `[x, y, z]` offset per frame
from `start`, from where the held vertices were then; at most 10 000) and `hold` (after the path,
keep them at its last offset; otherwise let go). What a grab holds moves at most 50 m/s, however
fast the path goes. A cloth holds at most 256 grabs, stored in its `grabs`; `sim clear_grabs`
(`id`) removes them all. In the app, Grab Cloth records a drag on the cloth as a grab (one offset
per frame while the timeline plays; otherwise spread over 12 frames), Shift at release holds it,
and Move Cloth Vertices does the same for the selected vertices from typed numbers; both bake the
cloth again.

Pins can also be soft: `pin_weights` holds a weight per vertex (0 free to 1 as firm as a pin;
vertices past the end are free), and each step pulls a weighted vertex that far toward where a pin
would hold it. `sim pin_weights` (`id`, `vertices`, `weight`) sets the weight of listed vertices;
`sim paint_pins` (`id`, `center` in the mesh's own space, `radius`, `value`, `strength`) is one brush
dab that moves the weights of the rest-shape vertices within `radius` toward `value`, less toward
the edge (the app's Paint Pin Weights sends a stroke as one batch of dabs, one undo step);
`sim pin_masked` (`id`, `pin`, default true) pins or releases the vertices whose sculpt mask is above
one half.

`particles` (`add` with `kind: "particles"`, under the emitter object) is a particle system shown as
instances. Its settings (`kind` with `type: "particles"`): `emitter` (`point` at the object's
origin, `surface` of the parent mesh, `volume` inside it), `rate` per second and `burst` at the start
frame, `lifetime` and `speed` with their `_variation`, `direction` (`normal`, `fixed` with
`fixed_direction`, `random`) and a `spread` cone in degrees, `inherit` (the emitter's own speed),
`gravity`, `drag` (against the air, or the `wind` with its `turbulence`), a `noise_*` acceleration
field, `attractors` (`attract` or `vortex`, `position`, `strength`, `radius`, `axis`), `collide`
with `bounciness` and `friction` (against every other visible mesh, or `collide_with`),
`capacity` (the slots of the pool: the most alive at once), and the drawn `size` with
`size_variation`. A pool slot is one point of the cache and a dead slot is stored as NaN. The cache is
in world space, so moving the system's own object does not move the particles. The system shows its
pool as instances of the first mesh inside it, or of a small sphere; the system object's own
material colours them. The viewport and the path-traced render draw the instances; up to 10,000
are drawn at once.

Smoke, fire and liquids have an `engine` in their settings: `"classic"` (the default, on the CPU)
or `"gpu"`. `set_kind` with `"engine": "gpu"` bakes a smoke or fire on the GPU gas solver and a
liquid on the GPU liquid solver; the cache, its file and what plays it are the same. A bake with
`"gpu"` on a machine without a graphics adapter is refused with a message that says so. The GPU
liquid fills a mesh (`pour` is refused) and reads its colliders where they are at the start frame.

Smoke with `"engine": "gpu"` can take a `plume`, for large clouds described in metres, seconds and
kelvin instead of the relative settings above: the box (`low`, `high`), what the source gives off
(`smoke`, `temperature` above the air, `velocity`, `push` outwards, `expansion` per second,
`flicker`, for `emit_seconds`), and how the gas moves (`buoyancy`, `weight`, `vorticity`,
`turbulence` with its `turbulence_size`, `turbulence_rate`, `turbulence_octaves` and
`turbulence_gain`, `smoke_fade`, `cooling`, `wind`, `wind_drag`, `still_air`). The smoke starts in
the source mesh's own shape, and `resolution` may go up to 512 cells along the longest side and 32
million in all. Two more settings work for any smoke: `keep_from` keeps only the frames from that
one on, so a still of a big cloud needs no cache of the whole way there, and `smoke_absorption` (0.15
by default) is the light white smoke still absorbs, as a share of what it scatters. `detail` carves folds
finer than the cells as it renders, with the same fields as a fog volume's; they stay in place while
the smoke moves through them, so use it for stills and slow smoke.

A plume burns when it has a `fire` (`fuel` per second, `ignition` and `hottest` in kelvin,
`burn_rate`, `heat`, `radiation` in kelvin per second, `expansion`, `soot`, `soot_glow`,
`burn_glow`). `thrown_from: [x, y, z]` throws the gas straight away from that point instead of all
along `velocity`, so a source of several pieces is a fan of jets (one solid piece does not fan).
`keep_motion` caches the gas's velocity for
`--motion-blur`, at twice the cache size. `lights` on the smoke settings samples a flame's glow as
light on the scene around it (on for new fires; off in files saved before it existed).

A long run on the GPU solver can be baked a stretch at a time, so its cache never has to hold every
frame. Set the environment variable `MODELCRAFT_SIM_STATE_DIR` to a folder: each bake leaves the gas
it ended with there, and a bake of the same simulation whose `keep_from` lies past that frame goes on
from it instead of starting over. The frames are the same as from one long run. The files are the
size of the grid (up to about a gigabyte) and are not removed; delete them when the run is done.

`modelcraft-cli commands` lists the operations as `sim op=…`, and `modelcraft-cli sim-bench rigid`,
`sim-bench cloth` and `sim-bench particles` measure a bake.

### Splines

One command, `spline`, with the operation in `op`: `{"cmd":"spline","op":"add","kind":"circle"}`.
A spline is an object that has no surface: it is drawn as a curve, and the generators below take
splines as children. `add` makes one: `kind` is `circle`, `rectangle`, `star`, `n_side`, `arc` or
`helix` (a primitive whose numbers `set_primitive` changes: `{"kind":"star","points":5,"inner":0.45,"outer":1,"plane":"xy"}`;
`plane` is `xy`, `yz` or `zx`, the axis the shape faces), or `empty` (a curve with no points, to
draw into). `set_tessellation` sets how many points the curve gets between its knots: `{"mode":"fixed","steps":8}`,
`{"mode":"uniform","length":0.1}` or `{"mode":"adaptive","tolerance":0.01,"angle_deg":12}`.
`make_editable` turns a primitive into points and handles; `set_curve` replaces the curve
(`spline.segments[]`, each with `kind` linear, bezier or b_spline, `closed` and `knots[]` of
`{pos, tan_in, tan_out, mode}`; handles are offsets from `pos`, `mode` is free, aligned, mirrored
or auto).

`edit` changes the points with one `edit` object (an undo step each; a primitive becomes editable
first): `{"cmd":"spline","op":"edit","id":3,"edit":{"edit":"append","segment":0,"knot":{"pos":[1,0,0]}}}`.
The edits are `append` (a point at the end of a segment; `segment` equal to the number of segments
starts a new one; `kind?`), `move_knots` (`moves [{at:{segment,knot}, pos}]`), `translate`
(`knots`, `by`), `set_handle` (`at`, `side` in or out, `offset`), `set_mode`, `set_kind`,
`set_closed`, `insert` (`segment`, `u`: one unit per piece of curve; the shape is kept), `remove`
(`knots`; a segment left empty goes), `add_segment` and `remove_segment`. A failed edit changes
nothing. A spline may have 1,024 segments and 100,000 points, and a curve is cut into at most
1,000,000 points when it is tessellated; numbers that are not finite are refused.

Corner and shape operations are edits too: `reverse` (`segment`) runs a curve the other way (a
closed curve keeps its first point first); `chamfer` (`knots`, `distance`) and `fillet` (`knots`,
`radius`) cut the corners at those points with a straight edge or a tangent arc, limited to half
of the shorter edge (only corners between straight edges are cut; an error says why when none
could be); `to_polygon` (`tess`) turns every curve into a polyline of the points the tessellation
gives; `set_closed` with `closed: true` joins a last point that lies on the first. `to_mesh`
(`id`) makes a mesh object with a flat face that fills the closed curves of a spline (a closed
curve inside another is a hole; open curves are left out).

`add_generator` makes a generator (`kind`: `extrude`, `revolve`, `loft` or `sweep`) that shows a
surface built from the splines inside it; `inputs` lists spline objects to move inside it (with
none, it starts with example splines). **Extrude** and **revolve** use every spline inside (a
closed spline inside another is a hole); **loft** blends through the splines in order (all closed
or all open); **sweep** moves the first spline (the profile: its origin rides the path) along the
second (the path) without twisting it. `set_generator` changes the options, which are different for
each kind: extrude `{distance, axis (auto, x, y, z), steps, cap_start, cap_end, bevel}`, revolve
`{angle (degrees, 360 is a full turn), steps, axis, caps}`, loft `{steps (between curves), smooth,
caps, points (0: the most any curve has)}`, sweep `{end_scale, twist, roll (degrees), caps}`.
The surface follows the splines: moving a point of a child re-evaluates the generator, and a
generator can sit inside an array, a symmetry or a smooth cage. Faces point outwards however the
splines were drawn, with UVs, and closed curves get caps (holes and concave outlines included).
A request that would build more than 2,000,000 faces, or a cap of more than 30,000 points, is an
error before anything is built. The exported mesh of a scene holds the generator's surface.

`bevel` (optional; extrude, and the text generator's `bevel`) cuts the edges of the caps:
`{"width": 0.05, "segments": 3, "shape": "chamfer" | "round", "ends": "both" | "start" | "end"}`
(for text, `start` is the back and `end` the front). A width of 0, the default, is no bevel and
builds exactly what a project without the field built. The outline is offset into the solid ring
by ring (holes grow), so the bevel is quads and the cap is filled at the innermost ring. The width
is limited three ways, and a note says when it was narrowed or left out: to 45 % of the depth per
bevelled end (90 % with one end), to 80 % of the inset at which an edge of the outline would shrink
to nothing, and halved until no ring crosses itself or another (a hole and its outline across a thin
stroke). Segments run from 1 to 64. A chamfer's rims are hard edges; a round bevel carries custom
normals, tangent to the side and the cap, so smooth shading shows no crease.

A **text** generator (`add_generator` with `kind` `text`) uses the same fonts in `modelcraft-cli`
as in the app: egui's bundled faces (`Ubuntu-Light`, the default, `Hack`, `egui-icons`) and the
craft-fonts faces the build embedded (`CRAFT_FONTS_DIR`), under the names the app's font picker
shows.

`modelcraft-cli commands` lists the operations as `spline op=…`.

### Animation

One command, `anim`, with the operation in `op`: `{"cmd":"anim","op":"set_key",…}`.
Key operations work in the active layer.
Time is in frames. A key is named by its object, attribute path and frame: `{id, path, frame}`.
Attribute paths: `translate.x|y|z`, `rotate.x|y|z` (XYZ Euler degrees), `scale.x|y|z`, `visible`,
`material.metallic`, `material.roughness`, `material.base_color.0`…`3`, `primitive.<parameter>`,
`step.<step id>.<parameter>`, `step.<step id>.enabled`, and for the other kinds the saved field
names (`levels`, `deformer.angle`, …). Whole-number attributes round; switches flip at 0.5.

| `op` | Fields |
|---|---|
| `set_key` | `id`, `path`, `frame?` (current frame), `value?` (current value) |
| `key_transform` | `ids`, `frame?`, `translate?`, `rotate?`, `scale?` (all true by default) |
| `remove_keys` | `keys` |
| `move_keys` | `keys`, `frames`, `value` |
| `scale_keys` | `keys`, `pivot` (frame), `time` (factor), `value_pivot`, `value` (factor) |
| `edit_key` | `id`, `path`, `frame`, then any of `value`, `interp` (stepped, linear, bezier), `tangent` (auto, flat, free, broken), `in_slope`, `out_slope` (value per frame), `in_weight`, `out_weight` (0..1 of the segment) |
| `set_key_shape` | `keys`, `interp?`, `tangent?` |
| `set_extrapolation` | `id`, `path`, `pre?`, `post?` (hold, linear, cycle, cycle_offset, ping_pong) |
| `remove_track` | `id`, `path?` (every curve of the object without it) |
| `bake_track` | `id`, `path`, `start?`, `end?` (the playback range), `step` (default 1) |
| `simplify_track` | `id`, `path`, `tolerance` |
| `euler_filter` | `ids`: rewrite keyed rotations as the equal angles nearest to the key before |
| `turntable` | `ids`, `axis` (x, y, z; default y), `turns` (default 1), `start?`, `end?`; replaces the rotation curves |
| `add_layer` | `name?`, `mode?` (add, override); the new layer becomes active |
| `remove_layer`, `set_active_layer` | `layer` (0 is the base layer) |
| `set_layer` | `layer`, `name?`, `weight?` (0..1), `mute?`, `mode?`, `solo?` (only solo layers play over the base), `lock?` (its keys cannot be changed) |
| `key_layer_weight` | `layer`, `frame?`, `value?` (its weight there without it), `clear?` (remove its weight keys): the layer's weight over time |
| `move_layer` | `layer`, `delta` (1 up, −1 down) |
| `paste_keys` | `keys`: `[{id, path, key: {t, v, interp?, tangent?, …}}]`, `offset?` (frames), `to?` (another object; attributes it lacks are skipped) |
| `set_attr` | `id`, `path`, `value`: set any numeric attribute without keying it |
| `set_path_point` | `id`, `frame`, `position` (`[x, y, z]` in world space): key the position on `frame` so the object's origin is there then, through animated parents and its pivot |
| `make_clip` | `name`, `ids`, `start?`, `end?` (the span of their keys), `keep_keys?`: lift the objects' base curves into a motion clip; without `keep_keys` a strip of it takes their place |
| `add_strip` | `clip`, `start?` (the current frame), `speed?`, `cycles?` |
| `set_strip` | `index`, `start?`, `speed?` (0.01 … 100), `cycles?` (0 … 1000), `weight?` (0 … 1), `blend_in?`, `blend_out?` (frames), `mute?` |
| `remove_strip` | `index` |
| `remove_clip` | `clip`: the clip and every strip of it |
| `add_shot` | `camera`, `name?`, `start?` (after the last shot, else the playback start), `end?` (47 frames on): a camera-sequencer shot; renders look through it over its frames |
| `set_shot` | `index`, `name?`, `camera?`, `start?`, `end?` |
| `remove_shot` | `index` |
| `flatten_layers` | `step` (default 1): bake every layer into the base curves |
| `set_time` | `frame` (poses the scene; not an undo step) |
| `set_time_range` | `start?`, `end?`, `fps?` |
| `set_auto_key` | `on` |
| `set_sound` | `path?` (a sound file to link; needed when there is none), `start?` (the scene frame its first sample plays at), `gain?` (0–2), `mute?` |
| `remove_sound` | — |
| `set_preview_range` | `start?`, `end?` (the In and Out frames playback keeps to; the other end stays or is the scene's range; neither clears it) |
| `add_marker` | `frame?` (the current frame when left out), `name?` (at most 200 characters), `color?` (0–7); a scene holds at most 4,096 markers |
| `edit_marker` | `id`, `frame?`, `name?`, `color?` |
| `remove_marker` | `id` |
| `snap_keys` | `keys` (as `move_keys`): each to the nearest whole frame |

```
$ printf '%s\n' '{"cmd":"add_primitive","kind":"cube"}' \
    '{"cmd":"anim","op":"set_key","id":1,"path":"translate.x","frame":0,"value":0}' \
    '{"cmd":"anim","op":"set_key","id":1,"path":"translate.x","frame":24,"value":6}' \
    '{"cmd":"anim","op":"set_time","frame":12}' | modelcraft-cli control
```

## Scripts

```
modelcraft-cli run-script <project|new> <script.rhai> [-o <out>] [options]
modelcraft-cli run-script <project|new> -e '<script text>' [options]
modelcraft-cli batch-script <script.rhai> <file>... --out-dir DIR [--format modelcraft|glb|obj|stl] [options]
```

`run-script` runs a [Rhai script](scripting.md) over a project (or an empty scene) and saves like
`run` does. `batch-script` runs one script over many files (projects or any importable model),
saves each result in `--out-dir` (named after the input; a second input with the same file name gets `_2`, `_3`, ... instead of overwriting the first), prints one line per file and exits with status 1 if any file
failed (`--stop-on-error` stops at the first). Scripts have no file access unless it is granted:
they may read the script's folder and the project's folder, and write nowhere (`batch-script`
lets them write in `--out-dir`).

| Option | Meaning |
|---|---|
| `--arg NAME=VALUE` | An argument the script reads with `arg("NAME", default)` or `args()` (repeatable; values read as true/false, whole numbers, numbers or text) |
| `--allow-read DIR`, `--allow-write DIR` | More folders the script may read or write (repeatable) |
| `--library DIR` | The folder `import "lib/name" as m;` reads [libraries](scripting.md#libraries) from (default: the script's own folder; none for `-e`) |
| `--time-limit SECS`, `--max-ops N` | The limits of one run (defaults 10 s, 10,000,000 operations) |
| `--json` | `run-script` prints one JSON object on stdout: `ok`, `value`, `output` (kind, text, line), `commands`, `operations`, `seconds`, `error` (file, line, column, message) |
| `--no-save` | Run and report, write nothing |

Errors print as `file:line:column: message` and give a non-zero exit status. Commands the script
ran before an error stay applied in memory but nothing is saved.

### Texture paint

One command, `texture_paint`, with the operation in `op`:
`{"cmd":"texture_paint","op":"setup","id":3,"size":2048}`. Every operation is one undo step; a stroke
paints the same texels from the window, a script or the journal. Channels are `base_color`,
`roughness`, `metallic`, `height` and `emission`; values are linear (colour as red, green, blue;
the other channels in the first number).

| `op` | Fields |
|---|---|
| `setup` | `id`, `size?` (16 to 8192, default 1024): texture paint with one empty base-colour layer; the mesh needs UVs |
| `remove` | `id` |
| `add_layer` | `id`, `channel`, `name?` (at most 64 layers per channel) |
| `delete_layer` | `id`, `channel`, `layer` |
| `move_layer` | `id`, `channel`, `layer`, `to` (0 is the bottom) |
| `set_layer` | `id`, `channel`, `layer`, `name?`, `opacity?`, `blend?` (`normal`, `multiply`, `add`, `overlay`), `visible?` |
| `fill` | `id`, `channel`, `layer`, `value` |
| `clear` | `id`, `channel`, `layer` |
| `set_bump` | `id`, `bump` (0 to 100) |
| `stroke` | `id`, `channel`, `layer`, `points` (on the surface, in the object's space), `normals?`, `pressure?`, `radius`, `strength`, `falloff?`, `value`, `erase?` |
| `add_image` | `name`, `width`, `height`, `rgba` (`width × height` RGBA pixels, eight bits, sRGB, rows from the top, as one base64 string): a picture to project, at most 4096 pixels on a side and 2048 × 2048 pixels in all, 32 per document; its id is a hash of the pixels (the app shows it) |
| `remove_image` | `image` (the id) |
| `project` | `id`, `channel`, `layer`, `projection`, `strength?` (0 to 1, default 1), `value?` (the stencil modes' colour, default white): lays the picture onto every texel of the layer that faces the view and lies under it |
| `project_stroke` | `id`, `channel`, `layer`, `projection`, then the `stroke` fields without `erase`: a stroke that paints the picture's colour, or `value` through it as a stencil |

A `projection` is `{"image": <id>, "clip": [16 numbers], "viewport": [w, h], "overlay": {"center": [x, y], "scale": s, "rotation": degrees}, "mode": "image" | "stencil" | "inverted_stencil", "occlude": bool}`.
`clip` takes the object's space to clip space (projection × view × the object's world matrix,
column-major); after the perspective divide x and y run from −1 to 1 across the viewport, y up.
The overlay places the picture's centre in viewport units from the top-left corner (y down), at
`scale` units per pixel, turned clockwise by `rotation`. Triangles facing away from the view are
skipped; `occlude` also skips points hidden behind the object's own surface (a depth buffer of at
most 1024 pixels a side, so it is approximate near silhouettes). The picture is sampled bilinearly;
colour channels take its colour, the others its brightness. Because the command carries the view,
it paints the same texels from the window, a script or the journal.

### Hair

One command, `hair`, with the operation in `op`: `{"cmd":"hair","op":"add","mesh":3}`. Hair is an
object under the mesh it grows from. Every operation is one undo step; strokes, numeric brush
applications and map edits give the same result from the window, a script or the journal.

| `op` | Fields |
|---|---|
| `add` | `mesh`, `grow?` (`amount` {`Count`: n} or {`PerUnitArea`: d}, `length`, `length_jitter`, `points_per_strand`, `seed`, `lean`, `lean_toward`, `bend`), `interp?` (`amount`, `blend` (`Barycentric` or {`Nearest`: {`k`}}), `points_per_strand?`, `length_jitter`, `clump`, `frizz`, `width`), `name?`; without them: 1,000 guides a tenth of the mesh's diagonal long and 20,000 hairs |
| `remove` | `id` |
| `import_curves` | `mesh`, `path` (a `.usda` or `.usdz` groom), `points?` (per guide, 2 to 64, default 16), `max_distance?` (default a twentieth of the mesh's size), `name?`: new hair whose guides are the file's `BasisCurves` (linear, or cubic Bézier, B-spline or Catmull–Rom, sampled), placed by their transforms and the stage's up axis and units, resampled by arc length and rooted at the nearest point of the mesh; curves whose root is farther than `max_distance` are left out and counted in a warning; constant, per-curve or per-point `widths` set the hair's root and tip width |
| `regrow` | `id`, `grow?`: grow the guides again, following the density map; grooming is lost |
| `set_render` | `id`, `interp` |
| `stroke` | `id`, `stroke`: `brush` {`kind` (comb, cut, length, puff, smooth, clump, frizz), `radius`, `strength`, `falloff`, `invert`, `cut_length`, `frequency`, `seed`}, `symmetry` {`x`, `y`, `z`}, `dabs` [{`center`, `normal`, `delta`, `pressure`}] in the emitter's space |
| `apply` | `id`, `brush`, `symmetry?`, `center?` [x, y, z], `direction?` [x, y, z]: one dab, over the whole groom when `center` is left out; `direction` is the comb movement |
| `edit_guides` | `id`, `guides` [n, …] (guide numbers from 0, at most 1,000,000), `edit`: {`type`: `bend`, `offset` [x, y, z]} moves each point by the offset times how far along the strand it is (the tip by all of it), {`type`: `length`, `factor`} (0.01 to 100) scales about the root, {`type`: `straighten`} lays the points on the root-to-tip line keeping the length; roots stay, the bake is cleared, a number past the end changes nothing |
| `map` | `id`, `map` (mask, density), `edit`: `fill` + `value` · `invert` · `clear` · `paint` + `center`, `radius`, `value`, `strength`, `falloff` |
| `set_dynamics` | `id`, `dynamics?` (`gravity`, `wind` in world units per second squared, `damping`, `stiffness`, `iterations`, `collide`, `clearance`), `timing?` (`start_frame`, `end_frame`, `fps`, `substeps`), `seed?`; throws a bake away |
| `bake` | `id`: simulate the guides over the frames (Verlet, length constraints, emitter collision) and cache them; the timeline, the viewport, renders and exports play the cache |
| `clear_bake` | `id` |

`modelcraft-cli render` and the Render View include hair: the object's base colour is the hair colour
and its roughness the fibre roughness (CPU path tracer only; the GPU one declines hair).

A bake is derived data: it is not saved in the project (the settings and seed are, so baking again gives
the same bytes) and it is dropped when the guides or the settings change. Hair exports from the command
line: `modelcraft-cli hair-export scene.modelcraft Hair out.glb [--strands N] [--guides] [--emitter]` writes
glTF lines (one `LINES` primitive; the point width as the `_WIDTH` vertex attribute; `extras.modelcraft` holds
the strand and point counts) and `hair-export … out.mcpc` the guides as a point cache (every baked frame, or
one frame without a bake), in world space unless `--emitter` is given.

The mask (1 where brushes act fully, 0 where they never touch a guide) and the density (where
`regrow` puts guides) are values on the emitter's vertices. Limits (checked before allocating):
200,000 guides, 5,000,000 hairs, 64 points per strand and 40 million points per operation, 50,000
dabs per stroke.

```
modelcraft-cli macro-script <commands.jsonl|project.journal> [--name NAME] [-o <out.rhai>]
```

`macro-script` writes a [recorded macro](scripting.md#recorded-macros) script from one JSON command
per line (as `run` reads them) or from a crash journal, printing it without `-o`. It replays the
commands on an empty scene to learn which objects each one creates, so the script names them
instead of relying on their numbers, and the script repeats the commands as one undo step.

### Rigging

One command, `rig`, with the operation in `op`: `{"cmd":"rig","op":"add_joint","parent":3}`.

| `op` | Fields |
|---|---|
| `add_joint` | `parent?`, `position?` [x, y, z] in world space (one unit up the parent's Y without it), `name?` |
| `orient_joints` | `ids`, `aim` (x, y, z; default y), `up` (default z), `children?`: aim each joint at its first child joint, children stay in place |
| `mirror_joints` | `id`, `axis` (default x), `find?`, `replace?` (for example `_L` → `_R`) |
| `bind_skin` | `mesh`, `joints`, `method` (heat, distance; default heat), `influences` (1–8, default 4), `dual_quaternion?` |
| `unbind_skin` | `mesh` |
| `set_skin` | `mesh`, `dual_quaternion` |
| `edit_weights` | `mesh`, `weights`: `normalize` · `prune` + `threshold` · `limit` + `max` · `mirror` + `axis`, `find`, `replace`, `tolerance` · `set` + `points`, `joint`, `weight` · `paint` + `joint`, `center` [x, y, z] in the mesh's space, `radius`, `strength` (−1..1) |

| `add_constraint` | `kind` (point, orient, scale, parent, aim), `target`, `sources`, `weights?` (one per source), `maintain_offset` (default true), `aim` (default y), `up` (default z), `up_object?`, `name?` |
| `add_ik` | `end` (the chain's end joint), `goal?` (an object; a group is created at the end joint without it), `pole?`, `bones` (default 2), `solver` (auto, two_bone, fabrik, ccd), `name?` |
| `set_driven_key` | `driver`, `driver_path`, `target`, `path`, `driver_value?`, `value?` (the attributes' current values without them): one key of the curve that maps the driver's value to the driven attribute |
| `set_driven_key_curve` | `id` (a driven key), `keys` (`[[driver value, value], …]`, 1 to 1024, distinct driver values; sorted, smooth tangents) |
| `set_expression` | `target`, `path`, `expr` (empty removes it) |
| `set_shake` | `target`, `position?` (`[x, y, z]` units, 0 to 10000), `rotation?` (`[x, y, z]` degrees, 0 to 360), `scale?` (fraction, 0 to 0.95), `frequency?` (changes a second, default 4), `seed?`: the object shakes about where it would be, the same for the same seed and frame; one per object, all amounts zero remove it |
| `set_constraint` | `id`, `weight?` (0–1; the IK/FK blend of an IK constraint), `enabled?`, `name?`, `source_weights?`, `solver?`, `iterations?`, `pole?` (an object id, 0 for none) |
| `remove_constraint` | `id` |
| `match_ik` | `id`, `to`: `fk` (the joints keep the solved pose, blend 0) or `ik` (the goal and pole move onto the chain, blend 1) |
| `bake_constraints` | `objects`, `start?`, `end?` (the playback range without them), `step` (default 1), `keep?`: key the solved transforms, then switch the constraints off |
| `follow_spline` | `target`, `spline` (a spline object), `position` (0 start … 1 end, by length; keyable as `constraint.<id>.position`), `follow` (default true: the `aim` axis, default z, points along the curve and `up`, default y, keeps up), `loops?` (positions past the ends wrap), `animate?` (key the position 0 → 1 from `start?` to `end?`, the playback range without them), `name?` |
| `set_path` | `id`, `follow?`, `loops?`, `aim?`, `up?`, `spline?` |
| `add_spline_ik` | `end` (the chain's end joint), `spline` (a spline object), `bones` (default 2), `start` (0 … 1 of the curve's length, where the root goes), `stretch?` (the bones scale so the end reaches the curve's end), `twist?` (degrees, spread from root to end), `name?` |
| `set_ik` | `id`, `stretch?` (IK and spline IK), `start?` and `twist?` (spline IK), `limit?` (`{"joint": id, "min": [x, y, z], "max": [x, y, z]}` in degrees, a joint the IK turns), `clear_limit?` (a joint) |
| `bake_simulation` | `meshes` (meshes with a baked rigid-body simulation), `step` (default 1), `keep?`: key each body's motion from its cache on its transform channels (base layer, in its parent's space), then switch the simulation off |

| `add_shape` | `mesh`, `from` (a mesh with the same points, in the shape wanted), `name?`; with `target` (a shape's index) and `at` (0–1) the shape becomes an in-between of that target |
| `set_shape` | `mesh`, `target`, `weight?`, `name?` |
| `remove_shape` | `mesh`, `target`, `frame?` (one in-between; the whole shape without it) |
| `add_lattice` | `mesh`, `divisions` [x, y, z] (1–8 cells, default 2), `linear?` (cell by cell instead of one Bézier volume) |
| `edit_lattice` | `id`, `points` (control point indices, X fastest, then Y, then Z), `translate?` or `to?` [x, y, z] in the lattice's space (the box is one unit wide), `reset?`, `linear?` |
| `add_cluster` | `mesh`, `points?`, `weights?`, `radius?` (every point within it of the centre, with a smooth falloff), `center?` [x, y, z] in the mesh's space, `name?` |
| `set_cluster_weights` | `id`, `points`, `weight` (0 takes them out) |
| `move_in_stack` | `id`, `delta` (negative: earlier) |
| `copy_weights` | `from` (a bound mesh), `to` (a mesh), `influences` (default 4): the weights at the closest point of `from`'s rest surface, blended by barycentric coordinates; `to` is bound to the same joints when it has no skin, and joints its skin lacks are added |
| `import_motion` | `path` (a BVH file), `scale` (default 1; 0.01 turns centimetres into metres), `start?` (the scene frame of the file's first frame; the playback start without it), `parent?`: joints keyed every file frame at `start + i · frame time · fps` |
| `retarget` | `from`, `to` (the top joints of the two skeletons), `map?` (`[[source name, target name], …]`; by name without it, ignoring case, namespaces and punctuation), `start?`, `end?` (the playback range), `step` (default 1), `rest_frame?` (the frame both stand in the same rest pose; the current frame), `translate` (default true: the top joint moves too, scaled by the roots' heights) |
| `add_control` | `joint`, `shape` (circle, square, star; default circle), `size?` (half the joint's longest bone without it), `mode` (rotate: the joint turns with the control; parent: it also moves), `name?` |
| `add_rig_template` | `kind` (biped, quadruped), `height` (default 1.8; the quadruped's height at the back), `name?` (its character set's name): a named, oriented skeleton with IK limbs, goals, poles, body controls and a character set, in one step |
| `add_face_rig` | `head` (a joint), `size?` (its longest bone): a jaw joint with a control, two eye joints aiming at an eyes target, a Face character set |
| `add_shape_sliders` | `mesh`, `size?`: a slider per blend shape whose knob height (0 at the bottom of its frame, 1 at the top) drives the weight |
| `add_character_set` | `name`, `objects`, `paths?` (attributes keyed together; the transform channels without them; attributes an object lacks are left out) |
| `key_character_set` | `index`, `frame?`: key every attribute of the set |
| `remove_character_set` | `index` |
| `posed_copy` | `mesh`, `name?`: a plain mesh with `mesh`'s current (skinned, deformed) points at the same place, to sculpt a corrective on |
| `add_corrective` | `mesh` (skinned), `from` (the sculpted posed copy, same points), `joint` (drives it), `cone` (degrees, default 60), `name?`: a blend-shape target carried back through the skin, weight 1 in the joint's current pose falling to 0 at the cone's edge |
| `set_corrective` | `mesh`, `target` (blend-shape index), `cone?`, `pose_now?` (the joint's current rotation becomes the pose), `clear?` (stop driving; weight 0) |
| `add_muscle` | `mesh`, `origin`, `insertion` (usually joints), `radius?` (15% of its length), `bulge` (default 1), `slide` (default 0.5), `name?`: a muscle in the mesh's stack that bulges the skin as its ends come closer |
| `set_muscle` | `id`, `radius?`, `bulge?`, `slide?`, `rest_now?` (its ends' distance now becomes its rest length) |

Blend shapes, lattices, clusters and skins are children of the mesh they deform and run in child
order after the parametric deformers: the deformer stack. A blend shape's weight is the attribute
`target.<index>.weight` of the blend-shape object and a lattice's control points are
`point.<index>.x|y|z` of the lattice, so `anim set_key` keys them. A cluster follows its own
transform.

Constraints run after every command and frame change, in dependency order: a constraint that reads
what another writes runs after it, and constraints that depend on themselves are skipped and named
in the command's `warnings`. A constraint's weight is the attribute `constraint.<id>.weight` of its
target, so `anim set_key` keys it (an IK/FK switch over time).

An expression is one formula giving one number: `+ - * / % ^`, comparisons, `&&`, `||`, `!`,
`cond ? a : b`, brackets, the constants `pi`, `tau`, `e`, and the functions `sin cos tan asin acos
atan atan2 sqrt abs floor ceil round min max clamp lerp pow exp ln sign step smoothstep deg rad
noise`. `noise(x, y, z)` is smooth gradient noise from -1 to 1 (0 on whole-number points), for
random-looking wander that `sin` cannot give, e.g. a formula deformer `noise(z * 0.2, 0, 0) * 0.1`
along x bends a rail unevenly.
Names: `frame`, `time` (seconds), `fps`, `self.<path>` (an attribute of the target) and
`@<object id>.<path>` or `@<object name>.<path>` (the first object with that name; a name with
dots or spaces needs the id). For example `{"cmd":"rig","op":"set_expression","target":4,"path":"rotate.z","expr":"sin(time * 2) * 30 + @Lever.translate.x"}`.
In the app, typing `=` and a formula into any keyable number in Properties sets the same
expression; a plain number typed there removes it again. Each formula is parsed once, a solve is
skipped when nothing it reads changed (drawing the same frame again costs no evaluation), and one
solve takes at most 262 144 steps (formula nodes and IK iterations); what does not fit is skipped
and reported like a cycle.

A point cache (`modelcraft-cli bake`) holds a skinned mesh as it is posed frame by frame.
Exporting to `.glb` keeps the rig instead: when the scene has skins, blend shapes, curves or
constraints, the file holds the joints, each bound mesh in its rest shape with joints and
weights, blend shapes as morph targets and one animation clip sampled at every frame of the
playback range (curves, layers, constraints and IK all baked into it). What glTF cannot hold is
printed as warnings. Importing a `.glb` or `.gltf` with skins, morph targets or animations
builds joints, skins, blend shapes and curves from it, under one group named after the file.

### Lights and cameras

One command, `stage`: `{"cmd":"stage","op":"add_light","kind":"spot"}`. `modelcraft-cli commands`
lists the operations.

| `op` | Fields |
|---|---|
| `add_light` | `kind` (point, spot, area, sun, dome, sky: a physical sky whose sun shines along the object's -Z), `name`, `parent`, `transform` |
| `set_light` | `id`, `light` (`kind`, `color` [r,g,b], `intensity`, `size`, `height`, `spread`, `softness`, `image`, `link`, `link_objects`, `link_sun_only`, `group`) |
| `link_light` | `id`, `mode` (`all`, `include`, `exclude`), `objects` [ids]: light linking, the light reaches only (or every object but) the listed objects; one undo step |
| `set_light_group` | `id`, `group`: the light group the light's light is counted in (letters, digits, `_` and `-`; empty: none); one undo step |
| `add_camera` | `name`, `parent`, `transform` |
| `set_camera` | `id`, `camera` (`focal_length` mm, `sensor_width`, `sensor_height`, `near`, `far`, `focus_distance`, `f_stop` (0: no blur), `orthographic`, `ortho_height`) |
| `set_focus` | `id`? (default: the render camera) and either `point` `[x, y, z]` or `object`: the camera's focus distance becomes the distance to that point (or the object's origin) along its view axis; refused behind the camera. One undo step, keyed by auto-key. The app's Pick Focus sends it with the clicked surface point |
| `set_render_camera` | `id` (none: the viewport's view) |
| `set_render_settings` | `config` (`width`, `height`, `samples`, `bounces`, `frame_start`, `frame_end`, `frame_step`, `format`, `passes`, `region` [left, top, right, bottom] from 0 to 1, `denoise`, `exposure`, `view` (standard, rec709, p3, film, aces), `working_space`, `colour_config`, `config_view`, `look`, `output`, `shutter` (motion blur: fraction of a frame, 0 off, up to 1), `shutter_offset` (`centred`, `opening`), `toon` {`enabled`, `bands`, `softness`, `shadow`, `rim`}, `contours` {`enabled`, `width`, `color`, `depth`, `angle`}) |
| `save_view` | `view` (`name`, `target` [x,y,z], `yaw`, `pitch` radians, `distance`, `fov_y` radians, `orthographic`): a viewport camera kept with the project; a view of the same name is replaced; at most 64 |
| `remove_view` | `name` |

A light or camera looks and shines along its own -Z axis. Intensity is a radiant intensity (W/sr)
for point and spot lights, an irradiance on a surface that faces it for a sun, and a radiance for
an area light (a glowing rectangle of `size` by `height` metres) and a dome (a flat colour, or a
Radiance HDR panorama in `image`, turned with the object about the vertical axis). Every number
is an attribute that can be keyed (`light.intensity`, `light.color.0`, `force.strength` (a force object; the bake samples it at every frame), `camera.focal_length`,
`camera.focus_distance`, `camera.f_stop` …). Values outside their range are held at the nearest
end.

**Light linking and light groups.** A light reaches every object unless `link_light` lists
objects for it: `include` lights only those, `exclude` every object but those. A listed group
stands for everything inside it, however deep (link a "Foreground" group, not its hundred stones).
A physical sky with `link_sun_only` applies its link to its sun alone: excluded objects lose the
sun's direct light and hard shadows but keep the sky's glow and reflections (an overcast-looking
foreground under a sunlit cloud). An object the light
does not reach gets no direct light from it (neither aimed at nor found by a bounce from that
object), but light the light puts on other objects still bounces onto it, and it still casts
shadows. Points, spots, suns, area lights, domes and physical skies link; glowing materials are
not light objects and reach everything; smoke and fog volumes link like
any object; hair and the scene's air receive every light. A render takes at most
32 linked lights and 8 light groups; further ones light every object or are in no group, with a
warning. With the `light_groups` pass each group is an EXR layer `light_<group>`:

```
{"cmd":"stage","op":"link_light","id":4,"mode":"exclude","objects":[2]}
{"cmd":"stage","op":"set_light_group","id":4,"group":"key"}
```

### Organising objects

One command, `organize`, with the operation in `op`: `{"cmd":"organize","op":"set_tag","ids":[1],"tag":{"type":"protection","position":true,"rotation":false,"scale":false}}`.
`modelcraft-cli commands` lists the operations.

| `op` | Fields |
|---|---|
| `set_tag`, `remove_tag` | `ids`, `tag` (`display` + `mode`: auto, smooth, flat, wireframe, see_through, bounding_box; `render` + `visible`; `protection` + `position`, `rotation`, `scale`; `look_at` + `target`) or `kind` |
| `move_tag` | `id`, `kind`, `index` among the object's tags (past the end: last); the Scene panel shows tags in this order |
| `add_layer`, `edit_layer`, `remove_layer`, `assign_layer` | `name`, `ids`, `id`, `color`, `visible`, `render`, `locked`, `layer` |
| `set_display_color` | `ids`, `color` ([r,g,b] from 0 to 1; none: the material's colour): the viewport only, renders keep the material |
| `set_user_attr`, `remove_user_attr` | `ids`, `name`, `value` (`{"type":"number","value":2.5}`; types number, switch, text, colour, vector) |
| `save_preset`, `apply_preset`, `remove_preset` | `from`, `name`, `parts`, `index`, `ids` |
| `set_pivot`, `pivot_to_center` | `ids`, `pivot` (object space), `keep_in_place` (default true) |
| `instance`, `make_unique` | `ids` |
| `place_nodes` | `places`: `[id, [x, y]]` each: where objects' nodes sit in Scene Nodes (layout only, saved with the project) |

A look-at tag is an aim constraint (+Z at the target) that the tag keeps in step. A protection tag
makes `set_transform` refuse a change of the channels it names. Hidden layers hide their objects
in the viewport, in renders and in exports; a layer with Render off shows them only in the
viewport; a locked layer refuses edits like a locked object. A number or switch user attribute is
the attribute `user.<name>` (a vector part is `user.<name>.x`), so `anim set_key` keys it.

### Retopology

One command, `retopo`, draws a new low-poly mesh on top of a reference object (any object with a
mesh, a sculpt included, as it shows): `{"cmd":"retopo","op":"face","reference":2,"corners":[…]}`.
Every new or moved point goes to the closest point of the reference's surface, lifted along its
normal by `offset?` (0.2 % of the reference's size when left out). With `symmetry`, faces are
mirrored across X = 0 of the retopology mesh and points near that plane stay on it. Each command is
one undo step, stored as `add_faces` / `place_points` history steps on the retopology mesh, so the
history replays without the reference.

| `op` | Fields |
|---|---|
| `face` | `id?` (the retopology mesh; without it a new mesh object is made of the face), `reference`, `corners` (3 or 4: `{"at":"vertex","v":3}` or `{"at":"point","p":[x,y,z]}` in world space), `symmetry?`, `offset?`. Corners on a line or on one spot, a face crossing over itself and a face over an edge that already has two faces are refused |
| `extend` | `id`, `reference`, `edges` (border edges; a run of them makes a strip of quads), `distance?` (the edges' mean length), `to?` (a world point the edges move toward instead), `symmetry?`, `offset?` |
| `relax` | `id`, `reference`, `verts?` (all when empty), `iterations?` (5; at most 200), `symmetry?`, `offset?`: border points stay |
| `project` | `id`, `reference`, `verts?`, `symmetry?`, `offset?`: moves the points back onto the surface |

### Scene variants

One command, `variant`: `{"cmd":"variant","op":"switch","id":1}`. A variant is a named set of
attribute overrides (any path `anim set_attr` takes: `translate.x`, `visible`, `material.metallic`, …)
over the main scene. `add` (name?), `rename`, `remove`, `switch` (no `id`: the main scene),
`override` (object, paths) and `clear_override`. Overrides go to the applied variant and take the
attribute's current value, which is still the main scene's: override first, then set the value. Every
switch first puts the main scene's values back, so the main data is never changed by switching;
edits to an overridden attribute while its variant is applied belong to the variant. An animated
attribute cannot be overridden. Variants and the applied one are saved with the project, and
`render --variant N` renders one without changing the file.

### Attribute graph

One command, `attr_graph`: `{"cmd":"attr_graph","op":"link","from":1,"to":3,"input":0}`. Nodes are
`driver` (object, path: reads an attribute), `driven` (object, path: writes one), `math` (op add,
subtract, multiply, divide, minimum, maximum, power; a, b), `function` (func negate, absolute, sine,
cosine, square_root, floor, round, sign, degrees, radians), `clamp` (min, max), `remap` (in_min,
in_max, out_min, out_max, clamp), `condition` (compare less, less_or_equal, greater,
greater_or_equal, equal, not_equal; a, b, then_value, else_value), `distance` (a, b: two objects),
`number` (value), `time` (frame), `read_vector` (object, path: a vector attribute such as
`translate`; outputs 0–2 are X, Y, Z), `vector_math` (op add, subtract, cross, scale, normalize; a, b:
three numbers each; inputs 0–2 are a, 3–5 are b; outputs X, Y, Z) and `vector_measure` (op length,
dot; a, b). Operations: `add` (kind, node?), `remove` (id), `set` (id,
node), `link` (from, output?, to, input?), `unlink` (to, input?), `group` (nodes, title?), `ungroup` (id), `set_group` (id, collapsed?,
title?: groups only arrange the editor), `look` (id, colour?: 0 for none or 1–8, collapsed?), `mute` (id, muted: a muted node passes the input of the same number as each output through, its own number for it when nothing is linked, 0 when it has none; a muted driven node drives nothing), `place` (places: `[id, [x, y]]` each, where nodes sit in the editor), `note` (note: id (0 adds one), title, text, colour?, pos, size?; at most 64 notes of 2,000 characters), `remove_note` (id), `reroute` (to, input?, points: the points the wire into that input passes through, at most 16; empty for none) — these four only arrange the editor — and `paste` (nodes: a list of
node settings, links?: `[from, output, to, input]` with indices into `nodes`; all are added in one
step or none are). An input with no link uses the
node's own number. Each driven node becomes one formula constraint named `Node graph <id>`, solved,
ordered and cycle-checked with the other constraints; a graph holds at most 256 nodes and 1024
links, and links never make a loop. The Attribute Nodes window edits the same graph.

### Surface materials

One command, `surface_material`: `{"cmd":"surface_material","op":"add","id":3,"name":"Rust"}`.
An object keeps a list of materials painted on regions of its mesh; every face has a slot, 0 for
the object's own material (`set_material`) and `k` for entry `k - 1` of the list (at most 63).
`add` (id, name?, material?: a copy of the object's material when left out), `set` (id, slot,
material), `rename` (id, slot, name), `delete` (id, slot: the entry goes and a
`remove_material_slot` step puts its faces back on slot 0 and moves the slots above down one, one
undo step) and `fill` (id, slot, faces: empty for all, spread: `faces`, `region` (the connected
faces around each listed one that share its slot) or `patch`; stored as a `fill_material` step).
The Material Brush records `add_step` {op: material_stroke, points [[x, y, z]…] (mesh space),
radius, slot}: each stamp paints the face under its point and every face whose centre is within
the radius. Faces that operations keep keep their slot; subdivision passes it to the faces it
splits off; an operation that builds its faces anew gives each one the slot of the nearest face
before it. Renders use each slot's whole material; GLB writes one primitive and OBJ one `usemtl`
group per slot in use, and importing a GLB or OBJ whose parts use several materials makes them
surface materials again. FBX, USD and 3MF write the object's own material only.

### Pose library

One command, `pose`: `{"cmd":"pose","op":"save","name":"Wave","ids":[3,4,5]}`. A pose keeps the
local transform of each object it was saved from, with the object's name. `apply` (pose, ids?,
blend 0..1, key?) poses every object of the pose (with `ids`, only those of them), `blend` of the
way from where they are; with `key` the nine transform channels are keyed at the current frame.
An object is found by its id when that id still names an object of the saved name, otherwise by
name, so a pose saved in one project poses the same rig in another; an ambiguous or missing name is
left out with a warning. `rename`, `remove`, and `import` (poses, replace?) for the `poses` list of
a `.mcposes` file (`{"format":"modelcraft-poses-1","poses":[…]}`, written by the Pose Library
window's Export Library). Poses are saved with the project.

## Rendering

`modelcraft-cli render <file|builtin:NAME> -o <out.png>` path-traces a project, any importable
model file or a built-in scene (`builtin:cornell`, `builtin:materials`, `builtin:interior`, `builtin:night-street`, `builtin:studio`, `builtin:showcase`, `builtin:furnace`, for smoke and fire `builtin:campfire` and `builtin:mist`, which render on the CPU, and for subsurface scattering `builtin:subsurface`) and
prints one JSON line: device, size, samples, triangles, scene and render seconds, million
samples per second (the samples actually taken), the mean samples per pixel, and, when asked
for, `adaptive` (threshold, minimum and whether every pixel converged), `time_limit` and
`time_limit_hit`, and `buckets` (size, order, buckets done of all). Rays per second are not
counted: a sample is one camera path, whose rays vary with the bounces.

| Option | Meaning |
|---|---|
| `--width N --height N` | Image size, default 960×540 |
| `--samples N` | Samples per pixel, default 64 |
| `--depth N` | Bounces, default 12 |
| `--device auto\|cpu\|gpu` | `auto` uses a hardware GPU when there is one and falls back to the CPU; `gpu` fails if it cannot |
| `--guiding`, `--splitting` | Learn where light comes from and send part of the paths that way; end or multiply paths by what they are expected to add to their pixel. Both render on the CPU (`auto` falls back to it), keep the expected image and help rooms lit indirectly from 64 samples up ([performance.md](performance.md)) |
| `--restir unbiased\|viewport` | Resample the direct light at the first surface (ReSTIR DI on the light tree), on the CPU and the GPU. `unbiased` keeps the expected image (for finals; about 3.5× lower error at equal samples on the many-light benchmark, at 2–3× the time per sample); `viewport` adds reuse between passes, which cleans the first few passes fastest but is up to a few percent darker and stops improving ([performance.md](performance.md)) |
| `--restir-candidates N`, `--restir-neighbors N` | Light samples per pixel and pass (default 8) and neighbouring pixels merged (default 4) |
| `--flip` (`render-bench`) | Also report the FLIP perceptual difference to the reference (low-dynamic-range form, exposure 0, 67 pixels per degree; not checked against the reference implementation) |
| `--denoise [svgf\|nfor]` | Filter the noise out: `nfor` (default; regression on the two half renderings, for finals) or `svgf` (the interactive filter). A `.exr` then holds the filtered image as R, G, B and the original as `noisy.R/G/B`. On `render-bench` it also reports the error after the filter and the filter's time ([performance.md](performance.md)) |
| `--hardware-rays` | Trace through the GPU's ray-query hardware. Needs a build with the cargo feature `hw-ray-query` (off by default, see AGENTS.md) and a device that has it; otherwise software tracing, with a note. Scenes with cut-outs use software too ([performance.md](performance.md)) |
| `--bvh binary\|wide` | Trace through the binary tree (default) or its compressed 8-wide form: the same images, faster on the CPU for large scenes, slower on the GPU ([performance.md](performance.md)) |
| `--yaw DEG --pitch DEG --fov DEG --ortho` | The camera, which always frames the whole scene |
| `--exposure EV` | Brightness in stops |
| `--view VIEW` | How a PNG turns light into colours: `standard` (the sRGB curve), `rec709` (the ITU-R BT.709 transfer curve, for a Rec. 709 video display), `p3` (Display P3: P3 primaries, the sRGB curve), `film` (a film curve that rolls highlights off) or `aces` (the same curve on each channel in ACEScg primaries, an ACES-style output transform; not the ACES reference transform), or the name of a view in `--colour-config`. Default `standard` |
| `--working-space NAME` | The space an `.exr` holds its light in: `rec709` (linear Rec. 709 / sRGB primaries, the light as traced; default), `acescg`, or a space of `--colour-config`. The colour layers (picture, noisy, albedo, diffuse, specular, emission) are converted, the file's `chromaticities` attribute names the space and a `workingSpace` text attribute its name. Light is traced with Rec. 709 primaries in every case |
| `--look FILE.cube` | A 3D LUT (`.cube`, read by craft-cms, at most 129³ and 96 MB) applied to a PNG's display colours after the view |
| `--colour-config FILE.toml` | ModelCraft's own colour config file, adding working spaces and views ([colour-config.md](colour-config.md)) |
| `--region X0,Y0,X1,Y1` | Render only this part of the picture, as fractions from the top left (0 to 1, X0 < X1, Y0 < Y1): the pixels outside take no samples, on the CPU and the GPU. A PNG is cut to the region; an `.exr` keeps the whole picture as its display window and the region as its data window, in place. With `--frames`, the project's own region applies when the option is not given |
| `--sky R,G,B`, `--no-ground` | A uniform sky instead of the studio light; no ground plane |
| `--sun ELEVATION[,AZIMUTH]` | Daylight: a physical sky with the sun at these angles in degrees |
| `--env FILE.hdr`, `--env-rotation DEG` | Light the scene with a Radiance HDR panorama, optionally turned |
| `--seed N` | The same seed gives the same image |
| `--adaptive` | Adaptive sampling: after `--min-samples`, a pixel whose estimated relative error (the larger of the standard error from its samples' variance and half the gap between its even and odd halves, over its mean luminance) is below `--noise-threshold` takes no more samples; the render ends when every pixel has stopped or `--samples` (now the most a pixel takes) is reached. CPU and GPU; resampled direct light (`--restir`) samples every pixel. Saved with a project as Render Settings ▸ Sampling |
| `--noise-threshold X` | The relative error at which a pixel stops, 0.0001 to 1 (default 0.01, one percent); implies `--adaptive` |
| `--min-samples N` | Samples every pixel takes before it may stop (default 16) |
| `--time-limit SECONDS` | Stop at the end of the pass running when the time is up (passes start at one sample and grow, at most 16 on the CPU and 64 on the GPU; buckets: at the end of the bucket). With `--frames`, each frame gets the limit. The JSON says `time_limit_hit` and how many samples were done |
| `--buckets SIZE` | Render the picture in square buckets of SIZE pixels (16 to 4096), each finished before the next starts: the same image, to the last bit, as without buckets for the same seed and samples. `--guiding`, `--splitting` and `--restir` need whole-image passes and render without buckets |
| `--bucket-order spiral\|rows` | Buckets outward from the centre, ring by ring (default), or row by row |
| `--motion-blur SHUTTER` | Motion blur: the shutter stays open for this fraction of a frame (0 off, up to 1), centred on the frame unless the project's Render Settings open it at the frame. Objects that move or deform (keeping their triangles) and a moving camera blur; each sample is traced at its own moment of the shutter, on the CPU and the GPU. The scene is also evaluated where the shutter opens and closes (and at up to three moments between for curved paths). Overrides the project's Shutter; with `--frames` every frame blurs. Hair, smoke and lights stay where they are at the frame |
| `--toon [BANDS]` | Toon (cel) shading instead of physically based light: each surface in flat tones of its base colour, `BANDS` lit tones (1–16, default 2) over a shadow tone, per light by the angle to it and whether it is shadowed, every light taken as one point (a glowing object at the centre of its glowing surface, at most the 64 strongest) so the steps stay hard however large the light; the sky lights surfaces flatly; no reflections or bounced light, and no noise from the lights. On the CPU and the GPU, with the same picture. `--no-toon` turns a project's saved toon shading off |
| `--toon-softness X`, `--toon-shadow X`, `--toon-rim X` | The blend between tones (0–1 of a band, default 0.05), the shadow tone (0–1 of full light, default 0.35) and a rim of the base colour where a surface turns away from the camera (0–4, default 0) |
| `--contours [WIDTH]` | Contour lines over the finished picture (filtered or not, either style): anti-aliased, `WIDTH` pixels wide (0.5–16, default 1.5), where the depth or the surface direction seen by neighbouring pixels jumps. `--no-contours` turns a project's saved lines off |
| `--contour-color R,G,B`, `--contour-depth X`, `--contour-angle DEG` | Line colour (linear, 0–1, default black); the relative depth step that starts a line (default 0.1; a plane seen at an angle draws none); the angle between surface directions that starts a crease line (default 40; 180 draws outlines only) |

A project with light objects is lit by them alone; one without any is lit by a studio set-up (a
soft sky and one key light sized to the scene) on a matte ground plane. A project with a render
camera (see below) is rendered through it, its lens fitted across the picture's width; `--camera
NAME|ID` picks one, `--no-camera` ignores it for the framing view, and the framing options
(`--yaw`, `--pitch`, `--fov`, `--ortho`) apply only when no camera object is used.

| Option | Meaning |
|---|---|
| `--frames FIRST-LAST[:STEP]` | Render these frames of the project (keys, simulations and the camera all follow the frame) to numbered files: `out_0001.png`, or the `#` signs of the name (`out_####.png`); the output may be `.png` or `.exr` |
| `--passes LIST` | The layers an `.exr` holds besides the picture, `albedo,normal,depth,motion,variance,diffuse,specular,emission,object_id,light_groups,contour` or `none` (default all); the light passes `diffuse`, `specular` and `emission` add up to the unfiltered picture; `object_id` is the ID of the object the pixel's first sample hit (0: nothing), unfiltered; the picture's `A` channel is the share of samples not covered by a holdout (matte) object; `light_groups` writes a layer `light_<group>` per light group (the light of that group's lights; the picture less all of them is the light of lights in no group); `contour` (`contour.A`, how much of each pixel a line covers) is written when contour lines are on |

A project's saved toon shading and contour lines (Render Settings, Toon and contours; the
`set_render_settings` fields `toon` and `contours`) apply to `render` and `render --frames`, under
the options above. With contour lines the picture (`R`, `G`, `B` of an `.exr`, and a `.png`)
carries the lines; `noisy.R/G/B` and the passes do not. `--nodes` renders use the options only.

An output ending in `.exr` holds linear radiance (`R`, `G`, `B`), its coverage `A` (0 where a
holdout object covers the pixel) and the feature images a denoiser or compositor reads:
`albedo.R/G/B`, `N.X/Y/Z` (world-space normal), `Z` (distance from the camera), `motion.X/Y`,
`variance` and `object_id` (the integer ID of the object the pixel's first sample hit, 0 for
nothing), all 32-bit float. The feature images come from the CPU path.
With `--frames` (and in the app's render queue), `motion.X/Y` is how far each pixel moved in the
picture since the frame before, in pixels, from the render camera's movement; objects that move on
their own do not add to it. A single still has no frame before and its motion is zero.

### Rendering on several machines

`modelcraft-cli render <file|builtin:NAME> -o <out> --nodes HOST[:PORT][,HOST[:PORT]…]` renders
one picture on other machines as well as this one. Each helper runs
`modelcraft-cli render-node [--listen ADDR:PORT] [--device auto|cpu|gpu] [--once]`. The picture is
the one this machine alone renders with the same seed (to the last digit on the CPU, to within
rounding on GPUs): every machine draws its own range of the same sample sequence and the films
are added up. The JSON line gains `nodes`: address, device, pieces of work and samples per
machine, and why a machine stopped early if it did.

| Option | Meaning |
|---|---|
| `--nodes A,B` | The helpers; a name without a port uses 47180 |
| `--no-local` | Leave this machine out of the work |
| `--chunk N` | Samples per piece of work (default: from the sample count, at most 64) |
| `--listen ADDR:PORT` (`render-node`) | Where a helper listens; the default, `127.0.0.1:47180`, is reachable from the same machine only |
| `--once` (`render-node`) | Serve one render, then exit |
| `--token-file FILE` | Read the shared token from a file instead of the environment variable `MODELCRAFT_FARM_TOKEN` |

Both ends need the same token; a helper answers nobody without it. The connection is not
encrypted: use a LAN or a VPN. The job carries the render options, the project or model file and
the `--env` panorama; every machine builds the scene from them and a machine whose scene comes
out different (a linked file it does not have, another version of the program) is not used.
`--guiding`, `--splitting` and `--denoise` act on this machine only: learning cannot be shared,
and the filter runs once on the finished picture. `--frames`, `--restir viewport`, `--adaptive`,
`--time-limit` and `--buckets` are refused (each decides as one render runs, which a farm splits).
Films travel with each pixel's sample count (protocol version 3).
A machine that fails or disappears costs only the piece it held.

`modelcraft-cli render-bench [--scenes a,b] [--size N] [--spp 1,4,16] [--seeds N] [--reference N]
[--device cpu|gpu] [--order z|independent] [--guiding] [--splitting] [--adaptive X [--min-samples N]]` measures error against samples and time on the
benchmark scenes, each against its own converged reference, and prints one JSON line per scene and
a table ([performance.md](performance.md) explains the protocol). With `--adaptive X` each budget
is the most samples a pixel takes, and the rows add `mean_spp`, the samples actually taken; compare
the efficiency column (one over error times seconds) with a run without it for equal-time error.

## Baking maps

`modelcraft-cli bake-maps <file> --target NAME|ID -o PREFIX` bakes maps from dense meshes onto the
target's UV layout and writes `PREFIX_normal.png`, `PREFIX_occlusion.png` … and one JSON line (files,
size, sources, texels covered and missed, seconds). The target needs UVs.

| Option | Meaning |
|---|---|
| `--source NAME\|ID[,…]` | The dense meshes; by default every other surface a render shows |
| `--maps LIST` | `normal`, `displacement`, `occlusion` (`ao`), `curvature`, `cavity`, `colour`, `thickness`, `edges`; default `normal` |
| `--size N`, `--width N --height N` | Map size in texels, default 1024 (at most 8192, and the memory a bake takes is bounded) |
| `--cage D --distance D` | Rays start `D` above the target (default 0.05) and reach `D` further down (default 0.1, world units); occlusion rays are `distance` long |
| `--rays N --seed N` | Occlusion rays per texel (default 64); the same seed gives the same map |
| `--padding N` | Texels spread past the layout's edges (default 4) |
| `--flip-green` | The other normal-map convention; by default green follows the picture's downward direction, as the path tracer reads normal maps |
| `--exr` | Write 32-bit float EXR files instead of PNG |

## Control channel

The same requests reach a document four ways (`crates/engine/src/control.rs`):

| Method | Params | Result |
|---|---|---|
| `engine.execute` | a command (`{"cmd": …}`), or `{"command": {…}}` | `{created, warnings}` |
| `engine.commands` | — | `[{name, help}]` |
| `document.info` | — | `{path, dirty, revision, objects: [{id, name, type, depth, parent, visible, faces, steps}], undo, redo}` |
| `document.revision` | — | `{document_id, revision}` |
| `document.save` | `{path?}` | `{path}` |
| `document.export` | `{path}` (.glb, .obj, .stl, .abc and the other export formats) | `{path}` |
| `script.run` | `{source, name?, args?}` | the script's report: `{ok, value, output, commands, operations, seconds, error, selection?}` ([scripting.md](scripting.md#over-the-control-channel)) |

Every reply is `{"ok":true,"result":…}` or `{"ok":false,"error":"…"}`.

- **stdin/stdout**: `modelcraft-cli control [project]` reads one line each: an engine command,
  `{"method": …, "params": …}`, or the short verbs `{"cmd":"info"}`, `{"cmd":"save","path":…}`,
  `{"cmd":"export","path":…}`. Local, so no token.
- **Loopback socket in the window**: `modelcraft --control` (or `--control-port N`), or
  **Edit ▸ Allow Agents to Control ModelCraft** (a preference, off by default). The channel is
  craft-control's: loopback only, a fresh 32-byte token per launch written to
  `<data folder>/modelcraft/control/<port>.token` (readable only by you; `MODELCRAFT_CONTROL_DIR`
  moves the folder, `MODELCRAFT_CONTROL_TOKEN` sets the token), the port in `current.port`, default
  port 28730 then the next 15. The first request of a connection carries `"token"`; requests are
  `{"id", "method", "params"}` lines. The window answers between frames, never during a drag or
  stroke; the status bar says when an agent changed the scene.
- **Loopback socket without a window**: `modelcraft-cli serve [project] [--port N]`, the same
  channel on a document of its own.
- **One request from a shell**: `modelcraft-cli call <method> ['<json params>'] [--port N]
  [--token T]` finds the port and token the way any craft-control client does.
- **MCP**: `modelcraft-cli mcp [project]` is an MCP server on stdio (craft-mcp-server) with the
  tools `info`, `commands`, `execute`, `save` and `export` on its own document;
  `modelcraft-cli mcp --app [--port N]` sends every tool call to the running window instead, so an
  agent and a person work on the same scene. Register it with an MCP client as the command
  `modelcraft-cli mcp --app`.

Example sessions:

```
$ printf '%s\n' '{"cmd":"add_primitive","kind":"cube"}' '{"cmd":"add_step","id":1,"op":{"op":"subdivide","levels":2}}' '{"cmd":"info"}' | modelcraft-cli control
$ modelcraft --control &
$ modelcraft-cli call engine.execute '{"cmd":"add_primitive","kind":"torus"}'
$ modelcraft-cli call document.info
```

## Interop with the suite

- **ArtCraft**: GLB, Y up, metres, the same convention as its three.js stage and image-to-mesh output.
- **TextureCraft**: export GLB with UVs (TEXCOORD_0) and stable material names; TextureCraft
  auto-unwraps meshes without UVs.
- **MaterialCraft**: link an `.mcmat` on an object's material; the path tracer renders its base colour, roughness, metallic, normal, height and opacity maps.
