//! The coastline as a [`RegionEffect`] recipe (example-owned).
//!
//! Water is not part of the core generation pipeline: this module re-expresses
//! the classic "coast" map — a water band along the perimeter of the map —
//! in the region-effects vocabulary, as the example-level counterpart of the
//! built-in [`Plateau`](fastlem::lem::effects::plateau::Plateau) and
//! [`Mountain`](fastlem::lem::effects::mountain::Mountain) recipes. It is
//! built from two regions and two apply-only effects:
//!
//!  - [`water_region`] — the *where* of the water (a [`Region`]): the sites
//!    within `depth × min(w, h)` Euclidean distance of a contiguous
//!    perimeter arc of length `width ×` perimeter (seeded start), around the
//!    bounding box of the sites;
//!  - [`beach_region`] — the *where* of the shoreline (a [`Region`]): the
//!    band of sites between the beach line and one more band depth inland,
//!    along the same seeded arc;
//!  - [`CoastBehavior`] — the *what* on the water region (an apply-only
//!    [`RegionEffect`]): every water site is set to the water floor, which
//!    slopes linearly from sea level at the beach line down to its deepest
//!    point at the map edge;
//!  - [`BeachRamp`] — the *what* on the beach region: the simulated land
//!    elevation is ramped from sea level at the water line to its full value
//!    one band depth inland (a smoothstep), so the water blends into the
//!    land instead of meeting it in a cliff.
//!
//! Together the two effects reproduce the old core coast exactly: the water
//! is the band itself (a single connected component, never extending beyond
//! it), the land outside it is bit-identical, and the shore is a smooth
//! ramp. The band's location is seeded (the old core coast's seed), so the
//! recipe is deterministic: the same model and parameters always give the
//! same water.
//!
//! Usage (see `examples/coast.rs`):
//!
//! ```rust,ignore
//! let water = water_region(&model, 0.5, 0.3).unwrap();
//! let beach = beach_region(&model, 0.5, 0.3).unwrap();
//! let terrain = TerrainGenerator::default()
//!     .set_model(model)
//!     .set_parameters(parameters)
//!     .set_region_effects(vec![
//!         (water.clone(), Box::new(CoastBehavior)),
//!         (beach, Box::new(BeachRamp::new(water))),
//!     ])
//!     .generate()
//!     .unwrap();
//! ```

use fastlem::core::graph_distance::graph_distances;
use fastlem::core::region::{Region, RegionError};
use fastlem::core::region_effect::{RegionEffect, RegionEffectError};
use fastlem::core::traits::Model;
use fastlem::core::units::Elevation;
use fastlem::core::units::Length;
use fastlem::models::surface::{model::TerrainModel2D, sites::Site2D};
use rand::{rngs::StdRng, Rng, SeedableRng};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

/// The seed of the RNG that picks the start of the coastline arc.
///
/// Kept fixed — the old core coast's seed, so the water band lands where the
/// core coast used to — for reproducible generations.
pub const COAST_RNG_SEED: u64 = 0x636F617374; // "coast"

/// The water-floor slope: the deepest point of the water floor sits
/// `WATER_DEPTH_SCALE ×` the largest positive pre-apply elevation below sea
/// level (1.0 elevation unit when there is no land) — the same convention
/// the old core coast used.
pub const WATER_DEPTH_SCALE: f64 = 0.5;

/// The *where* of the water: the region of the water band, i.e. the sites
/// within `depth × min(w, h)` Euclidean distance of a contiguous perimeter
/// arc of length `width ×` perimeter, around the bounding box of the sites.
///
/// `width` is the fraction of the perimeter that is water (`0` → the whole
/// map is land, `1` → an island) and `depth` is how far the beach line
/// (land-water boundary) is from the map edge, as a fraction of the map's
/// smallest dimension. Both must be finite numbers in `[0, 1]` (the callers
/// in the examples pass constants and validate them); when either is `0`
/// there is no band and [RegionError::Empty] is returned (the caller should
/// then skip the effect). The arc's start is seeded ([`COAST_RNG_SEED`]),
/// so the result is deterministic for a given model.
pub fn water_region(model: &TerrainModel2D, width: f64, depth: f64) -> Result<Region, RegionError> {
    // the band: the sites closer than one depth to the arc
    let Some((segments, band_depth)) = arc_geometry(model, width, depth) else {
        return Err(RegionError::Empty); // no band: the whole map is land
    };
    let mask = model
        .sites()
        .iter()
        .map(|site| distance_to_arc(site, &segments) < band_depth)
        .collect::<Vec<bool>>();

    let region = Region::from_mask(&mask)?;
    // sanity: the band is a single connected component of the model graph
    region.check(model.num(), model.graph())?;
    Ok(region)
}

/// The *where* of the shoreline: the beach band, i.e. the sites between one
/// and two band depths (`depth × min(w, h)`) from the same seeded perimeter
/// arc as [`water_region`].
///
/// [`BeachRamp`] shapes this band into the smooth transition between the
/// water and the land; it is disjoint from the water region, so the two
/// effects can be applied in either order. The same validation, seeding and
/// [RegionError::Empty] convention as [`water_region`] apply.
pub fn beach_region(model: &TerrainModel2D, width: f64, depth: f64) -> Result<Region, RegionError> {
    // the beach band: the sites at least one and less than two depths from
    // the arc
    let Some((segments, band_depth)) = arc_geometry(model, width, depth) else {
        return Err(RegionError::Empty); // no band
    };
    let mask = model
        .sites()
        .iter()
        .map(|site| {
            let dist = distance_to_arc(site, &segments);
            dist >= band_depth && dist < 2.0 * band_depth
        })
        .collect::<Vec<bool>>();

    let region = Region::from_mask(&mask)?;
    // sanity: the beach band is a single connected component of the model
    // graph (the ring around the water band)
    region.check(model.num(), model.graph())?;
    Ok(region)
}

/// The *what* of the coastline: an apply-only [`RegionEffect`] that sets the
/// region's sites to the water.
///
/// The water floor slopes linearly from sea level at the beach rim toward
/// the map edge, where it reaches its deepest point; the depth of that point
/// is [`WATER_DEPTH_SCALE`] times the largest positive pre-apply elevation
/// (the old core coast's `water_depth` convention). The distance from the
/// beach rim is measured as the graph distance to the region's rim (the
/// multi-source [`graph_distances`], the Plateau/Mountain idiom): the rim
/// sites' nearest non-members are the beach band's sites, so the floor
/// follows the actual connections of the model. Every water site is set to
/// its floor (the old core coast overwrote the band, rather than blending,
/// so the water line is the beach line itself — high simulated elevations
/// can never pinch off land pockets inside the band), which also makes the
/// water exactly the region: one connected component, never extending
/// beyond it.
///
/// Only the region's sites are modified: sites outside the band are
/// bit-identical. The effect uses no RNG (the region is fixed and the
/// distances are deterministic shortest paths), so it is deterministic.
#[derive(Clone, Copy, Debug)]
pub struct CoastBehavior;

impl RegionEffect for CoastBehavior {
    fn apply(
        &self,
        region: &Region,
        elevations: &mut [Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionEffectError> {
        let num = graph.order();

        // the distance field from the rim: every site's graph distance to
        // its nearest non-member (the beach band, then the inland)
        let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
        let d = graph_distances(graph, &rim);

        // the water floor's depth, scaled from the largest positive
        // pre-apply elevation (1.0 when there is no land)
        let max_land = elevations.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let k = if max_land.is_finite() && max_land > 0.0 {
            WATER_DEPTH_SCALE * max_land
        } else {
            1.0
        };

        let d_max = region.iter().fold(0.0_f64, |acc, &i| acc.max(d[i]));
        if !d_max.is_finite() {
            // no rim (degenerate: the region is the whole map): a flat
            // water floor at the deepest point
            for &i in region.iter() {
                elevations[i] = -k;
            }
            return Ok(());
        }

        // the water: every site at its floor, sea level at the beach rim
        // and deepest where the band is farthest from the beach (the map
        // edge)
        for &i in region.iter() {
            let t = d[i] / d_max; // 0 at the beach rim, 1 at the map edge
            elevations[i] = -k * t;
        }
        Ok(())
    }
}

/// The *what* of the shoreline: an apply-only [`RegionEffect`] that ramps the
/// beach band's simulated land elevation from sea level at the water line to
/// its full value at the band's outer rim (one more band depth inland), with
/// a smoothstep in between (the old core coast's shoreline blend).
///
/// The distance from the water line is the graph distance to the water
/// region (passed in [`BeachRamp::new`], the multi-source
/// [`graph_distances`]): the water region's sites are the band's rim on the
/// water side, so the distance follows the actual connections of the model.
/// The ramp only attenuates the elevation (`0 ≤ ramp ≤ 1`), so the simulated
/// land stays land: no new water is created in the beach band.
///
/// Only the region's sites are modified: sites outside the beach band are
/// bit-identical. The effect uses no RNG, so it is deterministic.
#[derive(Clone, Debug)]
pub struct BeachRamp {
    /// The water region, whose sites seed the distance-to-water-line field.
    water: Region,
}

impl BeachRamp {
    /// Create the beach ramp for the given water region (the band it ramps
    /// away from).
    pub fn new(water: Region) -> Self {
        Self { water }
    }
}

impl RegionEffect for BeachRamp {
    fn apply(
        &self,
        region: &Region,
        elevations: &mut [Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionEffectError> {
        let d = graph_distances(graph, self.water.sites());

        let d_max = region.iter().fold(0.0_f64, |acc, &i| acc.max(d[i]));
        if !d_max.is_finite() {
            // degenerate: no water region to ramp from — leave the band at
            // its simulated elevation
            return Ok(());
        }

        for &i in region.iter() {
            let t = d[i] / d_max; // 0 at the water line, 1 at the outer rim
            let ramp = t * t * (3.0 - 2.0 * t); // smoothstep
            elevations[i] *= ramp;
        }
        Ok(())
    }
}

/// The seeded perimeter-arc geometry shared by [`water_region`] and
/// [`beach_region`]: the arc's straight segments along the box edges and the
/// band depth in map units. `None` when there is no band (the callers turn
/// that into [RegionError::Empty]).
fn arc_geometry(
    model: &TerrainModel2D,
    width: f64,
    depth: f64,
) -> Option<(Vec<(Site2D, Site2D)>, f64)> {
    assert!(
        width.is_finite() && depth.is_finite() && (0.0..=1.0).contains(&width) && (0.0..=1.0).contains(&depth),
        "the coastline recipe: width and depth must be finite numbers in [0, 1] (got {width}, {depth})"
    );

    // no band: the whole map is land
    if width <= 0.0 || depth <= 0.0 {
        return None;
    }

    let (min, max) = (model.bound_min(), model.bound_max());
    let (w, h) = (max.x - min.x, max.y - min.y);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }

    // how far the beach line (land-water boundary) is from the map edge
    let band_depth = depth * w.min(h);
    if band_depth <= 0.0 {
        return None;
    }

    // a contiguous arc of the perimeter, at a seeded (reproducible) start
    let perimeter = 2.0 * (w + h);
    let arc_length = width * perimeter;
    let mut rng = StdRng::seed_from_u64(COAST_RNG_SEED);
    let start = rng.gen_range(0.0..perimeter);
    let segments = perimeter_arc_segments(min, max, start, arc_length);

    Some((segments, band_depth))
}

/// The Euclidean distance from a site to the arc (the minimum over its
/// segments).
fn distance_to_arc(site: &Site2D, segments: &[(Site2D, Site2D)]) -> f64 {
    segments
        .iter()
        .fold(f64::INFINITY, |d, &(a, b)| d.min(distance_to_segment(site, &a, &b)))
}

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
/// The rounded end caps of the bands fall out of the distance to these
/// segments: points near a cap center are closer to the cap's corner point
/// than to the edge line, so each band bends around it.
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
