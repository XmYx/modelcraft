# Colour config files

A project can name a colour config file (Render Settings ▸ Colour ▸ Colour config, or
`modelcraft-cli render --colour-config FILE.toml`). It is ModelCraft's own small TOML format: it
adds working spaces and views to the built-in ones. ModelCraft reads no other program's colour
config format.

```toml
# The format version; this build reads 1.
version = 1

# A working space: linear RGB with these primaries and white, as CIE xy.
[[space]]
name = "Rec. 2020 linear"
primaries = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]]   # red, green, blue
white = [0.3127, 0.3290]                                          # D65

# A view: how light becomes the colours of an 8-bit picture.
[[view]]
name = "Warm film"
display = "srgb"        # srgb, rec709 or p3 (default srgb)
tone = "film"           # none, film or aces (default none)
exposure = -0.5         # stops added to the project's exposure, -16 to 16 (default 0)
look = "looks/warm.cube" # a .cube 3D LUT, relative to this file's folder (optional)
```

## Working spaces

The path tracer works in linear light with Rec. 709 (sRGB) primaries. The working space is the
space files hold that light in: EXR colour layers (the picture, the noisy original, albedo and the
diffuse, specular and emission passes) are converted with a 3×3 matrix built from the primaries,
with Bradford adaptation when the whites differ, and the file's `chromaticities` attribute and a
`workingSpace` text attribute name it. Normals, depth and motion are not colours and stay as they
are. The built-in spaces are `rec709` and `acescg` (the ACES AP1 primaries and white); a config
space may not reuse those names.

## Views

A view takes the light (times 2 to the power of the exposure), applies its tone curve, encodes it
for its display and then applies its look:

- `tone`: `none` clips above white; `film` is the film curve (Narkowicz's published fit of the ACES
  reference rendering) on each channel; `aces` applies that curve on each channel in AP1 primaries
  and converts back, so very bright saturated light also turns towards white. It follows the public
  ACES description; it is not the ACES reference transform.
- `display`: `srgb` (the sRGB curve), `rec709` (the ITU-R BT.709 transfer curve) or `p3` (Display P3:
  the light converted to P3 primaries, the sRGB curve).
- `look`: a `.cube` 3D LUT applied to the display-encoded colours (0 to 1), read by craft-cms
  (sizes 2 to 129, at most 96 MB). The project's own look, if any, applies after the view's.

## Limits

A file is at most 1 MB of UTF-8 text with at most 64 spaces and 64 views; names are 1 to 64
characters and unique; unknown keys, primaries outside the xy triangle or that do not span a
space, and a version other than 1 are refused with a message, and the picture is then shown with
the project's built-in view.
