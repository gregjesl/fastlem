//! Example: place settlements and flatten their ground, in two passes.
//!
//! This example merges the former `settlement_locations.rs` (rank strategic
//! candidates) and `settlement_plateaus.rs` (resolve the top picks into
//! `RegionSpec::Disk` regions and regenerate with the `Plateau` effect) —
//! and, unlike its predecessors, it is built on the shared
//! `examples/common/` tooling: **both passes start from exactly the same
//! map as `terrain_generation_advanced.rs`** (the model and parameters come
//! from `common::advanced::build_advanced_model` /
//! `common::advanced::advanced_parameters`, and both images are rendered
//! with the shared hillshade + climate-mixed colormap from
//! `common::rendering`).
//!
//! The use case: a game map generator wants flat ground around its
//! settlements. The settlement *logic* stays in this example (the library
//! only exposes the terrain-shaping primitives — no `src/` changes here):
//!
//! 1. **Pass 1** — generate the shared base map and rank strategic
//!    candidates with the settlement heuristic (flatness / elevation
//!    moderation / water proximity); pick 8–10 of them whose disks are
//!    pairwise disjoint, with geographic diversity in the selection weight
//!    so the settlements are spread across the map (the disk spec always
//!    resolves to a connected region with a rim).
//! 2. **Pass 2** — apply the `Plateau` effect to those regions: each
//!    region is flattened to the mean of its pre-apply elevations (clamped
//!    at sea level) with a smoothstep blend band — the exact
//!    post-simulation `apply` step the generator performs, run directly on
//!    a copy of the pass-1 elevations (see the pass-2 comment for why the
//!    full `prepare` → simulate → `apply` pipeline is not used here).
//!
//! The example checks its own contract with `assert!`:
//! - in-process determinism (the pass-1 terrain is generated twice);
//! - the pass-1 terrain is bit-identical to the canonical
//!   `common::advanced::generate_advanced_map()` output;
//! - bit-identical elevations outside every blend band;
//! - max relief (max − min) inside each plateau below a documented
//!   threshold (`RELIEF_THRESHOLD`, actually 0.0 — the top is exactly flat);
//! - no new water (a negative pass-2 elevation must have been negative in
//!   pass 1).
//!
//! Both passes are rendered to `images/out/settlements/`: the pass-1 map
//! shows where the settlements are going to be placed (disks outlined in
//! gold, centers marked), and the pass-2 map shows the map after the
//! plateaus are applied.

use fastlem::core::graph_distance::graph_distances;
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::region::RegionSpec;
use fastlem::core::region_effect::RegionEffect;
use fastlem::core::traits::Model;
use fastlem::lem::effects::plateau::{Plateau, BLEND_WIDTH_FRACTION};
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::sites::Site2D;
use fastlem::models::surface::terrain::Terrain2D;
use naturalneighbor::Interpolator;

#[path = "common/mod.rs"]
mod common;

use common::advanced::{
    advanced_parameters, build_advanced_model, generate_advanced_map, perlin, BOUND_MAX, NUM_PER_SQUARE,
};
use common::rendering::{apply_brightness, base_map_color, Hillshade};

/// A ranked candidate settlement location.
struct Candidate {
    /// Index of the site in `Terrain2D::sites()` / `elevations()`.
    index: usize,
    site: Site2D,
    elevation: f64,
    score: f64,
}

/// Score every site of the terrain and return the top `top_n` candidates.
///
/// The heuristic relies only on public data: the site list, the elevation
/// vector, and `get_elevation(&Site2D)` for probing a ring of 8 points
/// around the site:
/// - **flatness** — low elevation variance on the ring (buildable,
///   gentle terrain);
/// - **moderation** — moderate normalized elevation (above the
///   outlets/sea level, below the peaks);
/// - **water** — the fraction of the sampled neighborhood that is
///   low-lying (proximity to water).
///
/// The score is `0.25·flatness + 0.15·moderation + 0.30·water`. Flatness
/// and elevation moderation are weighted low on purpose: the best
/// *settlement* ground is not the flattest ground on the map, and a hard
/// flatness/moderation gate would keep every settlement in the central
/// basin. Water proximity carries the most weight (a settlement wants a
/// river or coast nearby, but not *in* its disk). The ring radius is
/// scaled by the mean site spacing, so the neighborhood probed is the
/// same *number of sites* as in the former 10k-site examples.
fn rank_settlement_candidates(terrain: &Terrain2D, ring_radius: f64, top_n: usize) -> Vec<Candidate> {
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

    const RING_POINTS: usize = 8;
    const FLAT_SCALE: f64 = 0.25; // mean |deviation| on the ring considered "flat"
    const LOW_THRESHOLD: f64 = 0.10; // normalized elevation considered "water"
    const SEAFLOOR: f64 = 0.03; // below this normalized elevation a site is "in the water"

    let mut candidates: Vec<Candidate> = Vec::with_capacity(sites.len());

    for (i, site) in sites.iter().enumerate() {
        let elevation = elevations[i];
        // settlements are on land, a little above the beach line: skip
        // sites below `LAND_MARGIN` (absolute elevation). The base map
        // keeps the outlets at elevation 0.0, water is below; without
        // this, the flat seafloor of the canonical map's ocean would
        // dominate the ranking (flat + "water"), and even on land the
        // ranking would pile up on the bare beach (flatness and water
        // both saturate right at sea level)
        const LAND_MARGIN: f64 = 1.0;
        if elevation < LAND_MARGIN {
            continue;
        }
        let normalized = (elevation - min_elevation) / elevation_range;

        // Sample the elevation on a ring around the site.
        let mut ring: Vec<f64> = Vec::with_capacity(RING_POINTS);
        for k in 0..RING_POINTS {
            let angle = 2.0 * std::f64::consts::PI * k as f64 / RING_POINTS as f64;
            let sample = Site2D {
                x: site.x + ring_radius * angle.cos(),
                y: site.y + ring_radius * angle.sin(),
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

        let score = 0.25 * flatness + 0.15 * moderation + 0.3 * water;

        candidates.push(Candidate {
            index: i,
            site: *site,
            elevation,
            score,
        });
    }

    candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    candidates.truncate(top_n);
    candidates
}

/// The minimum Euclidean distance from candidate `k` to the centers of
/// the settlements already chosen (infinity when nothing is chosen yet).
fn min_dist_to_chosen(candidates: &[Candidate], k: usize, chosen: &[usize]) -> f64 {
    let c = &candidates[k].site;
    chosen
        .iter()
        .map(|&j| {
            let o = &candidates[j].site;
            ((c.x - o.x).powi(2) + (c.y - o.y).powi(2)).sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

fn main() {
    std::fs::create_dir_all("images/out/settlements").unwrap();

    // The plateau disk radius: 7.2 times the mean site spacing (9×
    // reduced by 20%) — about 2.55 units for the 80k-site base map, a
    // disk of ~160 sites.
    let site_spacing = (1.0 / NUM_PER_SQUARE).sqrt();
    let disk_radius = 7.2 * site_spacing;

    // The documented threshold for the max relief (max − min) inside a
    // plateau. The top is exactly flat (every site at the clamped pre-apply
    // mean), so the actual relief is 0.0 up to floating-point rounding.
    const RELIEF_THRESHOLD: f64 = 0.1;

    // ---------- pass 1: the shared base map + candidate ranking ----------
    // The base map is the exact map of `terrain_generation_advanced.rs`:
    // the model and parameters come from the shared `examples/common`
    // module. The generator re-seeds its RNG, so a regeneration of the
    // same model/parameters is bit-identical (determinism).
    let model = build_advanced_model();
    let parameters = advanced_parameters(&model);

    let pass1 = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .generate()
        .unwrap();

    // determinism: generating the same map again gives the same elevations
    let pass1_again = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .generate()
        .unwrap();
    assert_eq!(
        pass1.elevations(),
        pass1_again.elevations(),
        "the pass-1 generation must be deterministic"
    );

    // the pass-1 terrain must be bit-identical to the canonical base map
    // (the very call `terrain_generation_advanced.rs` renders)
    let advanced = generate_advanced_map();
    assert_eq!(
        pass1.elevations(),
        advanced.elevations(),
        "pass 1 must be the canonical base map"
    );

    // ---------- rank: settlement candidates ----------
    // the ring probes a neighborhood ~2 site spacings wide, the same
    // neighborhood size (in sites) as the former 10k-site examples
    let ring_radius = 2.0 * site_spacing;
    // a wide pool (300) so the diversity-weighted selection can reach
    // far-flung ground (e.g. the hilly south) once the central basin is
    // picked over
    let candidates = rank_settlement_candidates(&pass1, ring_radius, 300);

    // ---------- resolve: 8–10 settlements, spread across the map ----------
    // greedy with a geographic-diversity weight: at each step, pick the
    // candidate with the highest
    //
    //     base score * (0.25 + 0.75 * min_distance_to_chosen / DIVERSITY_SPREAD)
    //
    // (the factor is 1.0 for the first pick) — a strong penalty for
    // sitting close to a settlement already made, so later picks are
    // pushed to far corners of the map (this is what brings a settlement
    // into the hilly green region in the south, where the base score is
    // low but the diversity factor is high). Hard constraints on top: the
    // disks stay pairwise disjoint (centers >= 2r apart), centers stay
    // SPREAD_MIN apart, and no 4×4 grid cell holds more than MAX_PER_CELL
    // settlements.
    const NUM_SETTLEMENTS: usize = 10;
    const MIN_SETTLEMENTS: usize = 8;
    const SPREAD_MIN: f64 = 15.0;         // min center-to-center distance (units)
    const DIVERSITY_SPREAD: f64 = 60.0;   // distance that scores full diversity
    const GRID: usize = 4;              // grid cells per side
    const MAX_PER_CELL: usize = 2;

    let mut chosen: Vec<usize> = Vec::new();
    let mut remaining: Vec<usize> = (0..candidates.len()).collect();

    let cell_of = |site: &Site2D| {
        (
            (site.x / BOUND_MAX.x * GRID as f64).min(GRID as f64 - 1.0) as usize,
            (site.y / BOUND_MAX.y * GRID as f64).min(GRID as f64 - 1.0) as usize,
        )
    };
    while chosen.len() < NUM_SETTLEMENTS {
        let valid = |k: &usize| {
            let d = min_dist_to_chosen(&candidates, *k, &chosen);
            let cell = cell_of(&candidates[*k].site);
            let cell_count = chosen
                .iter()
                .filter(|&&j| cell_of(&candidates[j].site) == cell)
                .count();
            d >= 2.0 * disk_radius && d >= SPREAD_MIN && cell_count < MAX_PER_CELL
        };
        let best = remaining
            .iter()
            .filter(|&&k| valid(&k))
            .max_by(|a, b| {
                let eff = |&k: &usize| {
                    let diversity = if chosen.is_empty() {
                        1.0
                    } else {
                        (min_dist_to_chosen(&candidates, k, &chosen) / DIVERSITY_SPREAD).min(1.0)
                    };
                    candidates[k].score * (0.25 + 0.75 * diversity)
                };
                eff(a)
                    .partial_cmp(&eff(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(&best) = best else {
            break; // no remaining candidate fits the constraints
        };
        remaining.retain(|&k| k != best);
        chosen.push(best);
    }
    assert!(
        chosen.len() >= MIN_SETTLEMENTS,
        "at least {MIN_SETTLEMENTS} settlements must be kept (kept {})",
        chosen.len()
    );

    let regions: Vec<_> = chosen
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
        "Pass 1: ranked {} candidates, kept {} settlements spread across the map (radius {:.3} units).",
        candidates.len(),
        regions.len(),
        disk_radius
    );
    for (rank, (candidate, _)) in regions.iter().enumerate() {
        println!(
            "{:>4} | {:>9.3} | {:>9.3} | {:>7.3} | {:>8.4}",
            rank + 1,
            candidate.site.x,
            candidate.site.y,
            candidate.elevation,
            candidate.score
        );
    }

    // ---------- pass 2: apply the plateaus ----------
    // pass 2 is pass 1 with the `Plateau` effect's `apply` phase run on
    // every region — the exact post-simulation step the generator
    // performs (simulation → coast → prominences → each `apply` in
    // insertion order), run here directly on a copy of the pass-1
    // elevations.
    //
    // Why not just regenerate with `set_region_effects`? `Plateau` uses
    // both phases: `prepare` rewrites the region's parameters to a
    // *uniform* regime, but the canonical base map's parameters are not
    // uniform (fault/reef-warped Perlin erodibility). A changed regime is
    // not local: the simulation is iterative and the flow field is derived
    // from the elevations, so a flatter region reroutes streams and shifts
    // the elevations of distant sites (measured on this map: up to ~16
    // elevation units at a site outside every blend band). Running the
    // apply phase directly on the pass-1 elevations keeps the "identical
    // outside the blend band" contract strict; the full prepare →
    // simulate → apply pipeline with a non-trivial regime is covered by
    // `tests/region_effects.rs`, which compares against the regime's own
    // pre-apply simulation.
    let mut pass2 = pass1.elevations().to_vec();
    for (_, region) in &regions {
        Plateau::new(TopographicalParameters::default())
            .apply(region, &mut pass2, model.graph())
            .unwrap();
    }

    let base = pass1.elevations();
    let flat = &pass2;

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
    // the shared hillshaded rendering of the base map (same style as
    // `terrain_generation_advanced.rs`). Both images interpolate the
    // elevations with the same natural-neighbor interpolator over the same
    // sites, so the two images differ only where the plateaus did.
    let perlin = perlin();
    let hillshade = Hillshade::default_settings();
    let interpolator = Interpolator::new(pass1.sites());

    let render = |elevations: &[f64], file: &str| {
        let img_width = 500;
        let img_height = 500;

        let mut image_buf = image::RgbImage::new(img_width, img_height);

        for imgx in 0..img_width {
            for imgy in 0..img_height {
                let (site, site2) = hillshade.pixel_sites(imgx, imgy, img_width, img_height);
                let elevation = interpolator.interpolate(elevations, site).unwrap();
                let elevation2 = interpolator.interpolate(elevations, site2).unwrap();

                if let (Some(elevation), Some(elevation2)) = (elevation, elevation2) {
                    let brightness = hillshade.brightness(elevation, elevation2);
                    let color = apply_brightness(base_map_color(&perlin, site, elevation), brightness);
                    image_buf.put_pixel(imgx as u32, imgy as u32, image::Rgb(color));
                }
            }
        }

        // outline each settlement disk in gold and mark its center
        let gold = [255, 200, 0];
        for (candidate, _) in &regions {
            let cx = ((candidate.site.x / BOUND_MAX.x) * img_width as f64).round() as i64;
            let cy = ((candidate.site.y / BOUND_MAX.y) * img_height as f64).round() as i64;
            let r = (disk_radius / BOUND_MAX.x * img_width as f64).round() as i64;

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

        image_buf.save(file).unwrap();
    };

    // pass 1: the base map with the settlement placements marked
    render(base, "images/out/settlements/settlements_pass1.png");
    // pass 2: the map after the plateaus are applied
    render(flat, "images/out/settlements/settlements_pass2.png");

    println!(
        "Rendered images/out/settlements/settlements_pass1.png (settlement placements marked \
         in gold) and settlements_pass2.png (the map after the plateaus)."
    );
    println!("All contract checks passed (determinism, canonical base map, blend band, relief, no new water).");
}
