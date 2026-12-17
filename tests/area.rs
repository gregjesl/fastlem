use fastlem::core::traits::Model;
use fastlem::models::surface::{builder::TerrainModel2DBuilder, sites::Site2D};
mod voronoi_visualizer;
use voronoi_visualizer::voronoi_visualizer::Visualizer;
extern crate fastlem;

#[test]
fn test_terrain_generation() {
    let num = 10000;
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 200.0, y: 100.0 };

    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();

    let sites = model.sites();
    let areas = model.areas();

    // one area per site
    assert_eq!(areas.len(), sites.len());

    // every Voronoi cell has a strictly positive area
    assert!(areas.iter().all(|&a| a > 0.0));

    // Voronoi cells partition the bounding box, so the areas sum up to the box area
    let box_area = (bound_max.x - bound_min.x) * (bound_max.y - bound_min.y);
    let total: f64 = areas.iter().sum();
    let rel_err = (total - box_area).abs() / box_area;
    assert!(
        rel_err <= 0.01,
        "sum of areas {total} deviates from the bounding-box area {box_area} by {rel_err:.4} (relative)"
    );

    let image = Visualizer::new(
        sites
            .iter()
            .enumerate()
            .map(|(i, n)| (Site2D { x: n.x, y: n.y }, areas[i]))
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
