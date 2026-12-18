use rand::{rngs::StdRng, Rng, SeedableRng};
use std::marker::PhantomData;
use thiserror::Error;

use crate::{
    core::{
        coast::Coast,
        parameters::TopographicalParameters,
        prominence::Prominence,
        region::{Region, RegionError},
        region_effect::{RegionEffect, RegionEffectError},
        traits::{Model, Site},
        units::{Length, Step},
    },
    lem::drainage_basin::DrainageBasin,
    lem::stream_tree,
};

/// The default value of the exponent `m` for calculating stream power.
const DEFAULT_M_EXP: f64 = 0.5;

#[derive(Error, Debug)]
pub enum GenerationError {
    #[error("The number of topographical parameters must be equal to the number of sites")]
    InvalidNumberOfParameters,
    #[error("You must set topographical parameters before generating terrain")]
    ParametersNotSet,
    #[error("You must set `TerrainModel` before generating terrain")]
    ModelNotSet,
    #[error("The stream power exponent `m` must be a finite number greater than zero (got {0})")]
    InvalidMExp(f64),
    #[error("The coast width must be a finite number in the range [0, 1] (got {0})")]
    InvalidCoastWidth(f64),
    #[error("The coast depth must be a finite number in the range [0, 1] (got {0})")]
    InvalidCoastDepth(f64),
    #[error("Each prominence must be a finite, positive number (got {0})")]
    InvalidProminence(f64),
    #[error("The region of the region effect {0} is invalid: {1}")]
    InvalidRegion(usize, #[source] RegionError),
    #[error("A region effect failed: {0}")]
    RegionEffect(#[from] RegionEffectError),
}

/// Provides methods for generating terrain.
///
/// ### Required properties
///  - `model` is the vector representation of the terrain network.
///  - `parameters` is the topographical parameters of sites. Each parameter contains the uplift rates, erodibilities, base elevations and maximum slopes (see [TopographicalParameters] for details).
/// ### Optional properties
///  - `max_iteration` is the maximum number of iterations. If not set, the iterations will be repeated until the elevations of all sites are stable.
///  - `m_exp` is the exponent `m` of the stream power, used to compute the celerity of water as `erodibility * drainage_area^m`. It must be a finite number greater than zero. If not set, the default value `0.5` is used.
///  - `coast` controls the water at the edge of the map (see [Coast]). If not set, the map is a pure land map (no water).
///  - `prominences` are the mountain prominences (distinct peaks) of the terrain (see [Prominence]). If not set (or empty), no peaks are added.
///  - `region_effects` are the user-defined, region-targeted effects (see [RegionEffect]): pairs of a [Region] and a boxed effect. If not set (or empty), no region effects are applied.
///
/// Note: the generator is not `Clone` (region effects are boxed trait
/// objects); it is a builder, consumed by [TerrainGenerator::generate].
///
pub struct TerrainGenerator<S, M, T>
where
    S: Site,
    M: Model<S, T>,
{
    model: Option<M>,
    parameters: Option<Vec<TopographicalParameters>>,
    max_iteration: Option<Step>,
    m_exp: Option<f64>,
    coast: Option<Coast>,
    prominences: Option<Vec<Prominence>>,
    region_effects: Vec<(Region, Box<dyn RegionEffect>)>,
    _phantom: PhantomData<(S, T)>,
}

impl<S, M, T> Default for TerrainGenerator<S, M, T>
where
    S: Site,
    M: Model<S, T>,
{
    fn default() -> Self {
        Self {
            model: None,
            parameters: None,
            max_iteration: None,
            m_exp: None,
            coast: None,
            prominences: None,
            region_effects: Vec::new(),
            _phantom: PhantomData,
        }
    }
}

impl<S, M, T> TerrainGenerator<S, M, T>
where
    S: Site,
    M: Model<S, T>,
{
    /// Set the model that contains the set of sites.
    pub fn set_model(mut self, model: M) -> Self {
        self.model = Some(model);
        self
    }

    /// Set the topographical parameters of sites. See [TopographicalParameters] about the parameters.
    pub fn set_parameters(mut self, parameters: Vec<TopographicalParameters>) -> Self {
        self.parameters = Some(parameters);
        self
    }

    /// Set the maximum number of iterations.
    ///
    /// The iteration(loop) for calculating elevations will be stopped when the number of iterations reaches `max_iteration`.
    /// If not set, the iterations will be repeated until the elevations of all sites are stable.
    pub fn set_max_iteration(mut self, max_iteration: Step) -> Self {
        self.max_iteration = Some(max_iteration);
        self
    }

    /// Set the exponent `m` of the stream power.
    ///
    /// The celerity of water is computed as `erodibility * drainage_area^m`.
    /// `m_exp` must be a finite number greater than zero; otherwise
    /// [GenerationError::InvalidMExp] is returned by [TerrainGenerator::generate].
    /// If not set, the default value `0.5` is used, which reproduces the
    /// original (hardcoded) behavior exactly.
    pub fn set_m_exp(mut self, m_exp: f64) -> Self {
        self.m_exp = Some(m_exp);
        self
    }

    /// Set the water at the edge of the map.
    ///
    /// A coast is a *contiguous* arc of the map's perimeter, whose location
    /// is randomized (with a fixed seed, so it is reproducible) at generation
    /// time. `coast.width` is the fraction of the perimeter that is coast
    /// (`0` is a pure land map, `1` is an island) and `coast.depth` is how
    /// far the beach (land-water boundary) is from the map edge, as a
    /// fraction of the map's smallest dimension.
    ///
    /// Water is below sea level (elevation `0`), fills the band between the
    /// map edge and the beach line and slopes down from the beach line
    /// toward the map edge; outside the band the elevations are left as
    /// generated. Both `width` and `depth` must be finite numbers in the
    /// range `[0, 1]` (otherwise [GenerationError::InvalidCoastWidth] /
    /// [GenerationError::InvalidCoastDepth] is returned by
    /// [TerrainGenerator::generate]). If not set, the map is a pure land map.
    pub fn set_coast(mut self, coast: Coast) -> Self {
        self.coast = Some(coast);
        self
    }

    /// Set the mountain prominences (distinct peaks) of the terrain.
    ///
    /// Each [Prominence] is placed at a random location **on land** (a site
    /// with elevation ≥ 0; with a fixed seed, so it is reproducible) and a
    /// smooth radial bump of its height is added on top of the generated
    /// elevations, so the summit of each prominence is exactly its
    /// [Prominence::prominence] value higher than the surrounding base
    /// terrain. Prominences are placed after the coast is shaped, so they
    /// never end up in water. Each value must be a finite, positive number
    /// (otherwise [GenerationError::InvalidProminence] is returned by
    /// [TerrainGenerator::generate]). If not set (or empty), no peaks are
    /// added.
    pub fn set_prominences(mut self, prominences: Vec<Prominence>) -> Self {
        self.prominences = Some(prominences);
        self
    }

    /// Set the user-defined, region-targeted effects of the terrain.
    ///
    /// Each entry is a pair of a [Region] ("where") and a boxed
    /// [RegionEffect] ("what happens there"). The effects run in two
    /// phases, in **insertion order** (the effect inserted first runs
    /// first):
    ///
    ///  - `RegionEffect::prepare` runs before the simulation, after the
    ///    topographical parameters have been validated, and may rewrite
    ///    them (regimes, outlets, noise fields, ...);
    ///  - `RegionEffect::apply` runs after the simulation, **after the
    ///    coast and the prominences have been shaped**, and may reshape
    ///    the final elevations (bumps, flattening, ...).
    ///
    /// Every region is validated against the model before any mutation
    /// (indices in range, non-emptiness, connectedness; see
    /// [Region::check]), otherwise [GenerationError::InvalidRegion] is
    /// returned. Overlapping regions are legal: at every site, the effect
    /// inserted later runs last and wins (it sees the elevations already
    /// shaped by the earlier effects). A failed effect returns
    /// [GenerationError::RegionEffect]. If not set (or empty), no region
    /// effects are applied.
    ///
    /// The built-in recipes (deterministic exemplars that define the trait
    /// contract by example) live in `fastlem::lem::effects`; currently
    /// [crate::lem::effects::mountain::Mountain] and
    /// [crate::lem::effects::plateau::Plateau].
    pub fn set_region_effects(mut self, region_effects: Vec<(Region, Box<dyn RegionEffect>)>) -> Self {
        self.region_effects = region_effects;
        self
    }

    /// Generate terrain.
    pub fn generate(mut self) -> Result<T, GenerationError> {
        let model = {
            if let Some(model) = &self.model {
                model
            } else {
                return Err(GenerationError::ModelNotSet);
            }
        };

        let (num, sites, areas, graph, default_outlets) = (
            model.num(),
            model.sites(),
            model.areas(),
            model.graph(),
            model.default_outlets(),
        );

        let mut parameters = match self.parameters.take() {
            Some(parameters) if parameters.len() == num => parameters,
            Some(_) => return Err(GenerationError::InvalidNumberOfParameters),
            None => return Err(GenerationError::ParametersNotSet),
        };

        let m_exp = match self.m_exp {
            Some(m_exp) if m_exp.is_finite() && m_exp > 0.0 => m_exp,
            Some(m_exp) => return Err(GenerationError::InvalidMExp(m_exp)),
            None => DEFAULT_M_EXP,
        };

        let coast = match self.coast {
            Some(coast)
                if coast.width.is_finite() && (0.0..=1.0).contains(&coast.width) =>
            {
                if coast.depth.is_finite() && (0.0..=1.0).contains(&coast.depth) {
                    coast
                } else {
                    return Err(GenerationError::InvalidCoastDepth(coast.depth));
                }
            }
            Some(coast) => return Err(GenerationError::InvalidCoastWidth(coast.width)),
            None => Coast::default(),
        };

        let prominences = {
            let prominences = self.prominences.unwrap_or_default();
            for prominence in &prominences {
                if !(prominence.prominence.is_finite() && prominence.prominence > 0.0) {
                    return Err(GenerationError::InvalidProminence(prominence.prominence));
                }
            }
            prominences
        };

        // validate the regions of the region effects before any mutation,
        // then run their pre-simulation parameter generation (insertion
        // order, after the user's parameters are validated)
        let region_effects = self.region_effects;
        for (index, (region, _)) in region_effects.iter().enumerate() {
            if let Err(err) = region.check(num, graph) {
                return Err(GenerationError::InvalidRegion(index, err));
            }
        }
        for (region, effect) in &region_effects {
            effect.prepare(region, &mut parameters);
        }

        let outlets = {
            let outlets = parameters
                .iter()
                .enumerate()
                .filter(|(_, param)| param.is_outlet)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if outlets.is_empty() {
                default_outlets.to_vec()
            } else {
                outlets
            }
        };

        let mut rng: StdRng = SeedableRng::seed_from_u64(0);
        let mut elevations = parameters
            .iter()
            .map(|a| a.base_elevation + rng.gen::<f64>() * f64::EPSILON)
            .collect::<Vec<_>>();

        for _ in 0..self.max_iteration.unwrap_or(u32::MAX) {
            let stream_tree =
                stream_tree::StreamTree::construct(sites, &elevations, graph, &outlets);

            let mut drainage_areas: Vec<f64> = areas.to_vec();
            let mut response_times = vec![0.0; num];
            let mut changed = false;

            // calculate elevations for each drainage basin
            outlets.iter().for_each(|&outlet| {
                // construct drainage basin
                let drainage_basin = DrainageBasin::construct(outlet, &stream_tree, graph);

                // calculate drainage areas
                drainage_basin.for_each_downstream(|i| {
                    let j = stream_tree.next[i];
                    if j != i {
                        drainage_areas[j] += drainage_areas[i];
                    }
                });

                // calculate response times
                drainage_basin.for_each_upstream(|i| {
                    let j = stream_tree.next[i];
                    let distance: Length = {
                        let (ok, edge) = graph.has_edge(i, j);
                        if ok {
                            edge
                        } else {
                            1.0
                        }
                    };
                    let celerity = parameters[i].erodibility * drainage_areas[i].powf(m_exp);
                    response_times[i] += response_times[j] + 1.0 / celerity * distance;
                });

                // calculate elevations
                drainage_basin.for_each_upstream(|i| {
                    let mut new_elevation = elevations[outlet]
                        + parameters[i].uplift_rate
                            * (response_times[i] - response_times[outlet]).max(0.0);

                    // check if the slope is too steep
                    // if max_slope_func is not set, the slope is not checked
                    if let Some(max_slope) = parameters[i].max_slope {
                        let j = stream_tree.next[i];
                        let distance: Length = {
                            let (ok, edge) = graph.has_edge(i, j);
                            if ok {
                                edge
                            } else {
                                1.0
                            }
                        };
                        let max_slope = max_slope.tan();
                        let slope = (new_elevation - elevations[j]) / distance;
                        if slope > max_slope {
                            new_elevation = elevations[j] + max_slope * distance;
                        }
                    }

                    changed |= new_elevation != elevations[i];
                    elevations[i] = new_elevation;
                });
            });

            // calculate elevations for each lake basin
            // a lake is kept as a closed depression: the bottom stays at its base
            // elevation (it is a virtual outlet of the basin) and the floor rises from
            // the bottom as base elevation + uplift * response time.
            stream_tree.lakes.iter().for_each(|lake| {
                // construct the drainage basin of the lake (from the bottom)
                let drainage_basin = DrainageBasin::construct(lake.bottom, &stream_tree, graph);

                // calculate drainage areas within the lake basin
                drainage_basin.for_each_downstream(|i| {
                    let j = stream_tree.next[i];
                    if j != i {
                        drainage_areas[j] += drainage_areas[i];
                    }
                });

                // calculate response times from the bottom
                drainage_basin.for_each_upstream(|i| {
                    if i == lake.bottom {
                        response_times[i] = 0.0;
                    } else {
                        let j = stream_tree.next[i];
                        let distance: Length = {
                            let (ok, edge) = graph.has_edge(i, j);
                            if ok {
                                edge
                            } else {
                                1.0
                            }
                        };
                        let celerity = parameters[i].erodibility * drainage_areas[i].powf(m_exp);
                        response_times[i] = response_times[j] + 1.0 / celerity * distance;
                    }
                });

                // calculate elevations: the floor rises from the bottom (which stays at its base elevation)
                drainage_basin.for_each_upstream(|i| {
                    let mut new_elevation =
                        parameters[i].base_elevation + parameters[i].uplift_rate * response_times[i];

                    // check if the slope is too steep
                    // if max_slope_func is not set, the slope is not checked
                    // the bottom of the lake is a self-loop, so the slope is not checked there
                    if i != lake.bottom {
                        if let Some(max_slope) = parameters[i].max_slope {
                            let j = stream_tree.next[i];
                            let distance: Length = {
                                let (ok, edge) = graph.has_edge(i, j);
                                if ok {
                                    edge
                                } else {
                                    1.0
                                }
                            };
                            let max_slope = max_slope.tan();
                            let slope = (new_elevation - elevations[j]) / distance;
                            if slope > max_slope {
                                new_elevation = elevations[j] + max_slope * distance;
                            }
                        }
                    }

                    changed |= new_elevation != elevations[i];
                    elevations[i] = new_elevation;
                });
            });

            // if the elevations of all sites are stable, break
            if !changed {
                break;
            }
        }

        // shape the elevations for the coast at the edge of the map
        // (a no-op for a pure land map)
        model.apply_coast(&mut elevations, &coast);

        // shape the elevations for the mountain prominences (a no-op if none
        // are set); after the coast, so the peaks are placed on land
        if !prominences.is_empty() {
            model.apply_prominences(&mut elevations, &prominences);
        }

        // shape the elevations with the user-defined region effects
        // (insertion order, after the coast and the prominences)
        for (region, effect) in &region_effects {
            effect.apply(region, &mut elevations, graph)?;
        }

        Ok(model.create_terrain_with_outlets(&elevations, &outlets))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::surface::{
        builder::TerrainModel2DBuilder,
        model::TerrainModel2D,
        sites::Site2D,
    };

    fn test_model() -> (TerrainModel2D, Vec<TopographicalParameters>) {
        let model = TerrainModel2DBuilder::from_random_sites(
            200,
            Site2D {
                x: 0.0,
                y: 0.0,
            },
            Site2D {
                x: 100.0,
                y: 100.0,
            },
        )
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
        let parameters = vec![
            TopographicalParameters::default().set_erodibility(1.0);
            model.num()
        ];
        (model, parameters)
    }

    #[test]
    fn default_m_exp_is_identical_to_explicit_default() {
        let (model, parameters) = test_model();

        let base = TerrainGenerator::default()
            .set_model(model.clone())
            .set_parameters(parameters.clone())
            .generate()
            .unwrap()
            .elevations()
            .to_vec();

        let explicit = TerrainGenerator::default()
            .set_model(model)
            .set_parameters(parameters)
            .set_m_exp(DEFAULT_M_EXP)
            .generate()
            .unwrap()
            .elevations()
            .to_vec();

        assert_eq!(base, explicit);
    }

    #[test]
    fn custom_m_exp_changes_elevations() {
        let (model, parameters) = test_model();

        let half = TerrainGenerator::default()
            .set_model(model.clone())
            .set_parameters(parameters.clone())
            .set_m_exp(0.5)
            .generate()
            .unwrap()
            .elevations()
            .to_vec();

        let one = TerrainGenerator::default()
            .set_model(model)
            .set_parameters(parameters)
            .set_m_exp(1.0)
            .generate()
            .unwrap()
            .elevations()
            .to_vec();

        assert_ne!(half, one);
    }

    #[test]
    fn invalid_m_exp_is_rejected() {
        let (model, parameters) = test_model();

        for m_exp in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let result = TerrainGenerator::default()
                .set_model(model.clone())
                .set_parameters(parameters.clone())
                .set_m_exp(m_exp)
                .generate();
            let err = match result {
                Err(err) => err,
                Ok(_) => panic!("expected InvalidMExp for {m_exp}, got Ok(terrain)"),
            };
            assert!(matches!(err, GenerationError::InvalidMExp(_)));
        }
    }
}
