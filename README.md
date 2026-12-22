
# fastlem

![terrain](sample.webp)

[![Crates.io](https://img.shields.io/crates/v/fastlem)](https://crates.io/crates/fastlem)
[![Documentation](https://docs.rs/fastlem/badge.svg)](https://docs.rs/fastlem)

**fastlem** [/ˈfæstlɛm/] is a rust library that provides methods for simulating landscape evolution processes to create realistic terrain data with plausible relief.

Given a planar graph with topographic parameters assigned to each node, fastlem runs simulations and assigns elevations to the graph as output.

The **[fastlem web simulator](https://fastlem.peruki.dev/)** is available to try out manually creating virtual terrain with fastlem.
![fastlemweb2](https://github.com/TadaTeruki/fastlem/assets/69315285/1a98d63d-853d-4e76-bba5-b399f4772bf2)

## Agents

Coding agents should start by reading `agents/README.md`. 

## Installation


> [!WARNING]
> This project is currently under development. During `0.1.*` the interface may change a lot.
> 
> It is recommended to specify the version in detail.

```
[dependencies]
fastlem = "0.1.4"
```

## About the simulation

fastlem follows the **Salève** model[1], which is an analytical model for simulating landscape evolution in 2D. The algorithm for creating the drainage network follows the method of Guillaume Cordonnier, Jean Braun, Marie-Paule Cani, Bedrich Benes, Eric Galin, et al[2].

### Build a graph

Terrain data is represented as a planar graph. This graph structure is used to compute all topographic simulations for terrain generation.

For fastlem with 2D model, `TerrainModel2DBuilder` is required to construct the graph from given sites as `TerrainModel2D` by computing a Delaunay triangulation. You can optionally use `relaxate_sites` to move the sites to approximately equal positions using Lloyd's algorithm.

```rust
let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max) // generate sites randomly
    .relaxate_sites(1) // relaxate sites using Lloyd's algorithm
    .unwrap()
    .build() // build
    .unwrap();
```

### Create terrain generator

Before starting terrain generation, `TerrainGenerator` is required to use the planer graph and assign the topographic parameters to each site.

```rust 
let terrain_generator = TerrainGenerator::default()
    .set_model(model)
    .set_parameters(
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>(),
    );
```

 - **is_outlet** is whether the site can be an outlet (including oceans) or not. If `is_outlet`, the elevation is always set to 0.0.
 - **erodibility** is the erodibility of the site. This is the main parameter that determines the shape of the terrain.

The stream power exponent can also be configured per generator with `TerrainGenerator::set_m_exp(m)`. The celerity of water is computed as `erodibility * drainage_area^m`. `m` must be a finite number greater than zero (otherwise `GenerationError::InvalidMExp` is returned); the default is `0.5`, which reproduces the original behavior.

### Water at the edge of the map

By default the generated map is a pure land map. Water at the edge of the map is provided as an example-owned recipe built on region effects (rather than as core API): `examples/common/coast_behavior.rs` exposes the region builders and two `RegionEffect`s — `water_region` / `beach_region` and `CoastBehavior` (the water band) / `BeachRamp` (the smooth shoreline ramp). The caller chooses *which sides* of the map have sea, and *how far* the beach line is from the edge:

 - **sides** is the set of cardinal sides of the map's bounding box that have sea: any non-empty subset of `CoastSides::NORTH`, `CoastSides::EAST`, `CoastSides::SOUTH`, `CoastSides::WEST` (e.g. `CoastSides::NORTH | CoastSides::EAST`). All four sides (`CoastSides::ALL`) makes the map an island; no sides (`CoastSides::NONE`) produces a pure land map, and the caller skips the effects.
 - **min_depth** and **max_depth** are the nearest and farthest the beach (the land-water boundary) may sit from the edge of the map, as fractions of the map's smallest dimension: `0 < min_depth ≤ max_depth ≤ 1`.
 - **variation** (in `[0, 1]`) is how much of the `[min_depth, max_depth]` range the beach line actually uses: at position `t` along the map's perimeter the band depth is `min_depth + (max_depth − min_depth) × variation × fbm(t)`, where `fbm` is seeded low-frequency noise (fixed seed, so it is reproducible). `variation = 0` (or `min_depth = max_depth`) gives a straight band sitting at exactly `min_depth`.

Water is below sea level (elevation `0`), fills the band between the map edge and the beach line, and slopes down from the beach line toward the map edge; the shoreline is ramped smoothly to sea level, and outside the water and beach bands the elevations are left as generated. The recipe is deterministic (fixed-seed noise, no RNG handed to the effects), and the water's *location* depends only on the chosen sides — not on any seed.

```rust
// the edge-water recipe from examples/common/coast_behavior.rs
let water = water_region(&model, CoastSides::NORTH | CoastSides::EAST, 0.1, 0.5, 1.0).unwrap(); // water along two adjacent sides
let beach = beach_region(&model, CoastSides::NORTH | CoastSides::EAST, 0.1, 0.5, 1.0).unwrap(); // the shoreline band
let terrain = TerrainGenerator::default()
    .set_model(model)
    .set_parameters(
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>(),
    )
    .set_region_effects(vec![
        (water, Box::new(CoastBehavior)),
        (beach, Box::new(BeachRamp::new(water))),
    ])
    .generate()
    .unwrap();
```

`Terrain2D::water_region()` still exposes the final water (the largest connected set of sites below sea level), so downstream features reason over the same node sets.

### Mountain prominences

By default the generated terrain has no mountains. Mountains can be added with `TerrainGenerator::set_prominences(prominences)`, where each [`Prominence`](https://docs.rs/fastlem/latest/fastlem/core/prominence/struct.Prominence.html) has one property:

 - **prominence** is the height by which the peak rises above its surroundings (its topographic prominence), as a positive finite number (otherwise `GenerationError::InvalidProminence` is returned).

Each prominence is placed at a random location on land, at a distance from the other peaks (with a fixed seed, so it is reproducible), and is added after the simulation as a smooth hill centered on the chosen site: the summit ends up exactly at the requested prominence above the surrounding terrain, so each peak reads as a distinct summit. Only land is affected: water (elevation below sea level) is left untouched, and the peaks are placed after the coast is shaped, so they rise from the final landmass.

```rust
let terrain = TerrainGenerator::default()
    .set_model(model)
    .set_parameters(
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>(),
    )
    .set_prominences(vec![
        Prominence::new(12.0),
        Prominence::new(8.0),
        Prominence::new(5.0),
    ])
    .generate()
    .unwrap();
```

### Region effects

User-defined, region-targeted behavior can be added with `TerrainGenerator::set_region_effects(region_effects)`, where each entry is a pair of a [`Region`](https://docs.rs/fastlem/latest/fastlem/core/region/struct.Region.html) ("where") and a boxed [`RegionEffect`](https://docs.rs/fastlem/latest/fastlem/core/region_effect/trait.RegionEffect.html) ("what happens there"). An effect has two phases, mirroring the split of the pipeline, and both run in **insertion order** (the effect inserted first runs first):

 - **`prepare(&Region, &mut [TopographicalParameters])`** runs before the simulation, after the parameters have been validated; it can rewrite them (regimes, outlets, noise fields, ...). Default: no-op.
 - **`apply(&Region, &mut [Elevation], &graph) -> Result<(), RegionEffectError>`** runs after the simulation, after the prominences have been shaped; it can reshape the final elevations (bumps, flattening, ...). Default: no-op.

Every region is validated against the model before any mutation (indices in range, non-emptiness, connectedness — `GenerationError::InvalidRegion` otherwise); a failing effect surfaces as `GenerationError::RegionEffect`. Overlapping regions are legal: at every site, the effect inserted later runs last and wins. The crate never hands an RNG to an effect — effects are responsible for their own determinism.

The built-in recipes in `fastlem::lem::effects` are documented, tested, deterministic exemplars that define the trait contract by example. Currently:

 - `Mountain { prominence }` — one peak placed **inside the given region** instead of at a seeded-random site: the summit is the deterministic "deepest" site of the region (the land site with the largest graph distance to the region's rim), it ends up exactly `prominence` above the surrounding pre-bump terrain, the bump decays smoothly by graph distance over the region, and water sites are skipped (water stays water). It uses `apply` only.
 - `Plateau { base }` — flattens the given region into a **plateau**: a uniform, flat area for strategic locations (settlements, bases, farms) without any placement logic — the region is the user's choice. It is the first recipe that uses **both** phases: `prepare` rewrites the region's pre-simulation parameters to a uniform, deterministic regime (`base`, the same `TopographicalParameters` at every site of the region, no noise), and `apply` flattens the region **exactly** to the mean of its pre-apply elevations, clamped at sea level (0.0) — documented behavior, so a plateau never creates new water (a region whose mean is below sea level becomes a flat 0.0 shelf). The flattening blends into the surroundings by graph distance: a smoothstep band of `BLEND_WIDTH_FRACTION` (`0.25`) times the region's graph radius outside the rim, and sites outside the band are skipped, so their elevations stay **bit-identical** to the no-plateau run. The recipe uses no RNG, so it is deterministic by construction.

```rust
use fastlem::core::region::RegionSpec;
use fastlem::lem::effects::mountain::Mountain;

// a mountain inside a user-chosen region (a disk around site 42)
let region = RegionSpec::Disk { center: 42, radius: 30.0 }
    .resolve(&model)
    .unwrap();
let terrain = TerrainGenerator::default()
    .set_model(model)
    .set_parameters(
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>(),
    )
    .set_region_effects(vec![(region, Box::new(Mountain::new(12.0)))])
    .generate()
    .unwrap();
```

Note: region effects are boxed trait objects, so `TerrainGenerator` is no longer `Clone` (breaking change, tolerated during `0.1.*`).

### Generate terrain

```rust
let terrain = terrain_generator.generate().unwrap();
```

Terrains are generated by calling `TerrainGenerator::generate()`.

### Get elevations

In general you can get the sites and elevations as vectors by calling `[Terrain]::sites()` and `[Terrain]::elevations()`.

The indices of each vector correspond to each other.

```rust
let sites = terrain.sites();
let elevations = terrain.elevations();
// print
for i in 0..sites.len() {
    println!(
        "Site: ({}, {}), Elevation: {}",
        sites[i].x, sites[i].y, elevations[i]
    );
}
```

You can also query the elevation of a specific site in the 2D surface model by calling `Terrain2D::get_elevation(Site2D)`.

```rust
let site = Site2D { x, y };
let elevation = terrain.get_elevation(&site);
```

Note that this method uses natural neighbour interpolation (with the [naturalneighbor](https://crates.io/crates/naturalneighbor) package) to interpolate the specific elevation between sites and takes approximately O(logN).

### Regions

Terrain features can target **regions** — connected sets of sites — instead of raw 2D geometry. A [`Region`](https://docs.rs/fastlem/latest/fastlem/core/region/struct.Region.html) is a model-agnostic set of node indices into the model's sites (with O(1) membership tests); it is the unit of "where" for any feature.

A geometric intent is a `RegionSpec` that is resolved against a concrete model into a `Region` (resolution needs the sites and the graph, so it is model-aware). The provided specs are:

 - **`Disk { center, radius }`** — all sites within `radius` (a length) of the site `center`, restricted to the connected component that contains the center;
 - **`Random { size }`** — a contiguous blob of `size` sites, grown from a seeded-random start site (fixed seed, so it is reproducible).

Resolved regions are validated with the model graph: indices in range, non-emptiness, connectedness (`Region::is_connected`) and rim existence (`Region::has_rim`, at least one boundary edge to a non-member site). `Terrain2D` exposes the **water region** (`water_region()`, the largest connected set of sites below sea level), so downstream code reasons over the same node sets. Edge-length-weighted shortest paths (`core::graph_distance::graph_distance`, Dijkstra from one or many seed sites) are available for feature shaping that needs graph distance instead of Euclidean distance.

```rust
use fastlem::core::{region::{RegionSpec, Region}, traits::Model};

// a region around site 42 (radius in the same units as the sites)
let region: Region = RegionSpec::Disk { center: 42, radius: 30.0 }
    .resolve(&model)
    .unwrap();
region.validate(model.num()).unwrap();
assert!(region.is_connected(model.graph()));
```

Below is an example of using `get_elevation` to create an image of the generated terrain:

```rust
let img_width = 500;
let img_height = 500;

let mut image_buf = image::RgbImage::new(img_width, img_height);
// calculate the max elevation
let max_elevation = terrain
    .elevations()
    .iter()
    .fold(std::f64::MIN, |acc, &n| n.max(acc));

for imgx in 0..img_width {
    for imgy in 0..img_height {
        let x = bound_max.x * (imgx as f64 / img_width as f64);
        let y = bound_max.y * (imgy as f64 / img_height as f64);
        let site = Site2D { x, y };
        let elevation = terrain.get_elevation(&site);
        if let Some(elevation) = elevation {
            let color = ((elevation / max_elevation) * 255.0) as u8;
            // put grayscale pixel
            image_buf.put_pixel(imgx as u32, imgy as u32, image::Rgb([color, color, color]));
        }
    }
}

image_buf.save("image.png").unwrap();
```

### Reference 

[1] Steer, P.: Short communication: Analytical models for 2D landscape evolution, Earth Surf. Dynam., 9, 1239–1250, https://doi.org/10.5194/esurf-9-1239-2021, 2021.

[2] Guillaume Cordonnier, Jean Braun, Marie-Paule Cani, Bedrich Benes, Eric Galin, et al.. Large Scale Terrain Generation from Tectonic Uplift and Fluvial Erosion. Computer Graphics Forum, 2016, Proc. EUROGRAPHICS 2016, 35 (2), pp.165-175. [⟨10.1111/cgf.12820⟩](https://dx.doi.org/10.1111/cgf.12820). [⟨hal-01262376⟩](https://inria.hal.science/hal-01262376)


## Contributing

Contributions are welcome.
Feel free to open an issue or pull request if you have any problems or suggestions.

## Documentation

The [API reference](https://docs.rs/fastlem/latest/fastlem/) is available for this project.

The [examples](https://github.com/TadaTeruki/fastlem/tree/main/examples) are also useful. Reading the [landscape_evolution.rs](https://github.com/TadaTeruki/fastlem/blob/main/examples/landscape_evolution.rs) is recommended as a first step.

## License

MPL-2.0

## Preview of Examples

|**Simple Landscape Evolution**|**Simple Terrain Generation**|
|:---:|:---:|
|![Simple Landscape Evolution](images/out/landscape_evolution.png)|![Simple Terrain Generation](images/out/terrain_generation.png)|
|```$ cargo run --example landscape_evolution --release```|```$ cargo run --example terrain_generation --release```|

|**Advanced Terrain Generation**|**Terrain Generation from Given Parameters**|
|:---:|:---:|
|![Advanced Terrain Generation](images/out/terrain_generation_advanced.png)|![Terrain Generation from Given Parameters](images/out/sample_terrain.png)|
|```$ cargo run --example terrain_generation_advanced --release```|```$ cargo run --example sample_terrain --release```

|**Settlements: Placement (pass 1)**|**Settlements: After pass 2**|
|:---:|:---:|
|![Settlements: Placement](images/out/settlements/settlements_pass1.png)|![Settlements: After pass 2](images/out/settlements/settlements_pass2.png)|
|```$ cargo run --example settlements --release```|```$ cargo run --example settlements --release```

|**Coast: No Water** |**Coast: Partial** |**Coast: Island**|
|:---:|:---:|:---:|
|![Coast: No Water](images/out/coast/coast_none.png)|![Coast: Partial](images/out/coast/coast_partial.png)|![Coast: Island](images/out/coast/coast_island.png)|
|```$ cargo run --example coast --release```|||

|**Prominences: Land** |**Prominences: Coast** |**Prominences: Island**|
|:---:|:---:|:---:|
|![Prominences: Land](images/out/prominences/prominences_land.png)|![Prominences: Coast](images/out/prominences/prominences_coast.png)|![Prominences: Island](images/out/prominences/prominences_island.png)|
|```$ cargo run --example prominences --release```|||

|**Biome Detection: Base Map**|**Biome Detection: Overlay**|
|:---:|:---:|
|![Advanced Terrain Generation](images/out/terrain_generation_advanced.png)|![Biome Detection Overlay](images/out/biomes/biomes.png)|
|```$ cargo run --example terrain_generation_advanced --release```|```$ cargo run --example biomes --release```|


