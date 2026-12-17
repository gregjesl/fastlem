use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::{
    core::units::{Area, Elevation, Length},
    lem::{drainage_basin::DrainageBasin, stream_tree::StreamTree},
};

use super::{
    interpolator::TerrainInterpolator2D, lake::Lake, river::River, sites::Site2D,
};

/// Represents the result of terrain generation includeing the pair of sites and result Elevations.
/// Terrain2D also provides methods to query the interpolated elevations, the lakes
/// and the rivers of the generated terrain.
#[derive(Clone)]
pub struct Terrain2D {
    sites: Vec<Site2D>,
    elevations: Vec<Elevation>,
    interpolator: TerrainInterpolator2D,
    areas: Vec<Area>,
    graph: EdgeAttributedUndirectedGraph<Length>,
    default_outlets: Vec<usize>,
    /// The outlets that were actually used during the generation.
    outlets: Vec<usize>,
}

impl Terrain2D {
    pub(crate) fn new(
        sites: Vec<Site2D>,
        elevations: Vec<Elevation>,
        interpolator: TerrainInterpolator2D,
        areas: Vec<Area>,
        graph: EdgeAttributedUndirectedGraph<Length>,
        default_outlets: Vec<usize>,
        outlets: Vec<usize>,
    ) -> Self {
        Self {
            sites,
            elevations,
            interpolator,
            areas,
            graph,
            default_outlets,
            outlets,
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

    /// The areas of the sites of the terrain.
    pub fn areas(&self) -> &[Area] {
        &self.areas
    }

    /// The default outlets of the terrain.
    pub fn default_outlets(&self) -> &[usize] {
        &self.default_outlets
    }

    /// The outlets that were actually used during the generation.
    pub fn outlets(&self) -> &[usize] {
        &self.outlets
    }

    /// The lakes (closed depressions) of the terrain.
    ///
    /// Each lake is reported with its bottom site, the sites of its basin, its
    /// spillway, water level, surface area and volume.
    /// The lakes are computed from the final elevations of the generated terrain
    /// with the same flow routing that was used during the generation.
    pub fn lakes(&self) -> Vec<Lake> {
        let num = self.elevations.len();

        let stream_tree =
            StreamTree::construct(&self.sites, &self.elevations, &self.graph, &self.outlets);

        // `lake_of` indicates, for each site, the index of the lake it belongs to.
        let mut lake_of: Vec<Option<usize>> = vec![None; num];
        stream_tree.lakes.iter().enumerate().for_each(|(li, lake)| {
            lake.sites.iter().for_each(|&i| {
                lake_of[i] = Some(li);
            });
        });

        stream_tree
            .lakes
            .iter()
            .enumerate()
            .map(|(li, lake)| {
                // water level: the lowest rim crossing (spillway) of the depression
                // (a crossing into the basin of another lake counts as a rim crossing)
                let mut water_level = f64::INFINITY;
                let mut spillway: Option<usize> = None;
                lake.sites.iter().for_each(|&i| {
                    self.graph.neighbors_of(i).iter().for_each(|ja| {
                        let j = ja.0;
                        if lake_of[j] != Some(li) {
                            let sill = self.elevations[i].max(self.elevations[j]);
                            if sill < water_level {
                                water_level = sill;
                                spillway = Some(j);
                            }
                        }
                    });
                });
                // a connected graph always has a rim; fall back to the highest site of the lake
                let water_level = if water_level.is_finite() {
                    water_level
                } else {
                    lake.sites
                        .iter()
                        .map(|&i| self.elevations[i])
                        .fold(f64::NEG_INFINITY, f64::max)
                };

                // the water surface covers the sites of the basin that are below the water level
                let area = lake
                    .sites
                    .iter()
                    .filter(|&&i| self.elevations[i] < water_level)
                    .map(|&i| self.areas[i])
                    .sum();
                let volume = lake
                    .sites
                    .iter()
                    .map(|&i| (water_level - self.elevations[i]).max(0.0) * self.areas[i])
                    .sum();

                Lake {
                    bottom: lake.bottom,
                    sites: lake.sites.clone(),
                    spillway,
                    water_level,
                    area,
                    volume,
                }
            })
            .collect()
    }

    /// The lakes (closed depressions) of the terrain with their rim information:
    /// the bottom, the sites of the basin, the spillway site and the water level.
    fn lake_rims(&self) -> Vec<(usize, Vec<usize>, Option<usize>, Elevation)> {
        let num = self.elevations.len();

        let stream_tree =
            StreamTree::construct(&self.sites, &self.elevations, &self.graph, &self.outlets);

        // `lake_of` indicates, for each site, the index of the lake it belongs to.
        let mut lake_of: Vec<Option<usize>> = vec![None; num];
        stream_tree.lakes.iter().enumerate().for_each(|(li, lake)| {
            lake.sites.iter().for_each(|&i| {
                lake_of[i] = Some(li);
            });
        });

        stream_tree
            .lakes
            .iter()
            .enumerate()
            .map(|(li, lake)| {
                // water level: the lowest rim crossing (spillway) of the depression
                // (a crossing into the basin of another lake counts as a rim crossing)
                let mut water_level = f64::INFINITY;
                let mut spillway: Option<usize> = None;
                lake.sites.iter().for_each(|&i| {
                    self.graph.neighbors_of(i).iter().for_each(|ja| {
                        let j = ja.0;
                        if lake_of[j] != Some(li) {
                            let sill = self.elevations[i].max(self.elevations[j]);
                            if sill < water_level {
                                water_level = sill;
                                spillway = Some(j);
                            }
                        }
                    });
                });
                // a connected graph always has a rim; fall back to the highest site of the lake
                let water_level = if water_level.is_finite() {
                    water_level
                } else {
                    lake.sites
                        .iter()
                        .map(|&i| self.elevations[i])
                        .fold(f64::NEG_INFINITY, f64::max)
                };

                (lake.bottom, lake.sites.clone(), spillway, water_level)
            })
            .collect()
    }

    /// The rivers of the terrain.
    ///
    /// A site is part of a river when its cumulative drainage area (the area of
    /// all sites that drain into it, including the catchments of the lakes that
    /// spill into it) is greater than or equal to `min_drainage_area`.
    /// Each river is a maximal chain of such sites that follows the steepest-descent
    /// flow path from its source to an outlet; rivers are split at confluences, so
    /// the sites of the returned rivers are disjoint.
    /// The rivers are sorted by length in descending order.
    pub fn rivers(&self, min_drainage_area: Area) -> Vec<River> {
        let num = self.elevations.len();

        let stream_tree =
            StreamTree::construct(&self.sites, &self.elevations, &self.graph, &self.outlets);

        // the lakes of the terrain (their catchments drain over the rim)
        let lake_rims = self.lake_rims();
        // `lake_of` indicates, for each site, the index of the lake it belongs to
        let mut lake_of: Vec<Option<usize>> = vec![None; num];
        lake_rims.iter().enumerate().for_each(|(li, (_, sites, _, _))| {
            sites.iter().for_each(|&i| {
                lake_of[i] = Some(li);
            });
        });

        // cumulative drainage areas (the same accumulation used during the generation)
        let mut drainage_areas = self.areas.to_vec();

        // the catchment of a lake drains over the rim into the outside site of the spillway.
        // the spillway site may lie in the basin of another lake; in that case the water
        // keeps spilling over the rim of that lake, so follow the spill chain until the
        // first site that is not part of any lake.
        let mut seen: Vec<u32> = vec![0; num];
        let mut stamp: u32 = 0;
        lake_rims.iter().for_each(|(_, sites, spillway, _)| {
            let lake_area: f64 = sites.iter().map(|&i| self.areas[i]).sum();
            stamp += 1;
            let mut target = *spillway;
            while let Some(j) = target {
                if seen[j] == stamp {
                    break; // a cycle of lakes; attribute the catchment to the last site seen
                }
                seen[j] = stamp;
                match lake_of[j] {
                    Some(li) => {
                        target = lake_rims[li].2; // keep following the spill chain
                    }
                    None => {
                        break; // outside all lakes
                    }
                }
            }
            if let Some(j) = target {
                drainage_areas[j] += lake_area;
            }
        });

        // accumulate the drainage areas along the flow, basin by basin
        // (the roots are the outlets and the bottoms of the lakes)
        let roots: Vec<usize> = self
            .outlets
            .iter()
            .copied()
            .chain(lake_rims.iter().map(|(bottom, _, _, _)| *bottom))
            .collect();
        roots.iter().for_each(|&root| {
            let drainage_basin = DrainageBasin::construct(root, &stream_tree, &self.graph);
            if self.outlets.contains(&root) {
                eprintln!("DEBUG basin of outlet {root}: {} sites", drainage_basin.traversal_len());
            }
            drainage_basin.for_each_downstream(|i| {
                let j = stream_tree.next[i];
                if j != i {
                    drainage_areas[j] += drainage_areas[i];
                }
            });
        });

        // a site is a channel site when it is not in a lake and its drainage area is large enough
        eprintln!("DEBUG rivers: max_drainage={:.1} sum={:.1}", drainage_areas.iter().cloned().fold(0.0, f64::max), drainage_areas.iter().sum::<f64>());
        let is_channel: Vec<bool> = (0..num)
            .map(|i| lake_of[i].is_none() && drainage_areas[i] >= min_drainage_area)
            .collect();

        // the heads: the channel sites without a channel upstream neighbour
        let mut heads: Vec<usize> = (0..num)
            .filter(|&i| {
                is_channel[i]
                    && !self
                        .graph
                        .neighbors_of(i)
                        .iter()
                        .any(|ja| stream_tree.next[ja.0] == i && is_channel[ja.0])
            })
            .collect();
        heads.sort_unstable();

        // trace each river from its head downstream
        let mut rivers: Vec<River> = Vec::new();
        let mut claimed: Vec<bool> = vec![false; num];
        heads.iter().for_each(|&head| {
            if claimed[head] {
                return;
            }

            let mut sites: Vec<usize> = Vec::new();
            let mut length: Length = 0.0;
            let mut drainage: Vec<Area> = Vec::new();

            let mut i = head;
            while !claimed[i] && is_channel[i] {
                sites.push(i);
                drainage.push(drainage_areas[i]);
                claimed[i] = true;

                let j = stream_tree.next[i];
                if j == i {
                    break; // an outlet
                }
                if let (true, edge) = self.graph.has_edge(i, j) {
                    length += edge;
                }
                i = j;
            }

            rivers.push(River {
                sites,
                length,
                drainage_areas: drainage,
            });
        });

        // the longest rivers first
        rivers.sort_by(|a, b| {
            b.length
                .partial_cmp(&a.length)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.sites[0].cmp(&b.sites[0]))
        });

        rivers
    }
}
