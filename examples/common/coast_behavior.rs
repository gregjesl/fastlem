//! The coastline as a [`RegionEffect`] recipe (example-owned).
//!
//! Water is not part of the core generation pipeline: this module re-expresses
//! the classic "coast" map — a water band along the perimeter of the map —
//! in the region-effects vocabulary, as the example-level counterpart of the
//! built-in [`Plateau`](fastlem::lem::effects::plateau::Plateau) and
//! [`Mountain`](fastlem::lem::effects::mountain::Mountain) recipes.
//!
//! The caller chooses *where* the sea is: a non-empty set of the map's
//! cardinal sides ([`CoastSides`] — north, east, south and/or west; all four
//! makes the map an island, none gives no water and the caller skips the
//! effects). *How far* the beach line (land-water boundary) is from the map
//! edge is modulated along the chosen sides by seeded low-frequency fBm,
//! bounded between a minimum and a maximum distance, both as fractions of
//! the map's smallest dimension: at perimeter position `t` the band depth is
//! `D(t) = min + (max − min) × variation × fbm(t)` (see [`band_at`]). The
//! depth is a function of a **shared perimeter coordinate** `t` around the
//! map's bounding box, so adjacent chosen sides agree at their corner and
//! the shoreline is continuous around it. With `min = max` (or
//! `variation = 0`) the beach line is straight, at exactly the constant
//! depth `min` — the classic constant-width band.
//!
//! Distances are axis-aligned: a site's distance to the sea is the minimum
//! of its axis-aligned distances to the chosen sides (e.g.
//! `min(max.y − y, x − min.x)` for north + east), so "distance from the
//! edge" is unambiguous and there is no end-cap geometry.
//!
//! The recipe is built from two regions and two apply-only effects:
//!
//!  - [`water_region`] — the *where* of the water (a [`Region`]): the sites
//!    closer than the local band depth to the nearest chosen side;
//!  - [`beach_region`] — the *where* of the shoreline (a [`Region`]): the
//!    band of sites between one and two local band depths from the nearest
//!    chosen side;
//!  - [`CoastBehavior`] — the *what* on the water region (an apply-only
//!    [`RegionEffect`]): every water site is set to the water floor, which
//!    slopes linearly from sea level at the beach line down to its deepest
//!    point at the map edge;
//!  - [`BeachRamp`] — the *what* on the beach region: the simulated land
//!    elevation is ramped from sea level at the water line to its full value
//!    one band depth inland (a smoothstep), so the water blends into the
//!    land instead of meeting it in a cliff.
//!
//! Together the two effects shape the map exactly as the classic coast: the
//! water is the band itself (a single connected component, never extending
//! beyond it), the land outside it is bit-identical, and the shore is a
//! smooth ramp. The recipe's only randomness is the fixed-seed noise of the
//! beach line ([`COAST_NOISE_SEED`]), so it is deterministic: the same
//! model and parameters always give the same water, and the water's
//! *location* depends only on the chosen sides — not on any seed.
//!
//! Usage (see `examples/coast.rs`):
//!
//! ```rust,ignore
//! let water = water_region(&model, CoastSides::NORTH | CoastSides::EAST, 0.1, 0.5, 1.0).unwrap();
//! let beach = beach_region(&model, CoastSides::NORTH | CoastSides::EAST, 0.1, 0.5, 1.0).unwrap();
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
use noise::{NoiseFn, Perlin};
use std::f64::consts::PI;
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

/// Which sides of the map have sea: any non-empty subset of the cardinal
/// sides of the map's bounding box (all four → an island, none → no water,
/// the caller skips the effects).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoastSides(u8);

impl CoastSides {
    /// The north side (the top edge of the map).
    pub const NORTH: CoastSides = CoastSides(1 << 0);
    /// The east side (the right edge of the map).
    pub const EAST: CoastSides = CoastSides(1 << 1);
    /// The south side (the bottom edge of the map).
    pub const SOUTH: CoastSides = CoastSides(1 << 2);
    /// The west side (the left edge of the map).
    pub const WEST: CoastSides = CoastSides(1 << 3);
    /// No side: no water.
    pub const NONE: CoastSides = CoastSides(0);
    /// All four sides: the map is an island.
    pub const ALL: CoastSides = CoastSides(0b1111);

    /// Whether `side` is part of this set.
    pub fn contains(self, side: CoastSides) -> bool {
        (self.0 & side.0) != 0
    }

    /// Whether this set is empty (no side has sea).
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The union of two side sets.
    pub const fn union(self, other: CoastSides) -> CoastSides {
        CoastSides(self.0 | other.0)
    }
}

impl std::ops::BitOr for CoastSides {
    type Output = CoastSides;

    fn bitor(self, rhs: CoastSides) -> Self::Output {
        self.union(rhs)
    }
}

/// The seed of the Perlin noise that undulates the beach line (kept fixed,
/// the crate's fixed-seed convention — for reproducible generations).
pub const COAST_NOISE_SEED: u32 = 0x736561; // "sea"

/// The water-floor slope: the deepest point of the water floor sits
/// `WATER_DEPTH_SCALE ×` the largest positive pre-apply elevation below sea
/// level (1.0 elevation unit when there is no land) — the same convention
/// the old core coast used.
pub const WATER_DEPTH_SCALE: f64 = 0.5;

/// The *where* of the water: the region of the water band, i.e. the sites
/// closer than the local band depth to the nearest chosen side, around the
/// bounding box of the sites.
///
/// `sides` is the set of cardinal sides that have sea (any non-empty
/// subset; [`CoastSides::ALL`] → an island). `min_depth` and `max_depth`
/// are the nearest and farthest the beach line (land-water boundary) may
/// sit from the map edge, as fractions of the map's smallest dimension
/// (`0 < min_depth ≤ max_depth ≤ 1`), and `variation` (in `[0, 1]`) is how
/// much of the `[min_depth, max_depth]` range the beach line actually uses:
/// at perimeter position `t` the band depth is
/// `D(t) = min_depth + (max_depth − min_depth) × variation × fbm(t)` (the
/// seeded low-frequency fBm of [`band_at`]). `variation = 0` (or
/// `min_depth = max_depth`) gives a straight band at exactly `min_depth` —
/// the classic constant-depth coast.
///
/// The parameters are validated with plain checks (the callers in the
/// examples pass constants); [`CoastSides::NONE`] gives no band and
/// [RegionError::Empty] is returned (the caller should then skip the
/// effect). The result is deterministic for a given model and parameters.
pub fn water_region(
    model: &TerrainModel2D,
    sides: CoastSides,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
) -> Result<Region, RegionError> {
    // the band: the sites closer than the local depth to the nearest
    // chosen side
    let Some(geom) = CoastGeometry::new(model, sides, min_depth, max_depth, variation) else {
        return Err(RegionError::Empty); // no water: the whole map is land
    };
    let mask = model
        .sites()
        .iter()
        .map(|site| {
            let (dist, depth) = geom.distance_and_depth(site);
            dist < depth
        })
        .collect::<Vec<bool>>();

    let region = Region::from_mask(&mask)?;
    // sanity: the band is a single connected component of the model graph
    region.check(model.num(), model.graph())?;
    Ok(region)
}

/// The *where* of the shoreline: the beach band, i.e. the sites between one
/// and two local band depths from the nearest chosen side (the same sides
/// and parameters as the paired [`water_region`]).
///
/// [`BeachRamp`] shapes this band into the smooth transition between the
/// water and the land; it is disjoint from the water region, so the two
/// effects can be applied in either order. The same validation and
/// [RegionError::Empty] convention as [`water_region`] apply.
pub fn beach_region(
    model: &TerrainModel2D,
    sides: CoastSides,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
) -> Result<Region, RegionError> {
    // the beach band: the sites at least one and less than two local
    // depths from the nearest chosen side
    let Some(geom) = CoastGeometry::new(model, sides, min_depth, max_depth, variation) else {
        return Err(RegionError::Empty); // no band
    };
    let mask = model
        .sites()
        .iter()
        .map(|site| {
            let (dist, depth) = geom.distance_and_depth(site);
            dist >= depth && dist < 2.0 * depth
        })
        .collect::<Vec<bool>>();

    let region = Region::from_mask(&mask)?;
    // sanity: the beach band is a single connected component of the model
    // graph (the ring around the water band)
    region.check(model.num(), model.graph())?;
    Ok(region)
}

/// The pair the band builders compare, exposed for callers that want to
/// verify the recipe (the asserts in `examples/coast.rs`): the site's
/// distance to the sea (in map units, the minimum of the axis-aligned
/// distances to the chosen sides) and the local band depth at the site's
/// position on the shared perimeter coordinate (in map units,
/// `D(t) × min(w, h)` with [`water_region`]'s formula).
///
/// The same validation as the builders applies (plain checks; the
/// geometry must exist, i.e. at least one side is chosen).
#[allow(dead_code)] // used by examples/coast.rs, not by every includer
pub fn band_at(
    model: &TerrainModel2D,
    sides: CoastSides,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
    site: &Site2D,
) -> (f64, f64) {
    let geom = CoastGeometry::new(model, sides, min_depth, max_depth, variation)
        .expect("the coastline recipe: at least one side must be chosen");
    geom.distance_and_depth(site)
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

/// The shared geometry of the recipe: the map's bounding box, the chosen
/// sides and the band parameters (depths as fractions of the box's smallest
/// dimension).
struct CoastGeometry {
    sides: CoastSides,
    min: Site2D,
    max: Site2D,
    w: f64,
    h: f64,
    min_dim: f64,
    min_depth: f64,
    max_depth: f64,
    variation: f64,
    perlin: Perlin,
}

impl CoastGeometry {
    /// Build the geometry, validating the parameters with plain checks
    /// (the callers in the examples pass constants). `None` when there is
    /// no band (the callers turn that into [RegionError::Empty]).
    fn new(
        model: &TerrainModel2D,
        sides: CoastSides,
        min_depth: f64,
        max_depth: f64,
        variation: f64,
    ) -> Option<Self> {
        assert!(
            min_depth.is_finite()
                && max_depth.is_finite()
                && variation.is_finite()
                && min_depth > 0.0
                && max_depth <= 1.0
                && min_depth <= max_depth
                && variation >= 0.0
                && variation <= 1.0,
            "the coastline recipe: min_depth, max_depth and variation must be finite, with 0 < min_depth <= max_depth <= 1 and 0 <= variation <= 1 (got {min_depth}, {max_depth}, {variation})"
        );

        // no side has sea: the whole map is land
        if sides.is_empty() {
            return None;
        }

        let (min, max) = (model.bound_min(), model.bound_max());
        let (w, h) = (max.x - min.x, max.y - min.y);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }

        Some(Self {
            sides,
            min,
            max,
            w,
            h,
            min_dim: w.min(h),
            min_depth,
            max_depth,
            variation,
            perlin: Perlin::new(COAST_NOISE_SEED),
        })
    }

    /// The site's distance to the sea (in map units: the minimum of the
    /// axis-aligned distances to the chosen sides) and the local band depth
    /// (in map units: `D(t) × min(w, h)` at the site's position on the
    /// shared perimeter coordinate).
    fn distance_and_depth(&self, site: &Site2D) -> (f64, f64) {
        // the nearest chosen side (a fixed order, so distance ties are
        // deterministic) and the arc-length position s of the site's foot
        // on that side, going around the box from the southwest corner
        // along south, east, north and west
        let mut dist = f64::INFINITY;
        let mut s = 0.0;
        if self.sides.contains(CoastSides::NORTH) {
            let d = self.max.y - site.y;
            if d < dist {
                dist = d;
                s = self.w + self.h + (self.max.x - site.x);
            }
        }
        if self.sides.contains(CoastSides::EAST) {
            let d = self.max.x - site.x;
            if d < dist {
                dist = d;
                s = self.w + (site.y - self.min.y);
            }
        }
        if self.sides.contains(CoastSides::SOUTH) {
            let d = site.y - self.min.y;
            if d < dist {
                dist = d;
                s = site.x - self.min.x;
            }
        }
        if self.sides.contains(CoastSides::WEST) {
            let d = site.x - self.min.x;
            if d < dist {
                dist = d;
                s = 2.0 * self.w + self.h + (self.max.y - site.y);
            }
        }

        // the shared perimeter coordinate, normalized to [0, 1)
        let t = (s / (2.0 * (self.w + self.h))).rem_euclid(1.0);
        let f = self.fbm(t); // the [0, 1] depth factor at t
        let depth =
            (self.min_depth + (self.max_depth - self.min_depth) * self.variation * f)
                * self.min_dim;
        (dist, depth)
    }

    /// The seeded fBm in `[0, 1]` along the shared perimeter coordinate:
    /// two octaves of Perlin ([`COAST_NOISE_SEED`]) sampled around a circle
    /// with three base cycles around the full perimeter (the second octave
    /// doubles the frequency), which makes the signal exactly periodic in
    /// `t` — so the shoreline is continuous at the corners, where adjacent
    /// chosen sides meet.
    fn fbm(&self, t: f64) -> f64 {
        let angle = 3.0 * 2.0 * PI * t;
        let n0 = self.perlin.get([0.5 * angle.cos(), 0.5 * angle.sin()]);
        let n1 = self.perlin.get([0.5 * (2.0 * angle).cos(), 0.5 * (2.0 * angle).sin()]);
        // the octaves (amplitudes 1 and 0.5, normalized by 1.5) in [0, 1]
        0.5 + 0.5 * (n0 + 0.5 * n1) / 1.5
    }
}
