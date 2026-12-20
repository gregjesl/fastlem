//! The canonical base map shared by all examples.
//!
//! This is the "important code" of the `terrain_generation_advanced`
//! example: one seeded Perlin field drives a noise-warped fault/reef warp,
//! the plate-vs-continent outlet decision and the erodibility distribution
//! over a 100x100 domain. [`generate_advanced_map`] runs the whole pipeline
//! (model → parameters → simulation) so that every example builds off the
//! *same* map and its output can be compared "apples to apples".

use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::traits::Model;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};
use noise::{NoiseFn, Perlin};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

/// The minimum corner of the base map's bounding box.
pub const BOUND_MIN: Site2D = Site2D { x: 0.0, y: 0.0 };
/// The maximum corner of the base map's bounding box.
pub const BOUND_MAX: Site2D = Site2D { x: 100.0, y: 100.0 };
/// Seed of the Perlin noise generator (fixed, so the map is deterministic).
pub const NOISE_SEED: u32 = 0;
/// The number of sites per 1.0x1.0 square of world space.
pub const NUM_PER_SQUARE: f64 = 8.0;

/// The extent of the base map: `BOUND_MAX - BOUND_MIN`.
pub fn bound_range() -> Site2D {
    Site2D {
        x: BOUND_MAX.x - BOUND_MIN.x,
        y: BOUND_MAX.y - BOUND_MIN.y,
    }
}

/// The (deterministic) Perlin noise generator used by the base map.
///
/// `Perlin` is a pure function of its seed, so constructing a new one
/// wherever it is needed always yields identical values.
pub fn perlin() -> Perlin {
    Perlin::new(NOISE_SEED)
}

/// Generate the canonical base map.
///
/// Builds the site model (random sites + one Lloyd relaxation + edge
/// sites), distributes the topographical parameters (fault/reef-warped
/// noise, plate-vs-continent outlets, noise erodibility) and runs the
/// landscape evolution simulation. This is the map all examples should
/// build off of. It is the composition of [`build_advanced_model`],
/// [`advanced_parameters`] and a plain `TerrainGenerator` run.
///
/// Prints the same progress messages as the original example
/// ("creating a model...", "distributing params...", "generating...").
pub fn generate_advanced_map() -> Terrain2D {
    let model = build_advanced_model();
    let parameters = advanced_parameters(&model);

    println!("generating...");

    TerrainGenerator::default()
        .set_model(model)
        .set_parameters(parameters)
        .generate()
        .unwrap()
}

/// The number of *interior* (non-edge) random sites of the base map.
fn num_random_sites() -> usize {
    ((BOUND_MAX.x - BOUND_MIN.x) * (BOUND_MAX.y - BOUND_MIN.y) * NUM_PER_SQUARE) as usize
}

/// Build the site model of the canonical base map: random sites (fixed
/// internal seed) + one Lloyd relaxation + edge sites. This is the model
/// [`generate_advanced_map`] simulates, exposed separately so that a
/// caller can regenerate the *same* map with extra region effects (the
/// model is `Clone`, so several simulations of it share the exact same
/// sites and graph).
///
/// Prints "creating a model...".
pub fn build_advanced_model() -> TerrainModel2D {
    println!("creating a model...");

    TerrainModel2DBuilder::from_random_sites(num_random_sites(), BOUND_MIN, BOUND_MAX)
        .relaxate_sites(1)
        .unwrap()
        .add_edge_sites(None, None)
        .unwrap()
        .build()
        .unwrap()
}

/// The topographical parameters of the canonical base map for `model`
/// (which must be the one from [`build_advanced_model`]): fault/reef-warped
/// Perlin erodibility and the plate-vs-continent outlet mask (the edge-site
/// flood fill of [`determine_outlets`]). One parameter per site, 1:1 with
/// `model.sites()`.
///
/// Prints "distributing params...".
pub fn advanced_parameters(model: &TerrainModel2D) -> Vec<TopographicalParameters> {
    println!("distributing params...");

    let num = num_random_sites();
    let perlin = perlin();
    let sites = model.sites().to_vec();

    let base_is_outlet = sites
        .iter()
        .map(|site| {
            let site = apply_reef(&perlin, &apply_fault(&perlin, site));
            let persistence_scale = 50.;

            let plate_scale = 50.;
            let noise_persistence = octaved_perlin(
                &perlin,
                site.x / persistence_scale,
                site.y / persistence_scale,
                2,
                0.5,
                2.0,
            )
            .abs()
                * 0.7
                + 0.3;
            let noise_plate = octaved_perlin(
                &perlin,
                site.x / plate_scale,
                site.y / plate_scale,
                8,
                noise_persistence,
                2.4,
            ) * 0.5
                + 0.5;
            let continent_scale = 200.;
            let noise_continent = octaved_perlin(
                &perlin,
                site.x / continent_scale,
                site.y / continent_scale,
                3,
                0.5,
                1.8,
            ) * 0.7
                + 0.5;
            let ocean_bias = 0.035;
            noise_plate > noise_continent - ocean_bias
        })
        .collect::<Vec<bool>>();

    let start_index = (num + 1..sites.len()).collect::<Vec<_>>();
    let graph = model.graph();

    let is_outlet = determine_outlets(&sites, base_is_outlet, start_index, graph).unwrap();

    sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            let site = apply_reef(&perlin, &apply_fault(&perlin, site));
            let erodibility_scale = 75.0;
            let noise_erodibility = octaved_perlin(
                &perlin,
                site.x / erodibility_scale,
                site.y / erodibility_scale,
                5,
                0.7,
                2.2,
            )
            .abs()
                * 4.0
                + 0.1;
            TopographicalParameters::default()
                .set_erodibility(noise_erodibility)
                .set_is_outlet(is_outlet[i])
        })
        .collect::<Vec<TopographicalParameters>>()
}

/// The "fault" displacement at `site` (world units, up to `max_fault_radius`):
/// a noise-warped 2D offset that bends the whole map like a tectonic fault.
pub fn get_fault(perlin: &Perlin, site: &Site2D) -> (f64, f64) {
    let scale = 100.0;
    let max_fault_radius = 35.0;
    let bound_range = bound_range();

    let modulus = octaved_perlin(perlin, site.x / scale, site.y / scale, 3, 0.5, 2.0).abs()
        * 2.0
        * max_fault_radius;
    let direction_x = octaved_perlin(
        perlin,
        (site.x + bound_range.x) / scale,
        (site.y + bound_range.y) / scale,
        4,
        0.6,
        2.2,
    ) * 2.0;
    let direction_y = octaved_perlin(
        perlin,
        (site.x - bound_range.x) / scale,
        (site.y - bound_range.y) / scale,
        4,
        0.6,
        2.2,
    ) * 2.0;
    (direction_x * modulus, direction_y * modulus)
}

/// The "reef" displacement at `site` (world units, up to `max_reef_radius`):
/// a finer, sharper noise warp layered on top of the fault.
pub fn get_reef(perlin: &Perlin, site: &Site2D) -> (f64, f64) {
    let scale_scale = 800.0;
    let min_scale = 7.5;
    let max_scale = 20.0;
    let max_reef_radius = 5.0;
    let bound_range = bound_range();

    let scale = octaved_perlin(
        perlin,
        site.x / scale_scale,
        site.y / scale_scale,
        2,
        0.5,
        2.0,
    )
    .abs()
        * 2.0
        * (max_scale - min_scale)
        + min_scale;
    let modulus_rt = octaved_perlin(perlin, site.x / scale, site.y / scale, 3, 0.5, 2.0).abs()
        * 2.0;
    let modulus = modulus_rt.powf(3.5) * max_reef_radius;
    let direction_x = octaved_perlin(
        perlin,
        (site.x + bound_range.x) / scale,
        (site.y + bound_range.y) / scale,
        4,
        0.6,
        2.2,
    );
    let direction_y = octaved_perlin(
        perlin,
        (site.x - bound_range.x) / scale,
        (site.y - bound_range.y) / scale,
        4,
        0.6,
        2.2,
    );

    (direction_x * modulus, direction_y * modulus)
}

/// Warp `site` by the fault displacement ([`get_fault`]).
pub fn apply_fault(perlin: &Perlin, site: &Site2D) -> Site2D {
    let fault = get_fault(perlin, site);
    Site2D {
        x: site.x + fault.0,
        y: site.y + fault.1,
    }
}

/// Warp `site` by the reef displacement ([`get_reef`]).
pub fn apply_reef(perlin: &Perlin, site: &Site2D) -> Site2D {
    let reef = get_reef(perlin, site);
    Site2D {
        x: site.x + reef.0,
        y: site.y + reef.1,
    }
}

/// Fractal (octaved) Perlin noise, normalized to `[-1, 1]`.
pub fn octaved_perlin(
    perlin: &Perlin,
    x: f64,
    y: f64,
    octaves: usize,
    persistence: f64,
    lacunarity: f64,
) -> f64 {
    let mut value = 0.0;
    let mut amplitude = 1.0;
    let mut frequency = 1.0;
    let mut max_value = 0.0;

    for _ in 0..octaves {
        value += perlin.get([x * frequency, y * frequency, 0.0]) * amplitude;
        max_value += amplitude;
        amplitude *= persistence;
        frequency *= lacunarity;
    }

    value / max_value
}

/// Flood-fill the outlet mask so that only the connected component of
/// edge sites (indices in `start_index`) that is marked `base_is_outlet`
/// drains: returns `Some` of a per-site outlet mask, or `None` when no
/// edge site is an outlet (in which case the convex-hull defaults apply).
pub fn determine_outlets(
    sites: &Vec<Site2D>,
    base_is_outlet: Vec<bool>,
    start_index: Vec<usize>,
    graph: &EdgeAttributedUndirectedGraph<f64>,
) -> Option<Vec<bool>> {
    let mut queue = start_index
        .into_iter()
        .filter(|i| base_is_outlet[*i])
        .collect::<Vec<_>>();
    if queue.is_empty() {
        return None;
    }
    let mut outlets = vec![false; sites.len()];
    while let Some(i) = queue.pop() {
        if outlets[i] {
            continue;
        }
        outlets[i] = true;
        graph.neighbors_of(i).iter().for_each(|(j, _)| {
            if !outlets[*j] && base_is_outlet[*j] {
                queue.push(*j);
            }
        });
    }

    let is_outlet = outlets.iter().map(|&b| b).collect::<Vec<_>>();
    Some(is_outlet)
}
