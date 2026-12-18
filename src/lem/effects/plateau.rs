use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    graph_distance::graph_distances,
    parameters::TopographicalParameters,
    region::Region,
    region_effect::{RegionEffect, RegionEffectError},
    units::{Elevation, Length},
};

/// The blend width of a [Plateau], as a fraction of the region's graph
/// radius (the largest graph distance from a member site to the rim):
/// `BLEND_WIDTH_FRACTION * radius`.
///
/// The plateau top itself is flattened exactly (weight 1 at every member
/// site); the width is the band *outside* the region over which the
/// blending decays smoothly from full flattening to no change.
pub const BLEND_WIDTH_FRACTION: f64 = 0.25;

/// A built-in region effect that flattens the given region into a
/// **plateau**: a uniform, relatively flat area for strategic locations
/// (settlements, bases, farms) without any placement logic — the region is
/// the user's choice.
///
/// `Plateau` is the first recipe that uses **both** phases:
///
///  - `prepare` rewrites the region's pre-simulation parameters to a
///    uniform, deterministic regime (`base`): the same
///    [TopographicalParameters] at every site of the region, with no noise.
///    The simulation then evolves the region homogeneously (a gentle,
///    even pre-apply terrain). Note that `base_elevation` of `base` only
///    matters if the region contains outlets (the simulation overwrites it
///    at all other sites on the first pass);
///  - `apply` flattens the region toward the **mean of its pre-apply
///    elevations**, clamped at sea level (0.0): the mean of all the
///    region's elevations as the effect sees them (after the simulation,
///    the coast and the prominences), raised to 0.0 if it is below. The
///    clamp is documented behavior, not an accident: a plateau must never
///    create new water — a region whose mean is below sea level becomes a
///    flat 0.0 shelf. Every member site ends up **exactly** at the target
///    (a perfectly flat top).
///
/// The flattening blends into the surroundings over a band outside the
/// region's rim, by graph distance (the distance follows the actual
/// connections of the model):
///
///  - the weight of a site is `smoothstep(1 − d / w)`, where `d` is the
///    multi-source graph distance from the site to the **nearest member**
///    of the region (0 inside the region) and `w` is the blend width,
///    `BLEND_WIDTH_FRACTION` times the region's graph radius (the largest
///    distance from a member to the rim);
///  - member sites have `d = 0` and weight 1 (the full flattening);
///  - sites outside the region decay smoothly from the rim to weight 0;
///  - sites with weight 0 are skipped entirely, so elevations outside the
///    blend band are **bit-identical** to the no-plateau run.
///
/// `apply` never fails: the region has already been validated by the
/// region-effects machinery (`Region::check`), and the flattening cannot
/// produce an invalid elevation (the target is finite and ≥ 0).
///
/// The recipe uses no RNG at all (the target is the region's own mean and
/// the distances are deterministic shortest paths), so it is deterministic
/// by construction.
///
/// ### Properties
///  - `base` is the uniform pre-simulation regime written to every site of
///    the region (a [TopographicalParameters]); it must be a valid regime
///    (e.g. a finite, positive erodibility), as for any parameter of the
///    simulation.
#[derive(Clone, Debug)]
pub struct Plateau {
    pub base: TopographicalParameters,
}

impl Plateau {
    /// Create a plateau recipe with the given uniform pre-simulation
    /// regime for the region's sites.
    pub fn new(base: TopographicalParameters) -> Self {
        Self { base }
    }
}

/// The smoothstep blend: 0 for `t ≤ 0`, 1 for `t ≥ 1`, smooth in between.
fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl RegionEffect for Plateau {
    fn prepare(&self, region: &Region, parameters: &mut [TopographicalParameters]) {
        for &i in region.sites() {
            parameters[i] = self.base.clone();
        }
    }

    fn apply(
        &self,
        region: &Region,
        elevations: &mut [Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionEffectError> {
        // the target: the mean of the region's pre-apply elevations,
        // clamped at sea level so a plateau never creates new water.
        let mean = region.iter().map(|&i| elevations[i]).sum::<Elevation>()
            / region.len() as Elevation;
        let target = mean.max(0.0);

        // the distance of every site to the region (its nearest member):
        // multi-source Dijkstra seeded with the region's sites. Members
        // have distance 0 (weight 1: the full flattening), the outside
        // decays over the blend band.
        let to_region = graph_distances(graph, region.sites());

        // the region's graph radius: the largest distance from a member to
        // the rim (its nearest non-member), so the blend width is a
        // fraction of the region's size. For a region without a rim (the
        // whole graph) the radius is infinite and there is no outside.
        let num = graph.order();
        let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
        let rim_distance = graph_distances(graph, &rim);
        let radius = region
            .iter()
            .fold(0.0_f64, |acc, &i| acc.max(rim_distance[i]));
        let blend_width = BLEND_WIDTH_FRACTION * radius;

        for i in 0..num {
            let weight = if blend_width > 0.0 {
                smoothstep(1.0 - to_region[i] / blend_width)
            } else {
                // a single-site region (radius 0): only the site itself
                // is flattened
                if to_region[i] == 0.0 {
                    1.0
                } else {
                    0.0
                }
            };
            if weight > 0.0 {
                // lerp toward the target; weight 0 sites are skipped, so
                // the elevations outside the blend band stay bit-identical
                elevations[i] += weight * (target - elevations[i]);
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

    /// All-land elevations: a ramp, so the region mean is well-defined and
    /// different from most individual elevations (the simulation result is
    /// faked; the recipe works on final elevations).
    fn land_elevations(model: &TerrainModel2D) -> Vec<Elevation> {
        model.sites().iter().map(|s| s.x / 10.0).collect()
    }

    /// The blend width of the region (the same computation `apply` does).
    fn blend_width(model: &TerrainModel2D, region: &Region) -> f64 {
        let graph = model.graph();
        let num = model.num();
        let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
        let rim_distance = graph_distances(graph, &rim);
        let radius = region.iter().fold(0.0_f64, |acc, &i| acc.max(rim_distance[i]));
        BLEND_WIDTH_FRACTION * radius
    }

    /// Field-wise equality of parameters (`TopographicalParameters` does
    /// not derive `PartialEq`; the fields are `pub(crate)`, so this test
    /// can compare them directly).
    fn same_params(a: &TopographicalParameters, b: &TopographicalParameters) -> bool {
        a.base_elevation == b.base_elevation
            && a.erodibility == b.erodibility
            && a.uplift_rate == b.uplift_rate
            && a.is_outlet == b.is_outlet
            && a.max_slope == b.max_slope
    }

    #[test]
    fn plateau_flattens_the_region_to_the_clamped_mean() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let mut elevations = land_elevations(&model);

        let mean = region
            .iter()
            .map(|&i| elevations[i])
            .sum::<Elevation>()
            / region.len() as Elevation;
        let target = mean.max(0.0);

        let plateau = Plateau::new(TopographicalParameters::default());
        plateau.apply(&region, &mut elevations, graph).unwrap();

        for &i in region.sites() {
            assert!(
                (elevations[i] - target).abs() < 1e-9,
                "site {i}: the plateau top must be exactly the clamped mean (got {}, expected {})",
                elevations[i], target
            );
        }
        // and the top is flat: every site equal to every other
        let first = elevations[region.sites()[0]];
        for &i in region.sites() {
            assert_eq!(elevations[i], first, "the plateau top must be flat");
        }
    }

    #[test]
    fn plateau_below_sea_level_is_clamped_to_zero() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let num = model.num();

        // the whole map is a seafloor below sea level: the mean is
        // negative, so the target is the clamped 0.0 shelf
        let mut elevations = vec![-1.0; num];

        let plateau = Plateau::new(TopographicalParameters::default());
        plateau.apply(&region, &mut elevations, graph).unwrap();

        for &i in region.sites() {
            assert!(
                elevations[i] >= 0.0 && (elevations[i] - 0.0).abs() < 1e-9,
                "site {i}: the clamped plateau must be a 0.0 shelf (got {})",
                elevations[i]
            );
        }
    }

    #[test]
    fn plateau_is_bit_identical_outside_the_blend_band() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let num = model.num();
        let base = land_elevations(&model);
        let mut elevations = base.clone();

        let plateau = Plateau::new(TopographicalParameters::default());
        plateau.apply(&region, &mut elevations, graph).unwrap();

        let to_region = graph_distances(graph, region.sites());
        let width = blend_width(&model, &region);

        for i in 0..num {
            if to_region[i] > width {
                assert_eq!(
                    elevations[i], base[i],
                    "site {i} is outside the blend band and must be bit-identical"
                );
            } else if !region.contains(i) {
                // inside the band, outside the region: a strict convex
                // combination of the base elevation and the target
                let target = elevations[region.sites()[0]];
                assert!(
                    elevations[i] >= base[i].min(target) - 1e-12
                        && elevations[i] <= base[i].max(target) + 1e-12,
                    "site {i}: the band must blend between the base and the target (got {})",
                    elevations[i]
                );
            }
        }
    }

    #[test]
    fn plateau_creates_no_new_water() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();
        let num = model.num();

        // land with a patch of water inside the region
        let mut elevations = vec![0.0; num];
        for i in 0..num {
            if i % 3 == 0 {
                elevations[i] = -2.0;
            } else if i % 7 == 0 {
                elevations[i] = 5.0;
            }
        }
        let base = elevations.clone();

        let plateau = Plateau::new(TopographicalParameters::default());
        plateau.apply(&region, &mut elevations, graph).unwrap();

        for i in 0..num {
            assert!(
                !(elevations[i] < 0.0) || base[i] < 0.0,
                "site {i}: no new water may be created (base {}, got {})",
                base[i], elevations[i]
            );
        }
        for &i in region.sites() {
            assert!(
                elevations[i] >= 0.0,
                "site {i}: the plateau top must be at or above sea level (got {})",
                elevations[i]
            );
        }
    }

    #[test]
    fn plateau_prepare_writes_the_uniform_regime() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();

        let mut parameters = vec![TopographicalParameters::default(); model.num()];

        let plateau = Plateau::new(
            TopographicalParameters::default().set_erodibility(0.25).set_uplift_rate(0.2),
        );
        plateau.prepare(&region, &mut parameters);

        // every site of the region got the uniform regime
        for &i in region.sites() {
            assert!(
                same_params(&parameters[i], &plateau.base),
                "site {i}: prepare must write the uniform regime"
            );
        }
        // the sites outside the region keep their original parameters
        for i in 0..parameters.len() {
            if !region.contains(i) {
                assert!(
                    same_params(&parameters[i], &TopographicalParameters::default()),
                    "site {i} is outside the region and must keep its parameters"
                );
            }
        }
    }

    #[test]
    fn plateau_is_deterministic() {
        let model = test_model();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        let graph = model.graph();

        let mut a = land_elevations(&model);
        let mut b = land_elevations(&model);
        let plateau = Plateau::new(TopographicalParameters::default());
        plateau.apply(&region, &mut a, graph).unwrap();
        plateau.apply(&region, &mut b, graph).unwrap();
        assert_eq!(a, b, "the recipe must be reproducible");
    }
}
