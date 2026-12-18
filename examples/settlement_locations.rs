//! Example: identify candidate settlement locations on a fastlem-generated terrain.
//!
//! Use case: a video-game map generator wants to place settlements later, in a separate
//! crate. This example deliberately uses **only fastlem's public API**
//! (`TerrainModel2DBuilder`, `TerrainGenerator`, `Terrain2D::sites()` /
//! `elevations()` / `get_elevation(&Site2D)`), with no changes to the library, so it
//! doubles as a reference implementation for that downstream crate.
//!
//! Heuristic: for every site we estimate three properties purely from interpolated
//! elevations sampled on a ring around the site:
//! - **flatness** — low elevation variance on the ring (buildable, gentle terrain);
//! - **moderation** — moderate normalized elevation (above the outlets/sea level,
//!   below the peaks);
//! - **water** — the fraction of the sampled neighborhood that is low-lying
//!   (proximity to water).
//!
//! Sites are ranked by a weighted sum of the three components, the top N are printed,
//! and all candidates are marked in red on the rendered `image.png`.
//!
//! The generation is fully deterministic (`from_random_sites` uses a fixed internal
//! seed and the generator re-seeds its RNG), so the printed list is reproducible.
//!
//! The two-pass companion of this example is `settlement_plateaus.rs`: it ranks the
//! same way (the heuristic is duplicated there), resolves the top picks into
//! `RegionSpec::Disk` regions, and regenerates the same map with a `Plateau` region
//! effect so the chosen areas are flattened into plateaus.

use fastlem::core::{parameters::TopographicalParameters, traits::Model};
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{builder::TerrainModel2DBuilder, sites::Site2D, terrain::Terrain2D};

extern crate fastlem;

/// A ranked candidate settlement location.
struct Candidate {
    /// Index of the site in `Terrain2D::sites()` / `elevations()`.
    index: usize,
    site: Site2D,
    elevation: f64,
    score: f64,
    flatness: f64,
    moderation: f64,
    water: f64,
}

/// Score every site of the terrain and return the top `top_n` candidates.
///
/// The whole heuristic is self-contained here and relies only on public data:
/// the site list, the elevation vector, and `get_elevation(&Site2D)` for probing
/// the neighborhood of each site.
fn rank_settlement_candidates(terrain: &Terrain2D, top_n: usize) -> Vec<Candidate> {
    let sites = terrain.sites();
    let elevations = terrain.elevations();

    let (min_elevation, max_elevation) = elevations.iter().fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(lo, hi), &e| (lo.min(e), hi.max(e)),
    );
    let elevation_range = max_elevation - min_elevation;
    if elevation_range <= 0.0 {
        return Vec::new();
    }

    // Sampling ring: 8 points at a fixed radius around the site (world units).
    const RING_POINTS: usize = 8;
    const RING_RADIUS: f64 = 2.0;
    const FLAT_SCALE: f64 = 0.25; // mean |deviation| on the ring considered "flat"
    const LOW_THRESHOLD: f64 = 0.10; // normalized elevation considered "water"
    const SEAFLOOR: f64 = 0.03; // below this normalized elevation a site is "in the water"

    let mut candidates: Vec<Candidate> = Vec::with_capacity(sites.len());

    for (i, site) in sites.iter().enumerate() {
        let elevation = elevations[i];
        let normalized = (elevation - min_elevation) / elevation_range;

        // Sample the elevation on a ring around the site.
        let mut ring: Vec<f64> = Vec::with_capacity(RING_POINTS);
        for k in 0..RING_POINTS {
            let angle = 2.0 * std::f64::consts::PI * k as f64 / RING_POINTS as f64;
            let sample = Site2D {
                x: site.x + RING_RADIUS * angle.cos(),
                y: site.y + RING_RADIUS * angle.sin(),
            };
            if let Some(e) = terrain.get_elevation(&sample) {
                ring.push(e);
            }
        }
        if ring.is_empty() {
            continue; // cannot probe the neighborhood (interpolation failed everywhere)
        }

        // Flatness: spread of the ring elevations around the site elevation.
        let mean_deviation: f64 =
            ring.iter().map(|&e| (e - elevation).abs()).sum::<f64>() / ring.len() as f64;
        let flatness = (-mean_deviation / FLAT_SCALE).exp();

        // Moderation: peak at moderate elevation, zero below the seafloor.
        let moderation = if normalized < SEAFLOOR {
            0.0
        } else {
            let d = (normalized - 0.25) / 0.20;
            (-d * d).exp()
        };

        // Water: fraction of the ring that is below the low-elevation threshold,
        // i.e. how much of the immediate neighborhood is water.
        let low_count = ring
            .iter()
            .filter(|&&e| (e - min_elevation) / elevation_range <= LOW_THRESHOLD)
            .count();
        let water = low_count as f64 / ring.len() as f64;

        let score = 0.4 * flatness + 0.3 * moderation + 0.3 * water;

        candidates.push(Candidate {
            index: i,
            site: *site,
            elevation,
            score,
            flatness,
            moderation,
            water,
        });
    }

    candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    candidates.truncate(top_n);
    candidates
}

fn main() {
    let num = 10_000;
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 100.0, y: 100.0 };

    // Deterministic: `from_random_sites` uses a fixed internal seed.
    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();

    let sites = model.sites().to_vec();

    let terrain = TerrainGenerator::default()
        .set_model(model)
        .set_parameters(
            (0..sites.len())
                .map(|_| TopographicalParameters::default().set_erodibility(1.0))
                .collect::<_>(),
        )
        .generate()
        .unwrap();

    let candidates = rank_settlement_candidates(&terrain, 10);

    println!("Top {} candidate settlement locations:", candidates.len());
    println!(
        "{:>4} | {:>9} | {:>9} | {:>7} | {:>8} | {:>8} | {:>8} | {:>8}",
        "rank", "x", "y", "elev", "score", "flat", "moder", "water"
    );
    for (rank, c) in candidates.iter().enumerate() {
        println!(
            "{:>4} | {:>9.3} | {:>9.3} | {:>7.3} | {:>8.4} | {:>8.4} | {:>8.4} | {:>8.4}",
            rank + 1,
            c.site.x,
            c.site.y,
            c.elevation,
            c.score,
            c.flatness,
            c.moderation,
            c.water
        );
        println!("     site index: {}", c.index);
    }

    // Render the terrain and mark the candidates in red.
    // (color: [u8; 3], elevation: f64) — absolute color table, as in the other examples
    let color_table: Vec<([u8; 3], f64)> = vec![
        ([70, 150, 200], 0.0),
        ([240, 240, 210], 0.5),
        ([190, 200, 120], 1.0),
        ([25, 100, 25], 18.0),
        ([15, 60, 15], 30.0),
    ];

    let get_color = |elevation: f64| -> [u8; 3] {
        let color_index = {
            let mut i = 0;
            while i < color_table.len() {
                if elevation < color_table[i].1 {
                    break;
                }
                i += 1;
            }
            i
        };

        if color_index == 0 {
            color_table[0].0
        } else if color_index == color_table.len() {
            color_table[color_table.len() - 1].0
        } else {
            let color_a = color_table[color_index - 1];
            let color_b = color_table[color_index];

            let prop_a = color_a.1;
            let prop_b = color_b.1;

            let prop = (elevation - prop_a) / (prop_b - prop_a);

            [
                (color_a.0[0] as f64 + (color_b.0[0] as f64 - color_a.0[0] as f64) * prop) as u8,
                (color_a.0[1] as f64 + (color_b.0[1] as f64 - color_a.0[1] as f64) * prop) as u8,
                (color_a.0[2] as f64 + (color_b.0[2] as f64 - color_a.0[2] as f64) * prop) as u8,
            ]
        }
    };

    let img_width = 500;
    let img_height = 500;

    let mut image_buf = image::RgbImage::new(img_width, img_height);

    for imgx in 0..img_width {
        for imgy in 0..img_height {
            let x = bound_max.x * (imgx as f64 / img_width as f64);
            let y = bound_max.y * (imgy as f64 / img_height as f64);
            let site = Site2D { x, y };
            let elevation = terrain.get_elevation(&site);
            if let Some(elevation) = elevation {
                image_buf.put_pixel(imgx as u32, imgy as u32, image::Rgb(get_color(elevation)));
            }
        }
    }

    // Mark each candidate with a red cross.
    let mark = |image_buf: &mut image::RgbImage, cx: u32, cy: u32, half: i64| {
        for dy in -half..=half {
            let y = (cy as i64 + dy).clamp(0, img_height as i64 - 1) as u32;
            image_buf.put_pixel(cx, y, image::Rgb([255, 0, 0]));
        }
        for dx in -half..=half {
            let x = (cx as i64 + dx).clamp(0, img_width as i64 - 1) as u32;
            image_buf.put_pixel(x, cy, image::Rgb([255, 0, 0]));
        }
    };
    for c in &candidates {
        let cx = ((c.site.x / bound_max.x) * img_width as f64).round() as u32;
        let cy = ((c.site.y / bound_max.y) * img_height as f64).round() as u32;
        mark(&mut image_buf, cx, cy, 3);
    }

    image_buf.save("image.png").unwrap();
    println!("Rendered image.png (candidates marked in red).");
}
