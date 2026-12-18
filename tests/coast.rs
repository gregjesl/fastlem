use fastlem::core::coast::Coast;
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::traits::Model;
use fastlem::lem::generator::{GenerationError, TerrainGenerator};
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};
extern crate fastlem;

const BOUND_MIN: Site2D = Site2D { x: 0.0, y: 0.0 };
const BOUND_MAX: Site2D = Site2D { x: 200.0, y: 100.0 };
const NUM: usize = 10_000;
/// The smallest dimension of the bounding box.
const MIN_DIM: f64 = 100.0;

fn model_and_parameters() -> (TerrainModel2D, Vec<TopographicalParameters>) {
    let model = TerrainModel2DBuilder::from_random_sites(NUM, BOUND_MIN, BOUND_MAX)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
    let parameters = (0..model.num())
        .map(|_| TopographicalParameters::default().set_erodibility(1.0))
        .collect::<Vec<_>>();
    (model, parameters)
}

fn generate(coast: Option<Coast>) -> (TerrainModel2D, Terrain2D) {
    let (model, parameters) = model_and_parameters();
    let mut generator = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters);
    if let Some(coast) = coast {
        generator = generator.set_coast(coast);
    }
    let terrain = generator.generate().unwrap();
    (model, terrain)
}

/// The distance from a point inside the box to the boundary of the box.
fn dist_to_boundary(s: &Site2D) -> f64 {
    (s.x - BOUND_MIN.x)
        .min(BOUND_MAX.x - s.x)
        .min((s.y - BOUND_MIN.y).min(BOUND_MAX.y - s.y))
}

/// The number of sites in the connected component of `start` (breadth-first
/// search over the model's graph) restricted to the sites where `is_member`
/// is true.
fn component_size(model: &TerrainModel2D, is_member: &[bool], start: usize) -> usize {
    let mut visited = vec![false; model.num()];
    let mut stack = vec![start];
    visited[start] = true;
    let mut count = 1;
    while let Some(i) = stack.pop() {
        for ja in model.graph().neighbors_of(i).iter() {
            let j = ja.0;
            if !visited[j] && is_member[j] {
                visited[j] = true;
                count += 1;
                stack.push(j);
            }
        }
    }
    count
}

#[test]
fn coast_width_zero_is_pure_land() {
    let (_, plain) = generate(None);
    let (_, coasted) = generate(Some(Coast::new(0.0, 0.3)));
    let elevations = coasted.elevations();

    // no water anywhere
    assert!(
        elevations.iter().all(|&e| e >= 0.0),
        "a pure land map must have no water (found a negative elevation)"
    );

    // a coast of width 0 leaves the terrain unchanged
    assert_eq!(
        plain.elevations(),
        elevations,
        "coast_width = 0 must not change the elevations"
    );
}

#[test]
fn coast_width_one_is_an_island() {
    let depth = 0.3 * MIN_DIM;
    let (model, terrain) = generate(Some(Coast::new(1.0, 0.3)));
    let sites = terrain.sites();
    let elevations = terrain.elevations();
    let is_land: Vec<bool> = elevations.iter().map(|&e| e >= 0.0).collect();

    // every site well inside the water band is underwater
    for i in 0..elevations.len() {
        if dist_to_boundary(&sites[i]) < 0.5 * depth {
            assert!(
                elevations[i] < 0.0,
                "site {i} is inside the water band but is land"
            );
        }
    }

    // the land is a single connected component ...
    let land_sites: Vec<usize> = (0..elevations.len()).filter(|&i| is_land[i]).collect();
    assert!(!land_sites.is_empty(), "an island map must have land");
    assert_eq!(
        component_size(&model, &is_land, land_sites[0]),
        land_sites.len(),
        "the land of an island must be connected"
    );
    // ... and it does not touch the map boundary (it is surrounded by water)
    assert!(
        land_sites
            .iter()
            .all(|&i| dist_to_boundary(&sites[i]) > 0.9 * depth),
        "the land of an island must lie a full coast depth away from the boundary"
    );
}

#[test]
fn partial_coast_is_contiguous_at_the_requested_depth() {
    let depth = 0.3 * MIN_DIM;
    let (model, terrain) = generate(Some(Coast::new(0.5, 0.3)));
    let sites = terrain.sites();
    let elevations = terrain.elevations();
    let is_water: Vec<bool> = elevations.iter().map(|&e| e < 0.0).collect();
    let is_land: Vec<bool> = elevations.iter().map(|&e| e >= 0.0).collect();

    let water_sites: Vec<usize> = (0..elevations.len()).filter(|&i| is_water[i]).collect();
    let land_sites: Vec<usize> = (0..elevations.len()).filter(|&i| is_land[i]).collect();
    assert!(!water_sites.is_empty(), "a partial coast must have water");
    assert!(!land_sites.is_empty(), "a partial coast must have land");

    // the coast is one contiguous band of water
    assert_eq!(
        component_size(&model, &is_water, water_sites[0]),
        water_sites.len(),
        "the water of a partial coast must be connected"
    );

    // the land is connected ...
    assert_eq!(
        component_size(&model, &is_land, land_sites[0]),
        land_sites.len(),
        "the land of a partial coast must be connected"
    );
    // ... and it touches the map boundary
    assert!(
        land_sites.iter().any(|&i| dist_to_boundary(&sites[i]) < 2.0),
        "the land of a partial coast must touch the map boundary"
    );

    // the beach is at the requested depth: the water reaches almost the full
    // band depth from the boundary, and never farther than the band
    let max_water_dist = water_sites
        .iter()
        .map(|&i| dist_to_boundary(&sites[i]))
        .fold(0.0f64, f64::max);
    assert!(
        max_water_dist > 0.8 * depth,
        "the water should reach almost the full coast depth (got {max_water_dist} for depth {depth})"
    );
    assert!(
        water_sites
            .iter()
            .all(|&i| dist_to_boundary(&sites[i]) <= depth + 1e-9),
        "the water must not intrude farther than the coast depth"
    );
}

#[test]
fn out_of_range_coast_parameters_are_rejected() {
    let (model, parameters) = model_and_parameters();
    for (width, depth) in [
        (1.5, 0.5),
        (-0.1, 0.5),
        (f64::NAN, 0.5),
        (f64::INFINITY, 0.5),
        (f64::NEG_INFINITY, 0.5),
        (0.5, 1.5),
        (0.5, -0.1),
        (0.5, f64::NAN),
        (0.5, f64::INFINITY),
    ] {
        let result = TerrainGenerator::default()
            .set_model(model.clone())
            .set_parameters(parameters.clone())
            .set_coast(Coast::new(width, depth))
            .generate();
        assert!(
            matches!(
                result,
                Err(GenerationError::InvalidCoastWidth(_))
                    | Err(GenerationError::InvalidCoastDepth(_))
            ),
            "expected an invalid-coast error for width {width}, depth {depth}"
        );
    }
}
