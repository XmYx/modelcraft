# Feature names

User-visible labels are our own (craft-contrib `standards/naming.md`, RFC-0029). Each distinctive
label was checked on 2026-11-17 against the reference products' terminology and a web search of
trademark registers (USPTO TESS/EUIPO eSearch by term, class 9 software) for live marks covering
3D software. "Generic" means a common technical English term with no single owner. Unclear means no:
such a label is renamed. Internal ids (command names, file keys) may differ from labels.

| Label | Instead of a reference term for | Check | Result |
|---|---|---|---|
| Smooth Cage | a subdivision-surface generator object | No live software mark found; plain descriptive words | Use |
| Build History | construction history | Generic words; "construction history" avoided | Use |
| Scene (panel) | the object manager / outliner | Generic | Use |
| Properties (panel) | the attribute manager / channel box | Generic | Use |
| Patches | polygon groups / face sets | Generic geometry term in this sense; product terms avoided | Use |
| Stamp; Stamp picture, Import Stamp Picture | brush alpha; an imported alpha image | Generic | Use |
| Detail levels | multiresolution / subdivision levels in sculpting | Generic words | Use |
| Reconstruct lower levels | rebuilding the lower subdivision levels of a dense mesh | Generic words; product names avoided | Use |
| Shape layers | sculpt layers / 3D layers with an intensity | Generic words; the reference product's layer names avoided | Use |
| Morph target, Restore brush | a stored shape to brush back to | Generic words | Use |
| Live detail | dynamic topology | No live software mark found | Use |
| Collapse short edges, Collapse to This Level | edge collapse in dynamic topology; collapsing multiresolution levels into the base mesh | Generic words; the reference products' command names avoided | Use |
| Shake | a tag that jitters an object's transform | Generic English word | Use |
| Even remesh | voxel remeshing products | Generic words; product names avoided | Use |
| Quad Remesh | automatic quad retopology products and their remesher names | Generic words; the reference products' remesher names avoided | Use |
| Decimate, Project Detail | polygon reduction and detail projection plug-ins and commands | Generic words; the reference products' names avoided | Use |
| Bake Vector Displacement | vector displacement map export | Generic words | Use |
| Deform tool, Deform by Numbers | gizmo deformers while sculpting | Generic words; the reference products' gizmo names avoided | Use |
| Rectangle Mask, Lasso Mask, Rectangle Hide, Lasso Hide (region tools); Clip, Trim, Split by plane (with Clip, Trim and Split Line tools); Shell | selection-rectangle and lasso masking and visibility, clip and trim brushes, mesh extraction | Generic tool words; the reference product's tool names avoided | Use |
| Pull, Plateau, Buildup, Surface grab, Gouge, Slide, Bulge (brushes) | the reference sculpting app's hook, layer, clay build-up, topological move, groove, nudge and blob brushes | Plain verbs and nouns; the reference brush names avoided | Use |
| Trim, Fill, Polish (brushes) | planar trim, fill and polish brushes | Generic tool words | Use |
| Rotate, Elastic move, Scrape, Cloth (brushes); Radial copies | twist, elastic deform and scrape brushes; radial symmetry | Generic words | Use |
| Insert Part, Insert Part by Numbers, Tube, Tube along Selected Spline, Add Geometry | the reference sculpting app's insert-mesh and curve-tube brushes | Generic words; the reference brush names avoided | Use |
| Topological symmetry, Find Pairs from the Selected Edge | symmetry from mesh connectivity | Generic geometry words | Use |
| Hardness | brush focal shift | Generic | Use |
| Spaced, Dots, Spray, Trail, Drag out (stroke modes) | freehand, dots, spray, lazy-mouse and drag-rectangle strokes | Generic words; "lazy" naming avoided | Use |
| Shoulder, Needle (falloff curves) | curve presets | Generic | Use |
| Quad sphere | cube-mapped sphere primitive | Generic | Use |
| Disc, Polygon, Tube, Capsule, Pyramid, Tetrahedron, Octahedron, Dodecahedron, Icosahedron, Landscape (primitives); Hole radius, Feature scale | disc, n-gon, tube, capsule, pyramid, platonic solid and landscape primitives | Geometry words and plain nouns | Use |
| Text (generator); Letter spacing, Line spacing | an extruded-text generator | Generic word | Use |
| Text (spline); Add Text Spline | a spline primitive made of the outlines of a text's letters | Generic word | Use |
| Bake to Mesh | turning a generator into an editable mesh | Plain words for what it does | Use |
| Boolean Parts; Part Role (Union, Subtract, Intersect); Make Boolean Real; Release Parts | live booleans between sculpted parts and baking them into one mesh | Generic geometry words; the reference sculpting app's own names for the feature and its bake command are not used | Use |
| Volumes; Mesh to Volume, Volume Boolean (Union, Subtract, Intersect), Smooth Volume, Dilate Volume, Erode Volume, Volume Noise, Volume to Mesh; Signed distance, Fog, Voxel size, Iso value, Density, Adaptivity | sparse voxel volume objects and the operations between meshes and volumes | Generic words for what each does; the reference products' volume node and tool names are not used | Use |
| Attribute Nodes; Read Attribute, Drive Attribute, Math, Function, Clamp, Remap, Condition, Distance, Number, Time, Read Vector, Vector Math, Vector Measure (nodes) | the reference products' node editors for attribute connections and their utility nodes | Generic words; the reference products' node and editor names avoided | Use |
| Honeycomb (clone layout); Clone weights, Clone numbers, Set Weight, Use Every Clone | the honeycomb cloner mode and clone selections and weight maps | Generic words; the reference product's selection and weight tag names avoided | Use |
| Collision, Wrap (deformers); Bind Wrap, Keep outside, Keep inside, Relax passes | the collision deformer and the wrap / surface deformers and their binding | Generic words; the reference products' deformer names avoided | Use |
| Along Spline, Explode (deformers); Start on the spline, Roll, Fit to the spline's length, Spin, Fall | spline-wrap / curve-warp and explosion deformers | Generic words; the reference products' deformer names avoided | Use |
| Coil (primitive); Tube radius, Turns, Segments per turn | a helix / spring polygon primitive | Plain noun; distinct from the Helix spline | Use |
| Trace Clone Paths, Connect Clones | the tracer object that draws splines through clones or along their paths | Generic words; the reference product's tracer name avoided | Use |
| Fracture (generator); Pieces, Gap | the Voronoi fracture object | Generic word; the reference products' fracture object names avoided | Use |
| Point weights; Paint Weights, Paint Deformer Weights, Set on Selected Points, Fill, Invert, Smooth, Clear, Brush radius, Brush strength | painted deformer weights (vertex maps) | Generic words; the reference products' vertex-map names avoided | Use |
| Picture (field); Load Picture…, Picture size, Repeat the picture | a shader or texture field and texture-map displacement | Generic words; the reference products' shader-field names avoided | Use |
| Relax (deformer) | a volume-keeping smoothing deformer | Generic word | Use |
| Pick Clones | picking clones into a clone selection | Generic words | Use |
| Edit Lattice Points, Stop Editing Points | picking and dragging lattice control points in the viewport | Generic words | Use |
| Split into Piece Objects; Seed at the points of the second object inside | fracture pieces as objects and point-seeded fracture | Generic words | Use |
| Bulge, Squash, Smooth, Delta Smooth, Displace, Shrink Wrap, Formula (deformers); Reach, Fit to parent, Within box; Move along | bulge, squash-and-stretch, smoothing, delta smoothing, displacement, shrink-wrap and formula deformers; limited / unlimited / within-box modes; the formula deformer's direction | Generic geometry words; Reach describes how far the effect goes | Use |
| Wind, Melt, Inflate (deformers); Wavelength, Speed, Flutter, Spread | a travelling-wave wind deformer, a melt deformer and an inflate (push along normals) deformer | Generic weather and physical words; no product names | Use |
| Wire, Wrinkle, Push Sphere (deformers); Bind Wire, Reach, Wrinkles, Depth, Soft edge | wire, wrinkle and sculpt-object deformers | Generic words (a wire and a wrinkle are plain nouns); the reference's "sculpt" deformer is called Push Sphere for what it does | Use |
| Radial, Cylinder, Cone, Capsule, Torus, Random, Formula (falloff fields); Falloff layers, Switched on, Opacity | radial, cylinder, cone, capsule, torus, random and formula fields; the field-layer list with its enable switch and opacity | Geometry words and plain descriptions; the formula field uses the expression language of the animation crate | Use |
| Connect, Thicken, Reduce, Boolean (generators); Union, Subtract, Intersect; Join distance, Thickness, Grow, Keep, Operation | joining, solidify, polygon reduction and boolean generators | Plain geometry words; the reference product's generator names are not used as labels beyond these generic verbs | Use |
| Round (deformer) | spherify | Generic | Use |
| Ripple (deformer) | wave / sine deformer | Generic | Use |
| Transform by Numbers | numeric transform dialogs | Generic phrase | Use |
| Four Views | quad view | Generic | Use |
| Command Palette | command search | Generic (widely used) | Use |
| Undo History (panel) | history/undo list panels | Generic | Use |
| Save Incremental | versioned save commands | Generic description | Use |
| Snap, Toggle Snapping | snapping | Generic | Use |
| Select Edge Loop, Select Edge Ring, Grow Selection, Shrink Selection | selection tools | Generic modeling terms | Use |
| Bridge Faces, Fill Hole, Close Holes, Mirror X/Y/Z | polygon tools | Generic modeling terms | Use |
| Animation (panel), Key Sheet, Curve Editor | timeline, dope sheet and graph/function-curve editors | "Key sheet" and "curve editor" are generic descriptions; the reference apps' editor names are not used | Use |
| Joint, Add Joint, Orient Joints, Mirror Joints, Skin, Bind Skin, Unbind Skin, Normalize / Prune / Mirror Skin Weights | joints, skin binding and weight tools | Generic rigging terms | Use |
| Add IK to Joint Chain, IK blend, Match FK to IK, Match IK to FK, Constrain Position / Rotation / Scale, Constrain as Child, Constrain to Look At, Bake Constraints to Keys, Driven key, Formula | inverse kinematics, FK/IK switching, point / orient / scale / parent / aim constraints, baking, driven keys and expressions | Generic rigging terms and plain descriptions of what each constraint does; the solver names (Two bones, Reaching, Joint by joint) describe the methods, which the docs cite by their paper names | Use |
| Blend shapes, In-between shape, Lattice, Control point, Cell by cell, Cluster, Move Deformer Earlier / Later | morph targets with in-betweens, free-form deformation (Bézier volume or trilinear), cluster deformer, deformer stack order | Generic terms; "Cell by cell" describes the trilinear mode | Use |
| Follow Spline (path constraint), turn along the curve, loop | path / motion-path constraint | Generic words | Use |
| Add Control to Joint, Character Sets, Make Character Set from Selection, Key Character Set | rig controls (control curves), character sets | Generic animation terms ("character set" is a common description, not a product name) | Use |
| Add Biped Rig, Add Quadruped Rig | rig templates / auto-rig presets | Generic words | Use |
| Add Face Rig to Head Joint, Eyes target, Add Sliders for Blend Shapes, knob | facial rigs, face control boards / shape sliders | Generic words | Use |
| Export Point Cache… | point cache / geometry cache export | Generic words | Use |
| Clips view, Make Clip from Selection, strip, Add Strip at Current Frame, blend in / out, cycles | non-linear animation editors (clip/track editors) | Generic words | Use |
| Cached Playback, Clear Playback Cache | cached playback / evaluation caching | Generic words | Use |
| Copy Posed Mesh for Corrective, Add Corrective Shape from Mesh, cone, Use Current Pose, Stop Driving | pose-space deformation, corrective blend shapes, pose readers / cone readers | Generic rigging terms and plain words | Use |
| Add Muscle Between Selected, thickness, bulge, slide, Use Current Length as Rest | muscle systems, skin sliding | Generic words | Use |
| Camera Sequencer, Add Shot, View Follows Shots, Look Through | camera sequencer / shot list | Generic words ("camera sequencer" is a common description) | Use |
| Add Spline IK to Joint Chain, Stretch to Reach, joint limits (least / most turn), twist | spline IK, IK stretch, joint rotation limits | Generic rigging terms and plain words | Use |
| Keys from Simulation | bake simulation / bake rigid bodies to keyframes | Generic words | Use |
| Capture Preview | playblast / viewport preview render | Generic words; the reference apps' feature names are not used | Use |
| Copy Skin Weights to Selected | copy skin weights / weight transfer | Generic words | Use |
| Import Motion Capture | motion-capture / BVH import | Generic words | Use |
| Add Sound, Mute Sound, Remove Sound | timeline audio / soundtrack | Generic words | Use |
| Retarget Motion to Selected Skeleton | retargeting / animation transfer | Generic words | Use |
| Place Joints by Clicking, Paint Skin Weights, Weight Brush, Solo Layer, Lock Layer, Key Layer Weight, Move Layer Up / Down, Copy / Paste Keys, Select All Shown Keys, Show Ghosts, Edit Motion Path, Motion Path window, Zoom Values In / Out, Fit Values | joint tool, weight painting, layer solo / lock / weight keys, key clipboard, onion-skin ghosts, graph value zoom | Generic terms and plain descriptions | Use |
| Pose Library, Save Pose, Apply to Selected, Key when applying, Blend | pose library / pose manager | Generic words for a list of saved poses; the reference apps' panel names are not used | Use |
| Volume-Preserving Skin | dual-quaternion skinning | Our own description of what the option does; the method's name appears in the docs only | Use |
| Animation layer, Base layer, Add Layer, Layer weight, Mute Layer, Layer Replaces, Flatten Layers | animation layers (additive / override, merge) | Generic terms | Use |
| Motion Paths, Turntable, Smooth Rotation Keys | motion trails, turntable animation, Euler filter | Generic descriptions; "Euler filter" is the mathematician's name and appears only in the parity map and the command id | Use |
| Key Transform, Key Attribute, Auto-Key, Shift Keys, Scale Keys | set-key and auto-keyframe commands | Generic animation terms | Use |
| Transport, Loop Playback, Play Once, Loop, Back and Forth, Cycle Playback Mode, Transport buttons, Range start, Range end, Play Backwards, Stop Playback, Play Faster, Play Slower, Play Every Frame, Every Frame, Switch Time Display, Timecode, Add Marker, Next Marker, Previous Marker, Edit Marker, Remove Marker, Set Range Start Here, Set Range End Here, Preview Range, Clear Preview Range, Animation (pane), Animation Layers, Frame All Keys, Frame Selected Keys, Zoom Time In, Zoom Time Out, Snap Keys to Whole Frames, Stepped Keys, Linear Keys, Curved Keys, Automatic Tangents, Flat Tangents, Free Tangents, Split Tangents, Sound gain | the playback controls under the view and their loop modes | Generic playback words | Use |
| Stepped, Linear, Curved (interpolation); Automatic, Flat, Free, Split (tangents); Hold, Continue, Repeat, Repeat with offset, Back and forth (outside the keys) | key interpolation, tangent types, pre/post infinity | Plain words; no product's tangent-type names ("spline", "clamped", "plateau") used as labels | Use |
| Keyboard Shortcuts (dialog) | shortcut editors | Generic; the dialog is the suite's shared craft-keymap one | Use |
| Render View, Update while editing | interactive / progressive render windows (the references use product-specific names for theirs) | Generic words; no live software mark found for the phrase in class 9; the references' own names avoided | Use |
| Learn where light comes from (Render View) | path guiding, light cache or irradiance-map style options (the references use product-specific names) | A plain description of what it does; no product name used | Use |
| Resample direct light (Render View) | reservoir-based many-light options (the references use product-specific names for theirs) | A plain description of what it does; "ReSTIR" appears only in engineering notes as the name of the published technique, not in the interface | Use |
| Denoise (Render View, `--denoise`) | denoiser options (the references name theirs after vendors) | A plain verb; the filters are named after their published papers in engineering notes only | Use |
| Studio, Daylight, Panorama image (Render View lighting); Physical sky (light object) | dome lights, physical sun-and-sky systems, HDRI lighting | Generic words; the references' product names for their skies and domes avoided | Use |
| Mask, Draw, Clay, Smooth, Inflate, Grab, Pinch, Flatten, Crease | sculpt brushes | Generic sculpting verbs used across tools; no product-specific brush names (with trademarks or prefixes) used | Use |
| Bend, Twist, Taper | deformers | Generic | Use |
| Extrude, Inset, Bevel, Loop Cut, Merge, Weld, Subdivide, Triangulate | polygon tools | Generic modeling terms | Use |
| Bevel width, Bevel segments, Bevel shape (Chamfer, Round), Bevel on (Both caps, Start cap, End cap; Front and back, Front, Back) | bevelled caps of the Extrude and Text generators | Generic modeling words; the references' option names for their caps are not used | Use |
| Scripts (window and menu), Run Script, Run Selection, Output, Quick Scripts | script editors, script consoles and shelves of the references (their product names for them are avoided) | Generic words. A web search (2026-11-17) found no 3D software mark for "Quick Scripts"; the USPTO register itself was not queried, so treat this row as unconfirmed until a maintainer checks it | Use, pending that check |
| Export UV Layout | UV snapshot / UV template export | Generic description; product terms avoided | Use |
| Tree over Properties Layout | the reference modeller's standard panel arrangement | Generic description of the panels it stacks | Use |
| Seams, Mark Seam, Clear Seam, Unwrap UVs, Pin | UV cutting and flattening tools | Generic modeling terms; no product-specific tool names used | Use |
| Pack UV Islands, Project UVs, Planar, Box, Cylindrical, Spherical, Camera (projections) | UV layout and projection tools | Generic geometry terms; no product-specific tool names used | Use |
| UV Editor, UV Vertex / Edge / Face / Island, Weld, Pin, Heat map | UV editor tools | Generic terms; product tool names avoided | Use |
| Model / Sculpt / Paint (workspaces) | workspace layouts | Generic | Use |
| Materials on surface, Surface Material, Material Brush, Fill Selected Faces with Material, Fill All with Material, Fill Region with Material, Fill Patch with Material, Pick Material from Surface | painting materials on regions of one mesh (material painting with a material-capture look) | Generic words; the reference product's material-painting names are not used | Use |
| Array, Symmetry, Shear | array / symmetry generators and the shear deformer | Generic modeling words | Use |
| Falloff Field; Remap, Curve, Slow start, Slow finish, Combine with earlier fields | fields and field layers | Generic geometry and animation words; the reference's field and layer names are not used | Use |
| Read the field: Now, Delayed, Trail, Frozen; Delay (seconds), Soften over (seconds), Trail since (seconds), Frozen at (seconds) | the delay and freeze field layers | Plain time words; the reference's layer names are not used as labels | Use |
| Clones, Clone generator; layouts Linear, Radial, Grid, Scatter, Surface, Vertices, Along a Spline, Pieces; Move by: Each piece (letter), Words, Lines; Start along the spline, End along the spline, Turn along the curve | the cloner object and its modes | Plain descriptive words. The reference's object name, its motion-graphics brand and "honeycomb" are not used as labels (the internal command id `add_cloner` is not a label) | Use |
| Simulate (menu), Simulation (panel), Bake, Cancel, Play Cache | the simulation menu and panel | Generic words; the references' dynamics and cache menus are not used as labels | Use |
| Add Simulation, Cloth, Hair (context-menu submenus) | the object context menu's simulation and hair groups | Generic words; no reference product's menu or module names | Use |
| Particles, Emitter, Rate, Burst, Lifetime, Spread, Attractor, Vortex, Drag | particle systems | Generic words; no reference product's particle module, emitter or force names | Use |
| Colour by, Start colour, End colour, Size at death | per-particle colour and size over life | Generic words | Use |
| Particles hit each other | particles colliding with one another | Generic words | Use |
| Trail length (frames), Trail width | a line behind each particle along its recent path | Generic words ("trail" for the path left behind) | Use |
| Draw as cards facing the camera | particles drawn as camera-facing quads | Generic words (a "card" for a flat quad); no reference product's name for this | Use |
| Cloth, Pin, Stretch, Shear, Bend, Thickness, Self Collision, Wind, Turbulence | cloth simulation settings | Generic physical terms; no reference product's cloth module or setting names | Use |
| Tearing, Tears at stretch | cloth that tears when overstretched | Generic physical words; no reference product's tearing setting names | Use |
| Grab Cloth, Move Cloth Vertices, Clear Cloth Grabs, Offset X, Offset Y, Offset Z, Over frames, Hold at the end, Pull Vertices | pulling cloth vertices by hand in the viewport or by typed numbers | Plain verbs and nouns; no reference product's tool names | Use |
| Paint Pin Weights, Cloth Pins, Brush radius, Brush strength, Pin weight, Set Weight of Selected Vertices, Pin Sculpt-Masked Cloth Vertices, Release Sculpt-Masked Cloth Vertices | holding cloth vertices softly or firmly, painted or typed | Plain verbs and nouns; no reference product's pin or weight tool names | Use |
| Paint Texture Layers, Set Up Texture Paint, Remove Texture Paint, Paint layers, Add / Delete Paint Layer, Move Paint Layer Up / Down, Show or Hide Paint Layer, Fill / Clear Paint Layer, Next Paint Channel, Paint channel, Bump strength, Layer blend mode (Normal, Multiply, Add, Overlay), Layer opacity | texture painting on material channels with a layer stack | Generic words; the reference products' texture-painting and layer names avoided | Use |
| Projection image, Load Projection Image…, Project Image, Paint with Projection Image, Paint through Stencil, Invert Stencil, Show or Hide Projection Image, Adjust Projection Image, Fit Projection Image to View, Remove Projection Image, Projection brush (Off, Image, Stencil), Image X / Y / scale / turn / opacity, Projection strength, Skip hidden surfaces | painting a picture laid over the view onto a texture, and painting through it as a mask | Generic words; the reference products' projection-painting and stencil tool names avoided | Use |
| Pushes rigid bodies | cloth that moves the rigid bodies it touches (two-way coupling) | Plain description; no reference product's coupling setting names | Use |
| Smoke, Fire, Buoyancy, Smoke weight, Smoke fade, Cooling, Burn rate, Ignition heat, Grid resolution, Render density, Glow | gas simulation | Generic physical words; the references' smoke and fire product and module names are not used | Use |
| Plant, Species, Broadleaf tree, Conifer, Birch, Weeping willow, Shrub, Palm, Grass tuft, Fern, Age (years), Detail, Autumn colour | vegetation generator | Common names of plant habits and plain words for the settings; no reference's plant or tree tool name is used | Use |
| GPU solver | hardware-accelerated simulation | Two generic words for where the solver runs; no reference names its solver this way | Use |
| Rope, Pin the start, Pin the end | dynamic curves | Generic words; the references' rope and dynamic-curve tool names are not used | Use |
| Liquid, Fills the mesh, Pours from the surface, Particle spacing, Viscosity, Swirl, Show as a surface | liquid simulation | Generic words; the references' fluid product and module names are not used | Use |
| Soft Body, Keep volume, Keep shape, Inflate | soft-body simulation | Generic physical words; the references' soft-body tag and setting names are not used | Use |
| Gravity Force, Wind Force, Turbulence Force, Vortex Force, Attractor Force, Drag Force, Falloff radius, Gusts, Acts on | force objects acting on simulations | Generic physical terms; the references' force-object and field product names are not used | Use |
| Joint, Hinge, Ball, Slider, Spring, Motor, Rest length, Collision groups | rigid-body connectors, motors, springs and collision layers | Generic mechanical terms; the references' connector and dynamics-tag names are not used | Use |
| Simulation, Cache, Bake, Clear Cache, Start Frame, Substeps, Seed | simulation caches and bake commands | Generic words; the references' dynamics and cache product names are not used as labels | Use |
| Hair, Guides, Strands, Density, Clump, Frizz, Comb, Cut, Length, Puff, Smooth (hair tools) | the references' curve-hair and fur systems, their guide and brush names | Plain English words; no reference product, module or brush name (with trademarks or prefixes) is used | Use |
| Single Guides, Guide number, Select Next Hair Guide, Select Previous Hair Guide, Clear Hair Guide Choice, Bend tip X/Y/Z, Bend Chosen Hair Guides, Lengthen Chosen Hair Guides, Shorten Chosen Hair Guides, Straighten Chosen Hair Guides | choosing single hair guides and editing them | Plain verbs and nouns; no reference product's guide-selection or groom-editing tool names | Use |
| Fur Copies, Hair to Cards, Hair to Tubes, Make Polygons, Grow Fibres | instanced fur and feathers, hair-card conversion, and fibres grown from a mask as sculptable geometry | Plain English words; the reference sculpting app's fibre-mesh feature name and the references' fur and card tool names are not used | Use |
| Import Hair Curves, USD curves | reading a groom's curves from a USD file as hair guides | Plain description; USD is the open file format's own name | Use |
| Clone Modifier; modes Plain, Random, Noise, Step, Delay, Target, Formula, Time; Move, Turn, Grow, Tint, Strength; Change per second | effectors and their parameter tabs | "Effector" is the reference's term, so it is not used; "Shader" is called Noise because that is what the mode is; Time is a plain word for a change that grows with the seconds | Use |
| Dynamics (clone modifier mode); Simulate Clones, Clear Simulation, Floor, Floor height, Bounce, Friction | rigid-body dynamics on clones | Generic physics words; the reference's dynamics tag names are not used | Use |

Names deliberately **not** used as labels: the reference products' names and their branded features
(their remesher, sculpt-mesh, layer and brush product names, object/attribute manager names,
"construction history", "channel box", "subdivision surface" object name, "polygroups", "alphas",
"dyntopo", "multires"). The parity document names the products only to describe the comparison.
| Radial Menu | pie / marking menus | Generic ("radial menu" is a common UI pattern name); the reference term avoided | Use |
| Quick Bar | shelves / custom palettes | No live software mark found for this phrase in class 9; plain descriptive words | Use |
| Preferences | settings dialogs | Generic | Use |
| Lock, Unlock | protecting objects from edits | Generic | Use |
| Reference Only | template objects | Generic words; the reference term avoided | Use |
| Selection Sets | named selections / quick selection sets | Generic | Use |
| Layer colour; Collapse, Expand (scene tree rows) | display-layer colour chips and outliner disclosure | Generic words | Use |
| Move Up, Move Down, Move Out, Move Under Previous (scene tree) | reordering and re-parenting outliner items from the keyboard | Generic words | Use |
| Copy Tag, Cut Tag, Paste Tag, Add Tag, Move Left, Move Right; Visible to Camera, In Reflections, Casts Shadows, Matte (Render tag menu) | tag clipboard and tag switches in an object manager | Generic words | Use |
| Object Tags (Properties section) | the tag list of an attribute manager | Generic words | Use |
| Surface materials, Formulas, Simulation, Hair, Deformer weights, UVs, Vertex colours, File reference, Instance link (scene tree parts) | attached-data badges in an object manager | Generic words | Use |
| Copy Attributes, Paste Attributes | attribute copy tools | Generic | Use |
| Search objects | outliner filters | Generic | Use |
| Tool Options (window), Slide, Spacing curve, Rows, Variation, Caps, Lift, Segments, Profile (Flat, Round, Custom), Bevel Vertices, Extrude Edges | per-tool settings pages and bevel/extrude/loop-cut parameters in the reference products | Plain modeling words; the reference products' option names avoided | Use |
| Extrude Along Spline, Extrude Vertices; Twist (degrees), Scale at the end, Each face on its own, Spline (picker) | extruding faces along a curve and pulling a single vertex out in the reference products | Plain modeling words; the reference products' command names avoided | Use |
| Knife, Knife by Numbers, Slice by Plane, Connect Vertices, Polygon Pen, Polygon by Numbers | knife / line cut, plane cut, connect, create-polygon tools | Plain verbs and nouns; the reference products' tool names avoided | Use |
| Detach Faces, Duplicate Faces, Separate Shells, Combine Objects, Align, Distribute (Parts and Arrangement) | detach/extract, separate, combine and align/distribute tools | Plain verbs | Use |
| Bridge Edge Loops, Grid Fill | bridge-loop and grid-fill tools | Generic modeling terms | Use |
| Set Crease, Clear Crease, Mark Hard Edges, Mark Soft Edges | edge crease / sharpness and hard-edge tools | Generic modeling terms | Use |
| Harden Normals, Average Normals, Average Normals by Face Area, Reset Normals | custom per-corner shading normals | Generic modeling terms | Use |
| Transfer Positions, Transfer Normals, Copy Positions by Point Order | copying point positions and normals from one mesh to another | Generic modeling terms | Use |
| Booleans (Mesh menu group); Union, Difference, Intersect, Slice with Selection; Union, Difference, Intersect, Slice with Object; Close Boolean Cuts | booleans of a face selection within a mesh, booleans with open sheets, slicing a mesh into separate parts | Generic geometry words; the reference products' tool names are not used | Use |
| Offset Spline, Outline Spline, Spline Union, Spline Difference, Spline Intersection; Offset distance | spline offset/outline and 2D boolean tools | Generic geometry words | Use |
| Slide, Smooth Vertices, Relax Vertices | edge/vertex slide and smooth/relax tools | Plain verbs | Use |
| Retopology, Retopology Mode, Retopology Face from Points, Retopology Face by Numbers, Quads from Border Edges, Relax on Surface, Snap Points to Surface, Retopology Symmetry X | quad-drawing / topology-drawing retopology tools | Generic modeling words ("retopology" is the common technical term); the reference products' tool names avoided | Use |
| Metaballs, Volume (generators); Threshold, Grid cell, Smooth join | metaball and volume-builder/mesher objects | Generic words; the reference products' object names avoided | Use |
| Wireframe (generator); Atoms, Atom radius, Bonds, Bond radius, Sides | balls on the points and tubes along the edges of a mesh | Generic geometry words; no reference product's generator name | Use |
| NURBS Sphere, NURBS Cylinder, NURBS Torus, NURBS Patch; Control point, Point X, Point Y, Point Z, Point weight, Knot direction, Along U, Along V, Knot position, Insert Knot, Tolerance | NURBS surface objects, their control points, weights and knots | NURBS is the generic name of the mathematics (non-uniform rational B-splines), not a product; the rest are plain geometry words | Use |
| NURBS Circle, NURBS Curve (spline kinds); Degree | NURBS spline objects and the degree of their control points | NURBS is the generic name of the mathematics; Degree is the plain mathematical word | Use |
| NURBS Loft (spline generator); Degree across | the exact surface through NURBS splines | "Loft" is the generic shipbuilding and drafting term; NURBS the generic mathematics | Use |
| NURBS Extrude, NURBS Revolve, NURBS Planar, NURBS Birail (spline generators); Sections | exact NURBS surfaces from NURBS splines | Generic geometry words ("birail" is the descriptive term for a sweep along two rails); NURBS the generic mathematics | Use |
| Project Curve onto Surface, Project Curve Along the View | a NURBS spline projected onto a NURBS object | Plain geometry words | Use |
| Trim Surface with Curve, Cut Hole with Curve, Remove Trim; Trim (outline kept, a hole) | trimmed NURBS objects | Generic geometry words; "trim" is the plain word for cutting a surface back | Use |
| Rebuild Surface; Rebuild degree U, Rebuild degree V, Rebuild points U, Rebuild points V | a NURBS surface re-approximated to a chosen degree and point count | "Rebuild" is the plain word for making it again from its own points | Use |
| Stitch Selected Surfaces | surfaces joined into one mesh without cracks | "Stitch" is the plain word for joining along an edge | Use |
| NURBS Blend, Blend NURBS Surfaces, Blend Surfaces; This edge, Other edge, Nearest, U start, U end, V start, V end, Tension | a surface between two surfaces' edges, tangent to both | Generic geometry words ("blend" for a surface joining two others smoothly) | Use |
| NURBS Fillet, Fillet NURBS Surfaces, Fillet Surfaces; Fillet radius, Round on this surface's back, Round on the other surface's back, Trim both back to the fillet | a rolling-ball round between two crossing surfaces, each trimmed back to it | Generic geometry words ("fillet" for a rounded join of two surfaces, a common engineering and drafting term) | Use |
| Collapse to Point, Poke Faces, Spin Edges, Triangles to Quads | collapse, poke, spin/turn edge and quadrangulate tools | Plain verbs and geometry words | Use |
| Point Light, Spot Light, Area Light, Sun Light, Dome Light; Camera; Look Through; Render Through This Camera | light and camera objects, viewing through a camera, the camera a render uses | Generic lighting and photography words; the reference products' object names avoided | Use |
| Render Settings, Picture Viewer, Frame Queue, Passes, Region | render settings and render queue windows, the picture viewer, multi-pass output, render region | Generic words for what they do; the reference products' window names avoided | Use |
| Light linking (Light Only the Selected Objects, Keep the Light Off the Selected Objects, Light Every Object); Light group, Light groups (pass) | light linking and light groups / light path expressions per light in the references' renderers | Generic lighting words ("light linking" and "light group" are common technical terms with no single owner; no live class 9 mark found for either phrase) | Use |
| Sampling (Render Settings page); Adaptive sampling, Noise threshold, Minimum samples | the references' adaptive image samplers and their noise-limit settings | Generic rendering terms used across the literature; the references' own sampler names avoided | Use |
| Time limit (seconds) | render time limits | Generic words | Use |
| Buckets, Bucket size (pixels), Bucket order (Spiral from the centre, Rows) | bucket rendering and bucket sequences | Generic rendering term ("bucket" for an image tile is common usage with no single owner); the references' own sequence names avoided | Use |
| Shutter (frames), Shutter opens (Centred on the frame, Opening at the frame); motion blur | the shutter angle or shutter interval of motion blur | Generic photography words ("shutter", "motion blur"); the references' own setting names avoided | Use |
| Pick Focus, Cancel Pick Focus | picking a camera's focus distance from a point in the view | Generic photography words | Use |
| Object ID (render pass) | an object-index ID layer | Generic words for what it holds | Use |
| Bake Maps; Cage distance, Ray distance; Cavity | map baking, bake cages, cavity maps | Generic words for what they do; the reference products' bake dialog and map names avoided | Use |
| Spline; Circle, Rectangle, Star, N-Side, Arc, Helix (spline kinds); Intermediate points, Fixed steps, Uniform length, Adaptive, Tolerance, Largest turn (tessellation) | spline objects and their primitives | Plain geometry words; the references' "Points", "Intermediate points" and primitive names are generic nouns, no product term (such as their object type name) is used as a label | Use |
| Pen Tool; Point, Handle in, Handle out, Handles (Free, Aligned, Mirrored, Smooth), Curve type (Polyline, Bezier, B-spline), Closed, Add Point, Insert Point, Delete Points | spline drawing and point editing | Plain drawing words; the references' pen and tangent terms are generic craft terms, no product tool name is used | Use |
| Quad Strip Pen, Quad strip (points in pairs); Select All Points, Select No Points, Invert Point Selection, Move Points by Numbers, Move by | drawing a strip of connected quads; selecting and moving spline points | Generic geometry words ("quad strip" is a long-standing graphics term); the references' quad-drawing tool names avoided | Use |
| Extrude, Revolve, Loft, Sweep (spline generators); Cap at the start, Cap at the end, Scale at the end, Twist, Roll at the start, Smooth through the curves | surfaces from splines | Plain geometry verbs; the references' own object names for lathing ("Lathe") and their NURBS variants are not used as labels | Use |
| Reverse Spline, Chamfer Points, Fillet Points, Corner size, Convert Spline to Polygon, Convert Spline to Mesh | spline operations | Plain geometry verbs (chamfer and fillet are standard drafting terms) | Use |
| Scene Nodes; Add Node…, Add a node, Search nodes, Reset View; Parent, Children (ports) | node editors and their node browsers | Plain words for a window of nodes and its search; the references' node editor and browser product names are not used as labels | Use |
| Toon and contours (Render Settings page); Toon shading, Tone bands, Tone softness, Shadow tone, Rim light; Contour lines, Line width, Depth step, Crease angle; Toon Shading for Renders, Contour Lines for Renders | cel or toon shaders and line or outline renderers | Generic words for a long-standing illustration style ("toon", "cel") and for lines drawn along contours; the reference products' and other 3D tools' shader, line-art and outline product names are not used as labels | Use |
| View transform: Standard, Film curve | a filmic or display view transform and its named looks | Plain words; the references' and other 3D tools' view-transform names are not used as labels (internal id `film`) | Use |
| View: Standard (sRGB), Rec. 709 display, Display P3, ACES-style filmic; Working colour space: Linear Rec. 709 (sRGB primaries), ACEScg | display and view transforms, working colour spaces | sRGB, Rec. 709 (ITU-R BT.709), Display P3 and ACES/ACEScg are the names of public colour standards, used nominatively to say which standard a choice follows; "ACES-style" says it follows the public description and is not the reference transform | Use |
| Look file, Choose Look File…, Colour config, Choose Colour Config…, Colour (Render Settings page), Exposure (stops) | creative LUTs and colour-management configuration files | Generic words; no other tool's config or look product name is used | Use |
| Draw Render Region, Clear Render Region, Draw in Viewport, Clear Region | drawing a render region (border) in the viewport or the render window | Generic words | Use |
| Compiled modules (WebAssembly) | native plug-in SDKs | Generic; WebAssembly is an open W3C standard | Use |
| Asset Library; Add Library Folder…, Rescan Asset Library, Light the Render View, Apply to Selection | content browsers and asset managers | Generic words; the references' own browser product names are not used | Use |
| Isolate Selection, Hide Selected, Hide Unselected, Unhide All; Safe Frames; Editor Camera | view isolation, hiding and the render-frame overlay | Generic viewing words | Use |
| USD composition: sublayers, references, payloads, variants (on import); `.usdz` package | USD's own terms | Terms of the open USD specification, describing the format; not used as product names | Use |
| Export Alembic… | writing an Alembic (`.abc`) archive | Alembic is the open interchange format's own name, used to describe the file written, not as a product name | Use |
| Reference File…, Reload References, Make Reference Local, Show Reference as Boxes, Unload Reference (proxies) | file referencing, external references and stand-ins | Generic words ("reference", "proxy" in its plain sense); the references' own product terms for referenced scenes are not used as labels | Use |
| Subdivide Smooth Cages on the GPU | drawing subdivided cages with the graphics card | Plain description | Use |
| Live Link; Send to Live Link, Follow Referenced File, Follow changes to the file | links between applications | Generic words; the references' own bridge product names are not used | Use |
| Subsurface, Subsurface colour, Subsurface distance, Distance by colour, Scatter direction; Material Preset: Skin, Marble, Milk, Jade wax | subsurface scattering weight, colour, radius, radius scale and anisotropy in production surface shaders; ready-made translucent materials | Generic words ("subsurface scattering" is the optics term); the reference products' parameter names (radius, scale, anisotropy) avoided as labels; preset names are the substances | Use |
| Displacement; Displace at render time, Displacement height, Neutral height, Subdivision limit, Edge length in pixels | render-time (micropolygon) displacement with adaptive subdivision: the displacement scale, midlevel, max subdivision and dicing rate in production renderers | Generic words; the reference products' parameter names (midlevel, dicing rate) avoided as labels | Use |
| Image maps; Projection: UV, Triplanar; Triplanar scale, Blend sharpness; Filtering: Mipmapped, Bilinear | per-material texture projection (box or tri-planar mapping) and texture filtering settings | Generic graphics terms (triplanar mapping, mipmaps and bilinear filtering are textbook names: Williams 1983 for mipmaps); the reference products' node and parameter names avoided | Use |
| Tool Rail | a vertical tool palette or toolbox at the window's edge | Generic words; the reference products' palette names avoided | Use |
| Switch Between Object and Component Mode | the reference apps' toggle between object and component selection | Plain description of what it does | Use |
| Overlays (view header); Active View (View menu); Smooth, Flat, Wireframe, See-Through, Bounding Box Shading; Follow the Scene Shading; Toggle Projection; Orbit, Pan, Zoom (view buttons) | a viewport's overlay and shading menus, the perspective/orthographic switch and the navigation gizmo buttons | Generic graphics and camera words; the reference products' menu names avoided | Use |
| Zoom towards the pointer (preference) | zoom to the cursor / mouse position | Generic words | Use |
| Transform Tool; Axes, Pivot (toolbar); Active Object's Pivot, Selection Centre, Each Object's Own Pivot; Snap Options, Snap to Steps | a combined move/rotate/scale manipulator, the transform orientation and pivot-point menus, snapping settings | Generic words; the reference products' manipulator and pivot names avoided | Use |
| Point Normals, Polygon Normals, Normal length, Object Origins (overlays) | normal display and pivot/origin markers in a viewport | Generic geometry words | Use |
| Nodes (workspace); Scene Nodes, Attribute Nodes, Material Nodes (panes); Inspector, Node Inspector; Frame All Nodes | a workspace and docked panels for node editors, and the side panel showing the selected node's settings | Generic words; the reference products' node editor and attribute panel names are not used as labels | Use |
| Frame Selection; Insert Node…, Remove Link (wire menu); Add a node to the wire, Add a node on the link | framing the selected nodes, and putting a node on a connection or at the end of a dropped connection | Generic words; the reference products' node editor command names are not used | Use |
| Node Previews; Values, Patterns, Combine, Surface, Attributes, Vectors, Utilities (node categories); Number, Vector, Colour, Object, Any value (socket types) | thumbnails on shader nodes, node categories and socket data types | Generic words; the reference products' node category and socket type names are not used | Use |
| Snap Nodes to Grid, Node Overview, Tidy Nodes, Find Nodes…, Arrange; Align Left, Right, Top, Bottom, Centres Across, Centres Down; Distribute Across, Down; Node Colour…, Collapse Node, Expand Node; Add Note, Edit Note…, Remove Note; Add Reroute Point, Remove Reroute Point | node editor layout tools: grid snapping, a navigator, automatic layout, search, alignment, node colours, collapsing, sticky notes and wire relay points | Generic words; the reference products' names for frames, sticky notes and relay or "dot" nodes are not used | Use |
| Mute, Unmute, Mute Nodes | bypassing a node so it passes its input through | Generic words; the reference products' bypass command names are not used | Use |
| Material object, Material actions | the object whose material a material editor shows, and its menu of material commands | Generic words | Use |
| UV Editor (pane), UV Inspector; Unwrap solver, Pack Options, Project UVs (toolbar menus) | the reference products' UV editor windows and their option boxes | Generic words | Use |
| Render View (pane), Render Options (toolbar popover) | the reference products' interactive render windows and their option menus | Generic words | Use |
| Stroke, Symmetry, Presets, Surface Detail, Detail Levels, Shape Layers (Brushes panel sections) | the reference sculpting app's brush and layer palettes | Generic words | Use |
| Colour, Brush, Paint and Fill, Materials on Surface, Texture Layers, Projection (Paint panel sections); Recent (colours) | the reference painting apps' colour and brush palettes | Generic words | Use |
| Reset to Default (field menu) | the reference apps' reset-attribute commands | Generic words | Use |
| Search preferences; the Preferences categories (Interface, Appearance, Units, Display, Snapping and brushes, Quick Bar, Radial Menus) | the reference apps' preference category trees | Generic words | Use |
| Pick (in the View), Clear (object link fields) | the reference apps' link-field pick and clear buttons | Generic words | Use |
