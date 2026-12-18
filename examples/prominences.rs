use fastlem::core::coast::Coast;
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::prominence::Prominence;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, sites::Site2D, terrain::Terrain2D,
};
extern crate fastlem;

fn main() {
    // create the output directory
    std::fs::create_dir_all("images/out/prominences").unwrap();

    // Number of sites
    let num = 30_000;

    // Bounding box of the map
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 200.0, y: 100.0 };

    // Three maps: pure land, a partial coast, and an island — each with a few
    // mountain prominences (the requested height of each peak above the
    // surrounding terrain)
    let maps: [(&str, Coast, Vec<Prominence>); 3] = [
        (
            "images/out/prominences/prominences_land.png",
            Coast::default(),
            vec![
                Prominence::new(12.0),
                Prominence::new(8.0),
                Prominence::new(5.0),
            ],
        ),
        (
            "images/out/prominences/prominences_coast.png",
            Coast::new(0.5, 0.3),
            vec![Prominence::new(12.0), Prominence::new(6.0)],
        ),
        (
            "images/out/prominences/prominences_island.png",
            Coast::new(1.0, 0.3),
            vec![Prominence::new(10.0), Prominence::new(7.0)],
        ),
    ];

    for (file, coast, prominences) in maps {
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
            .set_coast(coast)
            .set_prominences(prominences)
            .generate()
            .unwrap();

        render(&terrain, file, bound_min, bound_max);
        println!("saved {file}");
    }
}

/// Render a terrain to a PNG: blue for water (elevation < 0, i.e. below sea
/// level) and green/tan/white for land.
fn render(terrain: &Terrain2D, file: &str, bound_min: Site2D, bound_max: Site2D) {
    let img_width = 800;
    let img_height = 400;

    // the water floor depth used by the generator:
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
