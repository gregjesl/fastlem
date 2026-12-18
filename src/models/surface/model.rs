use rand::{rngs::StdRng, Rng, SeedableRng};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    coast::{Coast, COAST_RNG_SEED},
    prominence::{Prominence, PROMINENCE_RNG_SEED},
    traits::{Model, Site},
    units::{Area, Elevation, Length},
};

use super::{interpolator::TerrainInterpolator2D, sites::Site2D, terrain::Terrain2D};

/// A 2D vector representation of the terrain network.
///
/// ### Properties
/// - `sites` is the set of sites.
/// - `areas` is the areas of each site.
/// - `graph` is the graph representing the conecctions between sites.
/// - `default_outlets` is the set of indices of sites that are set as outlets by default.
/// - `bound_min` and `bound_max` are the bounding rectangle of the sites.
#[derive(Clone)]
pub struct TerrainModel2D {
    sites: Vec<Site2D>,
    areas: Vec<Area>,
    graph: EdgeAttributedUndirectedGraph<Length>,
    default_outlets: Vec<usize>,
    bound_min: Site2D,
    bound_max: Site2D,
}

impl TerrainModel2D {
    pub(crate) fn new(
        sites: Vec<Site2D>,
        areas: Vec<Area>,
        graph: EdgeAttributedUndirectedGraph<Length>,
        default_outlets: Vec<usize>,
        bound_min: Site2D,
        bound_max: Site2D,
    ) -> Self {
        Self {
            sites,
            areas,
            graph,
            default_outlets,
            bound_min,
            bound_max,
        }
    }

    /// The minimum corner of the bounding rectangle of the sites.
    pub fn bound_min(&self) -> Site2D {
        self.bound_min
    }

    /// The maximum corner of the bounding rectangle of the sites.
    pub fn bound_max(&self) -> Site2D {
        self.bound_max
    }
}

impl Model<Site2D, Terrain2D> for TerrainModel2D {
    fn num(&self) -> usize {
        self.graph.order()
    }

    fn sites(&self) -> &[Site2D] {
        &self.sites
    }

    fn areas(&self) -> &[Area] {
        &self.areas
    }

    fn default_outlets(&self) -> &[usize] {
        &self.default_outlets
    }

    fn graph(&self) -> &EdgeAttributedUndirectedGraph<Length> {
        &self.graph
    }

    fn create_terrain_from_result(&self, elevations: &[Elevation]) -> Terrain2D {
        self.create_terrain_with_outlets(elevations, &self.default_outlets)
    }

    fn create_terrain_with_outlets(
        &self,
        elevations: &[Elevation],
        outlets: &[usize],
    ) -> Terrain2D {
        Terrain2D::new(
            self.sites.clone(),
            elevations.to_vec(),
            TerrainInterpolator2D::new(&self.sites),
            self.areas.clone(),
            self.graph.clone(),
            self.default_outlets.clone(),
            outlets.to_vec(),
        )
    }

    fn apply_coast(&self, elevations: &mut [Elevation], coast: &Coast) {
        // no coast (or no room for water): leave the terrain untouched
        if coast.width <= 0.0 || coast.depth <= 0.0 {
            return;
        }

        let (min, max) = (self.bound_min, self.bound_max);
        let (w, h) = (max.x - min.x, max.y - min.y);
        if w <= 0.0 || h <= 0.0 {
            return;
        }

        // how far the beach line (land-water boundary) is from the map edge
        let depth = coast.depth * w.min(h);
        if depth <= 0.0 {
            return;
        }

        // a contiguous arc of the perimeter, randomized (seeded) per generation
        let perimeter = 2.0 * (w + h);
        let arc_length = coast.width * perimeter;
        let mut rng = StdRng::seed_from_u64(COAST_RNG_SEED);
        let start = rng.gen_range(0.0..perimeter);
        let segments = perimeter_arc_segments(min, max, start, arc_length);

        // the water floor slopes linearly from sea level at the beach line
        // down to `water_depth` at the map edge
        let max_land = elevations.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let water_depth = if max_land > 0.0 { 0.5 * max_land } else { 1.0 };

        // the beach (elevation 0) blends into the natural land elevation
        // over a band of one depth width
        let blend = depth;

        for (site, elevation) in self.sites().iter().zip(elevations.iter_mut()) {
            let dist = segments
                .iter()
                .fold(f64::INFINITY, |d, &(a, b)| d.min(site.distance_to_segment(&a, &b)));

            if dist < depth {
                // water: below sea level, sloping down toward the map edge
                *elevation = -water_depth * (1.0 - dist / depth);
            } else if dist < depth + blend {
                // shoreline: blend from sea level at the beach line
                // to the natural elevation one band depth inland
                let t = (dist - depth) / blend;
                let ramp = t * t * (3.0 - 2.0 * t);
                *elevation *= ramp;
            }
        }
    }

    fn apply_prominences(&self, elevations: &mut [Elevation], prominences: &[Prominence]) {
        // no prominences (or no room for peaks): leave the terrain untouched
        if prominences.is_empty() {
            return;
        }

        let sites = self.sites();
        let num = sites.len();

        let (min, max) = (self.bound_min, self.bound_max);
        let (w, h) = (max.x - min.x, max.y - min.y);
        if w <= 0.0 || h <= 0.0 || num == 0 {
            return;
        }

        // the local site spacing; the peak radius spans a few spacings so the
        // summit stays a distinct peak at any site density
        let spacing = (w * h / num as f64).sqrt();
        let radius = PEAK_RADIUS_IN_SPACINGS * spacing;
        if radius <= 0.0 {
            return;
        }

        // candidates: the land sites (elevation >= 0, after the coast is shaped)
        let land: Vec<usize> = (0..num).filter(|&i| elevations[i] >= 0.0).collect();
        if land.is_empty() {
            return; // the whole map is water: nowhere to place a peak
        }

        // the bump of a prominence: a smooth radial bell that is
        // `prominence` high at the center and zero at the rim
        let mut rng = StdRng::seed_from_u64(PROMINENCE_RNG_SEED);
        let mut placed: Vec<Site2D> = Vec::with_capacity(prominences.len());

        for prominence in prominences {
            // pick a land site, at least two radii away from the peaks that
            // are already placed, so the bumps do not overlap and each summit
            // stays exactly at its requested prominence
            let center = (0..PLACEMENT_TRIES)
                .find_map(|_| {
                    let i = land[rng.gen_range(0..land.len())];
                    let candidate = sites[i];
                    if placed
                        .iter()
                        .all(|c| c.distance(&candidate) >= 2.0 * radius)
                    {
                        Some(candidate)
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| sites[land[rng.gen_range(0..land.len())]]);

            let (cx, cy) = (center.x, center.y);
            let radius2 = radius * radius;
            for (site, elevation) in sites.iter().zip(elevations.iter_mut()) {
                if *elevation < 0.0 {
                    continue; // water stays water: the peak rises from the land
                }
                let dx = site.x - cx;
                let dy = site.y - cy;
                let d2 = dx * dx + dy * dy;
                if d2 < radius2 {
                    let t = (d2.sqrt() / radius) * std::f64::consts::PI;
                    *elevation += prominence.prominence * 0.5 * (1.0 + t.cos());
                }
            }
            placed.push(center);
        }
    }
}

/// The radius of a prominence peak, in local site spacings.
///
/// A peak spans about twice this radius across the map, so it is a few sites
/// wide no matter how dense the sites are.
const PEAK_RADIUS_IN_SPACINGS: f64 = 4.0;

/// The number of random tries to place a prominence at least two radii away
/// from the already-placed ones before falling back to any land site.
const PLACEMENT_TRIES: u32 = 128;

/// The Euclidean distance from a point to a line segment.
fn distance_to_segment(p: &Site2D, a: &Site2D, b: &Site2D) -> f64 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 0.0 {
        ((p.x - a.x) * abx + (p.y - a.y) * aby) / len2
    } else {
        0.0
    }
    .clamp(0.0, 1.0);
    let dx = p.x - (a.x + t * abx);
    let dy = p.y - (a.y + t * aby);
    (dx * dx + dy * dy).sqrt()
}

impl Site2D {
    /// The Euclidean distance from this site to the line segment `(a, b)`.
    pub fn distance_to_segment(&self, a: &Site2D, b: &Site2D) -> f64 {
        distance_to_segment(self, a, b)
    }
}

/// The point on the perimeter of the bounding box at the arc-length position
/// `s` (starting at `min` and going along the bottom, right, top and left
/// edges).
fn perimeter_point(min: Site2D, max: Site2D, perimeter: f64, s: f64) -> Site2D {
    let w = max.x - min.x;
    let h = max.y - min.y;
    let s = s.rem_euclid(perimeter);
    if s <= w {
        Site2D::new(min.x + s, min.y)
    } else if s <= w + h {
        Site2D::new(max.x, min.y + (s - w))
    } else if s <= 2.0 * w + h {
        Site2D::new(max.x - (s - w - h), max.y)
    } else {
        Site2D::new(min.x, max.y - (s - 2.0 * w - h))
    }
}

/// A contiguous arc of the perimeter, from `start` for `length`, decomposed
/// into at most four straight segments along the box edges.
///
/// The rounded end caps of the water band fall out of the distance to these
/// segments: points near the cap center are closer to the cap's corner point
/// than to the edge line, so the band bends around it.
fn perimeter_arc_segments(
    min: Site2D,
    max: Site2D,
    start: f64,
    length: f64,
) -> Vec<(Site2D, Site2D)> {
    let w = max.x - min.x;
    let h = max.y - min.y;
    let perimeter = 2.0 * (w + h);
    let corner_offsets = [0.0, w, w + h, 2.0 * w + h];
    let eps = 1e-12;

    let mut segments = Vec::new();
    let mut s = start;
    let end = (start + length).min(start + perimeter);
    while s < end - eps {
        let lap = (s / perimeter).floor();
        // the arc is at most one lap long, so the next corner is in the
        // current lap or the next one
        let mut next_corner = f64::INFINITY;
        for lap in [lap, lap + 1.0] {
            for &c in &corner_offsets {
                let pos = c + lap * perimeter;
                if pos > s + eps {
                    next_corner = next_corner.min(pos);
                }
            }
        }
        let cut = next_corner.min(end);
        segments.push((
            perimeter_point(min, max, perimeter, s),
            perimeter_point(min, max, perimeter, cut),
        ));
        s = cut;
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::traits::Site;

    const MIN: Site2D = Site2D { x: 0.0, y: 0.0 };
    const MAX: Site2D = Site2D { x: 200.0, y: 100.0 };

    #[test]
    fn full_perimeter_arc_covers_all_four_edges() {
        let perimeter = 600.0;
        for start in [0.0, 73.0, 200.0, 350.0, 599.0] {
            let segments = perimeter_arc_segments(MIN, MAX, start, perimeter);
            // a full lap is split at every corner, plus at `start` when it
            // is not a corner: 4 or 5 segments
            assert!(
                segments.len() == 4 || segments.len() == 5,
                "start {start}: expected 4 or 5 segments, got {}",
                segments.len()
            );
            // every segment lies on the box boundary
            for &(a, b) in &segments {
                for p in [a, b] {
                    assert!(
                        (p.x == 0.0 || p.x == 200.0 || p.y == 0.0 || p.y == 100.0),
                        "segment endpoint {p:?} off the boundary (start {start})"
                    );
                }
            }
            // the segments chain end-to-end and their union covers the whole
            // boundary: every perimeter sample point lies on some segment
            for k in 0..1000 {
                let s = k as f64 * perimeter / 1000.0;
                let p = perimeter_point(MIN, MAX, perimeter, s);
                assert!(
                    segments.iter().any(|&(a, b)| {
                        distance_to_segment(&p, &a, &b).abs() < 1e-9
                    }),
                    "perimeter point {p:?} (s={s}) not covered by the arc (start {start})"
                );
            }
        }
    }

    #[test]
    fn half_perimeter_arc_is_contiguous() {
        for start in [0.0, 1.5, 199.0, 300.0, 450.0, 599.5] {
            let segments = perimeter_arc_segments(MIN, MAX, start, 300.0);
            // the segments chain: the end of one is the start of the next
            for w in 1..segments.len() {
                let prev = segments[w - 1].1;
                let next = segments[w].0;
                assert!(
                    (prev.x - next.x).abs() < 1e-9 && (prev.y - next.y).abs() < 1e-9,
                    "arc not contiguous at start {start}: {prev:?} -> {next:?}"
                );
            }
        }
    }

    #[test]
    fn distance_to_segment_is_exact() {
        let a = Site2D::new(0.0, 0.0);
        let b = Site2D::new(10.0, 0.0);
        let p = Site2D::new(5.0, 3.0);
        assert!((distance_to_segment(&p, &a, &b) - 3.0).abs() < 1e-12);
        // beyond the end of the segment, the closest point is the endpoint
        let q = Site2D::new(12.0, 4.0);
        assert!((distance_to_segment(&q, &a, &b) - q.distance(&b)).abs() < 1e-12);
    }
}
