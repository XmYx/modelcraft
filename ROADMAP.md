# ModelCraft roadmap

**Stage: preview** · next: modeling essentials (M1), then UVs and the TextureCraft hand-off (M2)

> **Last reviewed:** 2026-12-01 · **Last updated:** 2026-12-01 · **Change:** minor · **Target:** Cinema 4D (ease), Maya (depth), ZBrush (sculpting); see [docs/target-app-parity.md](docs/target-app-parity.md)

## Headline numbers

| | Value | Kind |
|---|---|---|
| Weighted parity with the full products (goal: 90 %) | 86.6 % | counted (`cargo xtask parity`) |
| Row parity, 394 in-scope rows of the full-product map | 88.7 % | counted |
| UI parity, 46 rows of the reference layout | 70.7 % | counted |
| Effort to 90 % weighted parity | ≈ 2,760 agent hours | estimated from row sizes ([gaps.md](docs/gaps.md)) |
| Viewport, 2.0 M triangles (RTX 4090) | 296 fps orbit, 283 fps sculpting | measured |
| Sculpt dab, 1.0 M quads | 0.2–0.4 ms engine, 1.2 ms in app | measured |
| Tests | 2,018 unit, property and UI tests (3 ignored benchmarks) at f9e6258 | counted (`cargo xtask ci`) |

### Readiness by audience

| Audience | Stage |
|---|---|
| Blocking out models for TextureCraft / ArtCraft | preview |
| Sculpting rough forms | preview |
| Professional modeling, rigging, animation | not yet |

## Features

See [docs/target-app-parity.md](docs/target-app-parity.md) (feature map) and
[docs/gaps.md](docs/gaps.md) (ranked work list). Plan: [docs/roadmap.md](docs/roadmap.md).

## Languages

English source texts; translations through craft-i18n. See
[docs/localization-parity.md](docs/localization-parity.md).

## Agents: CLI and MCP

`modelcraft-cli` runs every engine command (`run`, `exec`, `control` JSON lines); an MCP server is
planned. See [docs/cli.md](docs/cli.md).

## Progress log

| Date | What landed |
|---|---|

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-04 | minor | Headline refreshed for 0.1.0 after pass 4: 394 rows, weighted 86.6 %, row 88.7 %, UI 70.7 % |
| 2026-12-01 | minor | Headline refreshed after pass 3, wave 3: 380 rows, weighted 68.5 %, row 75.4 %, UI 64.1 % |
| 2026-12-01 | minor | Headline refreshed after pass 3, wave 2: 380 rows, weighted 62.6 %, row 69.9 %, UI 64.1 % |
| 2026-11-30 | minor | Headline refreshed after pass 3, wave 1: 379 rows, weighted 53.3 %, row 60.6 %, UI 55.4 % |
| 2026-11-17 | minor | Headline numbers from the full-product parity map (330 rows, area weights, row sizes) |
| 2026-11-17 | major | First roadmap with the vertical slice |
