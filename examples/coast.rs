use std::collections::VecDeque;

use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::region::{Region, RegionError};
use fastlem::core::traits::Model;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};

#[path = "common/coast_behavior.rs"]
mod coast_behavior;
use coast_behavior::{BeachRamp, CoastBehavior, CoastSides, band_at, beach_region, water_region};

extern crate fastlem;

/// The shape of the map, for the land assertions: a partial coast (the land
/// must touch the map boundary) or an island (it must not).
enum Shape {
    /// A partial coast: the land touches the map boundary somewhere.
    Partial,
    /// An island: every land site is (nearly) `depth` away from the boundary.
    Island { depth: f64 },
}

fn main() {
    // create the output directory
    std::fs::create_dir_all("images/out/coast").unwrap();

    // Number of sites
    let num = 30_000;

    // Bounding box of the map
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 200.0, y: 100.0 };

    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
    let parameters = (0..num)
        .map(|_| TopographicalParameters::default().set_erodibility(1.0))
        .collect::<Vec<_>>();

    // no side has sea → no water region: the "no water" map is the plain
    // base map itself (skipping the effects is what makes it bit-identical
    // to the base)
    assert_eq!(
        water_region(&model, CoastSides::NONE, 0.3, 0.3, 0.0),
        Err(RegionError::Empty),
        "no sides must not build a water region"
    );
    assert_eq!(
        beach_region(&model, CoastSides::NONE, 0.3, 0.3, 0.0),
        Err(RegionError::Empty),
        "no sides must not build a beach region"
    );
    let base = generate(&model, &parameters, None, None);
    render(&base, "images/out/coast/coast_none.png", bound_min, bound_max);
    println!("saved images/out/coast/coast_none.png (the plain base map)");

    // a partial coast: water along two adjacent sides, with a beach line
    // that undulates between 10% and 50% of the smallest map dimension
    // from the edge (the variable-coast preview)
    let partial_sides = CoastSides::NORTH | CoastSides::EAST;
    let partial_min = 0.1_f64;
    let partial_max = 0.5_f64;
    let partial_variation = 1.0_f64;
    let partial_water =
        water_region(&model, partial_sides, partial_min, partial_max, partial_variation).unwrap();
    let partial_beach = beach_region(
        &model,
        partial_sides,
        partial_min,
        partial_max,
        partial_variation,
    )
    .unwrap();
    let partial = generate(&model, &parameters, Some(&partial_water), Some(&partial_beach));
    check(
        &model,
        &base,
        &partial,
        Some(&partial_water),
        Some(&partial_beach),
        &Shape::Partial,
    );
    check_variable(
        &model,
        &partial_water,
        &partial_beach,
        partial_sides,
        partial_min,
        partial_max,
        partial_variation,
    );
    render(&partial, "images/out/coast/coast_partial.png", bound_min, bound_max);
    println!("saved images/out/coast/coast_partial.png");

    // an island: water along all four sides, with the same variable beach
    // line (min 0.05 / max 0.3 / variation 1.0) — a shallower band, so the
    // island itself is large
    let island_sides = CoastSides::ALL;
    let island_min = 0.05_f64;
    let island_max = 0.3_f64;
    let island_variation = 1.0_f64;
    let island_water =
        water_region(&model, island_sides, island_min, island_max, island_variation).unwrap();
    let island_beach =
        beach_region(&model, island_sides, island_min, island_max, island_variation).unwrap();
    let island = generate(&model, &parameters, Some(&island_water), Some(&island_beach));
    check(
        &model,
        &base,
        &island,
        Some(&island_water),
        Some(&island_beach),
        // the land stays at least min_depth × min(map dims) from the
        // boundary (the local band depth never drops below it)
        &Shape::Island { depth: island_min * min_map_dim(&model) },
    );
    check_variable(
        &model,
        &island_water,
        &island_beach,
        island_sides,
        island_min,
        island_max,
        island_variation,
    );
    render(&island, "images/out/coast/coast_island.png", bound_min, bound_max);
    println!("saved images/out/coast/coast_island.png");

    // the straight special case (min = max, variation = 0) keeps its exact
    // constant-depth contract — checked on the straight regions directly
    // (the assert is about the recipe's geometry, no generation needed)
    let straight_depth = 0.3_f64;
    let straight_water = water_region(&model, island_sides, straight_depth, straight_depth, 0.0).unwrap();
    let straight_beach = beach_region(&model, island_sides, straight_depth, straight_depth, 0.0).unwrap();
    check_straight(&model, &straight_water, &straight_beach, island_sides, straight_depth);

    // determinism: the recipe is deterministic (fixed-seed noise in the
    // regions, no RNG in the effects), so a second generation is
    // bit-identical
    let partial_again = generate(&model, &parameters, Some(&partial_water), Some(&partial_beach));
    assert_eq!(
        partial.elevations(),
        partial_again.elevations(),
        "the coastline recipe must be deterministic"
    );
    println!("determinism: two generations are bit-identical");
}

/// The variable-coast contract: the beach line's distance from the map edge
/// stays within `[min_depth, max_depth]` (as a fraction of the smallest map
/// dimension) at every site, the water is exactly the set of sites closer
/// than the local depth `D(t)` to the nearest chosen side (the beach, the
/// next band), and the line really undulates (the local depth profile is
/// not constant) when `variation > 0`.
fn check_variable(
    model: &TerrainModel2D,
    water: &Region,
    beach: &Region,
    sides: CoastSides,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
) {
    let min_dim = min_map_dim(model);
    let min_units = min_depth * min_dim;
    let max_units = max_depth * min_dim;

    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for i in 0..model.num() {
        let (dist, depth) =
            band_at(model, sides, min_depth, max_depth, variation, &model.sites()[i]);
        assert!(
            min_units <= depth && depth <= max_units,
            "site {i}: the local band depth {depth} must stay within [{min_units}, {max_units}]"
        );
        assert!(
            water.contains(i) == (dist < depth),
            "site {i}: the water must be exactly the sites closer than the local depth to the nearest chosen side"
        );
        assert!(
            beach.contains(i) == (dist >= depth && dist < 2.0 * depth),
            "site {i}: the beach must be exactly the sites between one and two local depths"
        );
        lo = lo.min(depth);
        hi = hi.max(depth);
    }
    if variation > 0.0 && min_depth < max_depth {
        assert!(
            hi - lo > 1.0,
            "the beach line must actually undulate (the local depth spans only {lo}..{hi})"
        );
    }
    println!(
        "variable coast: the beach line undulates between {lo:.1} and {hi:.1} units from the edge"
    );
}

/// The map's smallest dimension (the depths' unit).
fn min_map_dim(model: &TerrainModel2D) -> f64 {
    let (min, max) = (model.bound_min(), model.bound_max());
    (max.x - min.x).min(max.y - min.y)
}

/// The straight special case: with `min_depth = max_depth` (or
/// `variation = 0`) the band is at exactly the constant depth — the local
/// depth equals `depth × min(w, h)` at every site, and the water is exactly
/// the sites within that constant distance of the nearest chosen side (the
/// beach, the next band).
fn check_straight(
    model: &TerrainModel2D,
    water: &Region,
    beach: &Region,
    sides: CoastSides,
    depth: f64,
) {
    let min_dim = min_map_dim(model);
    let depth_units = depth * min_dim;

    for i in 0..model.num() {
        let (dist, local) = band_at(model, sides, depth, depth, 0.0, &model.sites()[i]);
        assert_eq!(
            local, depth_units,
            "site {i}: the local band depth must be exactly the constant depth"
        );
        assert!(
            water.contains(i) == (dist < depth_units),
            "site {i}: the water must be exactly the sites within the constant depth of the nearest chosen side"
        );
        assert!(
            beach.contains(i) == (dist >= depth_units && dist < 2.0 * depth_units),
            "site {i}: the beach must be exactly the next constant band"
        );
    }
    println!("straight coast: the band sits at exactly {depth_units:.1} units from the edge");
}

/// Generate the terrain with the coastline recipe (skipped when `water` is
/// `None`, i.e. a pure land map): the water floor on the water region, then
/// the beach ramp on the beach region (disjoint regions, either order works
/// — the water first keeps the reading order "water, then shore").
fn generate(
    model: &TerrainModel2D,
    parameters: &[TopographicalParameters],
    water: Option<&Region>,
    beach: Option<&Region>,
) -> Terrain2D {
    let mut effects: Vec<(Region, Box<dyn fastlem::core::region_effect::RegionEffect>)> =
        Vec::new();
    if let Some(water) = water {
        effects.push((water.clone(), Box::new(CoastBehavior)));
        if let Some(beach) = beach {
            effects.push((beach.clone(), Box::new(BeachRamp::new(water.clone()))));
        }
    }

    let mut generator = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.to_vec());
    if !effects.is_empty() {
        generator = generator.set_region_effects(effects);
    }
    generator.generate().unwrap()
}

/// The assertion contract of the recipe: bit-identity with the plain base
/// outside the two recipe regions (water band + beach band), no new water
/// outside the water band, the water exactly the water band (one contiguous
/// component, queried with [`Terrain2D::water_region`]), and one connected
/// land mass that touches the boundary (partial coast) or does not (island).
fn check(
    model: &TerrainModel2D,
    base: &Terrain2D,
    terrain: &Terrain2D,
    water: Option<&Region>,
    beach: Option<&Region>,
    shape: &Shape,
) {
    let base = base.elevations();
    let elev = terrain.elevations();
    let in_coast = |i: usize| {
        water.is_some_and(|w| w.contains(i)) || beach.is_some_and(|b| b.contains(i))
    };

    // bit-identical outside the recipe's two regions (and therefore: no new
    // water appears outside the water band)
    for i in 0..elev.len() {
        if !in_coast(i) {
            assert_eq!(
                elev[i], base[i],
                "site {i} is outside the water and beach regions and must be bit-identical to the base"
            );
        }
    }
    for i in 0..elev.len() {
        if !water.is_some_and(|w| w.contains(i)) {
            assert!(
                elev[i] >= 0.0 || base[i] < 0.0,
                "site {i}: no new water may appear outside the water region"
            );
        }
    }

    // the water: exactly the water region — one contiguous component, as
    // queried with Terrain2D::water_region
    let water_component = terrain
        .water_region()
        .expect("the water band must exist");
    let water_sites: Vec<usize> = (0..elev.len()).filter(|&i| elev[i] < 0.0).collect();
    assert!(!water_sites.is_empty(), "the water band must not be empty");
    let expected_water = water
        .expect("a watered map must have a water region")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut water_sites_sorted = water_sites.clone();
    water_sites_sorted.sort_unstable();
    assert_eq!(
        water_sites_sorted, expected_water,
        "the water must be exactly the water region (every band site under water, nothing else)"
    );
    assert_eq!(
        water_component.len(),
        water_sites.len(),
        "the water must be a single contiguous component"
    );

    // the land: a single connected component
    let elev = terrain.elevations();
    let land: Vec<usize> = (0..elev.len()).filter(|&i| elev[i] >= 0.0).collect();
    assert!(!land.is_empty(), "the land must not be empty");
    let mut seen = vec![false; elev.len()];
    let mut queue = VecDeque::new();
    queue.push_back(land[0]);
    seen[land[0]] = true;
    let mut count = 1usize;
    while let Some(i) = queue.pop_front() {
        for &(j, _) in model.graph().neighbors_of(i) {
            if elev[j] >= 0.0 && !seen[j] {
                seen[j] = true;
                count += 1;
                queue.push_back(j);
            }
        }
    }
    assert_eq!(
        count,
        land.len(),
        "the land must be a single connected component"
    );

    // the distance of a site to the map boundary (the sites' bounding box)
    let (min, max) = (model.bound_min(), model.bound_max());
    let dist_to_boundary = |i: usize| {
        let s = model.sites()[i];
        (s.x - min.x).min(max.x - s.x).min(s.y - min.y).min(max.y - s.y)
    };

    match shape {
        Shape::Partial => {
            assert!(
                land.iter().any(|&i| dist_to_boundary(i) < 2.0),
                "the land must touch the map boundary somewhere"
            );
        }
        Shape::Island { depth } => {
            for &i in &land {
                assert!(
                    dist_to_boundary(i) > 0.9 * depth,
                    "site {i}: the land must not touch the boundary (distance {})",
                    dist_to_boundary(i)
                );
            }
        }
    }
}

/// Render a terrain to a PNG: blue for water (elevation < 0, i.e. below sea
/// level) and green/tan/white for land.
fn render(terrain: &Terrain2D, file: &str, bound_min: Site2D, bound_max: Site2D) {
    let img_width = 800;
    let img_height = 400;

    // the water floor depth used by the recipe (CoastBehavior):
    // half of the maximum land elevation (1.0 for flat terrain)
    let max_land = terrain
        .elevations()
        .iter()
        .copied()
        .filter(|e| *e > 0.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_land = if max_land.is_finite() { max_land } else { 1.0 };
    let water_depth = 0.5 * max_land;

    let mut image_buf = image::RgbImage::new(img_width, img_height);
    for (imgx, imgy, pixel) in image_buf.enumerate_pixels_mut() {
        let x = bound_min.x + (bound_max.x - bound_min.x) * (imgx as f64 / img_width as f64);
        let y = bound_max.y - (bound_max.y - bound_min.y) * (imgy as f64 / img_height as f64);
        if let Some(elevation) = terrain.get_elevation(&Site2D { x, y }) {
            *pixel = image::Rgb(color(elevation, max_land, water_depth));
        }
    }

    image_buf.save(file).unwrap();
}

fn color(elevation: f64, max_land: f64, water_depth: f64) -> [u8; 3] {
    if elevation < 0.0 {
        // water: light blue at the beach, dark blue at the water floor
        let t = (-elevation / water_depth).clamp(0.0, 1.0);
        lerp([125, 195, 235], [8, 48, 110], t)
    } else {
        // land: green in the lowlands, tan in the midlands, white at the peaks
        let t = (elevation / max_land).clamp(0.0, 1.0);
        if t < 0.5 {
            lerp([96, 163, 96], [196, 178, 122], t * 2.0)
        } else {
            lerp([196, 178, 122], [247, 247, 247], (t - 0.5) * 2.0)
        }
    }
}

fn lerp(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    [
        (a[0] as f64 + (b[0] as f64 - a[0] as f64) * t) as u8,
        (a[1] as f64 + (b[1] as f64 - a[1] as f64) * t) as u8,
        (a[2] as f64 + (b[2] as f64 - a[2] as f64) * t) as u8,
    ]
}
