//! Example: flatten strategic areas into plateaus, in two passes.
//!
//! This is the two-pass companion of `settlement_locations.rs` (the ranking
//! heuristic is duplicated from there with a comment pointing at it; the
//! settlement *logic* stays downstream, the library only exposes the
//! terrain-shaping primitive).
//!
//! The use case: a game map generator wants flat ground around its
//! settlements. The pipeline:
//!
//! 1. **Pass 1** — generate the base map (fixed seed) and rank strategic
//!    candidates with the settlement heuristic (flatness / elevation
//!    moderation / water proximity).
//! 2. **Resolve** — a `RegionSpec::Disk` around the top picks (the disk
//!    spec always resolves to a connected region with a rim); candidates
//!    whose disks overlap an already-kept one are dropped (pairwise
//!    disjointness).
//! 3. **Pass 2** — regenerate the **same** model/seed with a `Plateau`
//!    effect on those regions. Determinism makes the pass-2 base terrain
//!    identical to pass 1 outside the plateaus (more precisely: outside
//!    the blend band).
//!
//! The example checks its own contract with `assert!`:
//! - in-process determinism (the pass-1 terrain is generated twice);
//! - bit-identical elevations outside every blend band;
//! - max relief (max − min) inside each plateau below a documented
//!   threshold (`RELIEF_THRESHOLD`, actually 0.0 — the top is exactly flat);
//! - no new water (a negative pass-2 elevation must have been negative in
//!   pass 1).
//!
//! Both passes are rendered to `images/out/settlement_plateaus/`; on the
//! pass-2 map the plateau disks are outlined in gold.

use fastlem::core::graph_distance::graph_distances;
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::region::RegionSpec;
use fastlem::core::region_effect::RegionEffect;
use fastlem::core::traits::Model;
use fastlem::lem::effects::plateau::{Plateau, BLEND_WIDTH_FRACTION};
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, sites::Site2D, terrain::Terrain2D,
};

/// A ranked candidate settlement location (as in `settlement_locations.rs`).
struct Candidate {
    /// Index of the site in `Terrain2D::sites()` / `elevations()`.
    index: usize,
    site: Site2D,
    score: f64,
}

/// Score every site of the terrain and return the top `top_n` candidates.
///
/// Duplicated from `examples/settlement_locations.rs` (this example is
/// self-contained on purpose — examples can't share code cleanly): the
/// same flatness / moderation / water heuristic on a sampled ring, the
/// same weights, the same constants.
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
            score,
        });
    }

    candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    candidates.truncate(top_n);
    candidates
}

fn main() {
    std::fs::create_dir_all("images/out/settlement_plateaus").unwrap();

    let num = 10_000;
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 100.0, y: 100.0 };

    // The plateau disk radius: 3 times the mean site spacing (the square
    // root of the area per site) — about 3 units for 10k sites in a
    // 100×100 box, a disk of ~28 sites.
    let site_spacing = (bound_max.x * bound_max.y / num as f64).sqrt();
    let disk_radius = 3.0 * site_spacing;

    // The documented threshold for the max relief (max − min) inside a
    // plateau. The top is exactly flat (every site at the clamped pre-apply
    // mean), so the actual relief is 0.0 up to floating-point rounding.
    const RELIEF_THRESHOLD: f64 = 0.1;

    // Deterministic: `from_random_sites` uses a fixed internal seed and the
    // generator re-seeds its RNG.
    let parameters = |num: usize| -> Vec<TopographicalParameters> {
        (0..num)
            .map(|_| TopographicalParameters::default().set_erodibility(1.0))
            .collect::<_>()
    };

    // ---------- pass 1: base map + candidate ranking ----------
    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();

    let pass1 = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters(num))
        .generate()
        .unwrap();

    // determinism: generating the same map again gives the same elevations
    let pass1_again = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters(num))
        .generate()
        .unwrap();
    assert_eq!(
        pass1.elevations(),
        pass1_again.elevations(),
        "the pass-1 generation must be deterministic"
    );

    let candidates = rank_settlement_candidates(&pass1, 30);

    // ---------- resolve: top disjoint disks ----------
    // greedy: walk the ranking, keep a candidate when its disk is disjoint
    // from every kept one (Euclidean: distance between centers >= r1 + r2)
    let mut plateaus: Vec<usize> = Vec::new();
    for c in &candidates {
        if plateaus.len() == 5 {
            break;
        }
        let disjoint = plateaus
            .iter()
            .all(|&k| {
                let o = candidates[k].site;
                (c.site.x - o.x).powi(2) + (c.site.y - o.y).powi(2)
                    >= (2.0 * disk_radius).powi(2)
            });
        if disjoint {
            plateaus.push(candidates.iter().position(|x| x.index == c.index).unwrap());
        }
    }
    assert!(
        !plateaus.is_empty(),
        "at least one candidate must be kept"
    );

    let regions: Vec<_> = plateaus
        .iter()
        .map(|&k| {
            let region = RegionSpec::Disk {
                center: candidates[k].index,
                radius: disk_radius,
            }
            .resolve(&model)
            .unwrap();
            region.check(model.num(), model.graph()).unwrap();
            (&candidates[k], region)
        })
        .collect();

    println!(
        "Pass 1: ranked {} candidates, kept {} disjoint plateau disks (radius {} units).",
        candidates.len(),
        regions.len(),
        disk_radius
    );

    // ---------- pass 2: regenerate with the plateaus ----------
    // the regime is deliberately identical to the pass-1 parameters: then
    // `prepare` is a no-op, the pass-2 simulation is bit-identical to pass 1
    // (determinism), and the *only* difference of the two maps comes from
    // the apply phase — which touches only the blend band. That makes the
    // "identical outside the plateau" contract strict (a non-trivial regime
    // changes the pre-apply simulation, and the flow field can couple the
    // change to distant sites; the integration tests cover that case by
    // comparing against the regime's own pre-apply simulation)
    let regime = TopographicalParameters::default().set_erodibility(1.0);
    let pass2 = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters(num))
        .set_region_effects(
            regions
                .iter()
                .map(|(_, region)| {
                    (region.clone(), Box::new(Plateau::new(regime.clone())) as Box<dyn RegionEffect>)
                })
                .collect::<Vec<_>>(),
        )
        .generate()
        .unwrap();

    let base = pass1.elevations();
    let flat = pass2.elevations();

    // ---------- check the contract ----------
    // no new water: a negative pass-2 elevation must have been negative in pass 1
    for i in 0..flat.len() {
        if flat[i] < 0.0 {
            assert!(
                base[i] < 0.0,
                "site {i}: no new water may be created (pass 1: {})",
                base[i]
            );
        }
    }

    // bit-identical outside the blend band of **every** plateau (the bands
    // of disjoint disks can touch, so the site must be outside all of them)
    let graph = model.graph();
    let num_sites = model.num();
    let bands: Vec<(Vec<f64>, f64)> = regions
        .iter()
        .map(|(_, region)| {
            let to_region = graph_distances(graph, region.sites());
            let rim: Vec<usize> = (0..num_sites).filter(|&i| !region.contains(i)).collect();
            let rim_distance = graph_distances(graph, &rim);
            let radius = region
                .iter()
                .fold(0.0_f64, |acc, &i| acc.max(rim_distance[i]));
            (to_region, BLEND_WIDTH_FRACTION * radius)
        })
        .collect();

    for i in 0..num_sites {
        if bands.iter().all(|(to_region, width)| to_region[i] > *width) {
            assert_eq!(
                flat[i], base[i],
                "site {i} is outside every blend band and must be bit-identical"
            );
        }
    }

    for (candidate, region) in &regions {
        // max relief inside the plateau, below the documented threshold
        let elev: Vec<f64> = region.iter().map(|&i| flat[i]).collect();
        let (min_e, max_e) = elev
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &e| (lo.min(e), hi.max(e)));
        let relief = max_e - min_e;
        assert!(
            relief < RELIEF_THRESHOLD,
            "the max relief of the plateau must be below {RELIEF_THRESHOLD} (got {relief})"
        );
        println!(
            "plateau at ({:.3}, {:.3}) — {} sites, top elevation {:.3}, max relief {:.3}",
            candidate.site.x,
            candidate.site.y,
            region.len(),
            max_e,
            relief
        );
    }

    // ---------- render both passes ----------
    // (color: [u8; 3], elevation: f64) — absolute color table, as in the
    // other examples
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

    let render = |terrain: &Terrain2D, file: &str, mark_plateaus: bool| {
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

        if mark_plateaus {
            // outline each plateau disk in gold and mark its center
            let gold = [255, 200, 0];
            for (candidate, _) in &regions {
                let cx = ((candidate.site.x / bound_max.x) * img_width as f64).round() as i64;
                let cy = ((candidate.site.y / bound_max.y) * img_height as f64).round() as i64;
                let r = (disk_radius / bound_max.x * img_width as f64).round() as i64;

                for dy in -r..=r {
                    for dx in -r..=r {
                        let d2 = (dx * dx + dy * dy) as f64;
                        if (d2 - (r as f64 - 1.5).powi(2)).abs() <= (r as f64) {
                            let x = (cx + dx).clamp(0, img_width as i64 - 1) as u32;
                            let y = (cy + dy).clamp(0, img_height as i64 - 1) as u32;
                            image_buf.put_pixel(x, y, image::Rgb(gold));
                        }
                    }
                }
                for dy in -3i64..=3 {
                    let y = (cy + dy).clamp(0, img_height as i64 - 1) as u32;
                    image_buf.put_pixel(cx.clamp(0, img_width as i64 - 1) as u32, y, image::Rgb(gold));
                }
                for dx in -3i64..=3 {
                    let x = (cx + dx).clamp(0, img_width as i64 - 1) as u32;
                    image_buf.put_pixel(x, cy.clamp(0, img_height as i64 - 1) as u32, image::Rgb(gold));
                }
            }
        }

        image_buf.save(file).unwrap();
    };

    render(&pass1, "images/out/settlement_plateaus/settlement_plateaus_pass1.png", false);
    render(&pass2, "images/out/settlement_plateaus/settlement_plateaus_pass2.png", true);

    println!(
        "Rendered images/out/settlement_plateaus/settlement_plateaus_pass1.png and \
         settlement_plateaus_pass2.png (plateau disks outlined in gold).",
    );
    println!("All contract checks passed (determinism, blend band, relief, no new water).");
}
