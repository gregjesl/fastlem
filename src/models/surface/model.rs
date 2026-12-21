use rand::{rngs::StdRng, Rng, SeedableRng};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    prominence::{mountain_bell, Prominence, PROMINENCE_RNG_SEED},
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
        Terrain2D::new(
            self.sites.clone(),
            elevations.to_vec(),
            TerrainInterpolator2D::new(&self.sites),
            self.graph.clone(),
        )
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

        // candidates: the land sites (elevation >= 0)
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
                    let t = d2.sqrt() / radius;
                    *elevation += prominence.prominence * mountain_bell(t);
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


