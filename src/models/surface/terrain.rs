use std::collections::VecDeque;
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    region::Region,
    units::{Elevation, Length},
};

use super::{interpolator::TerrainInterpolator2D, sites::Site2D};

/// Represents the result of terrain generation includeing the pair of sites and result Elevations.
/// Terrain2D also provides methods to query the interpolated elevations and the
/// water region of the generated terrain.
#[derive(Clone)]
pub struct Terrain2D {
    sites: Vec<Site2D>,
    elevations: Vec<Elevation>,
    interpolator: TerrainInterpolator2D,
    graph: EdgeAttributedUndirectedGraph<Length>,
}

impl Terrain2D {
    pub(crate) fn new(
        sites: Vec<Site2D>,
        elevations: Vec<Elevation>,
        interpolator: TerrainInterpolator2D,
        graph: EdgeAttributedUndirectedGraph<Length>,
    ) -> Self {
        Self {
            sites,
            elevations,
            interpolator,
            graph,
        }
    }

    pub fn sites(&self) -> &[Site2D] {
        &self.sites
    }

    pub fn elevations(&self) -> &[Elevation] {
        &self.elevations
    }

    /// Get interpolated elevation.
    pub fn get_elevation(&self, site: &Site2D) -> Option<Elevation> {
        self.interpolator.interpolate(&self.elevations, site)
    }

    /// The graph of the terrain (sites are the nodes, edge weights are the
    /// site-to-site distances). Region validation helpers such as
    /// [`Region::is_connected`] and [`Region::has_rim`] take this graph.
    pub fn graph(&self) -> &EdgeAttributedUndirectedGraph<Length> {
        &self.graph
    }

    /// The water region of the terrain: the largest connected component
    /// (in the terrain graph) of the sites below sea level (elevation < 0).
    ///
    /// Returns `None` when no site is below sea level (a pure land map).
    /// Downstream features should reason over this region instead of the
    /// scalar `elevation >= 0` predicate.
    pub fn water_region(&self) -> Option<Region> {
        let num = self.elevations.len();
        let is_water: Vec<bool> = self.elevations.iter().map(|&e| e < 0.0).collect();
        let mut visited = vec![false; num];
        let mut best: Option<Vec<usize>> = None;

        for i in 0..num {
            if !is_water[i] || visited[i] {
                continue;
            }
            let mut sites = Vec::new();
            let mut queue: VecDeque<usize> = VecDeque::new();
            queue.push_back(i);
            visited[i] = true;
            sites.push(i);
            while let Some(k) = queue.pop_front() {
                for &(j, _) in self.graph.neighbors_of(k) {
                    if is_water[j] && !visited[j] {
                        visited[j] = true;
                        sites.push(j);
                        queue.push_back(j);
                    }
                }
            }
            if best.as_ref().map_or(true, |b| sites.len() > b.len()) {
                best = Some(sites);
            }
        }

        // the loop only finds non-empty components
        best.and_then(|sites| Region::new(sites).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{
            region::RegionSpec,
            traits::Model,
        },
        models::surface::{builder::TerrainModel2DBuilder, sites::Site2D},
    };

    fn test_terrain(elevations: Vec<Elevation>) -> Terrain2D {
        let model = TerrainModel2DBuilder::from_random_sites(
            200,
            Site2D { x: 0.0, y: 0.0 },
            Site2D { x: 100.0, y: 100.0 },
        )
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
        Terrain2D::new(
            model.sites().to_vec(),
            elevations,
            TerrainInterpolator2D::new(model.sites()),
            model.graph().clone(),
        )
    }

    #[test]
    fn water_region_is_none_on_pure_land() {
        let terrain = test_terrain(vec![1.0; 200]);
        assert!(terrain.water_region().is_none());
    }

    #[test]
    fn water_region_is_the_largest_below_sea_level_component() {
        // a disk of water sites (connected by construction) plus one
        // isolated underwater site far from it
        let model = TerrainModel2DBuilder::from_random_sites(
            200,
            Site2D { x: 0.0, y: 0.0 },
            Site2D { x: 100.0, y: 100.0 },
        )
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
        let disk = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();

        let mut elevations = vec![1.0; 200];
        for &i in disk.sites() {
            elevations[i] = -1.0;
        }
        elevations[199] = -1.0; // the isolated site (not a disk member)

        let terrain = test_terrain(elevations);
        let region = terrain.water_region().unwrap();
        assert_eq!(
            region.sites(),
            disk.sites(),
            "the water region must be the largest underwater component"
        );
        region.validate(200).unwrap();
        assert!(region.is_connected(terrain.graph()));
    }
}
