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
   - Optional **prominences** post-step (`Model::apply_prominences`, run by
     `generate()` after the loop, when `set_prominences` was called): each
     `Prominence` is placed at a seeded-random land site (elevation ≥ 0, at
     least 2 peak radii from the other peaks) and a smooth radial bump is
     added so the summit ends up exactly at the requested prominence above
     the surrounding terrain. Water sites are skipped, so water stays water.
   - **Edge water is not a core step**: water at the edge of the map is an
     example-owned region-effect recipe (`examples/common/coast_behavior.rs`,
     see §3): the caller chooses which cardinal **sides** of the map have sea
     (`CoastSides`, a non-empty subset of north/east/south/west — all four →
     island, none → the caller skips the effects); the band between the map
     edge and the beach line becomes water (elevation < 0, sea level is 0,
     sloping down toward the map edge) and the shoreline is ramped smoothly to
     sea level. The beach line's distance from the edge is modulated along the
     chosen sides by seeded low-frequency fBm (a shared perimeter coordinate,
     continuous at the corners) between `min_depth × min(map dims)` and
     `max_depth × min(map dims)`; `min = max` (or `variation = 0`) → a
     straight band at exactly `min_depth`. The final water is queryable from
     core via `Terrain2D::water_region()`.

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
  prominence.rs                Prominence { prominence } — the height of one peak above its surroundings
  region.rs                    Region (connected set of node indices, O(1) contains) + RegionSpec
                               (Disk / Random) + RegionError — the model-agnostic "where" for features
  region_effect.rs             RegionEffect trait (two phases: prepare / apply, both default no-ops,
                               object-safe) + RegionEffectError — the public extension point for
                               region-targeted behavior
  graph_distance.rs            edge-length-weighted shortest paths (Dijkstra): graph_distance,
                               graph_distances (multi-source) — graph counterpart of Euclidean distance
src/lem/                       the simulation ("LEM" = Landscape Evolution Model)
  generator.rs                 TerrainGenerator (set_model/set_parameters/set_m_exp/set_prominences
                               /set_region_effects) + the full iteration loop (heart of the library)
  effects/                     built-in region effects (the "recipe book": deterministic exemplars)
    mountain.rs                Mountain { prominence } — one peak at the deepest site of the region
                               (apply only)
    plateau.rs                 Plateau { base } — flatten the region into a plateau: `prepare`
                               writes a uniform regime (`base`) to the region's sites, `apply`
                               flattens the region exactly to the clamped mean (max with 0.0,
                               so no new water) of its pre-apply elevations, blending by a
                               smoothstep over graph distance over a band of BLEND_WIDTH_FRACTION
                               (0.25) times the region's graph radius; no RNG
  stream_tree.rs               PRIVATE mod: flow directions + lake removal
  drainage_basin.rs            PRIVATE mod: per-outlet basin traversal
src/models/                    implementations of the Model trait
  surface/                     the 2D model (currently the only one)
    sites.rs                   Site2D (pub)
    builder.rs                 TerrainModel2DBuilder (name corrected in this fork; upstream spells it wrong)
    model.rs                   TerrainModel2D (new() is pub(crate); public path = builder.build();
                               stores the bounding box — bound_min()/bound_max(); implements
                               Model::apply_prominences for the mountain peaks)
    terrain.rs                 Terrain2D (new() is pub(crate); sites(), elevations(), get_elevation())
    interpolator.rs            PRIVATE mod: natural-neighbor wrapper
examples/                      runnable demos, each renders image.png into the CWD
                               (coast.rs, prominences.rs and settlements.rs write
                               images/out/<name>/*.png instead)
  landscape_evolution.rs       minimal end-to-end (30k sites) — read this first
  terrain_generation.rs        100k sites + Perlin-noise erodibility/outlets + edge sites
  sample_terrain.rs            parameters interpolated from seed nodes in data/sample.json
  common/                        shared code for the examples (pulled in via
                               `#[path = "common/mod.rs"] mod common;`): advanced.rs
                               holds the canonical base map (domain constants,
                               `build_advanced_model()` + `advanced_parameters()` —
                               the model and parameters of the map — and
                               `generate_advanced_map()`, their composition; fault/
                               reef warp, `determine_outlets`, `octaved_perlin`),
                               coast_behavior.rs the edge-water recipe (the
                               example-owned replacement for the former core
                               coast: `CoastSides` + `water_region`/
                               `beach_region` region builders +
                               `CoastBehavior`/`BeachRamp` effects; the beach
                               line undulates by seeded fBm between min/max
                               depth, fixed seed `COAST_NOISE_SEED`) and
                               rendering.rs the hillshaded rendering
                               (climate-mixed colormap, `Hillshade`, color
                               math). All examples build off this map so their
                               outputs compare apples to apples
  terrain_generation_advanced.rs  showcase: renders the shared base map (see
                               common/) — hillshading + climate-mixed colormap
                               (~60 lines)
  data/sample.json             seed nodes: {x, y, erodibility, is_outlet}
  coast.rs                     no water / two adjacent sides (variable beach
                               line) / island (30k sites) — edge water as the
                               common/coast_behavior.rs recipe; asserts
                               bit-identity outside the water+beach bands,
                               exactly the requested water, the local band
                               depth within [min, max] (and really
                               undulating), the straight case at exactly the
                               constant depth, connected water and land,
                               deterministic → images/out/coast/
  prominences.rs               mountains on land / along a coast / on an island (30k sites),
                               two-pass (coast recipe, then Mountain per disk); asserts
                               bit-identity outside the disks, exact prominences, distinct
                               local maxima, deterministic → images/out/prominences/
  settlements.rs               two-pass settlement demo on the
                               shared base map (common::advanced): pass 1 ranks candidates
                               (flatness / elevation moderation / water heuristic, land
                               only) and picks 8–10 of a 300-candidate
                               pool with a geographic-diversity weight
                               into disjoint RegionSpec::Disk regions
                               (7.2× site spacing); pass 2
                               flattens them with the Plateau effect's
                               apply phase (run on a copy of the pass-1 elevations);
                               asserts determinism, bit-identity with
                               generate_advanced_map(), bit-identical outside the blend
                               band, max relief and no new water; then connects the
                               settlement centers into a road network — a minimum
                               spanning tree (Prim) whose edge weights are the
                               turn/elevation/water-aware shortest road costs
                               (state-aware Dijkstra over directed hops on the
                               terrain graph; `ROAD_TURN_WEIGHT`,
                               `ROAD_ELEVATION_WEIGHT`, `ROAD_WATER_WEIGHT`
                               constants, water charged below `WATER_LEVEL`),
                               augmented with the cheapest extra links until every
                               settlement has at least two direct neighbors (roads
                               passing through a settlement are split there) —
                               rendered in white on the pass-2 image →
                               images/out/settlements/settlements_pass{1,2}.png
  biomes.rs                    probe (example-only, no core changes): builds the
                               shared base map (`common::advanced`), then — post-hoc on
                               the generated `Terrain2D` — classifies sites into biomes by
                               elevation, samples ~100 sites (>=1 per present biome),
                               builds a Voronoi diagram over them (`voronoice`) and merges
                               adjacent same-biome cells, and renders a hillshaded base map
                               + biome tint + crisp region outlines (100×100 domain, ~80k
                               sites)
                               → images/out/biomes/biomes.png
tests/                         visual smoke tests (render image.png; no assertions), plus
                               assertion suites for the prominences and the region effects
  prominences.rs               integration tests WITH real assertions (summit exactly at the
                               requested prominence, on land, a distinct local max, water
                               untouched, deterministic; invalid values →
                               GenerationError::InvalidProminence)
  region_effects.rs            integration tests WITH real assertions (Mountain summit exactly
                               at the requested prominence, on land, a distinct local max, water
                               untouched, deterministic; invalid regions →
                               GenerationError::InvalidRegion; two-effect insertion
                               order, later entry wins; overlaps apply sequentially; `prepare`
                               rewrites the pre-simulation parameters; Plateau flattens the
                               region exactly to the clamped pre-apply mean with a flat top,
                               no new water, bit-identical outside the blend band, uniform
                               regime via `prepare`, overlapping plateaus follow the insertion
                               order, invalid regions rejected through the shared machinery)
  voronoi_visualizer/          shared helper module — each test does `mod voronoi_visualizer;`
images/out/                    PNGs referenced by the root README (coast/*.png,
                               prominences/*.png and settlements/*.png for those demos)
agents/                        notes for agents
  README.md                    this file
  kanban/                      task board: backlog/ → todo/ → in-progress/ → review/ → completed/
```

## 4. Public API cheat sheet

| Item | Path | Notes |
|---|---|---|
| `Site2D { x, y }` | `models::surface::sites` | Implements `Site`; `From<Site2D> for naturalneighbor::Point` |
| `TerrainModel2DBuilder` | `models::surface::builder` | `from_random_sites(n, min, max)` (deterministic seed), `set_sites`, `set_bounding_box`, `relaxate_sites(k)` (Lloyd via voronoice), `add_edge_sites(nx, ny)`, `build()` → `Result<TerrainModel2D, ModelBuilderError>` |
| `TerrainModel2D` | `models::surface::model` | `new()` is `pub(crate)`. Implements `Model<Site2D, Terrain2D>`: `num()`, `sites()`, `areas()`, `default_outlets()`, `graph()`; plus `bound_min()` / `bound_max()` (the sites' bounding box) |
| `Prominence` | `core::prominence` | One mountain peak: `prominence` = its height above the surrounding terrain (topographic prominence). Must be a finite, positive number; `Prominence::new(h)` |
| `Region` | `core::region` | A model-agnostic set of node indices into `Model::sites()` (sorted, deduplicated, O(1) `contains`). `new(sites)` (dedupes, rejects empty), `from_mask`, `sites()`, `len()`, `contains(i)`, `validate(num)` (range + non-empty), `check(num, graph)` (validate + `is_connected`), `is_connected(graph)`, `has_rim(graph)` (≥ 1 boundary edge to a non-member), `complement(num)` |
| `RegionEffect` | `core::region_effect` | The public extension point for region-targeted behavior: `prepare(&Region, &mut [TopographicalParameters])` (pre-simulation parameter generation, default no-op) and `apply(&Region, &mut [Elevation], &graph) -> Result<(), RegionEffectError>` (post-simulation shaping, default no-op). Object-safe; the crate never hands an RNG to effects — they own their determinism |
| `RegionEffectError` | `core::region_effect` | thiserror enum returned by `RegionEffect::apply`: `NoLandSite`, `InvalidProminence(Elevation)`, `Message(String)` |
| `Mountain` | `lem::effects::mountain` | Built-in `RegionEffect` recipe (apply only): one peak inside the given region — summit at the deterministic "deepest" land site (max graph distance to the rim via multi-source `graph_distances`), exactly `prominence` above the surrounding pre-bump terrain, smooth cosine-bell falloff by graph distance, water sites skipped, no RNG |
| `Plateau` | `lem::effects::plateau` | Built-in `RegionEffect` recipe using **both** phases: `prepare` writes the uniform regime `base` (`TopographicalParameters`) to every site of the region; `apply` flattens the region **exactly** to the mean of its pre-apply elevations, clamped at 0.0 (documented, so a plateau never creates new water — a below-sea-level region becomes a flat 0.0 shelf), blending into the surroundings by a smoothstep over graph distance over a band of `BLEND_WIDTH_FRACTION` (0.25) × the region's graph radius; sites outside the band are bit-identical; no RNG (the target is the region's own mean, the distances are deterministic shortest paths) |
| `BLEND_WIDTH_FRACTION` | `lem::effects::plateau` | `pub const f64 = 0.25` — the plateau blend width as a fraction of the region's graph radius |
| `RegionSpec` | `core::region` | Geometric intent resolved against any `M: Model<S, T>` into `Result<Region, RegionError>`: `Disk { center, radius }` (sites within `radius`, restricted to the center's connected component) and `Random { size }` (seeded contiguous blob, `REGION_RNG_SEED`). `resolve(model)` |
| `graph_distance` | `core::graph_distance` | `graph_distance(graph, seed)` / `graph_distances(graph, seeds)` — edge-length-weighted Dijkstra; one `Vec<Length>` per query, `f64::INFINITY` for unreachable sites |
| `TopographicalParameters` | `core::parameters` | `Default`: elevation 0, erodibility 1, uplift 1, not outlet, no max_slope. Builder-style `set_*`. Implements `Lerpable` (spatial interpolation of parameters) |
| `TerrainGenerator` | `lem::generator` | `set_model`, `set_parameters(Vec<...>)`, `set_max_iteration`, `set_m_exp(f64)` (stream-power exponent, default `0.5`, must be finite and > 0), `set_prominences(Vec<Prominence>)` (mountain peaks; default = none), `set_region_effects(Vec<(Region, Box<dyn RegionEffect>)>)` (region-targeted effects; default = none), `generate()` → `Result<Terrain2D, GenerationError>`. **Not `Clone`** (region effects are boxed trait objects) |
| `Terrain2D` | `models::surface::terrain` | `new()` is `pub(crate)` (takes the private interpolator type). `sites()`, `elevations()` (parallel vectors, same indices), `get_elevation(&Site2D) -> Option<Elevation>`, `graph()`, `water_region() -> Option<Region>` (largest connected component of sites below sea level) |
| `Site` / `Model` traits | `core::traits` | `Site: Copy + Clone + Default` with `distance` / `squared_distance`. `Model<S, T>` with `create_terrain_from_result(&[Elevation]) -> T` and `apply_prominences(&mut [Elevation], &[Prominence])` (default no-op; the 2D model shapes the peaks) |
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
| Coast / edge water (coast arc, water band, shoreline ramp) | `examples/common/coast_behavior.rs` (the recipe: region builders + effects), `examples/coast.rs` (the demo + its assertions) — there is no core coast API anymore |
| Mountains / prominences (peak placement, bump shape) | `src/core/prominence.rs`, `Model::apply_prominences` impl in `src/models/surface/model.rs`, `set_prominences` + `InvalidProminence` in `src/lem/generator.rs`, `tests/prominences.rs` |
| Regions (spec resolution, validation, graph distance) | `src/core/region.rs`, `src/core/graph_distance.rs`, `Terrain2D::water_region` in `src/models/surface/terrain.rs` |
| Region effects (trait contract, validation, recipes) | `src/core/region_effect.rs`, `set_region_effects` + `InvalidRegion`/`RegionEffect` error variants in `src/lem/generator.rs`, `src/lem/effects/mountain.rs`, `src/lem/effects/plateau.rs`, `tests/region_effects.rs` |
| Biome / terrain-class detection (post-hoc on a generated `Terrain2D`) | `examples/biomes.rs` (the probe: elevation thresholds, seeded sampling, `voronoice` diagram + same-biome cell merge, overlay render), `src/core/region.rs` (candidate `Region` output type), `Terrain2D::water_region` in `src/models/surface/terrain.rs` |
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
| `cargo test` | runs the visual smoke tests plus the assertion suites (`prominences.rs`, `region_effects.rs`, 10k sites where they build maps; writes `image.png` into CWD, gitignored) |
| `cargo run --example landscape_evolution --release` | minimal demo → `image.png` |
| `cargo run --example terrain_generation --release` | noise-driven demo |
| `cargo run --example sample_terrain --release` | seed-node demo (needs `examples/data/sample.json`) |
| `cargo run --example terrain_generation_advanced --release` | showcase (the nicest output) |
| `cargo run --example coast --release` | edge-water demo → `images/out/coast/*.png` |
| `cargo run --example prominences --release` | mountain-peaks demo → `images/out/prominences/*.png` |
| `cargo doc --open` | local rustdocs (or see docs.rs) |

Always run examples/tests with `--release`; debug builds are slow for 30k–100k sites.

### Reference image hashes (deterministic-output acceptance criteria)

These two examples render a deterministic `image.png` (from the repo root) and
print its SHA-256. The hash must match the committed reference in `images/out/`:

| Example | Reference image | SHA-256 |
|---|---|---|
| `cargo run --example terrain_generation --release` | `images/out/terrain_generation.png` | `7ce630816c9c6a15060e6f80fc43af461d2f7ce3232d75a4176180be1dd2ab78` |
| `cargo run --example terrain_generation_advanced --release` | `images/out/terrain_generation_advanced.png` | `7fc9914a53554ea4620d0690ce7ee2d0f95e0252c4ef1d7e95f43df071a0cdb9` |

The hashes were re-recorded on 2026-12-19 when the lake-removal regression
(`ad18360`) was reverted and the reference images regenerated.

## 7. Conventions

- **Builder-style setters**: `pub fn set_x(mut self, v: T) -> Self` — consume `self`,
  return `self`. New setters should follow this.
- **Errors**: one `thiserror` enum per module (`GenerationError`, `ModelBuilderError`).
- **Doc comments** on all public items, with a `### Properties` section for structs
  (match the existing style).
- Use the **unit aliases** from `core::units` in signatures instead of bare `f64`.
- **Determinism**: RNGs are intentionally seeded with fixed values
  (`StdRng::from_seed([0u8; 32])` in the builder, `seed_from_u64(0)` in the
  generator, `seed_from_u64(PROMINENCE_RNG_SEED)` for the peak locations,
  `seed_from_u64(REGION_RNG_SEED)` for `RegionSpec::Random` blobs) so output is
  reproducible. Keep it that way — don't introduce unseeded randomness. The
  example-owned edge-water recipe seeds its beach-line fBm with
  `COAST_NOISE_SEED` (`0x736561`, "sea") in
  `examples/common/coast_behavior.rs`.
  Region effects introduce **no new RNGs**: the crate never hands an RNG to a
  `RegionEffect` (the trait docs put determinism on the effect itself), and the
  `Mountain` recipe is RNG-free (its summit is the deterministic deepest site
  of the region; ties broken by the lowest index), as is the `Plateau` recipe
  (its target is the region's own pre-apply mean and its distances are
  deterministic shortest paths).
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
- **Edge water is example-owned, not core**: there is no `Coast` / `set_coast` /
  `apply_coast` API anymore. The water band is built by the recipe in
  `examples/common/coast_behavior.rs` (regions + `CoastBehavior` / `BeachRamp`
  region effects); core only *queries* the final water via
  `Terrain2D::water_region()`. Features that need water (settlements, biomes,
  the prominences example) read that region from the pass-1 terrain.
- **Prominences are a post-step that runs right after the simulation** (in
  `generate()`: simulation → `apply_prominences`), so "on land" for a core
  prominence means elevation ≥ 0 as generated, and the bump skips water sites
  entirely (water stays water).
- **Region effects run last**: in `generate()` the order is simulation →
  `apply_prominences` → each `RegionEffect::apply` in insertion
  order (so "on land" for a recipe means elevation ≥ 0 after the earlier
  effects), while
  `RegionEffect::prepare` runs before the simulation, after the parameters are
  validated. Regions are validated with `Region::check` (range, non-empty,
  connected) before any mutation → `GenerationError::InvalidRegion(index, err)`;
  a recipe that needs water (e.g. the edge-water recipe's `BeachRamp`) receives
  the water `Region` from the caller, not from the generator;
  a failing `apply` → `GenerationError::RegionEffect` (wrapping
  `RegionEffectError`). Overlapping regions are legal; the later entry wins per
  site. See `tests/region_effects.rs`.
- **`TerrainGenerator` is no longer `Clone`** (region effects are
  `Box<dyn RegionEffect>`; breaking change tolerated during `0.1.*`, the builder
  is consumed by `generate` anyway). Don't re-add `#[derive(Clone)]`.
- `relaxate_sites` / `add_edge_sites` need a bounding box (set or computed from sites);
  `add_edge_sites` additionally requires sites.
- Most "tests" in `tests/` are **visual smoke tests** — no `assert!`; passing means
  "it ran and wrote an image". The exceptions are the assertion suites in
  `tests/prominences.rs` and `tests/region_effects.rs` (and the in-example
  assertions in `examples/coast.rs` / `examples/prominences.rs`, and the
  `#[cfg(test)]` units in the library itself) — those do carry real
  behavioral assertions. For everything else, render and eyeball `image.png`.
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
