use std::collections::VecDeque;

use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::prominence::Prominence;
use fastlem::core::region::{Region, RegionSpec};
use fastlem::core::region_effect::RegionEffect;
use fastlem::core::traits::{Model, Site};
use fastlem::lem::effects::mountain::Mountain;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};

#[path = "common/coast_behavior.rs"]
mod coast_behavior;
use coast_behavior::{BeachRamp, CoastBehavior, CoastSides, beach_region, water_region};

extern crate fastlem;

fn main() {
    // create the output directory
    std::fs::create_dir_all("images/out/prominences").unwrap();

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

    // Three maps: pure land, a partial coast (two adjacent sides, the beach
    // line undulating between 20% and 50% of the smallest map dimension from
    // the edge), and an island (all four sides, straight constant depth) —
    // each with a few mountain peaks (the requested height of each peak
    // above the surrounding terrain)
    let maps: [(&str, CoastSides, f64, f64, f64, Vec<Prominence>); 3] = [
        (
            "images/out/prominences/prominences_land.png",
            CoastSides::NONE,
            0.3,
            0.3,
            0.0,
            vec![
                Prominence::new(12.0),
                Prominence::new(8.0),
                Prominence::new(5.0),
            ],
        ),
        (
            "images/out/prominences/prominences_coast.png",
            CoastSides::NORTH | CoastSides::WEST,
            0.1,
            0.5,
            1.0,
            vec![Prominence::new(12.0), Prominence::new(6.0)],
        ),
        (
            "images/out/prominences/prominences_island.png",
            CoastSides::ALL,
            0.3,
            0.3,
            0.0,
            vec![Prominence::new(10.0), Prominence::new(7.0)],
        ),
    ];

    for (file, sides, min_depth, max_depth, variation, prominences) in maps {
        let terrain =
            generate_map(&model, &parameters, sides, min_depth, max_depth, variation, &prominences);
        render(&terrain, file, bound_min, bound_max);
        println!("saved {file}");
    }
}

/// Build one map with the coastline recipe (when some side has sea) and the given
/// peaks as `Mountain` region effects — the two-pass flow:
///
///  - **pass 1**: the plain base map with the coastline recipe
///    (`CoastBehavior` + `BeachRamp`) — the final water;
///  - the peak centers: the land sites farthest from the map boundary,
///    greedily at least two disk radii apart and only where the mountain's
///    bell keeps the summit a strict local maximum (deterministic);
///  - **pass 2**: the same model regenerated with `[CoastBehavior,
///    BeachRamp, Mountain, ...]` in insertion order — deterministic, so the
///    water is bit-identical to pass 1 and the peaks sit on the final land
///    (the `Mountain` effects run last and skip the water sites).
///
/// The in-example assertions are the contract: pass 2 is bit-identical to
/// pass 1 outside the peak disks, each summit is exactly at its requested
/// prominence (above the pass-1 surroundings, on land), the summits are
/// distinct local maxima, and a second pass-2 generation is bit-identical.
fn generate_map(
    model: &TerrainModel2D,
    parameters: &[TopographicalParameters],
    sides: CoastSides,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
    prominences: &[Prominence],
) -> Terrain2D {
    // pass 1: the base map with the coastline recipe (a pure land map when
    // no side has sea)
    let water = if sides.is_empty() {
        None
    } else {
        Some(
            water_region(model, sides, min_depth, max_depth, variation)
                .unwrap(),
        )
    };
    let beach = water.as_ref().map(|_| {
        beach_region(model, sides, min_depth, max_depth, variation)
            .unwrap()
    });
    let pass1_terrain = generate(model, parameters, water.as_ref(), beach.as_ref(), &[]);
    let pass1 = pass1_terrain.elevations().to_vec();

    // the land of pass 1 (the largest connected component of elevation >= 0)
    let land = largest_land_component(model, &pass1)
        .expect("the map must contain land for the peaks");

    // the peak disks: centered at the land sites farthest from the map
    // boundary, greedily at least two radii apart (the same radius the core
    // prominences use: 4 local site spacings), and only where the bell keeps
    // the summit a strict local maximum
    let (min, max) = (model.bound_min(), model.bound_max());
    let spacing = ((max.x - min.x) * (max.y - min.y) / model.num() as f64).sqrt();
    let disk_radius = 4.0 * spacing;
    let prominence_values: Vec<f64> = prominences.iter().map(|p| p.prominence).collect();
    let centers = pick_peak_centers(
        model,
        &land,
        &pass1,
        &prominence_values,
        2.0 * disk_radius,
    );

    let peaks: Vec<(Region, usize, f64)> = centers
        .iter()
        .zip(prominences.iter())
        .map(|(&center, prominence)| {
            let disk = RegionSpec::Disk {
                center,
                radius: disk_radius,
            }
            .resolve(model)
            .unwrap();
            (disk, center, prominence.prominence)
        })
        .collect();

    // pass 2: the same model with the coastline and the peaks in insertion
    // order (the peaks must run after the water, so they sit on the final
    // land)
    let terrain = generate(model, parameters, water.as_ref(), beach.as_ref(), &peaks);
    let elev = terrain.elevations();

    // bit-identical to pass 1 outside every peak disk
    for i in 0..elev.len() {
        if peaks.iter().all(|(disk, _, _)| !disk.contains(i)) {
            assert_eq!(
                elev[i], pass1[i],
                "site {i} is outside every peak disk and must be bit-identical to pass 1"
            );
        }
    }

    // each summit: exactly the requested prominence above its pass-1
    // surroundings, on land, a distinct local maximum
    let mut found: Vec<usize> = Vec::new();
    for (disk, center, prominence) in &peaks {
        let summit = deepest_land_site(model, disk, &pass1)
            .unwrap_or(*center);
        assert!(
            pass1[summit] >= 0.0,
            "the summit must be placed on the final land (pass-1 elevation {})",
            pass1[summit]
        );
        assert!(
            elev[summit] > 0.0,
            "the summit must not end up in water (elevation {})",
            elev[summit]
        );
        assert!(
            (elev[summit] - pass1[summit] - prominence).abs() <= 1e-9,
            "the summit must be exactly the requested prominence above its surroundings (got {})",
            elev[summit] - pass1[summit]
        );
        assert!(
            model
                .graph()
                .neighbors_of(summit)
                .iter()
                .all(|ja| elev[summit] > elev[ja.0]),
            "the summit must be a local maximum"
        );
        assert!(
            found.iter().all(|&s| s != summit),
            "every summit must be distinct"
        );
        found.push(summit);
    }

    // determinism: a second pass-2 generation is bit-identical
    let again = generate(model, parameters, water.as_ref(), beach.as_ref(), &peaks);
    assert_eq!(
        elev,
        again.elevations(),
        "the two-pass coastline + peaks flow must be deterministic"
    );

    terrain
}

/// Generate the terrain with the given region effects: the coastline recipe
/// (skipped when `water` is `None`), then one `Mountain` per peak disk, in
/// insertion order.
fn generate(
    model: &TerrainModel2D,
    parameters: &[TopographicalParameters],
    water: Option<&Region>,
    beach: Option<&Region>,
    peaks: &[(Region, usize, f64)],
) -> Terrain2D {
    let mut effects: Vec<(Region, Box<dyn RegionEffect>)> = Vec::new();
    if let Some(water) = water {
        effects.push((water.clone(), Box::new(CoastBehavior)));
        if let Some(beach) = beach {
            effects.push((beach.clone(), Box::new(BeachRamp::new(water.clone()))));
        }
    }
    for (disk, _, prominence) in peaks {
        effects.push((disk.clone(), Box::new(Mountain::new(*prominence))));
    }

    let mut generator = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.to_vec());
    if !effects.is_empty() {
        generator = generator.set_region_effects(effects);
    }
    generator.generate().unwrap()
}

/// The largest connected component (in the model graph) of the land sites
/// (`elevation >= 0`).
fn largest_land_component(model: &TerrainModel2D, elevations: &[f64]) -> Option<Region> {
    let num = elevations.len();
    let mut seen = vec![false; num];
    let mut largest: Option<Region> = None;

    for start in 0..num {
        if elevations[start] < 0.0 || seen[start] {
            continue;
        }
        let mut sites = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(start);
        seen[start] = true;
        while let Some(i) = queue.pop_front() {
            sites.push(i);
            for &(j, _) in model.graph().neighbors_of(i) {
                if elevations[j] >= 0.0 && !seen[j] {
                    seen[j] = true;
                    queue.push_back(j);
                }
            }
        }
        let region = Region::new(sites).unwrap();
        if largest.as_ref().map_or(true, |l| region.len() > l.len()) {
            largest = Some(region);
        }
    }
    largest
}

/// The shared cosine bell of the prominences (the same curve `Mountain`
/// applies): 1 at the summit, 0 at the edge of the bump radius.
fn mountain_bell(t: f64) -> f64 {
    0.5 * (1.0 + (std::f64::consts::PI * t).cos())
}

/// Whether a mountain of prominence `p` whose bump is centered on the site
/// `c` keeps its summit a strict local maximum on the base terrain.
///
/// `Mountain` raises a neighbour `j` of the summit by at most
/// `p * (1 - bell(edge(c,j) / r_max))`, where `r_max` is the farthest disk
/// site from `c`: the effect's true bump radius is the largest graph
/// distance from the summit to a region site, and graph distances are at
/// least the straight-line ones, so the radius is at least `r_max` (and the
/// bell is increasing). The summit stays strictly above neighbour `j`
/// exactly when that margin exceeds the neighbour's base relief. Water
/// neighbours need no condition: the effect skips them, so they stay below
/// the summit.
fn keeps_a_local_max(
    model: &TerrainModel2D,
    base: &[f64],
    c: usize,
    p: f64,
    disk_radius: f64,
) -> bool {
    let center = model.sites()[c];
    let radius2 = disk_radius * disk_radius;
    let r_max2 = model
        .sites()
        .iter()
        .filter(|s| s.squared_distance(&center) <= radius2)
        .map(|s| s.squared_distance(&center))
        .fold(0.0_f64, f64::max);
    if r_max2 <= 0.0 {
        // an isolated disk: only the summit is bumped, so the local maximum
        // must come from the base terrain alone
        return model
            .graph()
            .neighbors_of(c)
            .iter()
            .all(|&(j, _)| base[j] < 0.0 || base[j] < base[c]);
    }
    let r_max = r_max2.sqrt();
    model.graph().neighbors_of(c).iter().all(|&(j, edge)| {
        if base[j] < 0.0 {
            return true; // water stays water, below the summit
        }
        let margin = p * (1.0 - mountain_bell((edge / r_max).min(1.0)));
        base[j] < base[c] + margin
    })
}

/// Pick one peak center per prominence from the land sites: the sites
/// farthest from the map boundary (the sites' bounding box), greedily at
/// least `min_separation` apart from the already-picked ones (so the peak
/// disks do not overlap) and only where the mountain's bell keeps the summit
/// a strict local maximum (on rough ground a bump would be swamped by a
/// higher neighbour, so the search moves on to the next candidate).
/// Deterministic (no RNG): boundary-distance ties broken by the site index.
fn pick_peak_centers(
    model: &TerrainModel2D,
    land: &Region,
    base: &[f64],
    prominences: &[f64],
    min_separation: f64,
) -> Vec<usize> {
    let (min, max) = (model.bound_min(), model.bound_max());
    let dist_to_boundary = |i: usize| {
        let s = model.sites()[i];
        (s.x - min.x).min(max.x - s.x).min(s.y - min.y).min(max.y - s.y)
    };

    let mut candidates: Vec<usize> = land.iter().copied().collect();
    candidates.sort_by(|&a, &b| {
        dist_to_boundary(b)
            .partial_cmp(&dist_to_boundary(a))
            .unwrap()
            .then_with(|| a.cmp(&b))
    });

    let mut centers = Vec::new();
    for &c in &candidates {
        if centers.len() == prominences.len() {
            break;
        }
        let s = model.sites()[c];
        if !centers
            .iter()
            .all(|&o| s.squared_distance(&model.sites()[o]) >= min_separation * min_separation)
        {
            continue;
        }
        if !keeps_a_local_max(
            model,
            base,
            c,
            prominences[centers.len()],
            min_separation * 0.5, // the disk radius (the separation is two radii)
        ) {
            continue; // too rough here: the peak would not read as a summit
        }
        centers.push(c);
    }
    assert_eq!(
        centers.len(),
        prominences.len(),
        "the land is too small for {} peaks at least {min_separation} units apart",
        prominences.len()
    );
    centers
}

/// The "deepest" land site of the region, the way `Mountain` places its
/// summit: the land site with the largest graph distance to the region's rim
/// (the nearest non-member), ties broken by the lowest index. `elevations`
/// are the elevations the effect sees (pass 1 here: the disks are disjoint,
/// so earlier peaks do not reach into this one).
fn deepest_land_site(
    model: &TerrainModel2D,
    region: &Region,
    elevations: &[f64],
) -> Option<usize> {
    let num = model.num();
    let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
    let rim_distance = fastlem::core::graph_distance::graph_distances(model.graph(), &rim);

    region
        .iter()
        .filter(|&&i| elevations[i] >= 0.0)
        .max_by(|a, b| {
            rim_distance[**a]
                .partial_cmp(&rim_distance[**b])
                .unwrap()
                .then_with(|| b.cmp(a))
        })
        .copied()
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
