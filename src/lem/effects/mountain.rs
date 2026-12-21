use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    graph_distance::{graph_distance, graph_distances},
    prominence::mountain_bell,
    region::Region,
    region_effect::{RegionEffect, RegionEffectError},
    units::{Elevation, Length},
};

/// A built-in region effect: one mountain peak placed **inside the given
/// region** instead of at a seeded-random site.
///
/// The peak is the counterpart of [Prominence](crate::core::prominence::Prominence)
/// with a user-chosen "where": the summit is placed at the deterministic
/// "deepest" site of the region — the land site (elevation ≥ 0, in the
/// elevations the effect sees) with the largest graph distance to the rim
/// (the nearest non-member site, via the multi-source [`graph_distances`]),
/// and a smooth radial bump is added on top of the generated elevations:
///
///  - the summit ends up **exactly** `prominence` higher than its
///    surrounding pre-bump terrain (the same guarantee as
///    `Model::apply_prominences`);
///  - the bump decays with the **graph distance from the summit** (the
///    distance follows the actual connections of the model) over a radius
///    equal to the largest graph distance from the summit to a site of the
///    region, so it tapers to zero at the far end of the region;
///  - water sites (elevation < 0) are skipped, so water stays water;
///  - the blend is the shared cosine bell of the prominences
///    (`mountain_bell`), so the peak reads with the same character.
///
/// The placement uses no RNG at all (the summit is the unique deepest site;
/// distance ties are broken by the lowest site index), so the recipe is
/// deterministic by construction.
///
/// `Mountain` implements only the `apply` phase (post-simulation elevation
/// shaping); `prepare` is the default no-op.
///
/// ### Properties
///  - `prominence` is the height of the peak above the surrounding
///    pre-bump terrain (unit: L). It must be a finite, positive number
///    (otherwise [RegionEffectError::InvalidProminence] is returned by
///    `apply`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mountain {
    pub prominence: Elevation,
}

impl Mountain {
    /// Create a mountain with the given height above the surrounding terrain.
    pub fn new(prominence: Elevation) -> Self {
        Self { prominence }
    }
}

impl RegionEffect for Mountain {
    fn apply(
        &self,
        region: &Region,
        elevations: &mut [Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionEffectError> {
        let prominence = self.prominence;
        if !(prominence.is_finite() && prominence > 0.0) {
            return Err(RegionEffectError::InvalidProminence(prominence));
        }

        // the distance of every site to the rim (its nearest non-member):
        // multi-source Dijkstra seeded with the complement of the region.
        // For a member site this is the graph distance to the region's rim.
        let num = graph.order();
        let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
        let rim_distance = graph_distances(graph, &rim);

        // the summit: the land site of the region farthest from the rim
        // (ties broken by the lowest index, so the placement is
        // deterministic and reproducible)
        let mut summit: Option<usize> = None;
        for &i in region.sites() {
            if elevations[i] < 0.0 {
                continue; // water stays water: the peak rises from the land
            }
            let better = match summit {
                Some(s) => {
                    rim_distance[i] > rim_distance[s]
                        || (rim_distance[i] == rim_distance[s] && i < s)
                }
                None => true,
            };
            if better {
                summit = Some(i);
            }
        }
        let summit = match summit {
            Some(summit) => summit,
            None => return Err(RegionEffectError::NoLandSite),
        };

        // the bump radius: the largest graph distance from the summit to a
        // site of the region, so the bell tapers to zero at the far end of
        // the region (a single-site region has radius 0: only the summit
        // receives the full prominence)
        let from_summit = graph_distance(graph, summit);
        let radius = region
            .iter()
            .fold(0.0_f64, |acc, &i| acc.max(from_summit[i]));

        for &i in region.sites() {
            if elevations[i] < 0.0 {
                continue; // water stays water
            }
            let bump = if radius > 0.0 {
                let t = (from_summit[i] / radius).min(1.0);
                prominence * mountain_bell(t)
            } else {
                prominence
            };
            if bump > 0.0 {
                elevations[i] += bump;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::region::RegionSpec;
    use crate::core::traits::Model;
    use crate::models::surface::{
        builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D,
    };

    /// A small, deterministic test model (same construction convention as
    /// the other unit tests of the crate).
    fn test_model() -> TerrainModel2D {
        TerrainModel2DBuilder::from_random_sites(
            200,
            Site2D { x: 0.0, y: 0.0 },
            Site2D { x: 100.0, y: 100.0 },
        )
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap()
    }

    /// All-land elevations (the region effects are applied to the final
    /// elevations; here the simulation result is faked with a simple ramp).
    fn land_elevations(model: &TerrainModel2D) -> Vec<Elevation> {
        model.sites().iter().map(|s| s.x / 10.0).collect()
    }

    #[test]
    fn mountain_summit_is_the_deepest_land_site() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let num = model.num();
        let mut elevations = land_elevations(&model);

        let mountain = Mountain::new(50.0);
        mountain.apply(&region, &mut elevations, graph).unwrap();

        // recompute the expected summit: the land site farthest from the rim
        let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
        let rim_distance = graph_distances(graph, &rim);
        let expected = region
            .iter()
            .filter(|&&i| land_elevations(&model)[i] >= 0.0)
            .max_by(|a, b| {
                let da = rim_distance[**a];
                let db = rim_distance[**b];
                da.partial_cmp(&db).unwrap().then_with(|| b.cmp(a))
            })
            .copied()
            .unwrap();

        // the summit got exactly the requested prominence above its
        // pre-bump elevation, and it is a strict local maximum
        let base = land_elevations(&model);
        assert!(
            (elevations[expected] - base[expected] - 50.0).abs() < 1e-9,
            "the summit must be exactly the requested prominence (got {})",
            elevations[expected] - base[expected]
        );
        for &(j, _) in graph.neighbors_of(expected) {
            assert!(
                elevations[expected] > elevations[j],
                "the summit must be higher than its neighbour {j}"
            );
        }

        // only the sites of the region are modified
        for i in 0..num {
            if !region.contains(i) {
                assert_eq!(
                    elevations[i], base[i],
                    "site {i} is outside the region and must be untouched"
                );
            }
        }
    }

    #[test]
    fn mountain_water_sites_are_untouched() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let num = model.num();

        // half the region is water
        let mut elevations = vec![0.0; num];
        for i in 0..num {
            if i % 2 == 0 {
                elevations[i] = -1.0;
            }
        }

        let mountain = Mountain::new(50.0);
        mountain.apply(&region, &mut elevations, graph).unwrap();

        for &i in region.sites() {
            if i % 2 == 0 {
                assert_eq!(
                    elevations[i], -1.0,
                    "site {i} is water and must stay water"
                );
            }
        }
    }

    #[test]
    fn mountain_all_water_region_is_an_error() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let mut elevations = vec![-1.0; model.num()];

        let result = Mountain::new(50.0).apply(&region, &mut elevations, graph);
        assert_eq!(result, Err(RegionEffectError::NoLandSite));
    }

    #[test]
    fn mountain_rejects_invalid_prominences() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let mut elevations = land_elevations(&model);

        for prominence in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let result = Mountain::new(prominence).apply(&region, &mut elevations, graph);
            assert!(
                matches!(result, Err(RegionEffectError::InvalidProminence(_))),
                "expected InvalidProminence for {prominence}, got {result:?}"
            );
        }
    }

    #[test]
    fn mountain_is_deterministic() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();

        let mut a = land_elevations(&model);
        let mut b = land_elevations(&model);
        Mountain::new(50.0).apply(&region, &mut a, graph).unwrap();
        Mountain::new(50.0).apply(&region, &mut b, graph).unwrap();
        assert_eq!(a, b, "the recipe must be reproducible");
    }
}
