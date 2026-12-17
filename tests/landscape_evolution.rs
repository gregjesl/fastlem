use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::traits::Model;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{builder::TerrainModel2DBuilder, sites::Site2D};
mod voronoi_visualizer;
use voronoi_visualizer::voronoi_visualizer::Visualizer;
extern crate fastlem;

#[test]
fn test_landscape_evolution() {
    let num = 10000;
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 200.0, y: 100.0 };
    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();

    let model_num = model.num();
    let default_outlets = model.default_outlets().to_vec();
    // keep a clone so the determinism check below can re-generate from the same model
    let model_clone = model.clone();

    let parameters: Vec<_> = (0..num)
        .map(|_| {
            TopographicalParameters::default()
                .set_base_elevation(0.0)
                .set_erodibility(1.0)
                .set_uplift_rate(1.0)
                .set_is_outlet(false)
                .set_max_slope(Some(3.14 * 0.1))
        })
        .collect();
    let parameters_clone = parameters.clone();

    let terrain = TerrainGenerator::default()
        .set_model(model)
        .set_parameters(parameters)
        .generate()
        .unwrap();

    let sites = terrain.sites();
    let elevations = terrain.elevations();

    // the terrain keeps exactly one site per model site
    assert_eq!(sites.len(), model_num);

    // every elevation must be finite (no NaN/inf)
    assert!(elevations.iter().all(|&e| e.is_finite()));

    // default outlets keep their base elevation (0.0 for every site in this test)
    for &outlet in &default_outlets {
        assert!(
            elevations[outlet].abs() <= 1e-12,
            "outlet {outlet} moved away from its base elevation: {}",
            elevations[outlet]
        );
    }

    // determinism: generating again from a clone of the model is bit-identical
    let terrain_again = TerrainGenerator::default()
        .set_model(model_clone)
        .set_parameters(parameters_clone)
        .generate()
        .unwrap();
    assert_eq!(elevations, terrain_again.elevations());

    let image = Visualizer::new(
        sites
            .iter()
            .enumerate()
            .map(|(i, n)| (Site2D { x: n.x, y: n.y }, elevations[i]))
            .collect::<Vec<(Site2D, f64)>>(),
    )
    .set_x_range(bound_min.x, bound_max.x)
    .set_y_range(bound_min.y, bound_max.y);

    image
        .render_image(Some(500), None)
        .unwrap()
        .save("image.png")
        .unwrap();
}
