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
//! 3. **Roads** — connect the settlement centers into a network: a
//!    **minimum spanning tree** (Prim's algorithm) over the complete
//!    settlement graph, augmented with the cheapest extra links until
//!    **every settlement is directly connected to at least two others**
//!    (a road that passes through a third settlement is split into two
//!    links, so pass-through never "counts" as a connection). Each link
//!    is the shortest road on the Delaunay terrain graph under the cost
//!    model — per-hop cost = edge length + `ROAD_TURN_WEIGHT` × turn cost
//!    + `ROAD_ELEVATION_WEIGHT` × |Δelevation| + `ROAD_WATER_WEIGHT` ×
//!    depth below `WATER_LEVEL` (the colormap's blue band — a high cost
//!    that allows river fords but avoids large water regions), found by a
//!    state-aware Dijkstra over directed hops (a full Steiner tree is out
//!    of scope for an example). Drawn in white on the pass-2 image, under
//!    the gold settlement markers.
//!
//! The example checks its own contract with `assert!`:
//! - in-process determinism (the pass-1 terrain is generated twice);
//! - the pass-1 terrain is bit-identical to the canonical
//!   `common::advanced::generate_advanced_map()` output;
//! - bit-identical elevations outside every blend band;
//! - max relief (max − min) inside each plateau below a documented
//!   threshold (`RELIEF_THRESHOLD`, actually 0.0 — the top is exactly flat);
//! - no new water (a negative pass-2 elevation must have been negative in
//!   pass 1);
//! - roads: the MST spans every settlement, the augmented network gives
//!   every settlement at least two direct neighbors, every road connects
//!   its two centers without passing through a third settlement, every hop
//!   of every road is a graph edge, and zero turn/elevation/water weights
//!   reproduce the plain edge-length shortest paths (`graph_distance`).
//!
//! Both passes are rendered to `images/out/settlements/`: the pass-1 map
//! shows where the settlements are going to be placed (disks outlined in
//! gold, centers marked), and the pass-2 map shows the map after the
//! plateaus are applied.

use fastlem::core::graph_distance::{graph_distance, graph_distances};
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::region::RegionSpec;
use fastlem::core::region_effect::RegionEffect;
use fastlem::core::traits::Model;
use fastlem::lem::effects::plateau::{Plateau, BLEND_WIDTH_FRACTION};
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::sites::Site2D;
use fastlem::models::surface::terrain::Terrain2D;
use fastlem::core::units::Length;
use naturalneighbor::Interpolator;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

/// The elevation below which terrain counts as "water" for the road cost
/// model: the top of the base-map colormap's blue band (`[0.0, 0.2]` in
/// `common::rendering`). The canonical base map has no sites below sea
/// level, so the low-elevation band *is* the rendered water — the penalty
/// charges hops proportionally to their depth below this line, which makes
/// a river ford (a few shallow hops) affordable but a large water region
/// (many deep hops) effectively prohibitive.
const WATER_LEVEL: f64 = 0.2;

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

/// One hop of a state-aware road Dijkstra in the min-heap: the cost so far
/// and the directed hop `(site, previous site)`. The start state is
/// `(source, source)` — the only state where `site == previous`.
#[derive(Clone, Copy)]
struct RoadHeapEntry(f64, usize, usize);

impl PartialEq for RoadHeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RoadHeapEntry {}

impl PartialOrd for RoadHeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RoadHeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // `BinaryHeap` is a max-heap, so invert the order to pop the
        // smallest cost first
        self.0
            .partial_cmp(&other.0)
            .unwrap_or(Ordering::Equal)
            .reverse()
            .then_with(|| self.1.cmp(&other.1).reverse())
            .then_with(|| self.2.cmp(&other.2).reverse())
    }
}

/// The cost of one hop of a road (the single source of truth for the
/// cost model, shared by the Dijkstra and the link costs):
///
/// ```text
/// edge length + turn_weight × turn + elevation_weight × |Δelevation|
///           + water_weight × max(0, WATER_LEVEL − elevation of `j`)
/// ```
///
/// where `turn` is 0.0 for a straight continuation and 1.0 for a full
/// U-turn — `(1 − cos θ) / 2` of the turning angle at site `i` — and is
/// 0.0 when `p == i` (the first hop out of a source), |Δelevation| is the
/// elevation change along the hop, and the water term charges the depth
/// below `WATER_LEVEL` of the hop's destination (a high cost that allows
/// river fords but avoids large water regions; see `WATER_LEVEL`).
fn road_hop_cost(
    sites: &[Site2D],
    elevations: &[f64],
    edge: Length,
    p: usize,
    i: usize,
    j: usize,
    turn_weight: f64,
    elevation_weight: f64,
    water_weight: f64,
) -> f64 {
    // turning angle at `i` between the hops `p → i` and `i → j`
    let vx = sites[i].x - sites[p].x;
    let vy = sites[i].y - sites[p].y;
    let tx = sites[j].x - sites[i].x;
    let ty = sites[j].y - sites[i].y;
    let mag = (vx * vx + vy * vy).sqrt() * (tx * tx + ty * ty).sqrt();
    let turn = if mag > 0.0 {
        let cos = ((vx * tx + vy * ty) / mag).clamp(-1.0, 1.0);
        (1.0 - cos) / 2.0
    } else {
        0.0
    };
    let water = (WATER_LEVEL - elevations[j]).max(0.0);
    edge
        + turn_weight * turn
        + elevation_weight * (elevations[j] - elevations[i]).abs()
        + water_weight * water
}

/// The total cost of a road along `path` (a list of site indices):
/// the sum of the hop costs, with the first hop charged no turn (the
/// road "arrives" with no incoming direction).
fn road_path_cost(
    path: &[usize],
    sites: &[Site2D],
    elevations: &[f64],
    turn_weight: f64,
    elevation_weight: f64,
    water_weight: f64,
) -> f64 {
    path.windows(2)
        .enumerate()
        .map(|(k, hop)| {
            // the incoming direction of the first hop is unknown (the road
            // "arrives" from nowhere), so it is charged no turn
            let p = if k == 0 { hop[0] } else { path[k - 1] };
            road_hop_cost(
                sites,
                elevations,
                hop_len(sites, hop[0], hop[1]),
                p,
                hop[0],
                hop[1],
                turn_weight,
                elevation_weight,
                water_weight,
            )
        })
        .sum()
}

/// The Euclidean length of the segment between two sites (the road cost
/// model's "edge length" term, independent of the graph edge weight —
/// the two coincide for the Delaunay graph, but this keeps the link cost
/// self-contained).
fn hop_len(sites: &[Site2D], i: usize, j: usize) -> Length {
    let dx = sites[i].x - sites[j].x;
    let dy = sites[i].y - sites[j].y;
    (dx * dx + dy * dy).sqrt()
}

/// A road link between two settlement centers (indices into the
/// `centers` list): its cost and its path (a list of site indices from
/// the first center to the second). A path's *interior* never contains a
/// third settlement center — a shortest road that passes through one is
/// split into two links, so a pass-through never "counts" as a direct
/// connection.
struct Link {
    from: usize,
    to: usize,
    cost: f64,
    path: Vec<usize>,
}

/// Add a link between the settlement centers `a` and `b` along `path`
/// (recomputing its cost from the cost model), keeping only the cheapest
/// link for each center pair (order-insensitive key).
fn add_link(
    links: &mut HashMap<(usize, usize), Link>,
    a: usize,
    b: usize,
    path: &[usize],
    sites: &[Site2D],
    elevations: &[f64],
    turn_weight: f64,
    elevation_weight: f64,
    water_weight: f64,
) {
    let key = if a < b { (a, b) } else { (b, a) };
    let cost = road_path_cost(
        path,
        sites,
        elevations,
        turn_weight,
        elevation_weight,
        water_weight,
    );
    match links.get(&key) {
        Some(old) if old.cost <= cost => {}
        _ => {
            let (from, to) = (key.0, key.1);
            links.insert(
                key,
                Link {
                    from,
                    to,
                    cost,
                    path: path.to_vec(),
                },
            );
        }
    }
}

/// The turn/elevation/water-aware shortest roads from one settlement to
/// every site of the terrain graph.
///
/// The state is the directed hop `(current site, previous site)`, so the
/// cost model can charge a penalty for *turning* at a site — plain
/// Dijkstra over sites cannot do that (the turn cost depends on where the
/// road came from). Each hop is priced by [`road_hop_cost`]:
/// edge length + `turn_weight` × turn + `elevation_weight` ×
/// |Δelevation| + `water_weight` × depth below `WATER_LEVEL` (on the
/// final, pass-2 elevations).
///
/// Fully deterministic (no RNG): Dijkstra on a fixed graph with fixed
/// weights, ties broken by site and previous-site index.
///
/// Returns the road cost from `source` to every site (`f64::INFINITY`
/// for unreachable sites) and the road path — the list of site indices
/// from `source` to that site — for every site.
fn road_shortest_paths(
    graph: &EdgeAttributedUndirectedGraph<Length>,
    sites: &[Site2D],
    elevations: &[f64],
    source: usize,
    turn_weight: f64,
    elevation_weight: f64,
    water_weight: f64,
) -> (Vec<f64>, Vec<Vec<usize>>) {
    let num = graph.order();
    // encode a state (site, previous site) in one u64
    let key = |i: usize, p: usize| (i as u64) * (num as u64) + p as u64;

    let mut dist: HashMap<u64, f64> = HashMap::new();
    let mut pred: HashMap<u64, u64> = HashMap::new();
    let mut best_site: Vec<(f64, usize)> = vec![(f64::INFINITY, 0); num];

    let mut heap: BinaryHeap<RoadHeapEntry> = BinaryHeap::new();
    dist.insert(key(source, source), 0.0);
    best_site[source] = (0.0, source);
    heap.push(RoadHeapEntry(0.0, source, source));

    while let Some(RoadHeapEntry(cost, i, p)) = heap.pop() {
        let k = key(i, p);
        let Some(&d) = dist.get(&k) else {
            continue;
        };
        if cost > d {
            continue; // a stale entry
        }
        if cost < best_site[i].0 {
            best_site[i] = (cost, p);
        }

        for &(j, w) in graph.neighbors_of(i) {
            let nd = cost
                + road_hop_cost(
                    sites,
                    elevations,
                    w,
                    p,
                    i,
                    j,
                    turn_weight,
                    elevation_weight,
                    water_weight,
                );
            let nk = key(j, i);
            match dist.get(&nk) {
                Some(&old) if nd >= old => {}
                _ => {
                    dist.insert(nk, nd);
                    pred.insert(nk, k);
                    heap.push(RoadHeapEntry(nd, j, i));
                }
            }
        }
    }

    // reconstruct the path to every reachable site by walking the
    // predecessor chain back to the start state `(source, source)`
    let mut paths: Vec<Vec<usize>> = vec![Vec::new(); num];
    for (j, &(cost, p)) in best_site.iter().enumerate() {
        if cost.is_infinite() {
            continue;
        }
        let mut path = vec![j];
        let (mut i, mut prev) = (j, p);
        while prev != i {
            let pk = pred
                .get(&key(i, prev))
                .expect("a road path must trace back to its source");
            prev = (pk % (num as u64)) as usize;
            i = (pk / (num as u64)) as usize;
            path.push(i);
        }
        path.reverse();
        paths[j] = path;
    }

    (best_site.iter().map(|&(c, _)| c).collect(), paths)
}

/// Prim's minimum spanning tree over a complete graph with the given
/// symmetric cost matrix (the roads connect 8–10 settlements, so the
/// O(n²) complete-graph Prim is the whole algorithm). Returns the tree
/// edges as `(from, to)` pairs.
fn prim_mst(cost: &[Vec<f64>]) -> Vec<(usize, usize)> {
    let n = cost.len();
    if n <= 1 {
        return Vec::new();
    }
    let mut in_tree = vec![false; n];
    in_tree[0] = true;
    let mut edges = Vec::with_capacity(n - 1);
    for _ in 1..n {
        let mut best = (f64::INFINITY, 0usize, 0usize);
        for i in 0..n {
            if !in_tree[i] {
                for j in 0..n {
                    if in_tree[j] && cost[i][j] < best.0 {
                        best = (cost[i][j], i, j);
                    }
                }
            }
        }
        in_tree[best.1] = true;
        edges.push((best.1, best.2));
    }
    edges
}

/// Stamp a 3-pixel-wide line between two pixels (roads are thicker than the
/// 1-pixel settlement cross; the short interpolation steps keep the line
/// connected even for long, shallow segments).
fn draw_thick_line(img: &mut image::RgbImage, ax: i64, ay: i64, bx: i64, by: i64, color: image::Rgb<u8>) {
    let dx = bx - ax;
    let dy = by - ay;
    let steps = (dx.abs().max(dy.abs()).max(1)) * 2;
    let w = img.width() as i64;
    let h = img.height() as i64;
    for s in 0..=steps {
        let t = s as f64 / steps as f64;
        let x = (ax as f64 + dx as f64 * t).round() as i64;
        let y = (ay as f64 + dy as f64 * t).round() as i64;
        for oy in -1..=1 {
            for ox in -1..=1 {
                let px = (x + ox).clamp(0, w - 1) as u32;
                let py = (y + oy).clamp(0, h - 1) as u32;
                img.put_pixel(px, py, color);
            }
        }
    }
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

    // The road cost model weights (all in length units): the per-hop road
    // cost is
    //
    //     edge length + ROAD_TURN_WEIGHT × turn
    //                 + ROAD_ELEVATION_WEIGHT × |Δelevation|
    //                 + ROAD_WATER_WEIGHT × depth below WATER_LEVEL
    //
    // where `turn` is 0.0 for a straight continuation and 1.0 for a full
    // U-turn. All three are customizable here; they are tuned so a road
    // strongly prefers straight routes (a turn-heavy path costs about ten
    // times a straight one per unit turned), crosses gentle slopes
    // cheaply, and pays a high price for low-elevation ("water") ground —
    // a ford of a few shallow hops is affordable, a large water region is
    // effectively prohibitive. Roads still follow the terrain graph (they
    // never invent shortcuts).
    const ROAD_TURN_WEIGHT: f64 = 5.0;
    const ROAD_ELEVATION_WEIGHT: f64 = 0.5;
    const ROAD_WATER_WEIGHT: f64 = 20.0;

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

    // ---------- roads: connect the settlements ----------
    // The settlement centers are the road endpoints. The network is a
    // **minimum spanning tree** (Prim's algorithm) over the complete
    // settlement graph, augmented with the cheapest extra links until
    // **every settlement is directly connected to at least two others** —
    // the MST alone leaves leaves with a single connection, and a road
    // network should feel like a network. Each link's weight is the
    // shortest road cost between the two centers on the Delaunay terrain
    // graph (the `graph` the model already builds) under the cost model
    // above. A full Steiner tree could shorten the network further by
    // adding Steiner points, but for 8–10 terminals in an example the MST
    // baseline is the right trade-off; the road *paths* themselves are
    // still cost-optimized (each is a shortest road).
    //
    // A shortest road between two centers that passes through a *third*
    // settlement center is split into two links at that center: the
    // pass-through counts as two direct connections (two roads merging
    // into one leading into a settlement), and no link's interior ever
    // contains a settlement, so a road from A to B never "counts" as a
    // connection to a settlement C in between.
    //
    // One state-aware Dijkstra per settlement gives the cost from that
    // settlement to every site (and the path to each), so the complete
    // (≤ 10 × 10) link table is filled by `regions.len()` runs —
    // deterministic, no RNG.
    let centers: Vec<usize> = regions.iter().map(|(candidate, _)| candidate.index).collect();
    let num_settlements = centers.len();
    // site index → settlement index (to split roads at pass-through centers)
    let mut site_to_settlement: Vec<Option<usize>> = vec![None; num_sites];
    for (s, &center) in centers.iter().enumerate() {
        site_to_settlement[center] = Some(s);
    }
    let road_runs: Vec<(Vec<f64>, Vec<Vec<usize>>)> = centers
        .iter()
        .map(|&c| {
            road_shortest_paths(
                graph,
                model.sites(),
                flat,
                c,
                ROAD_TURN_WEIGHT,
                ROAD_ELEVATION_WEIGHT,
                ROAD_WATER_WEIGHT,
            )
        })
        .collect();

    // links: split every pair's shortest road at intermediate settlement
    // centers; keep only the cheapest link per center pair
    let mut links: HashMap<(usize, usize), Link> = HashMap::new();
    for i in 0..num_settlements {
        for j in (i + 1)..num_settlements {
            let path = &road_runs[i].1[centers[j]];
            let (mut a, mut start) = (i, 0);
            for (k, &site) in path.iter().enumerate() {
                if let Some(s) = site_to_settlement[site] {
                    if s != i && s != j {
                        add_link(
                            &mut links,
                            a,
                            s,
                            &path[start..=k],
                            model.sites(),
                            flat,
                            ROAD_TURN_WEIGHT,
                            ROAD_ELEVATION_WEIGHT,
                            ROAD_WATER_WEIGHT,
                        );
                        (a, start) = (s, k);
                    }
                }
            }
            add_link(
                &mut links,
                a,
                j,
                &path[start..],
                model.sites(),
                flat,
                ROAD_TURN_WEIGHT,
                ROAD_ELEVATION_WEIGHT,
                ROAD_WATER_WEIGHT,
            );
        }
    }

    // the link graph: a pair of centers has a link only when their
    // shortest road does not pass through a third settlement (then the
    // links of the two segments take its place — the split chain keeps
    // the graph connected), so missing pairs cost infinity
    let link_key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    let cost_matrix: Vec<Vec<f64>> = (0..num_settlements)
        .map(|i| {
            (0..num_settlements)
                .map(|j| {
                    if i == j {
                        0.0
                    } else {
                        links.get(&link_key(i, j)).map_or(f64::INFINITY, |l| l.cost)
                    }
                })
                .collect()
        })
        .collect();
    let mst = prim_mst(&cost_matrix);

    // the network: the MST, plus the cheapest links that bring every
    // settlement to at least two direct neighbors (each such link only
    // ever raises a settlement's degree, so the loop terminates; the MST
    // keeps the network connected no matter what is added)
    let mut adj: Vec<HashSet<usize>> = (0..num_settlements).map(|_| HashSet::new()).collect();
    let mut links_in: Vec<&Link> = Vec::new();
    for &(a, b) in &mst {
        let link = &links[&link_key(a, b)];
        adj[a].insert(b);
        adj[b].insert(a);
        links_in.push(link);
    }
    loop {
        let need: Vec<usize> = (0..num_settlements).filter(|&s| adj[s].len() < 2).collect();
        if need.is_empty() {
            break;
        }
        let mut best: Option<&Link> = None;
        for link in links.values() {
            if adj[link.from].contains(&link.to) || adj[link.to].contains(&link.from) {
                continue; // the two centers are already directly connected
            }
            if !need.contains(&link.from) && !need.contains(&link.to) {
                continue; // only add links that raise a settlement's degree
            }
            if best.map_or(true, |b| link.cost < b.cost) {
                best = Some(link);
            }
        }
        let Some(link) = best else {
            break;
        };
        adj[link.from].insert(link.to);
        adj[link.to].insert(link.from);
        links_in.push(link);
    }

    let roads: Vec<&Vec<usize>> = links_in.iter().map(|link| &link.path).collect();

    // ---------- check the road contract ----------
    // the MST of a complete graph spans every settlement: n − 1 edges
    assert_eq!(mst.len(), num_settlements.saturating_sub(1));
    // every settlement is directly connected to at least two others
    for (s, neighbors) in adj.iter().enumerate() {
        assert!(
            neighbors.len() >= 2,
            "settlement {s} must be directly connected to at least two others (got {})",
            neighbors.len()
        );
    }
    // the network is connected (the MST alone already guarantees this)
    let mut seen = vec![false; num_settlements];
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(s) = stack.pop() {
        for &t in &adj[s] {
            if !seen[t] {
                seen[t] = true;
                stack.push(t);
            }
        }
    }
    assert!(seen.iter().all(|&v| v), "the road network must be connected");
    // every road connects its two centers, passes through no third
    // settlement, and hops only along graph edges
    for link in &links_in {
        let road = &link.path;
        assert_eq!(
            road.first(),
            Some(&centers[link.from]),
            "a road must start at its first settlement"
        );
        assert_eq!(
            road.last(),
            Some(&centers[link.to]),
            "a road must end at its second settlement"
        );
        for &site in &road[1..road.len() - 1] {
            assert!(
                site_to_settlement[site].is_none(),
                "a road must not pass through a third settlement (it would be split into two links)"
            );
        }
        for hop in road.windows(2) {
            let (has_edge, _) = graph.has_edge(hop[0], hop[1]);
            assert!(has_edge, "every road hop must be a graph edge");
        }
    }
    // with zero turn/elevation/water weights the cost model is plain edge
    // length, so the road costs must reproduce `graph_distance` (the
    // library's own length-only Dijkstra) from the first settlement
    let (zero_costs, _) =
        road_shortest_paths(graph, model.sites(), flat, centers[0], 0.0, 0.0, 0.0);
    let plain = graph_distance(graph, centers[0]);
    for i in 0..num_sites {
        assert!(
            (zero_costs[i] - plain[i]).abs() <= 1e-6 * (1.0 + plain[i]),
            "site {i}: zero-weight road cost {} must equal the plain graph distance {}",
            zero_costs[i],
            plain[i]
        );
    }

    let total_cost: f64 = links_in.iter().map(|link| link.cost).sum();
    println!(
        "Roads: {} links over {} settlements (MST + augmentation to ≥ 2 direct neighbors per \
         settlement; turn weight {:.1}, elevation weight {:.1}, water weight {:.1} below \
         elevation {:.1}), total road cost {:.1} units",
        links_in.len(),
        num_settlements,
        ROAD_TURN_WEIGHT,
        ROAD_ELEVATION_WEIGHT,
        ROAD_WATER_WEIGHT,
        WATER_LEVEL,
        total_cost
    );
    for (s, neighbors) in adj.iter().enumerate() {
        let mut others: Vec<usize> = neighbors.iter().copied().collect();
        others.sort_unstable();
        println!("  settlement {:>2}: {} direct connections ({:?})", s + 1, neighbors.len(), others);
    }

    // ---------- render both passes ----------
    // the shared hillshaded rendering of the base map (same style as
    // `terrain_generation_advanced.rs`). Both images interpolate the
    // elevations with the same natural-neighbor interpolator over the same
    // sites, so the two images differ only where the plateaus did.
    let perlin = perlin();
    let hillshade = Hillshade::default_settings();
    let interpolator = Interpolator::new(pass1.sites());

    let render = |elevations: &[f64], file: &str, roads: &[&[usize]]| {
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

        // draw the road network in white, under the settlement markers
        let road_color = image::Rgb([255, 255, 255]);
        for road in roads {
            for hop in road.windows(2) {
                let ax = (model.sites()[hop[0]].x / BOUND_MAX.x * img_width as f64).round() as i64;
                let ay = (model.sites()[hop[0]].y / BOUND_MAX.y * img_height as f64).round() as i64;
                let bx = (model.sites()[hop[1]].x / BOUND_MAX.x * img_width as f64).round() as i64;
                let by = (model.sites()[hop[1]].y / BOUND_MAX.y * img_height as f64).round() as i64;
                draw_thick_line(&mut image_buf, ax, ay, bx, by, road_color);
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

    // pass 1: the base map with the settlement placements marked (no roads
    // yet — the network is drawn on the final, pass-2 terrain)
    render(base, "images/out/settlements/settlements_pass1.png", &[]);
    // pass 2: the map after the plateaus are applied, with the road network
    let road_slices: Vec<&[usize]> = roads.iter().map(|r| r.as_slice()).collect();
    render(flat, "images/out/settlements/settlements_pass2.png", &road_slices);

    println!(
        "Rendered images/out/settlements/settlements_pass1.png (settlement placements marked \
         in gold) and settlements_pass2.png (the map after the plateaus, with the road \
         network connecting the settlements in white)."
    );
    println!(
        "All contract checks passed (determinism, canonical base map, blend band, relief, no new water, roads)."
    );
}
