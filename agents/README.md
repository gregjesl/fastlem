# Agent Guide — fastlem

> **Read this file first.** It exists so you can start a task *without* reading the
> whole codebase. After this file, read the root `README.md` (user-facing docs),
> and then **only** the specific files listed in §5 for your task.

## 1. What this project is

- **fastlem** is a Rust library that generates 2D terrain (elevations over a set of
  2D points) by simulating landscape evolution: tectonic uplift vs. fluvial erosion
  (the **Salève model**, 2D analytical variant).
- This repo is a **fork** used for adding new features.
  - `origin` → `github.com/gregjesl/fastlem`
  - upstream project → `github.com/TadaTeruki/fastlem` (linked from the root README)
- Version **0.1.4**, edition 2021, license **MPL-2.0**.
- The public API is **unstable** — the root README warns it may change a lot during
  `0.1.*`. Breaking changes are tolerated, but they must be reflected in the root
  README and in this file.

## 2. Mental model: how terrain is generated

Pipeline: **sites → model → parameters → simulation loop → terrain**

1. **Sites** — 2D points (`Site2D { x, y }`) inside a bounding box.
2. **Model** (`TerrainModel2D`, built from sites):
   - Voronoi diagram (crate `voronoice`) → per-site **area** (L²);
   - Delaunay triangulation → **graph** (crate `terrain-graph`:
     `EdgeAttributedUndirectedGraph<Length>`, edge weight = Euclidean distance).
     Water only flows along graph edges;
   - **Default outlets** = convex-hull vertices. Used only when no site is marked
     `is_outlet`.
3. **Parameters** (`TopographicalParameters`, one per site, 1:1 with
   `model.sites()`): `base_elevation`, `erodibility` (the main shape parameter),
   `uplift_rate`, `is_outlet`, `max_slope` (radians in `[0, π/2)`, or `None`).
4. **Simulation** (`TerrainGenerator::generate()`, in `src/lem/generator.rs`):
   iterates until elevations stop changing (or `max_iteration` is hit). Each pass:
   - **Stream tree**: every site flows to its steepest-descent neighbor. Closed
     loops ("lakes") are detected and fixed by flipping flow along ridges
     (Cordonnier et al. algorithm, `src/lem/stream_tree.rs`);
   - **Per outlet**: build its **drainage basin** (`src/lem/drainage_basin.rs`),
     accumulate **drainage areas** downstream, compute **response times** upstream
     (celerity = `erodibility * drainage_area^0.5`), then compute **elevations**
     upstream: `elevation = outlet_elevation + uplift_rate * (response_time −
     outlet_response_time)`, clamped by `max_slope` (via `tan`).
   - Outlet sites keep their initial `base_elevation` (≈ 0.0 by default).
5. **Terrain** (`Terrain2D`): sites + elevations + natural-neighbor interpolator
   (crate `naturalneighbor`). `get_elevation(&Site2D)` gives an interpolated
   elevation in O(log N) — used to render images.

Algorithm references (full citations in the root README):
Steer 2021 (Salève model), Cordonnier et al. 2016 (drainage network).

## 3. Repository map

```
Cargo.toml                     deps: voronoice 0.2, terrain-graph 1.0, naturalneighbor 1.2,
                               rand 0.8, thiserror 1.0; dev: image 0.24, noise 0.8, serde
src/lib.rs                     3 modules: core, lem, models
src/core/                      fundamental types — no simulation logic
  units.rs                     f64 type aliases: Length, Elevation, UpliftRate, Erodibility,
                               Area, Slope; Step = u32
  parameters.rs                TopographicalParameters (builder-style setters, Lerpable impl)
  traits.rs                    Site trait + Model<S,T> trait  ← the extension point for new models
src/lem/                       the simulation ("LEM" = Landscape Evolution Model)
  generator.rs                 TerrainGenerator + the full iteration loop (heart of the library)
  stream_tree.rs               PRIVATE mod: flow directions + lake removal
  drainage_basin.rs            PRIVATE mod: per-outlet basin traversal
src/models/                    implementations of the Model trait
  surface/                     the 2D model (currently the only one)
    sites.rs                   Site2D (pub)
    builder.rs                 TerrainModel2DBuilder (name corrected in this fork; upstream spells it wrong)
    model.rs                   TerrainModel2D (new() is pub(crate); public path = builder.build())
    terrain.rs                 Terrain2D (new() is pub(crate); sites(), elevations(), get_elevation())
    interpolator.rs            PRIVATE mod: natural-neighbor wrapper
examples/                      runnable demos, each renders image.png into the CWD
  landscape_evolution.rs       minimal end-to-end (30k sites) — read this first
  terrain_generation.rs        100k sites + Perlin-noise erodibility/outlets + edge sites
  sample_terrain.rs            parameters interpolated from seed nodes in data/sample.json
  terrain_generation_advanced.rs  showcase: noise-warped faults/reefs, plate vs. continent
                               outlets (~410 lines)
  data/sample.json             seed nodes: {x, y, erodibility, is_outlet}
tests/                         visual smoke tests (render image.png; no assertions)
  voronoi_visualizer/          shared helper module — each test does `mod voronoi_visualizer;`
images/out/                    PNGs referenced by the root README
agents/                        notes for agents
  README.md                    this file
  kanban/                      task board: backlog/ → todo/ → in-progress/ → review/ → completed/
```

## 4. Public API cheat sheet

| Item | Path | Notes |
|---|---|---|
| `Site2D { x, y }` | `models::surface::sites` | Implements `Site`; `From<Site2D> for naturalneighbor::Point` |
| `TerrainModel2DBuilder` | `models::surface::builder` | `from_random_sites(n, min, max)` (deterministic seed), `set_sites`, `set_bounding_box`, `relaxate_sites(k)` (Lloyd via voronoice), `add_edge_sites(nx, ny)`, `build()` → `Result<TerrainModel2D, ModelBuilderError>` |
| `TerrainModel2D` | `models::surface::model` | `new()` is `pub(crate)`. Implements `Model<Site2D, Terrain2D>`: `num()`, `sites()`, `areas()`, `default_outlets()`, `graph()` |
| `TopographicalParameters` | `core::parameters` | `Default`: elevation 0, erodibility 1, uplift 1, not outlet, no max_slope. Builder-style `set_*`. Implements `Lerpable` (spatial interpolation of parameters) |
| `TerrainGenerator` | `lem::generator` | `set_model`, `set_parameters(Vec<...>)`, `set_max_iteration`, `set_m_exp(f64)` (stream-power exponent, default `0.5`, must be finite and > 0), `generate()` → `Result<Terrain2D, GenerationError>` |
| `Terrain2D` | `models::surface::terrain` | `new()` is `pub(crate)` (takes the private interpolator type). `sites()`, `elevations()` (parallel vectors, same indices), `get_elevation(&Site2D) -> Option<Elevation>` |
| `Site` / `Model` traits | `core::traits` | `Site: Copy + Clone + Default` with `distance` / `squared_distance`. `Model<S, T>` with `create_terrain_from_result(&[Elevation]) -> T` |
| Unit aliases | `core::units` | `Length`, `Elevation`, `UpliftRate`, `Erodibility`, `Area`, `Slope` are all `f64`; `Step = u32` |

### Minimal usage (also in the root README)

```rust
let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
    .relaxate_sites(1)
    .unwrap()
    .build()
    .unwrap();

let terrain = TerrainGenerator::default()
    .set_model(model)
    .set_parameters(
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>(),
    )
    .generate()
    .unwrap();

let elevation = terrain.get_elevation(&Site2D { x, y }); // Option<f64>
```

Rendering pattern (see any example): loop over image pixels, map pixel →
world coord, `get_elevation`, map elevation → color, `image::RgbImage::save()`.
The `noise` and `image` crates are **dev-dependencies** — usable in examples/tests
only, not in the library.

## 5. Where to look (task → files)

| Task | Start in |
|---|---|
| Add/change a per-site topographic parameter | `src/core/parameters.rs`, then its use in `src/lem/generator.rs` |
| Change simulation math (response time, celerity, slope clamp, convergence) | `src/lem/generator.rs` |
| Change flow routing / lake handling | `src/lem/stream_tree.rs` |
| Change basin iteration | `src/lem/drainage_basin.rs` |
| Add a new model type (e.g. 3D surface) | new `src/models/<dim>/`; implement `Site` + `Model<S, T>` from `src/core/traits.rs`; follow `src/models/surface/` as template |
| Change model construction (Voronoi, areas, graph, default outlets) | `src/models/surface/builder.rs` |
| Change elevation interpolation / queries | `src/models/surface/interpolator.rs`, `terrain.rs` |
| New parameterization style (noise, seed nodes, …) | copy a pattern from `examples/terrain_generation*.rs` |
| New rendering / color maps | any `examples/*.rs` (pixel loop + color table) |
| Add a test | `tests/<name>.rs` — copy `tests/area.rs`; reuse `tests/voronoi_visualizer/` |
| Performance work | profile with `--release`; the per-iteration work is in `generator.rs` + `stream_tree.rs` |

## 6. Commands

Rust toolchain lives in `~/.cargo/bin` — **it is not on the default PATH** in this
environment. Prefix commands:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
```

Verified with Rust **1.100.1** (2026):

| Command | Purpose |
|---|---|
| `cargo check --all-targets` | fast compile check (lib + examples + tests) — passes as of HEAD `58710f8` |
| `cargo build --release` | optimized build |
| `cargo test` | runs the 3 visual smoke tests (10k sites each; writes `image.png` into CWD, gitignored) |
| `cargo run --example landscape_evolution --release` | minimal demo → `image.png` |
| `cargo run --example terrain_generation --release` | noise-driven demo |
| `cargo run --example sample_terrain --release` | seed-node demo (needs `examples/data/sample.json`) |
| `cargo run --example terrain_generation_advanced --release` | showcase (the nicest output) |
| `cargo doc --open` | local rustdocs (or see docs.rs) |

Always run examples/tests with `--release`; debug builds are slow for 30k–100k sites.

## 7. Conventions

- **Builder-style setters**: `pub fn set_x(mut self, v: T) -> Self` — consume `self`,
  return `self`. New setters should follow this.
- **Errors**: one `thiserror` enum per module (`GenerationError`, `ModelBuilderError`).
- **Doc comments** on all public items, with a `### Properties` section for structs
  (match the existing style).
- Use the **unit aliases** from `core::units` in signatures instead of bare `f64`.
- **Determinism**: RNGs are intentionally seeded with fixed values
  (`StdRng::from_seed([0u8; 32])` in the builder, `seed_from_u64(0)` in the
  generator) so output is reproducible. Keep it that way — don't introduce
  unseeded randomness.
- Keep `cargo check --all-targets` clean. Known baseline warnings and their fix
tasks live in `agents/kanban/backlog/` (deprecated `std::f64::*` constants,
unused `rtree_rs` dependency).

## 8. Gotchas

- **`TerrainModel2DBuilder`** — the builder's name was corrected in this fork from an
  upstream spelling error (breaking change, tolerated during `0.1.*`; see the
  `rename-terrain-model-2d-builder` kanban card for the old name). Do not revert to it.
- **Private modules**: `lem::stream_tree`, `lem::drainage_basin`,
  `models::surface::interpolator` are *not* re-exported — treat them as
  implementation details.
- Both `TerrainModel2D::new()` and `Terrain2D::new()` are `pub(crate)`
  (`Terrain2D::new` additionally takes the private `TerrainInterpolator2D`), so
  **external code cannot construct either directly**. The only public construction path
  is `TerrainModel2DBuilder::build()` → `TerrainGenerator::generate()`.
- `set_parameters` must provide **exactly one parameter per site** (1:1 with
  `model.sites()`), otherwise `GenerationError::InvalidNumberOfParameters`.
- **Outlets**: if no site has `is_outlet = true`, the convex-hull sites become
  outlets. Outlet elevations stay at their initial `base_elevation` (≈ 0 by default).
- `max_slope` is in **radians**, range `[0, π/2)`; clamping uses `tan(max_slope)`.
- The stream-power exponent `m` is configurable via `TerrainGenerator::set_m_exp(m)` (must be finite and > 0, otherwise `GenerationError::InvalidMExp`); the default is `DEFAULT_M_EXP = 0.5` in `generator.rs`.
- `uplift_rate` defaults to 1.0; upstream docs discourage tuning it.
- `relaxate_sites` / `add_edge_sites` need a bounding box (set or computed from sites);
  `add_edge_sites` additionally requires sites.
- The "tests" in `tests/` are **visual smoke tests** — no `assert!` anywhere. Passing
  means "it ran and wrote an image". Don't rely on `cargo test` to catch
  behavioral regressions; render and eyeball `image.png`.
- `Cargo.lock` and `image.png` are gitignored.
- External crates doing the heavy lifting — check their docs (docs.rs) rather than
  re-implementing: `voronoice` (Voronoi/Delaunay + Lloyd), `terrain-graph` (graph
  type, `neighbors_of` returns `(node, edge_weight)` pairs, `has_edge` returns
  `(bool, weight)`), `naturalneighbor` (interpolation; points need `Into<Point>` and
  values need `Lerpable`).

## 9. Definition of done

1. `cargo check --all-targets` passes (and `cargo test` if behavior changed).
2. Public API changes are reflected in the root `README.md` **and** in this file
   (§4 table, §3 map, gotchas).
3. Determinism preserved (no new unseeded RNGs).
4. New public items have rustdoc comments in the existing style.
5. No new clippy-level sloppiness: follow the conventions in §7.

## 10. Sources of truth

- This file (agent orientation) — **keep it current**.
- Root `README.md` — user-facing usage + algorithm references.
- `examples/landscape_evolution.rs` — the canonical minimal workflow.
- docs.rs/fastlem — published API (lags this fork).
- Papers (cited in the root README) — ground truth for the math.

## 11. Kanban board

Task cards live in `agents/kanban/<stage>/` (kebab-case `<slug>.md`) and move
through `backlog/ → todo/ → in-progress/ → review/ → completed/`. Card format:
title, `Created` date, `Summary`, `Acceptance Criteria` (checkboxes),
`Project Plan` (checkboxes). Workflow:

1. New work starts as a card in `backlog/` (or `todo/` if immediately queued).
2. When starting, **move the card to `in-progress/` and fill in the
   `Project Plan` before editing code**.
3. When implementation and verification are done, add a short summary of what
   changed and how it was verified, and move the card to `review/`.
   **Do not move it to `completed/` before approval.**
4. After approval, commit the code and the card together, then move the card
   to `completed/`.
