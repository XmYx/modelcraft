# The Craft render engine: scope and status

This is the map of the render engine: what it is asked to do, what it does today, in which crate,
and what comes next. The literature behind the choices, with the ranking of techniques by gain
per effort, is in [render-research.md](render-research.md); measured speed and error are in
[performance.md](performance.md); the command line is in [cli.md](cli.md).

The engine is written from published papers and open specifications. Each module names its
sources. No other renderer's code was read (see the clean-room rules in `AGENTS.md`).

## What it is for

One engine renders ModelCraft's final pictures and its live preview:

| Asked for | Status | Where |
|---|---|---|
| Rendering on the processor | Done: the reference path tracer, all cores, the same picture for the same seed | `craft-render-core` |
| Rendering on the graphics card | Done for surfaces, lights and textures: one wgpu compute pipeline that agrees with the processor path to a relative error under 0.002. Hair, smoke, fog and fire render there too; path guiding and adaptive splitting stay on the processor, and the command falls back to it by itself | `craft-render-gpu` |
| Rendering on several machines | Done on the command line: `render --nodes` and `render-node`, processor and graphics-card nodes mixed, the same picture as one machine. Not yet: a window for it in the app, encryption | `craft-render-farm`, `modelcraft-cli` |
| A live ray-traced preview | Done: the Render View restarts on every change and shows passes as they arrive, filtered while it converges. Smoke and fire show in the graphics-card path too | `apps/modelcraft` (Render View), `craft-render-denoise` |
| Light transport of the current state of the art | See the list below | `craft-render-core`, `-guide`, `-bvh` |
| Smoke, fog, fire | Done on the processor and the graphics card: boxes of participating media, sparse grids, black-body fire. Not yet: volume objects in the app, reading simulation caches and OpenVDB files, lights aimed at flames | `craft-render-core::medium`, `::spectrum` |
| Glass and layered surfaces | Done: the OpenPBR-style surface (fuzz, coat, metal, dielectric with thin film, rough transmission with absorption by depth). Not yet: dispersion, nested dielectrics | `craft-render-core::bsdf`, `::material` |
| Light inside objects | Done for subsurface scattering: random walks through the medium a closed mesh bounds, on the processor and the graphics card, set from the app and saved in projects, with presets from measured substances. Not yet: murky liquids (a medium inside a transmissive object), the separable kernel in the viewport | `craft-render-core::subsurface` |
| Real substances | Done as data: 11 metals, 17 glasses, crystals, liquids and plastics, 11 translucent substances, water, air and fog, each from its published measurement, with the diffusion profile and the two-pass kernel for translucent ones. Not yet: a browser for them in the app | `craft-render-substances` |

## Light transport today

- Unidirectional path tracing with next-event estimation and multiple importance sampling
  (Kajiya 1986; Veach and Guibas 1995), Russian roulette, Owen-scrambled Sobol' samples handed out
  along the z-curve so the error looks like blue noise.
- Many lights through a light tree (Conty Estevez and Kulla 2018); panoramas sampled by
  brightness with MIS compensation (Karlík et al. 2019); resampled direct lighting (Bitterli et
  al. 2020) on the processor and the graphics card.
- Learned sampling: a hash-grid radiance cache and directional distributions, with roulette and
  splitting by expected contribution (Müller et al. 2017; Rath et al. 2022), on the processor.
- Geometry in a bounding volume hierarchy (binned surface-area heuristic, optional 8-wide form)
  shared by the processor and the graphics card. Clones, particles, fur copies and instance
  objects are render-time instances: each mesh is stored once with its own tree in its own
  space, and a top-level tree over the instances' boxes moves each ray into the mesh's space
  (a two-level hierarchy, as in Pharr, Jakob and Humphreys' object instancing). An instance
  keeps its own transform, material and object (motion and the like work per instance); an
  emissive mesh is copied per instance instead, since lights are sampled per world triangle.
  At most 4,194,304 instances; transforms that are not finite or not invertible are skipped.
- Hair as round-cone curves with the fibre scattering model of Chiang et al. 2016.
- Denoising without vendor libraries: a variance-guided filter for the preview and a first-order
  regression filter for finals.
- Subsurface scattering by random walks inside the object (Chiang et al. 2016), with spectral
  free-flight sampling and Henyey–Greenstein scattering shared with the media code.
- Participating media by null-collision tracking: weighted delta tracking that carries the three
  colour channels along one path (Woodcock et al. 1965; Kutz et al. 2017), ratio tracking for
  shadow rays (Novák et al. 2014), majorants on a coarse grid so empty space costs nothing, and
  Henyey–Greenstein scattering. Media may overlap. A flame emits along the ray; a temperature
  field colours it by Planck's law through the CIE observer.

## The pieces added in this slice

### Smoke, fog and fire (`craft-render-core::medium`)

A medium is a box placed in the scene with a density (one value or a grid), absorption and
scattering coefficients by colour channel, a scattering direction, and optionally a flame field
and a temperature field. Grids store blocks of 8 × 8 × 8 voxels and skip the empty ones.

Checked against closed forms: Beer–Lambert attenuation for uniform and grid media; delta and
ratio tracking against a ray-marched optical depth; a medium that only scatters is invisible in
even light, whatever its shape, colour or scattering direction (energy is neither made nor
lost); emission along a ray with and without absorption; light sampling, phase sampling and
their combination agree; black-body colours lie on the Planckian locus. Hostile input (values
that are not numbers, enormous coefficients, a box with no volume, a grid with one huge value)
renders without a crash and in bounded time.

Two built-in scenes show it: `builtin:campfire` (flames coloured by temperature under a column
of smoke) and `builtin:mist` (a room of fog with a shaded lamp).

Known limits: flames light the scene only through paths that happen to cross them, so a small
bright fire is noisy at low sample counts; learned sampling and resampled lighting switch
themselves off in a scene with media; the graphics-card path (`media.wgsl`) runs
the same tracking with the grids and majorants packed into its buffers, and draws the same samples.

### Light inside objects: subsurface scattering (`craft-render-core::subsurface`)

A surface with a subsurface weight sends that share of the light under its interface into the
object. Inside, the object is a homogeneous medium bounded by its own mesh. The material sets it
the way the OpenPBR specification describes, in our words: a **colour** (what the object shows
under even light), a **distance** (the mean free path, in scene units) multiplied per channel by
a **distance by colour**, and a **scatter direction** (the Henyey–Greenstein mean cosine). The
colour is turned into the single-scattering albedo by the fitted inversion of Chiang, Kutz and
Burley ("Practical and Controllable Subsurface Scattering for Production Path Tracing", SIGGRAPH
2016 Talks); a scatter direction other than zero keeps the reduced coefficients, so the look stays
put while the phase function changes (Wrenninge, Villemin and Hery 2017).

The walk: a free flight drawn for one colour channel chosen by the path's throughput and weighted
by the average over the three (the spectral sampling the media code also uses, Kutz et al. 2017);
Henyey–Greenstein scattering ([`medium::sample_phase`]); at the surface, exact Fresnel decides
between internal reflection and leaving. Light enters and leaves as a diffuse transmission lobe,
so the exit point is lit by next-event estimation like any diffuse surface, and the light passes
count it as diffuse. A walk takes at most 512 steps; light still inside is counted as absorbed. The
graphics card runs the same walk from the same random numbers (`walk` in `pathtrace.wgsl`; the
medium travels in the four-float table, so the kernel keeps its eight storage buffers).

Checked: a white subsurface sphere vanishes in the white furnace (no energy made or lost, for
three distances and scatter directions); light sampling, BSDF sampling and their combination
agree; a thin translucent wall glows where a matte one is black; walks from a deep slab of each
of the eleven measured substances return the light the dipole of `craft-render-substances`
predicts, within 0.03 wherever the reduced albedo is at most 0.9993 (marble red is the largest
gap, 0.808 against 0.830; nearly lossless channels lose up to 8 % to the step bound); the graphics card agrees with the
processor (the same walks from the same random numbers: a relative MSE of about 1e-7 between the
two pictures, against 0.05 between two processor seeds, at one bounce and at eight); hostile settings and open meshes render finite
pictures in bounded time.

In the app: Properties, Material: Subsurface, Subsurface colour, Subsurface distance, Distance by
colour and Scatter direction, each one undo step and saved with the project; ready-made Skin,
Marble and Milk from Jensen et al.'s measured coefficients (for a scene in metres) and Jade wax
(chosen by eye), from the Rendering menu and the command palette. The built-in scene
`builtin:subsurface` shows three translucent spheres.

Known limits: an object should be closed and should not contain other objects (a walk treats any
surface it meets as the way out); light enters and leaves diffusely, so a smooth translucent
surface does not refract the view into it; glTF export writes the base colour only (the presets
set it to the measured colour); the rasterized viewport shows the base colour (the separable
kernel is not in it yet); high-albedo substances (milk, marble) lose a little light to the step
bound on large objects.

### Real substances (`craft-render-substances`)

| Module | Holds | From |
|---|---|---|
| `metals` | n and k by wavelength for gold, silver, copper, aluminium, iron, chromium, nickel, titanium, cobalt, platinum, tungsten; from them the face-on colour and the edge tint the surface model takes | Johnson and Christy 1972, 1974; Rakić 1995; Rakić et al. 1998 |
| `dielectrics` | Dispersion formulas for fused silica, crown and flint glasses, water, ice, diamond, sapphire, fluorite, rock salt, rutile, cubic zirconia, silicon carbide, acrylic, polycarbonate, polystyrene, ethanol: the index at any visible wavelength and the Abbe number | Malitson 1965; the SCHOTT catalogue; Daimon and Masumura 2007; and the sources named per substance |
| `media` | Absorption and reduced scattering of apple, chicken, cream, ketchup, marble, potato, skim and whole milk and two skins; absorption of clear water, and water as a material; Rayleigh scattering of air; fog by visibility | Jensen et al. 2001; Hale and Querry 1973; Rayleigh 1871; Koschmieder 1924 |
| `subsurface` | The dipole diffusion profile of those substances and a separable kernel that applies it to a picture in two passes | Jensen et al. 2001; Jimenez, Zsolnai et al. 2015 |

The numbers were read from the publications, or from the refractiveindex.info database
(M. N. Polyanskiy, public domain) that reproduces them, not typed from memory; tests hold the
glass formulas to the maker's catalogue values, the metals to the colours they are known by, and
the diffusion profiles to the reflectances the paper measured.

The `subsurface` module is there because of *Separable Subsurface Scattering* (Jimenez, Zsolnai,
Jarabo, Freude, Auzinger, Wu, von der Pahlen, Wimmer and Gutierrez, Computer Graphics Forum 34
(6), 2015): the paper that made skin and marble affordable in real time by replacing a round
blur with one kernel applied along the rows and then the columns. Its second author, Károly
Zsolnai-Fehér, is also the voice of Two Minute Papers; the module's documentation says so, and
tells the reader to hold on to their papers. A second paper of his is on the list below.

### Rendering on several machines (`craft-render-farm`)

A render of N samples per pixel is N numbered samples of every pixel. The coordinator cuts the
numbers into chunks, every node renders its chunks of the same sequence, and the films are added
up in chunk order: the sum is the picture one machine renders with that seed, whichever node was
faster. A node that fails costs only its chunk.

```
MODELCRAFT_FARM_TOKEN=… modelcraft-cli render-node --listen 10.0.0.12:47180     # on each helper
MODELCRAFT_FARM_TOKEN=… modelcraft-cli render scene.modelcraft -o out.exr --samples 512 --nodes 10.0.0.12,10.0.0.13
```

Every machine builds the scene from the job (the options and the project file) with the code a
plain `render` uses, and reports a fingerprint of what it built; a machine whose scene differs is
refused before it renders. Nodes answer only a coordinator that presents the shared token. The
connection is not encrypted: a farm belongs on a LAN or a VPN.

Known limits: files a project links to but does not contain (material maps on disk) do not
travel, and such a node is refused by the fingerprint; every chunk's film crosses the network
whole (64 bytes per pixel), which is what limits a farm of fast graphics cards on small
pictures; learned sampling is switched off on a farm because machines cannot share what they
learn. On graphics cards the sum differs from a single render by rounding only (one pixel in
half a million by one level of 255 in our check); on processors it is the same to the last
digit.

## What comes next

In the order that buys the most for the pictures people make:

1. **Lights aimed at flames.** Sample emissive media as lights (a table over the flame grid), so a
   fire lights its surroundings without noise.
2. **Murky liquids.** Let a transmissive closed mesh carry a scattering medium (the subsurface
   walk exists; the medium behind a refracting interface does not yet), and guide long walks in
   bright substances (Křivánek and d'Eon 2014).
3. **Volume objects in the app**, reading simulation caches and sparse volume files.
4. **Dispersion.** One wavelength per path through a dispersing surface, with the per-channel
   indices `dielectrics` already provides; later a spectral mode.
5. **Caustics through water and glass.** Manifold next-event estimation (Hanika et al. 2015;
   Zeltner et al. 2020) for the light a refracting surface focuses.
6. **A Metropolis mode for hard light paths**, with its large-step probability tuned while it
   runs as in "Automatic Parameter Control for Metropolis Light Transport" (Zsolnai and
   Szirmay-Kalos, Eurographics 2013).
7. **The separable kernel in the viewport shader**, scaled by depth, for skin and marble in the
   rasterized view.
8. **The farm**: a window in the app, an encrypted connection, smaller films on the wire, linked
   files sent with the job.
