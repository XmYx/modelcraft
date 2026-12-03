# ModelCraft user guide

This guide walks through ModelCraft as it works today: modeling, sculpting, painting, UVs,
animation, simulation, rendering, file exchange and automation. Every command named here is also
in the command palette (Ctrl+K): type a few letters of its name and press Enter.

Shortcuts are written for Linux and Windows. On macOS, read Cmd where this guide says Ctrl. Every
shortcut can be changed (see [Preferences, shortcuts and accessibility](#preferences-shortcuts-and-accessibility)).

## Contents

- [Getting started](#getting-started)
- [Navigating the viewport](#navigating-the-viewport)
- [Building objects](#building-objects)
- [Polygon modeling](#polygon-modeling)
- [Deformers, fields, cloners and effectors](#deformers-fields-cloners-and-effectors)
- [Splines and NURBS](#splines-and-nurbs)
- [Sculpting](#sculpting)
- [UVs, painting, texturing and baking](#uvs-painting-texturing-and-baking)
- [Materials, node editors and tags](#materials-node-editors-and-tags)
- [Rigging and animation](#rigging-and-animation)
- [Simulation, particles, hair and fur](#simulation-particles-hair-and-fur)
- [Rendering](#rendering)
- [Files and exchange](#files-and-exchange)
- [Scripting and automation](#scripting-and-automation)
- [Preferences, shortcuts and accessibility](#preferences-shortcuts-and-accessibility)

## Getting started

### Running the app

ModelCraft is built from source with Rust. From the repository folder:

```
cargo run --release -p modelcraft
```

A file name after the command opens it: a `.modelcraft` project, or a `.glb`, `.gltf`, `.obj`,
`.stl` or `.ply` model, which is imported into a new scene.

Two built-in demo scenes show what the app does without any files:

```
cargo run --release -p modelcraft -- --demo model    # a modeling scene with build history
cargo run --release -p modelcraft -- --demo sculpt   # a dense mesh ready to sculpt
```

Other start options:

| Option | Does |
|---|---|
| `--workspace model\|sculpt\|paint\|uv\|animate\|groom` | Start in this workspace |
| `--quad` | Start with four views |
| `--theme <ID>` | Use this suite theme for this run (for example `craft.graphite`) |
| `--mode light\|dark\|system` | Use this light or dark mode for this run |
| `--asset-folder <DIR>` | Show this folder in the Asset Library for this session |
| `--control` | Let agents control this window over the local control channel (see [Scripting and automation](#scripting-and-automation)) |
| `--help`, `--version` | Print the help or the version |

![The Model workspace: the menu bar and toolbar at the top, the Scene tree and Undo History on the left, the viewport in the middle with the time bar under it, and Properties on the right](images/guide-model.png)

### The window

From top to bottom:

- **The menu bar**: File, Edit, Select, Create, Mesh, Sculpt, Scripts, View, UV, Animate, Rig,
  Simulate, Rendering, Spline, Organize, Hair, Window and Help. Every menu entry shows its
  shortcut beside it.
- **The toolbar**: the six workspace tabs, then (in the workspaces that model) the selection modes
  Object, Vertex, Edge and Face, the tools Select, Move, Rotate and Scale, an Add menu, the Snap
  switch, and on the right the Four Views switch and the Navigation preset.
- **The tool options bar**: settings for the current mode and tool (for example the extrude
  distance in face mode), and in the UV, Animate and Groom workspaces a strip of that workspace's
  most-used actions.
- **The panels and the viewport** in the middle.
- **The status bar** at the bottom: what the current tool does and which keys change it, the
  result of the last command, errors you can act on, and the frame rate.

The **Window** menu lists every window of the app (Scene Nodes, Attribute Nodes, Material Nodes,
Render View, Render Settings, Picture Viewer, UV Editor, Animation Panel, Layers, Coordinates
Panel, Variants Panel, Scripts Window, Plugins Window, Preferences, Keyboard Shortcuts and the
Command Palette), and its **Panels** submenu ticks the dockable panels shown in this workspace.

### Workspaces

A workspace is a layout of panels for one kind of work. Each keeps its own layout, saved in the
preferences.

| Workspace | Shortcut | Layout |
|---|---|---|
| Model | Ctrl+1 | Scene tree over Undo History on the left, viewport, Properties on the right |
| Sculpt | Ctrl+2 | Brushes panel on the left, viewport, Properties on the right |
| Paint | Ctrl+3 | Scene tree, viewport, Paint panel on the right |
| UV | Ctrl+4 | The Model layout; opens the UV Editor window, with a strip of UV actions |
| Animate | Ctrl+5 | Scene tree tabbed with Undo History, viewport, Properties; opens the Animation panel under the view |
| Groom | Ctrl+6 | Scene tree, viewport, a wider Properties (where the hair tools are), with a strip of hair actions |

The UV, Animate and Groom workspaces keep the Model modes, tools and shortcuts. The UV Editor is a
floating window, not a docked pane.

### Panels

- **Scene** (the scene tree) lists every object, nested under its parent. Each row has switches
  for visibility, lock, reference-only and "in renders", a type badge and the name, a mark for
  each tag, and a material swatch. Click to select, Shift+click to add. Drag a row onto another to
  put it under it (or below the rows to put it at the top level). The search box filters by name
  or type, and keeps the parents of matches visible. Right-click a row for Rename, Move Under,
  Lock or Unlock, Reference Only On or Off, Duplicate and Delete; Move Under is also the keyboard
  path for reparenting.
- **Properties** shows the selected object. A tab row at the top picks a page: All (every section
  in one scroll, the default), Basic, Coordinates, Object, Material, Rig, Tags and History. Click a
  tab to show one page; Shift+click adds or removes a page. A row above it has Back and Forward
  (through the objects it showed), Lock (keep showing one object while the selection moves on) and
  Search attributes (find any number of the object by name and edit it). Numbers with a natural
  range (roughness, strengths, weights) have a short slider beside the field. A key marker beside a
  field shows whether it is animated (see [Rigging and animation](#rigging-and-animation)).
- **Undo History** lists every step of the undo history. Click a step to go back or forward to it.
- **Brushes** (Sculpt workspace) and **Paint** (Paint workspace) hold the brush settings.
- **Coordinates** (View ▸ Coordinates Panel, off at start) types position, rotation and size or
  scale for the selected objects or components, in object or world space, as one undo step.
- **Simulation**, **Variants** and **Asset Library** are described in their sections.

Panels dock like tabs: drag a tab to another group or split, float it, or use the tab's menu, the
panel's options menu or View ▸ Panels. View ▸ Panels ▸ Reset Panels puts the current workspace
back to its default layout.

### The time bar

A time bar sits under the view in every workspace: go to start, previous key, play, next key, go
to end, a frame slider with ticks at keys, the current frame, the Auto-Key switch, Key Transform,
and a button that opens the Animation panel. It hides while the Animation panel is open, and
View ▸ Time Bar turns it off.

### The command palette

![The command palette open over the viewport, filtering commands as you type, with each command's shortcut beside it](images/guide-palette.png)

Ctrl+K (or Edit ▸ Command Palette…, Help ▸ Command Palette…) opens a search over every command of
the app. Type part of a name, move with the arrow keys and press Enter. Each entry shows its
shortcut, so the palette is also a way to learn them.

### The radial menu

Shift+Q opens the radial menu at the pointer: up to eight actions for what you are doing (adding
objects, editing components, sculpting brushes, switching workspace). Click a slice, press its
number 1–8, move with Tab and press Enter, or flick the pointer towards a slice and click. Esc
closes it.

### Context menus

- Scene tree rows: Rename, Move Under, Lock or Unlock, Reference Only On or Off, Duplicate, Delete.
- Quick Bar buttons: Remove from the Quick Bar.
- Each view's header has its own menus (see [Navigating the viewport](#navigating-the-viewport)).

### Undo and the history

Every change is one undo step: Ctrl+Z undoes, Ctrl+Shift+Z redoes. The undo history is bounded by
memory (1 GiB), not by a step count, and it is saved with the project, so you can undo after
reopening a file (Edit ▸ Keep Undo History in Saved Files switches this off).

### Common shortcuts

| Action | Shortcut |
|---|---|
| New, Open…, Save, Save As… | Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S |
| Save Incremental | Ctrl+Alt+S |
| Import… | Ctrl+I |
| Export glTF Binary (.glb)… | Ctrl+Shift+E |
| Undo, Redo | Ctrl+Z, Ctrl+Shift+Z |
| Delete, Duplicate, Rename | Delete, Ctrl+D, F2 |
| Select All, Select None | Ctrl+A, Esc |
| Transform by Numbers… | Ctrl+T |
| Command Palette… | Ctrl+K |
| Radial Menu | Shift+Q |
| Keyboard Shortcuts… | Ctrl+Alt+K |
| Preferences… | Ctrl+, |
| Focus Next Panel | F6 |
| Model, Sculpt, Paint, UV, Animate, Groom workspaces | Ctrl+1 … Ctrl+6 |

## Navigating the viewport

![Four views side by side: perspective, front, right and top, each with its own header menus](images/guide-quad.png)

### Orbit, pan and zoom

Choose a navigation preset in the toolbar's Navigation box (or View ▸ Navigation, or Preferences):

| Preset | Orbit | Pan | Zoom |
|---|---|---|---|
| Alt + mouse buttons | Alt + left drag | Alt + middle drag, or middle drag | Alt + right drag |
| Middle mouse button | Middle drag | Shift + middle drag | Wheel |
| Right mouse button | Right drag | Shift + right drag, or middle drag | Wheel |

The mouse wheel zooms in every preset. With the viewport focused (click it), the arrow keys
orbit, Shift + arrow keys pan, and + and - zoom.

### Views

| Action | Shortcut |
|---|---|
| Frame Selection (or everything when nothing is selected) | F |
| Perspective View | Alt+1 |
| Front View | Alt+2 |
| Right View | Alt+3 |
| Top View | Alt+4 |
| Toggle Four Views | Space |
| Isolate Selection | Alt+I |
| Hide Selected | H |
| Hide Unselected | Shift+H |
| Unhide All | Ctrl+Shift+H |

Isolate Selection shows only the selection (and what is under it) in every view, without
changing the scene. Hide Selected, Hide Unselected and Unhide All are each one undo step.

### The view header

Each view has its own header menus. They change only that view:

- **View**: Perspective, Front, Right and Top; Frame Selection; **Save View**, which keeps the
  view's camera in the project as a named view (up to 64), each saved view as an entry that takes
  the view there, and Remove Saved View.
- **Display**: the shading mode (follow the scene setting, Smooth Shaded, Flat Shaded, Wireframe,
  See-Through, Bounding Box), Show Patches, and **Look**: Studio Light (the objects' colours) or a
  fixed look for judging form: Clay, Red Wax, Chrome, Toon or Normal Colours.
- **Options**: Grid, Axes, Statistics, Safe Frames, Reset View Options. Statistics overlays the
  selected object's (or the scene's) points and polygons, the sculpt detail level, an estimate of
  the mesh memory and the grid spacing.
- **Camera**: the Editor Camera, every camera object in the scene to look through, and Reset
  Camera.
- **Filter**: hide meshes (with generators and clones), splines, lights and cameras, bones, motion
  paths, hair guides, or wireframes and cages in this view only. Hidden kinds are neither drawn nor
  picked. Show Everything puts them back.
- **Panel**: Single View, Four Views, or Show This View Alone.

### Display modes

Organize ▸ Display Mode sets the shading for the views that follow the scene setting: Smooth
Shaded, Flat Shaded, Wireframe, See-Through or Bounding Box. A **Display tag** on an object gives
that object its own mode. View ▸ Wireframe on Selection draws the selected object's wireframe over
its shading, and View ▸ Show Patches colours polygon groups.

### Snapping, axes and measuring

- **Toggle Snapping** (Shift+S, or the Snap button) makes gizmo drags step by the grid, angle and
  scale steps set in Preferences. Holding Ctrl during a drag inverts snapping for that drag.
- **View ▸ Snapping and Axes** chooses the gizmo axes (World Axes, Local Axes, Parent Axes, Normal
  Axes) and snapping to geometry: Snap to Vertices, Snap to Edges and Snap to Surfaces snap a move
  onto other objects; a marker shows the snap point.
- **Measure** (same menu) measures between two clicks on vertices, edge points or surfaces, and
  shows the distance and its X, Y and Z parts in your length unit, in the view and the status bar.
  Clear Measurement removes it.

### Cameras

- **Create ▸ Lights and cameras ▸ Add Camera** adds a camera object; **Add Camera From View**
  places one where the active view is.
- A camera has a focal length, sensor size, focus distance, f-stop, aperture blades, white balance,
  lens distortion and an orthographic switch in Properties, and every number can be keyed.
- **Look Through Selected Camera** (Ctrl+Shift+0, View menu) makes the active view look through
  it; moving the view then moves the camera. **Stop Looking Through Camera** returns to the editor
  camera. Each view header's Camera menu does the same per view.
- **Render Through Selected Camera** (View menu) makes it the camera that renders use.
- While a view looks through a camera, Options ▸ Safe Frames draws the render frame at the render
  size's shape, with 90 % and 80 % inner frames, and dims what falls outside.

Known limits: the near and far clipping planes are stored and drawn but the viewport and renders
choose their own, and there is no roll while looking through a camera.

### Reference images

**Create ▸ Lights and cameras ▸ Reference Image…** turns a picture into a plane facing the front
view, at the picture's shape. It is drawn for reference only: never picked and never rendered.

## Building objects

### Primitives

**Create ▸ Primitives** (also the toolbar's Add menu) adds editable primitives with UVs: Cube,
Plane, Sphere, Quad sphere, Cylinder, Cone, Torus, Disc (with an optional hole), Polygon, Tube,
Capsule, Pyramid, Tetrahedron, Octahedron, Dodecahedron, Icosahedron, Landscape and Coil.

Their parameters (sizes, segments, and so on) stay editable in Properties after creation.

- **Quad sphere** is a cube-mapped sphere of even quads, the usual base for sculpting.
- **Landscape** is a seeded fractal-noise height field: size, height, segments, feature scale,
  octaves and seed.
- **Coil** is a tube wound into a helix: radius, tube radius, height, turns, segments per turn and
  sides.

### Generators

A generator is an object that builds its result from the objects inside it, live: change an input
and the result follows. **Create ▸ Generators** has:

| Generator | What it makes |
|---|---|
| Smooth Cage | A subdivided surface of the mesh inside it (0–6 levels) |
| Linear Array, Radial Array | Copies of its input in a row or around an axis, joined into one mesh |
| Symmetry | Its input mirrored across one plane |
| Connect | Its inputs joined into one mesh |
| Thicken | An open sheet closed into a solid, or a closed mesh made a hollow shell (both sides, outward or inward) |
| Reduce | Its input with a share of its triangles kept, holding UV seams and patch lines |
| Boolean | Union, subtract or intersect of the closed meshes inside it, in order |
| Fracture | Its closed input broken into up to 256 closed pieces around seeded points, with an optional gap |
| Text | Extruded 3D letters in any font the app carries |
| Metaballs | A blobby surface around the meshes inside it, which flow together when close |
| Volume | The closed meshes inside it combined as solids (added, subtracted or intersected, with a smooth seam) and meshed again |
| Wireframe | A ball on every point and a tube along every edge of its input |
| NURBS Sphere, NURBS Cylinder, NURBS Torus, NURBS Patch | NURBS surfaces (see [Splines and NURBS](#splines-and-nurbs)) |
| Group | An empty group to collect objects |

Notes:

- **Boolean** works on closed meshes only. Shared faces and touching surfaces are handled, and UVs
  and patches survive along the cut. A Connect or another Boolean inside works as an input.
- **Text** has size, depth, letter and line spacing, left, centre or right alignment, and a cap
  bevel (width, segments, chamfer or round, on the front, back or both). Characters a font lacks
  are left out and named. There is no kerning.
- Generators nest: a generator can be the input of another.
- **Bake to Mesh** (Mesh ▸ Merge and Remove) turns any generator into an ordinary editable mesh in
  one undo step.

### The build history

Every edit you make to a mesh's components is recorded as a step in its **Build History**
(Properties, History page). Steps stay editable:

- Select a step to change its settings; the steps after it run again.
- Switch a step off or remove it.
- A step that no longer fits its mesh (for example, it names faces that an earlier change removed)
  is skipped and flagged, never fatal.
- **Collapse History** (Ctrl+Shift+C) bakes the steps into the mesh.

### Smooth cages

**Add Smooth Cage** puts a subdivision surface over the selected mesh: you edit the coarse cage
and see the smooth result. In Properties:

- **Levels** sets the viewport subdivision (0–6).
- **Own render levels** gives final renders a separate level count (0–6).
- Edge creases and hard edges on the cage are respected (see [Polygon modeling](#polygon-modeling)).

The viewport subdivides cages on the graphics card (Preferences ▸ Display ▸ Subdivide Smooth Cages
on the GPU, on by default). Without a usable GPU, the processor does it.

### Objects, groups and organization

- **Edit** menu: Copy Attributes and Paste Attributes (onto many objects), Lock or Unlock (a
  locked object refuses edits), Reference Only On or Off (drawn, never picked), Save Selection as
  Set (a named selection saved in the scene).
- **Organize** menu: Layers…, New Layer from Selection, Create Instance, Make Instance Unique,
  Pivot to Center, Protect or Unprotect, and Display Mode.
- **Instances** share their master's mesh but have their own transform and material. Make Unique
  turns one into a real copy. Deleting a master keeps its instances as real meshes.
- **Layers** (Organize ▸ Layers…) show, render and lock groups of objects; hidden layers leave the
  viewport, renders and exports.
- **Pivots**: the pivot fields in Properties, Pivot to Center and Reset Pivot move the pivot
  without moving the object.
- **User attributes** (Properties ▸ Tags page, Add Attribute): Number, Switch, Text, Colour and
  Vector values on any object. Numbers and vector parts can be keyed and scripted.
- **Attribute presets** save an object's material, tags and user attributes (optionally its
  placement) under a name in the scene.
- **Scene variants** (View ▸ Variants Panel): named sets of overridden numbers (transform,
  visibility, material, shape, any keyable number) over the main scene. Switch between them in one
  undoable step; they are saved with the project. Variants do not override render settings or
  animated values.

### Moving things by numbers

Every gizmo drag has a numeric path:

- The Move, Rotate and Scale fields in Properties.
- **Transform by Numbers…** (Ctrl+T) applies a move, turn or scale to the selection as one step.
- The **Coordinates** panel (View ▸ Coordinates Panel).

Edits made with several objects selected apply to all of them as one undo step.

## Polygon modeling

### Components and selection

| Action | Shortcut |
|---|---|
| Object Mode, Vertex Mode, Edge Mode, Face Mode | 1, 2, 3, 4 |
| Select Tool, Move Tool, Rotate Tool, Scale Tool | Q, W, E, R |
| Select All | Ctrl+A |
| Select Edge Loop | Alt+L (or double-click an edge) |
| Select Edge Ring | Alt+R |
| Grow Selection, Shrink Selection | Ctrl+=, Ctrl+- |

Click selects, a drag draws a selection box, and Shift adds or removes.

**Soft selection** (Select menu) pulls the vertices around the selection along when you move,
rotate or scale, by a radius and a falloff curve:

| Action | Shortcut |
|---|---|
| Toggle Soft Selection | O |
| Soft Radius Bigger, Soft Radius Smaller | Alt+], Alt+[ |
| Cycle Component Symmetry (off, X, Y, Z) | Shift+Y |

The weights show as colour on the vertices. Distance is measured straight through space, not along
the surface. **Component symmetry** mirrors moves, turns and scales across X, Y or Z, matching
vertices by position; vertices with no mirror partner move on their own.

Moves, turns and scales of components are recorded as one step in the build history.

### The Mesh menu

The Mesh menu is grouped into submenus. Tools with settings open an options window that previews
live; Apply or Enter makes one undo step, Esc cancels.

**Add Geometry**

| Tool | Shortcut | Notes |
|---|---|---|
| Extrude | Shift+E | Distance, offset, rows on the walls, seeded variation, caps; as a region or each face on its own |
| Inset | Shift+I | Per face |
| Bevel | Shift+B | Edges: 1–16 segments; Flat, Round or Custom (tension) profile. Border edges are skipped. Vertices can be bevelled too |
| Bridge Faces | Shift+G | Joins exactly two selected faces (face mode) with a tube |
| Bridge Edge Loops… | | Joins two border runs of the same length with rows of quads |
| Grid Fill… | | Closes a hole whose border is even with a grid of quads |
| Fill Hole | Shift+F | Closes one hole by one of its edges |
| Subdivide | Shift+D | A destructive subdivision step |

Extrude on the border edges of an open mesh extrudes them outwards and up.

**Cut**

| Tool | Shortcut | Notes |
|---|---|---|
| Loop Cut | Shift+L | N cuts around an edge ring, with slide, symmetric placement and a spacing curve; stops at non-quads |
| Knife | C | Drag a line across the mesh |
| Knife by Numbers… | Alt+C | Type the line's ends and view |
| Slice by Plane… | Shift+C | Cut along a plane, keeping both halves, optionally only through selected faces |
| Connect Vertices | Shift+J | Two corners of a face split it; three or more are joined in order |
| Polygon Pen | P | Click points snapped to vertices, edges and the surface; Enter makes a polygon |
| Polygon by Numbers… | Alt+Shift+P | Type the points of a new polygon |

The knife's "visible faces only" option skips faces turned away from you; it does not test
whether faces are hidden behind others. The Polygon Pen makes one polygon at a time.

**Slide and Smooth**: Slide… (edges across their faces, vertices along an edge, staying on the
surface), Smooth Vertices… and Relax Vertices… (relax moves only along the surface).

**Merge and Remove**: Merge Vertices (Shift+M), Collapse History (Ctrl+Shift+C), Bake to Mesh.

**Mirror**: Mirror X (Shift+X), Mirror Y, Mirror Z. Mirrors the mesh with a welded seam and keeps
UVs.

**Polygons and Normals**: Triangulate, Flip Normals, Set Crease…, Clear Crease, Mark Hard Edges,
Mark Soft Edges, Harden Normals, Average Normals, Average Normals by Face Area, Reset Normals.

**Transfer**: Transfer Positions, Transfer Normals, Copy Positions by Point Order.

**More Edits**: Collapse to Point, Poke Faces, Spin Edges, Triangles to Quads.

**Patches and Cleanup**: Group Patches by Angle, Group Patches by Shell, New Patch from Selection,
Select Patch, Select N-gons, Select Triangles, Select Open Borders, Clean Up Mesh.

**Parts and Arrangement**: Detach Faces, Duplicate Faces, Separate Shells, Combine Objects, and
Align and Distribute commands for objects.

### Creases and hard edges

- **Set Crease…** gives the selected edges a crease of 0–10 (live preview). Creased edges stay sharp
  for as many subdivision levels as their value, and fractional values blend, in both the
  Subdivide step and Smooth Cages.
- **Mark Hard Edges** splits the shading along the selected edges; **Mark Soft Edges** undoes it.
- Crease and hard-edge marks survive flips, mirrors, arrays, saving, and edits that rebuild nearby
  faces (on the edges that remain).

### Normals

Every mesh is shaded with smooth normals up to a 40° angle between faces. Custom normals override
this per corner:

- **Harden Normals**, **Average Normals**, **Average Normals by Face Area** and **Reset Normals**
  act on the selected vertices, edges or faces, or on the whole mesh in object mode, as one step.
- **Flip Normals** turns faces round.
- Custom normals survive flips, arrays, symmetry, moves and saving; tools that rebuild faces drop
  them on the new faces.

### Transferring between meshes

- **Transfer Positions** and **Transfer Normals** look each point up at the closest point of the
  source mesh's surface (any topology). **Copy Positions by Point Order** copies a shape between
  meshes with the same points.
- **Transfer UVs** (UV menu) copies UVs the same way (see the UV section).

Select the source first, then the target.

### Cleanup

Every result is rebuilt and checked, so an operation cannot leave broken topology behind;
non-manifold and lamina faces are repaired. Patches and Cleanup finds n-gons, triangles, open
borders, faces with no area and poles. **Clean Up Mesh** welds close vertices and removes faces
with no area.

### Mesh booleans

Booleans are done with the Boolean generator (Create ▸ Generators ▸ Add Boolean), then Bake to
Mesh if you want an editable result. Booleans need closed meshes; there are no booleans on
selected faces or open meshes.

## Deformers, fields, cloners and effectors

### Deformers

A deformer sits under the mesh it bends. **Create ▸ Deformers**:

| Deformer | Does |
|---|---|
| Bend, Twist, Taper, Shear, Bulge, Squash | Shape changes in the deformer's own frame |
| Ripple | Waves across the surface |
| Round | Pushes the shape towards a sphere |
| Smooth | Smooths, by passes and strength |
| Relax | Smooths while keeping the volume |
| Delta Smooth | Smooths only what the deformers before it did |
| Displace | Moves points along their normals by seeded noise or by falloff fields (so a Picture field displaces by an image) |
| Shrink Wrap | Pulls points onto a target object (nearest point, or along the deformer's Y axis), with an offset |
| Wrap | Binds points to a target surface (**Bind Wrap**) and follows it as it moves and deforms |
| Collision | Keeps points outside (or inside) a target object, then relaxes the dent |
| Along Spline | Lays the mesh along a spline, with a start, a roll and an option to fit the curve's length |
| Explode | Breaks the mesh into faces that fly away from the deformer, with spin and a fall |
| Formula | Moves points by a formula of their place, index and the time |

Bend, Twist and Taper (and the others with a box) work limited (held past the box), unlimited
(carry on) or within the box only, over a box fitted to the mesh or one of their own size.

Deformers, blend shapes, lattices, clusters and skins share one stack per mesh. **Move Deformer
Earlier** and **Move Deformer Later** (Rig menu) reorder it.

**Deformer weights**: **Paint Deformer Weights** (Create ▸ Deformers) paints, per point, how much
of the deformer's move each point takes. Hold Ctrl to take away; a stroke is one undo step.
Properties can also fill, set on the selected points, invert, smooth or clear the weights.

### Falloff fields

A field limits where a deformer or clone modifier acts. Put it inside the deformer or modifier.
**Create ▸ Fields**: Sphere, Box, Linear, Noise, Radial, Cylinder, Cone, Capsule, Torus, Random,
Formula and Picture.

- Every field has a remap curve.
- A **Picture** field lays a loaded image across its plane (optionally repeated) and uses its
  brightness.
- Several fields in one deformer or modifier form a list of **falloff layers**: each has an
  on/off switch, a blend (multiply, add, subtract, smallest or largest) and an opacity, and the
  list can be reordered by keyboard.

### Clones

**Create ▸ Clones** adds a Clones object that copies the objects inside it. Layouts: Linear,
Radial, Grid, Honeycomb, Scatter, Surface and Vertices. Layouts are seeded and capped at 10,000
clones. Clones share one mesh, so they are cheap to draw.

### Clone modifiers

Clone modifiers change the clones of the Clones object they sit in: their position, rotation,
scale and tint, stacked in order. Modes: Plain, Random, Noise, Step, Delay (follows the timeline),
Target, Formula (from the clone's index, count, place and the time) and Time (a steady change per
second from a start time).

- Fields inside a modifier weigh each clone.
- **Pick Clones** (Create ▸ Clones) lets you click clones in the view to give them a weight of 1 or
  0; Properties also takes weights for typed ranges such as `0-4, 7, 10-20:2`.

### Tracing clones

- **Trace Clone Paths** steps through the playback range and makes one spline per clone along
  where it went (up to 256 clones and 2,000 frames).
- **Connect Clones** makes one spline through the clones as they are now.

## Splines and NURBS

### Spline objects

A spline is a curve without a surface. The **Spline** menu adds them: Add Circle Spline, Add
Rectangle Spline, Add Star Spline, Add N-Side Spline, Add Arc Spline, Add Helix Spline, Add Text
Spline, Add Empty Spline, Add NURBS Circle Spline and Add NURBS Curve Spline.

- Each primitive has a Properties page, a choice of plane (XY, YZ or ZX) and a choice of how many
  intermediate points the curve gets (fixed, uniform length or adaptive).
- A **Text** spline gives the outlines of letters (holes included) in any font the app carries.
- **Make Spline Editable** turns a primitive into points and handles.

### Drawing and editing points

- **Pen Tool** (Shift+P): click adds a point, a drag pulls out a smooth handle, clicking the first
  point closes the curve; Enter finishes, Backspace removes the last point, Esc stops.
- On the selected spline, drag points and handles in the view's plane, double-click to insert a
  point, press Delete to remove points.
- Properties lists every point with number fields and the handle mode, and switches a curve
  between polyline, Bézier and B-spline.

The pen does not snap, and points cannot be box-selected.

### Spline operations

From the Spline menu (also the palette and Properties), each one undo step:

- **Reverse Spline**, **Chamfer Points**, **Fillet Points**.
- **Convert Spline to Polygon**, **Convert Spline to Mesh** (a flat mesh, holes kept).
- **Offset Spline** (sideways in the curve's plane) and **Outline Spline** (an open curve becomes a
  closed band, a closed one a ring), by an offset distance set in Properties.
- **Spline Union**, **Spline Difference** and **Spline Intersection** of two or more closed curves,
  giving a new spline with holes kept. Results have straight edges.

### Surfaces from splines

Put splines inside these generators (Spline menu); the surface follows when you edit the splines:

- **Extrude**: along an axis, with steps, caps, holes from nested splines and an optional cap bevel.
- **Revolve**: around an axis, at any angle, with caps.
- **Loft**: through several section curves, smooth or straight, with caps.
- **Sweep**: profiles along a path, with end scale, twist and roll.

The **Along Spline** deformer bends a mesh along a spline, and **Follow Spline** (Rig menu) moves an
object along one (see [Rigging and animation](#rigging-and-animation)).

### NURBS curves

**NURBS Circle** (an exact circle) and **NURBS Curve** (a free cubic) are spline kinds:

- Degree 1 to 9, every control point and weight editable by number in Properties.
- Knots can be inserted without changing the shape.
- A tolerance sets how closely the curve is followed when it is drawn and meshed.
- They feed the spline generators above; Make Spline Editable turns one into ordinary points.

### NURBS surfaces

- **NURBS Sphere**, **NURBS Cylinder**, **NURBS Torus** and **NURBS Patch** (Create ▸ Generators):
  every control point, weight and knot is editable.
- From NURBS splines (Spline menu): **NURBS Loft**, **NURBS Extrude**, **NURBS Revolve**, **NURBS
  Planar** (a flat closed outline that is star-shaped around its centre) and **NURBS Birail** (a
  profile along two rails).
- A NURBS object is meshed live within its **Tolerance** (Properties). **Bake to Mesh** makes an
  editable mesh.

### Trimming, projecting and joining

- **Project Curve onto Surface** and **Project Curve Along the View** lay a NURBS spline onto a NURBS
  object as a new spline.
- **Trim Surface with Curve** keeps what lies inside a closed NURBS spline projected onto the
  surface; **Cut Hole with Curve** cuts it out. Up to 64 trims per surface, listed in Properties
  with Remove Trim. Trims follow the surface when its control points move. A projection across a
  closed surface's seam is refused.
- **Stitch Selected Surfaces** (Properties) joins NURBS surfaces into one mesh without cracks.
- **Rebuild Surface** (Properties) remakes a NURBS object as a plain surface of a chosen degree and
  point count; its trims move with it.

There is no surface fillet yet.

## Sculpting

![The Sculpt workspace: the Brushes panel on the left, a dense mesh being sculpted in the viewport, and Properties on the right](images/guide-sculpt.png)

Switch to the Sculpt workspace (Ctrl+2) with a mesh selected. Drag over the surface to sculpt.
**Ctrl inverts** the brush and **Shift smooths**. `[` and `]` make the brush smaller and larger.

### Brushes

The Sculpt menu and the Brushes panel list twenty-four brushes:

| Brush | Key | Brush | Key |
|---|---|---|---|
| Draw | D | Plateau | |
| Clay | C | Fill | |
| Smooth | S | Surface Grab | |
| Inflate | I | Gouge | |
| Grab | G | Slide | |
| Pinch | P | Bulge | |
| Flatten | L | Rotate | |
| Crease | K | Elastic Move | |
| Mask | M | Scrape | |
| Pull | H | Restore | |
| Trim | T | Cloth | |
| Polish | O | | |
| Buildup | B | | |

- **Elastic Move** moves a region smoothly while keeping its volume.
- **Restore** brushes the surface back to its stored morph target (see below).
- **Cloth** pushes the surface along the stroke while keeping edge lengths, so it folds and
  wrinkles instead of stretching.

### Brush settings

In the Brushes panel:

- **Radius** and **Strength**, each with a slider.
- **Falloff curve**: Smooth, Dome, Linear, Sharp, Flat, Shoulder or Needle, plus a **Hardness**
  that keeps full strength over part of the radius.
- **Stamp**: None, Noise, Rings, Square, eight built-in pictures (Dots, Scales, Cracks, Weave,
  Pores, Star, Stripes, Honeycomb) or your own (**Import Stamp Picture…** reads PNG, JPEG, EXR and
  other images as grey, kept with the project). **Stamp turn** rotates the stamp.
- **Stroke**: Spaced (with a dab spacing), Dots, Spray (with a scatter), Trail (a stabilized line
  with a leash), Drag out (one dab sized by the drag) and Curve (draw the line first; on release,
  dabs are placed evenly along a smooth curve through it).
- **Pen pressure**: "Pressure sets strength" and "Pressure sets size". A device that reports no
  pressure counts as full pressure.
- **Presets**: ten built-in presets; Save Preset keeps your own (in the preferences).

### Symmetry

- **Toggle X Symmetry** (X) mirrors strokes across X; Y and Z are in the Brushes panel.
- **Radial copies** repeat every dab 2 to 64 times around an object axis, together with the
  mirrors.

### Masks

A mask protects the surface from brushes.

| Action | Shortcut |
|---|---|
| Mask Brush | M |
| Clear Mask | Alt+M |
| Invert Mask | Ctrl+9 |
| Grow Mask, Shrink Mask | Ctrl+], Ctrl+[ |

**Mask All** is in the Sculpt menu; **Blur Mask**, **Sharpen Mask**, **Mask Hollows** and **Mask
Ridges** are in the command palette; **Mask Occlusion** is in Sculpt ▸ Patches and Visibility.

### Region tools

Sculpt ▸ Patches and Visibility, and the Brushes panel:

| Tool | Shortcut | Does |
|---|---|---|
| Brush Tool | Shift+B | Back to the brush |
| Rectangle Mask Tool | Shift+R | Drag a rectangle to mask |
| Lasso Mask Tool | Shift+A | Draw an outline to mask |
| Rectangle Hide Tool, Lasso Hide Tool | | Hide what is inside |
| Clip Line Tool | | Drag a line: the side to its right is flattened onto the plane through it (left with Ctrl) |
| Trim Line Tool | | Cuts that side away |
| Split Line Tool | | Splits the mesh there and keeps both sides |
| Deform Tool | | A sideways drag bends, twists, tapers, shears, bulges or squashes the whole mesh |
| Region by Numbers… | Ctrl+Shift+R | The keyboard path for rectangles and outlines |
| Clip, Trim or Split by Plane… | Ctrl+Shift+P | The keyboard path for the line tools, by axis, view or typed normal |
| Deform by Numbers… | | The keyboard path for the Deform tool |

The mask holds vertices in place and hidden parts stay put. Trims and splits are history steps.

### Patches and visibility

Patches are groups of faces. In Sculpt ▸ Patches and Visibility:

- **Sculpt Patches by Angle**, **by UV Island**, **by Part**, **Sculpt Patch from Mask**.
- **Hide Patch Under Pointer** (Shift+H), **Isolate Patch Under Pointer** (Shift+I), **Show All**
  (Alt+H), **Invert Visibility**, **Hide Masked**.

Hidden faces are skipped by picking and brushes and saved with the sculpt.

### Detail levels

**Detail levels** let you sculpt at several resolutions of the same mesh:

- **Detail Level Up** (Page Up) subdivides and moves to the finer level.
- **Detail Level Down** (Page Down) returns to a coarser level; detail you sculpted stays and
  follows coarse edits.

### Shape layers

**Shape layers** record strokes as named offsets you can dial in and out:

- **Add Shape Layer**, then sculpt: strokes go into the selected layer.
- Each layer has a strength from −1 to 1, and can be merged into the sculpt or removed.

Shape layers have no mask of their own, and they must be merged before stepping down a detail
level.

### Morph target

- **Store Morph Target** keeps the current shape.
- The **Restore** brush brings the surface back to it; inverted, it pushes away.
- **Switch with Morph Target** swaps the shape and the target; **Clear Morph Target** forgets it.

Changing the detail level drops the morph target.

### Live detail

**Live Detail** (Shift+L) splits the triangles under the brush down to a detail size as you
sculpt. With **Collapse short edges** (on by default) it also merges edges much shorter than the
detail size and turns edges to even out the triangles, so a stroke with a larger detail size
makes the surface coarser again. Borders, patch borders, UV seams and masked parts keep their
shape; UVs are kept. Live detail waits until every hidden part is shown. With detail levels it
stays off and offers **Collapse to This Level**, which keeps the level shown as the mesh and drops
the others (one undo step).

### Remeshing and reducing

| Command | Where | Does |
|---|---|---|
| Even Remesh | Ctrl+R | Rebuilds a closed mesh as even quads, keeping its volume within 0.05 %; drops UVs and patches |
| Decimate | Sculpt ▸ Patches and Visibility | Keeps a share of the triangles, holding open edges, UV seams, patch lines and vertex colours; "Keep detail where masked" keeps more where you masked |
| Project Detail | Sculpt ▸ Patches and Visibility | Moves the sculpted mesh onto another object's surface, within a reach; the mask protects |
| Extract Shell from Mask | Sculpt ▸ Patches and Visibility | A new thickened object from the fully masked faces |
| Close Holes | Palette, Brushes panel | Fills every hole, or those up to a number of edges |

### Performance

On the test machine (RTX 4090), the viewport kept 283 frames per second while sculpting a
2.0-million-triangle mesh, and a dab on a 1-million-quad mesh took 0.2–0.4 ms in the engine and
about 1.2 ms in the app. At 12.6 million triangles the window sculpted at about 60 frames per
second. Sculpt strokes are journaled, so a crash loses none of them.

## UVs, painting, texturing and baking

### UVs

Every primitive starts with UVs, and most edits carry them along. Some edits make simple UVs
(extrude walls, bridges) or none (Even Remesh, live detail); unwrap again after those.

The **UV** menu (and the UV workspace, Ctrl+4) has:

| Action | Shortcut |
|---|---|
| UV Editor | Ctrl+Shift+U |
| Mark Seam, Clear Seam | Alt+M, Alt+Shift+M |
| Mark Seams by Angle | |
| Unwrap UVs | Alt+U |
| Unwrap UVs (Angle-Based) | |
| Unwrap UVs by Polygon Groups | |
| Relax UVs, Straighten UVs, Stitch UV Islands | |
| Transfer UVs | |
| Pack UV Islands | Alt+P |
| Project UVs: Planar, Box, Cylindrical, Spherical, From View | |
| Export UV Layout… | |

- **Seams** show red in the viewport.
- **Unwrap UVs** flattens with a conformal solver; **Unwrap UVs (Angle-Based)** uses an
  angle-based solver (an island that does not converge falls back to the conformal solver, and the
  report says so). **Unwrap UVs by Polygon Groups** makes one island per patch.
- **Pack UV Islands** lays islands out with a margin, optional rotation and even texel density;
  the Pack Options popover sets them, plus UDIM tiles.
- **Project UVs: From View** projects as the active view sees the mesh.
- **Transfer UVs**: select the mesh with the UVs first, then the one to give them to.
- **Export UV Layout…** writes the UV outlines as SVG or PNG (one file per UDIM tile when asked).

### The UV Editor

The UV Editor window selects UV Vertex, UV Edge, UV Face and UV Island elements (click, box or
keyboard), and moves, rotates and scales them by dragging, keys or numbers. It also has Pin and
Unpin, Weld, Flip U and Flip V, the unwrap solver choice, the UDIM tiles box, a checker background,
heat maps of angle, area and stretch distortion, texel density numbers, and **Checker in the 3D
view**, which draws the checker on every mesh with UVs. Every edit is an undoable history step.

UDIM tiles are numbered from 1001, ten to a row. Materials do not read UDIM image sets yet.

### Vertex colour painting

The Paint workspace (Ctrl+3) paints a colour per face corner:

| Action | Shortcut |
|---|---|
| Vertex Paint Brush | B |
| Fill Selection with Colour | Alt+F |
| Fill All with Colour | Shift+F |
| Paint Radius Bigger, Paint Radius Smaller | Alt+], Alt+[ |

The Paint panel has colour fields (red, green, blue, alpha), a hex field, swatches, Paint or Erase,
radius, strength, falloff, and "Pressure sets strength". Each stroke is one undo step. Colours show
tinted in the viewport and go into glTF exports. **Export GLB for TextureCraft…** writes a GLB for
texture painting in that app. ModelCraft itself does not paint image textures.

### Baking maps

**UV ▸ Bake Maps…** (also the Rendering menu) bakes from dense meshes onto a target's UV layout:

- Maps: normal, displacement, occlusion, curvature, cavity, colour, thickness and edges.
- Settings: width and height, cage distance, ray distance, occlusion rays, padding, flip the normal
  map's green channel, and Write EXR files (32-bit float) instead of PNG.
- Select the target (which needs UVs), then either select the dense meshes too or tick "Bake from
  every other visible surface".
- **Attach the maps to the target's material** links the normal, colour and occlusion maps into
  the target's material graph in one undo step.
- **Bake Maps Now** starts the bake on a worker thread; **Cancel Bake** (or Esc) stops it.

Also in the Bake Maps window and the menus:

- **Bake Vector Displacement** writes what a shape layer added as full 3D offsets, in tangent or
  object space, as a float EXR.
- **Vertex Colours to Texture** writes the corner colours out through the UVs as a PNG.
- **Texture to Vertex Colours…** reads a picture through the UVs into the corner colours.

## Materials, node editors and tags

### Materials

Every object has a material in Properties (Material page): base colour, metallic and roughness,
plus coat, sheen, transmission, index of refraction, emission, and the tint light takes inside a
transparent object (a colour and a distance, so water and tinted glass darken with depth).

**Subsurface** lets light go into the object and scatter inside before it comes out somewhere
else, as in skin, marble, milk and wax: thin parts glow when lit from behind and shadow edges turn
soft and coloured. **Subsurface colour** is the colour the object shows; **Subsurface distance**
is how far light travels inside before it scatters, in scene units; **Distance by colour**
stretches that distance per channel (in skin red goes furthest); **Scatter direction** makes the
light inside scatter backwards (below 0) or onwards (above 0). The object should be closed. Only
renders show it; the viewport and exported files show the base colour.

- **Copy Material to Selection** puts the active object's material onto the others.
- **Material Preset: Water**, **Material Preset: Sea water** and **Material Preset: Clear glass**
  (Rendering menu, Create ▸ Materials) set the whole selection, in one undo step. So do
  **Skin**, **Marble** and **Milk**, from laboratory measurements of those substances for a scene
  measured in metres (scale **Subsurface distance** with your model if it is not), and **Jade
  wax**, a green translucent chosen by eye.
- A MaterialCraft `.mcmat` file can be linked on a material; the path tracer reads its base colour,
  roughness, metallic, normal, height and opacity maps. The viewport shows the flat colour.

The viewport shows base colours (and the base colour of a material graph through the UVs), with
studio lighting; the full material shows in the Render View.

### Material Nodes

**Material Nodes…** (Rendering menu, Window menu) edits a material graph:

- **Add Material Graph** gives the active object a graph; **Remove Material Graph** takes it away.
- A strip at the top shows every material in the scene; click one to work on it.
- Nodes: number, colour, noise, ramp, mix, math, image and normal map, feeding one surface node
  (base colour, metallic, roughness, emission, normal). Image nodes read PNG, EXR and HDR files.
- The **Canvas** view (the default) draws wires; link by dragging, or port to port from the
  keyboard. Shift+A opens a searchable node browser. The **Cards** view shows a card per node with
  a thumbnail and a list for each input that chooses what feeds it.
- Every edit is one undo step. Graphs with loops or too many nodes are refused.

There are no node groups or copy and paste.

### Scene Nodes and Attribute Nodes

- **Scene Nodes…** (View and Window menus) shows every object as a node with its parent link, so
  you see deformers, fields and modifiers feeding their objects. Add primitives and groups from the
  browser (Shift+A), remove objects, and make or cut parent links by dragging or from the keyboard.
- **Attribute Nodes…** wires any keyable number of any object into any other: Read Attribute and
  Drive Attribute nodes, with Math, Function, Clamp, Remap, Condition, Distance, Number and Time
  nodes between them. Each link is one undo step; loops are refused. A socket carries one number,
  so vectors and colours connect channel by channel.

### Formulas in fields

Type `=` into any keyable number field in Properties to drive it with a formula, for example
`=@Lever.rotate.z * 2`. Formulas read the frame, the time and any attribute of any object, with
arithmetic, comparisons and 24 functions. Errors and cycles show in the field. Driven keys (a
value driven through a curve by another attribute) work the same way.

### Tags

Tags give an object a behaviour. **Create ▸ Tags** or Properties (Tags page, Add Tag):

- **Display**: the object's own display mode.
- **Render**: keeps the object out of renders (also the "in renders" switch in the scene tree).
- **Protection**: refuses changes to chosen channels (**Protect or Unprotect** in Organize).
- **Look At**: keeps the object aimed at another (select the objects, then the one to look at).

Each tag shows as a mark in the scene tree row.

## Rigging and animation

### Joints and skinning

The **Rig** menu:

- **Add Joint** (J) adds a joint (a chain when one is selected); **Place Joints by Clicking** adds
  them by clicking in the viewport. **Orient Joints** aims joints at their children;
  **Mirror Joints Across X** mirrors and renames.
- **Bind Skin** binds the selected mesh to joints (automatic weights by heat over the surface, or
  by distance); **Unbind Skin** removes it.
- **Volume-Preserving Skin** switches a skin to dual-quaternion blending, which keeps limbs from
  collapsing when they twist.
- **Paint Skin Weights** paints a joint's weight on the posed mesh, with radius, strength and
  subtract; each stroke is one undo step.
- **Normalize Skin Weights**, **Prune Small Skin Weights**, **Mirror Skin Weights Across X**.
- **Copy Skin Weights to Selected** gives another mesh the weights at the closest point of the
  bound mesh.

### IK and constraints

- **Add IK to Joint Chain**: two-bone chains with a pole, or longer chains; Stretch to Reach and
  joint limits are in Properties. The IK weight blends between the joints' own rotations and the
  solved ones, and can be keyed.
- **Add Spline IK to Joint Chain** lays a chain along a spline, with stretch, twist and a keyable
  blend.
- **Match FK to IK** and **Match IK to FK** switch without a jump.
- **Constrain Position**, **Constrain Rotation**, **Constrain Scale**, **Constrain as Child** and
  **Constrain to Look At**: several weighted sources, kept offsets, a keyable weight. Cycles are
  reported and skipped.
- **Follow Spline** puts an object at a point along a spline, optionally turned along the curve,
  and keys it from start to end over the playback range.
- **Bake Constraints to Keys** turns solved motion into keys and switches the constraints off;
  **Remove Constraints** removes them.

### Blend shapes, lattices and clusters

- **Add Blend Shape from Mesh** makes a target from another mesh with the same points; **Add
  In-Between Shape from Mesh** adds an in-between at a chosen weight. Weights are keyable.
- **Add Lattice** puts a lattice of up to 8 cells per axis around a mesh; its control points are
  moved by number in Properties and can be keyed. The cage is drawn, but its points cannot be
  picked in the viewport.
- **Add Cluster from Vertices** makes weighted points follow an object.

### Motion capture and retargeting

- **Import Motion Capture…** reads a BVH file as joints keyed every frame.
- **Retarget Motion to Selected Skeleton** pairs joints by name (ignoring case, namespaces and
  punctuation) and transfers the motion, scaling the root's movement by the skeletons' heights.
- **Keys from Simulation** turns a baked rigid body into transform keys.

### Keys

Every number an object stores can be keyed: transforms, visibility, material, primitive
parameters, history steps and deformers.

| Action | Shortcut |
|---|---|
| Key Transform | K |
| Toggle Auto-Key | Shift+K |
| Play / Pause | Shift+Space |
| Next Frame, Previous Frame | . (period), , (comma) |
| Next Key, Previous Key | Alt+., Alt+, |
| Go to Start, Go to End | Shift+, , Shift+. |
| Animation Panel | Ctrl+Shift+T |

- **Auto-Key** sets keys whenever you change a transform or an already animated value.
- The **key marker** beside a field in Properties shows not animated, animated, or key on this
  frame. With the field focused, Enter or Space keys or removes the key here; Shift shows the
  curve. Falloff, clone-modifier and physics fields have no marker yet.

### The Animation panel

![The time bar and the Animation panel under the viewport, with the Key Sheet's key diamonds and the playback controls](images/guide-timeline.png)

The Animation panel (Animate menu, Ctrl+Shift+T, or the time bar's button) holds the timeline, the
Key Sheet and the Curve Editor:

- **Timeline**: frames per second, start and end of the playback range, and the playback mode
  (Play once, Loop, Back and forth). The ruler is a keyboard slider.
- **Key Sheet**: a row per curve with key diamonds. Select keys by click, box or Select All Shown
  Keys; move, scale (**Scale Keys** around the current frame) and shift (**Shift Keys**) them;
  **Delete Selected Keys**, **Copy Selected Keys** and **Paste Keys at Current Frame** (also onto
  another object). Every action works by pointer, keyboard or typed numbers.
- **Key fields**: frame, value, interpolation (Stepped, Linear, Curved) and tangents (Automatic,
  Flat, Free, Split, with handle weights and slopes).
- **Outside the keys**: Hold, Continue, Repeat, Repeat with offset, Back and forth.

### The Curve Editor

![The Curve Editor with coloured curves, a value axis, and key and tangent fields](images/guide-curve-editor.png)

The Curve Editor draws the selected curves in colour on a value axis. Drag keys and handles, or
type every value. Zoom In, Zoom Out, Fit Range, Zoom Values In, Zoom Values Out and Fit Values
control the view; Highest value shown and Lowest value shown set it by hand. It shares the bottom
panel with the Key Sheet.

Cleanup: **Smooth Rotation Keys** removes whole-turn and flip jumps from rotation curves.

### Animation layers

In the Animation panel:

- **Add Layer** makes a layer whose keys are added to the animation below; **Layer Replaces** makes
  its curves replace it instead.
- Each layer has a weight (keyable with **Key Layer Weight**, so it can fade over time), **Mute
  Layer**, **Solo Layer** and **Lock Layer**, and **Move Layer Up** / **Move Layer Down**.
- Keys go to the active layer. **Flatten Layers** bakes every layer into the base curves.

### Motion paths and ghosts

- **Show Motion Paths** draws the path of selected moving objects in the viewport, with a tick per
  frame and a mark per key.
- **Show Ghosts** draws three steps before and after the current frame (joints as bones, other
  objects as axis crosses).

Paths cannot be edited in the viewport.

### More animation tools (Animate menu)

- **Turntable**: one turn about Y over the playback range, repeating.
- **Pose Library**: Save Pose for the selected objects, Apply or Apply to Selected (optionally
  blended part of the way, and Key when applying), Rename Pose, Remove Pose, and Export Library… /
  Import Library… as a `.mcposes` file.
- **Capture Preview**: records the active view frame by frame to an MP4 movie or numbered PNG
  pictures (Use Playback Range, or a first and last frame). Esc or Stop Capture ends it early.
  There is no sound track.
- **Camera Sequencer**: shots name a camera over a range of frames (Add Shot). While the frame is
  in a shot, renders look through that shot's camera; **View Follows Shots** makes the active view
  do the same, so playback and Capture Preview cut too.
- **Sound**: the Animation panel's Add Sound… links one sound file (WAV, AIFF, MP3, AAC, Opus or
  Ogg Vorbis) to the scene, with a start frame, Mute Sound and Remove Sound. It is drawn as a
  waveform under the ruler and played in step with playback. The sound is linked, not stored in
  the project.

## Simulation, particles, hair and fur

### Simulations

The **Simulate** menu adds a simulation to the selected mesh, and the **Simulation** panel
(Simulate ▸ Simulation Panel) edits it:

| Command | Simulates |
|---|---|
| Add Rigid Body | A body that falls and collides (box, sphere, hull or mesh shape; mass, friction, bounciness, damping, sleeping, collision groups) |
| Add Collider | A passive body that follows its keyed animation |
| Add Cloth | Stretch, shear and bend stiffness, pins, collisions with friction, self collision, wind and tearing |
| Add Soft Body | A closed mesh that keeps its volume and springs back to its shape (Keep volume, Keep shape, Inflate) |
| Add Liquid | Liquid that fills a mesh or pours from its surface, shown as a surface mesh or as drops |
| Add Rope | A spline that hangs and swings, pinned at the start or end |
| Add Smoke, Add Fire | A gas on a grid around the mesh, with buoyancy and burning fuel |
| Add Particles | A particle system (see below) |

- **Joints** between rigid bodies (fixed, hinge, ball, slider, spring, to another body or the world)
  are added and edited in the Simulation panel, with limits, motors and springs.
- **Bake Simulation** (Ctrl+Alt+B) runs the simulation in the background with a progress bar and
  caches every frame; **Cancel Simulation** (or Esc) stops it; **Play Simulation Cache** plays from
  the first frame; **Clear Simulation Cache** throws it away. A cache is marked out of date when its
  settings change, and is saved with the project.
- Simulations are deterministic: the same scene and seed give the same result.

Cloth tools:

- **Pin Selected Cloth Vertices**, **Release Selected Cloth Vertices**, **Pin Sculpt-Masked Cloth
  Vertices**, **Release Sculpt-Masked Cloth Vertices**.
- **Paint Pin Weights** paints soft pins (Ctrl erases); the **Cloth Pins** window types a weight for
  the selected vertices.
- **Grab Cloth** records a drag on the cloth (while the timeline plays) as a hand that every bake
  replays; Shift at release holds it there. **Move Cloth Vertices** does the same from typed
  numbers. **Clear Cloth Grabs** removes them. The cloth is not solved live during the drag; it is
  baked again afterwards.
- With "Pushes rigid bodies" on, a cloth's weight and knocks move the rigid bodies it touches.

Limits: smoke and fire are shown as small tinted cubes, not as a rendered volume, and there are no
colliders inside the gas. Liquids have no foam or spray. Cloths do not push one another.

### Forces

**Add Gravity Force**, **Add Wind Force**, **Add Turbulence Force**, **Add Vortex Force**, **Add
Attractor Force** and **Add Drag Force** (Simulate menu) add force objects. They act from where they
are and which way they point, with a falloff radius, on particles, cloth, hair dynamics and rigid
bodies. A force can be moved with keys, and its strength keyed (a gust, a ramp).

### Particles

A particle system emits from a point, a surface or a volume: rate, burst, lifetime, speed and spread
(each with a variation), inherited emitter speed, colour by age or speed, size over life, collisions
with bounce and friction against any mesh, and force objects. Particles are drawn as instances of
a sphere, or of a mesh you put inside the system, in the viewport, exports and renders. Up to a
million particles per system.

### Hair

The **Hair** menu (and the Groom workspace, Ctrl+6):

- **Add Hair** grows seeded guides on the selected mesh (count, length, jitter, density map).
  **Regrow Guides** grows them again; **Remove Hair** removes them.
- **Groom with the Pointer** (Alt+H) turns on the hair brushes: Comb, Cut, Length, Puff, Smooth,
  Clump and Frizz Hair Brush. Shift smooths, Ctrl inverts. **Larger Hair Brush** and **Smaller Hair
  Brush** change the size, **Hair Symmetry X / Y / Z** mirrors, and **Hair Mask All**, **Hair Mask
  Invert** and **Hair Mask Clear** protect guides. **Apply Hair Brush to All Guides** (Alt+Enter)
  applies the current brush without dragging. Each stroke is one undo step.
- **Show Hair Strands** and **Show Hair Guides** switch the drawing. Render hairs are interpolated
  from the guides (density, clump, frizz, width taper) and drawn on the GPU.
- **Bake Hair Dynamics** simulates the guides with gravity, wind, force objects and collision with
  the emitter; **Clear Hair Bake** removes it.
- **Fur Copies** places a copy of the hair's child object, or a built-in feather card, on each guide
  or hair.
- **Hair to Cards** and **Hair to Tubes** make a new mesh of ribbons or tubes, with UVs along each
  strand. The result is a copy that does not follow later grooming.
- **Grow Fibres** grows tube fibres on the selected mesh as an ordinary mesh you can sculpt,
  optionally only where the sculpt mask is.
- **Import Hair Curves…** reads the curves of a USD groom as guides on the selected mesh.
- **Export Hair as glTF…** and **Export Hair Point Cache…** write the hair out.

On the test machine (RTX 4090), the viewport drew 1,000,000 hair strands at 821 frames per second.

## Rendering

![The Render View showing a path-traced scene, with the lighting, device and sample settings beside the picture](images/guide-render-view.png)

### The Render View

**Render View** (F9, Rendering menu) path-traces the scene progressively: the picture gets cleaner
with every pass.

- **Render** and **Stop** start and stop it; **Update while editing** restarts it when the scene,
  materials or camera change.
- **Lighting**: Studio, Daylight (with Sun height and Sun direction) or Panorama image (Choose
  Panorama… for an HDR picture, with a turn). A scene with light objects is lit by them alone.
- **Device**: Automatic, Processor (CPU) or Graphics card (GPU).
- **Samples**, **Width** and **Height**.
- **Denoise** smooths the noise away while keeping edges and textures.
- **Learn where light comes from** gives cleaner pictures of rooms lit indirectly (on the CPU).
- **Resample direct light** gives cleaner pictures with many lights.
- **Save Image…** saves the picture; **Pictures…** opens the Picture Viewer; **Settings…** opens
  Render Settings.

### Lights

**Create ▸ Lights and cameras**: **Add Point Light**, **Add Spot Light** (cone angle and edge
softness), **Add Area Light** (rectangle, disk or sphere), **Add Sun Light** (apparent size) and
**Add Dome Light** (a colour or a panorama, turning with the object). Lights have colour,
intensity and keys, and are drawn in the viewport. Any object with emission lights the scene too.

### The path tracer

- It renders on the processor (all cores) or the graphics card (Vulkan, Metal or DirectX 12),
  with the same results on both. On the test machine the GPU was 30–50 times faster than the
  24-thread CPU.
- Materials: the full layered surface (coat, sheen, metal, glass with thin film, rough
  transmission with absorption, emission, opacity), image textures, normal maps and bump.
- Hair renders on the CPU path tracer (the GPU hands hair scenes to the CPU).
- Camera objects give depth of field (f-stop, focus distance, aperture blades), white balance and
  lens distortion.
- Render Settings (Quality page) caps the light bounces in total and by kind (diffuse, glossy,
  transmission) and the brightest indirect sample.

Not available yet: adaptive sampling, motion blur, render-time displacement, light linking and
per-light outputs.

### Render Settings and the frame queue

**Render Settings…** (Ctrl+Shift+F9) has six pages; each change is one undo step saved with the
project:

- **Output**: width, height, the camera, exposure in stops, and the view transform: Standard, or
  Film curve (highlights roll off into white).
- **Save**: the format (PNG 8-bit, or EXR float, with half floats and one part per layer as
  options) and where frames are written (a name such as `shot_####.png`).
- **Passes**: the layers an EXR holds beside the picture: albedo, normal, depth, motion, variance,
  and the diffuse, specular and emission light passes, which add up to the picture.
- **Region**: keep only a region of the picture. The whole picture is still rendered and the saved
  picture is cut to it.
- **Quality**: samples per pixel, light bounces by kind, the brightest indirect sample, and
  Denoise finished pictures.
- **Frame Queue**: first frame, last frame and frame step.

**Render Frames to Files** renders the range on a worker thread, with progress; **Cancel Frame
Render** (or Esc) stops it. One frame queue runs at a time.

### The Picture Viewer

**Picture Viewer** (Shift+F9) keeps the recent finished pictures, with a histogram, and compares
two pictures side by side (Split), by difference, or by numbers.

### Rendering from the command line

`modelcraft-cli render scene.modelcraft -o out.png --samples 128` renders a project without the
window. It writes PNG or EXR, renders frame ranges (`--frames 1-24`), picks a camera (`--camera`),
a device (`--device cpu|gpu`), a panorama (`--env`), daylight (`--sun`) and denoising
(`--denoise`). `--nodes` shares one render across several machines running
`modelcraft-cli render-node`; the connection is not encrypted, so use it on a trusted network only.
See [cli.md](cli.md#rendering) for every option.

## Files and exchange

### The project file

A ModelCraft project is a `.modelcraft` file: a ZIP archive holding the scene, stored meshes,
sculpt layers, simulation caches and (optionally) the undo history.

- **Save** writes atomically: the old file stays intact until the new one is complete.
- **Save Incremental** (Ctrl+Alt+S) saves under the next numbered file name and carries on in
  that file.
- **Open Recent** (File menu) lists recent files.
- New, Open, Open Recent and Quit ask **Save changes?** (Save, Don't Save, Cancel) when there is
  unsaved work.

### Autosave and crash recovery

Every command is written to a journal before the next one runs, so a crash loses nothing:

- A saved project's journal sits beside it (`<file>.modelcraft.journal`) until the next save.
- Untitled scenes are journaled in the app's recovery folder, with a snapshot every three minutes.
- After a crash, opening the project shows **Recover unsaved work**: **Recover** replays the journal,
  **Discard** drops it. The journal keeps the work until you choose.
- `modelcraft-cli recover scene.modelcraft` replays the journal from the command line.

Unsaved text in the Scripts window is also kept and comes back at the next start.

### Import and export

**File ▸ Import…** (Ctrl+I) and **File ▸ Export**:

| Format | Import | Export | Notes |
|---|---|---|---|
| glTF 2.0 (`.gltf`, `.glb`) | Yes | `.glb` | Skins, blend shapes and one animation clip come in and go out; vertex colours too. Export triangulates |
| Wavefront OBJ | Yes | Yes | Quads kept |
| STL | Yes | Yes | |
| PLY | Yes | No | |
| FBX | Binary and ASCII 6.x/7.x | FBX 7.4 ASCII | Meshes with quads, UVs, normals, material colour, hierarchy |
| 3MF | Yes | Yes | One object per mesh, base colours, Z up and a named unit |
| USD (`.usda`, `.usdz`) | Yes | Yes | Hierarchy, transforms, meshes with UVs, preview-surface materials; sublayers, references, payloads and variants are read; scene variants are written as a variant set |
| USD binary (`.usdc`) | Yes | No | |
| Alembic (`.abc`) | Yes | Yes | Export samples every frame of the playback range for animated scenes. Import reads the first frame only |

**File ▸ Exchange Settings** sets the **Up axis** (From the file, Y up, Z up) and the **File unit**
(metres, centimetres, millimetres, inches) used when reading and writing.

Exports write a pivot into the object's transform, and a file reference as its contents.

### File references and proxies

**File ▸ Reference File…** (Ctrl+Alt+I) brings in a mesh file, or another `.modelcraft` project, as
a group of locked objects that stays linked to the file:

- **Reload References** (Ctrl+Alt+R) reads changed files again; opening a project says which
  referenced files changed or are missing.
- **Show Reference as Boxes** shows the contents as boxes; **Unload Reference** keeps one box that
  never renders; **Show Reference in Full** brings it back.
- **Change Referenced File…**, **Edit Referenced Project**, **Follow Referenced File** (reload when
  the file changes) and **Make Reference Local** (keep the objects, drop the link).
- The contents are kept in the project, so a missing file loses nothing.

### Live link

**File ▸ Live Link ▸ Send to Live Link** (Ctrl+Alt+L) sends the selected objects (or the whole
scene) as a GLB to a folder that running applications share. The Live Link submenu lists what has
been sent; choosing one brings it in as a reference that reloads whenever it is sent again. The
protocol is plain files, so any app can take part ([live-link.md](live-link.md)).

### Asset Library

**File ▸ Asset Library ▸ Asset Library** (Ctrl+Shift+L) shows the scenes, models, materials and
panoramas in the folders you add (**Add Library Folder…**; **Rescan Asset Library** looks again).
Search and filter by kind. Enter imports a model, opens a scene, applies a material to the
selection, or lights the Render View with a panorama.

## Scripting and automation

![The Scripts window with a script in the editor and its output below, an error linked to its line](images/guide-scripts.png)

### The Scripts window

**Scripts Window** (Ctrl+J, Scripts menu) is an editor for scripts in Rhai, a small scripting
language. Everything a script changes is an ordinary command, so it is undoable like your own
edits.

| Key | Does |
|---|---|
| Ctrl+Enter | Run Script |
| Ctrl+Shift+Enter | Run Selection |
| Ctrl+S | Save the script file |
| Esc | Close the window and return to the viewport |

The Output panel shows `print` lines, warnings and errors; click an error to go to its line.

```rhai
undo_group("Staircase", || {
    for i in 0..12 {
        let s = add_primitive("cube", "Step " + i);
        scale_to(s, 1.0, 0.1, 0.3);
        move_to(s, 0, 0.2 * i, 0.3 * i);
    }
});
```

- **The scripts folder** (shown at the bottom of the Scripts menu) holds your `.rhai` files; they
  appear in the Scripts menu, files in a `quick` subfolder appear on the Quick Scripts strip (Show
  Quick Scripts), and `startup.rhai` runs when the app starts. **Reload Scripts** looks again.
- **Tools**: a script can register its own commands with `register_tool`; they appear in the
  Scripts menu under Scripted Tools.
- **Callbacks**: `on_selection_changed`, `on_scene_changed`, `on_scene_loaded` and
  `on_frame_changed` run a function when those things happen.
- **Sandbox**: scripts have time and size limits, no network and no access to programs. They may
  read the script's and the project's folders, and write only when you tick "Allow writing files".

The full function list is in [scripting-api.md](scripting-api.md).

### Macros

**Record Macro** (Scripts menu, palette, or the Scripts window) records what you do; choose **Stop
Recording Macro** to end it, and the macro opens in the Scripts window as a script. It replays as one
undo step, works on whatever is selected, and **Save as Tool** puts it in the Scripts menu or the
Quick Scripts strip.

### The Quick Bar

Any command can be a button on the **Quick Bar**: tick it in Preferences ▸ Quick Bar, or right-click
a button and choose Remove from the Quick Bar.

### Plugins

A plugin is a folder of scripts with a manifest. **Plugins…** (Scripts menu) opens the Plugins
window:

- **Install from Folder…** checks and installs a plugin; **Reload Plugins** finds new ones.
- Before a plugin runs, the window shows what it asks to do (change your scene, add commands, be
  told about changes, read or write files in the project's folder). **Don't Allow** has the
  focus; **Allow** runs it. The decision is remembered, and an update that asks for more asks again.
- **Turn Off**, **Turn On** and **Remove…** manage installed plugins.
- Plugins can include compiled WebAssembly modules for heavy work, run in a strict sandbox.

See [plugins.md](plugins.md) to write one.

### The command line

`modelcraft-cli` works on projects without opening a window:

```
modelcraft-cli new scene.modelcraft
modelcraft-cli exec scene.modelcraft '{"cmd":"add_primitive","kind":"cube"}'
modelcraft-cli info scene.modelcraft          # the object tree with counts
modelcraft-cli convert in.obj out.glb
modelcraft-cli export scene.modelcraft out.glb
modelcraft-cli render scene.modelcraft -o out.png
modelcraft-cli run-script scene.modelcraft tool.rhai -o out.modelcraft
modelcraft-cli batch-script fix.rhai a.modelcraft b.glb --out-dir fixed
modelcraft-cli recover scene.modelcraft
```

Every change the app makes is a command written as JSON with a `cmd` field; the CLI, scripts,
the crash journal and the control channel all use the same commands. `modelcraft-cli commands`
lists them, and [cli.md](cli.md) describes each.

### The control channel and MCP

Other programs and agents can drive ModelCraft:

- **In the window**: Edit ▸ **Allow Agents to Control ModelCraft** (off by default), or start the
  app with `--control`. The channel listens on the local machine only and needs a fresh token per
  launch. The status bar says when an agent changed the scene, and every change is undoable.
- **Without a window**: `modelcraft-cli serve` (a socket), `modelcraft-cli control` (lines on
  standard input and output), or `modelcraft-cli call engine.execute '{...}'` for one request.
- **MCP**: `modelcraft-cli mcp` is an MCP server for agent clients; with `--app` it drives the
  running window, so an agent and a person work on the same scene.

## Preferences, shortcuts and accessibility

![The Preferences window with its Interface, Appearance, Navigation, Units, Display, Snapping and brushes, and Quick Bar sections](images/guide-preferences.png)

### Preferences

**Preferences…** (Ctrl+,, Edit menu) holds:

- **Interface**: the language. This build ships no translations, so it shows English.
- **Appearance**: the theme (follow the suite, or a suite theme) and the mode (Light, Dark, or
  follow the system).
- **Navigation**: the mouse preset.
- **Units**: the length unit (Metres, Centimetres, Millimetres, Inches, Feet). Scenes are stored in
  metres; the unit changes how lengths read and are typed.
- **Display**: Show the ground grid, Show the axis triad, Wireframe on Selection, Show Patches, and
  Subdivide Smooth Cages on the GPU.
- **Snapping and brushes**: the move, rotate and scale snapping steps, and the brush size.
- **Quick Bar**: tick the commands that get a button.

### Keyboard shortcuts

![The Keyboard Shortcuts dialog listing commands by menu, with a binding being edited and a conflict shown](images/guide-shortcuts.png)

**Keyboard Shortcuts…** (Ctrl+Alt+K, Edit and Help menus) lists every command by menu. Change any
binding; the dialog shows conflicts and keeps saved sets. Bindings can apply everywhere or only in
one context: single letters mean different things in the Model workspaces (Model, UV, Animate,
Groom), Sculpt and Paint, so tool and brush keys are bound per context. While you type in a text
field, single-letter shortcuts go to the field.

### Working from the keyboard

Every action has a keyboard path:

- Every command is in the command palette (Ctrl+K), and most have a shortcut.
- Tab moves between controls; **Focus Next Panel** (F6) moves between panels; Esc closes a dialog,
  menu or tool window and returns focus.
- Every gizmo drag has a numeric alternative (Properties fields, Transform by Numbers, the
  Coordinates panel). Box selections have Region by Numbers, lines have Knife by Numbers and Clip,
  Trim or Split by Plane, and the polygon pen has Polygon by Numbers.
- Keys and curves can be selected, moved and typed in the Key Sheet and Curve Editor without the
  pointer.
- Node editors link ports from the keyboard.
- In tool options windows (Extrude, Bevel, Loop Cut and others), Enter applies and Esc cancels.

### Screen readers

ModelCraft publishes its interface through the platform's accessibility tree:

- Controls have names that start with their visible label, and their state and value.
- The scene tree publishes tree items with their level and selection.
- The viewport publishes a node per object with its selected state.
- Statistics, the measure tool and status messages are announced through a polite live region.

The tree is checked by automated tests; this is not the same as a full test with every screen
reader, so please report what does not work for you.

### Seeing

The dark and light themes keep text at a contrast of at least 4.5:1. The light or dark mode can
follow the system (Preferences ▸ Appearance).
