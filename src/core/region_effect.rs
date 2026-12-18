use thiserror::Error;
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use super::{
    parameters::TopographicalParameters,
    region::Region,
    units::{Elevation, Length},
};

/// An error that can occur when a [RegionEffect] is applied to the terrain.
///
/// Built-in effects return the specific variants below; user-defined effects
/// can report their own failures with [RegionEffectError::Message].
#[derive(Error, Debug, PartialEq)]
pub enum RegionEffectError {
    #[error(
        "the region contains no land site (elevation >= 0); the effect has nowhere to be applied"
    )]
    NoLandSite,
    #[error("The mountain's prominence must be a finite, positive number (got {0})")]
    InvalidProminence(Elevation),
    #[error("{0}")]
    Message(String),
}

/// A user-defined, region-targeted effect on the generated terrain.
///
/// Region effects are the public extension point of
/// [crate::lem::generator::TerrainGenerator]: pairs of a [Region]
/// ("where") and a boxed effect ("what happens there") are passed to
/// `TerrainGenerator::set_region_effects` and run in two phases, mirroring
/// the split of the generation pipeline:
///
///  - [`prepare`](RegionEffect::prepare) runs **before the simulation**,
///    after the topographical parameters have been validated, and may
///    rewrite them (regimes, outlets, noise fields, ...).
///  - [`apply`](RegionEffect::apply) runs **after the simulation**, after
///    the coast and the prominences have been shaped, and may reshape the
///    final elevations (bumps, flattening, ...).
///
/// Both phases run in **insertion order**: the effect inserted first runs
/// first. Overlapping regions are legal — at every site, the effect
/// inserted later runs last and "wins" (its `apply` sees the elevations
/// already shaped by the earlier effects and may modify them further).
///
/// ### Properties
///  - The trait is object-safe; effects are stored as
///    `Box<dyn RegionEffect>`.
///  - Effects are **responsible for their own determinism**: the crate
///    never hands an RNG to an effect, so any randomness inside an effect
///    must be seeded by the effect itself. The built-in recipes in
///    `fastlem::lem::effects` follow the crate's fixed-seed convention.
///  - Both phases default to no-ops, so an effect usually implements only
///    one of them.
pub trait RegionEffect {
    /// Pre-simulation parameter generation.
    ///
    /// `parameters` holds the validated topographical parameters of all
    /// sites (1:1 with the model's sites). The effect is expected to
    /// modify only the parameters of the sites of `region`, but all of
    /// them are visible.
    ///
    /// The default implementation does nothing.
    fn prepare(&self, _region: &Region, _parameters: &mut [TopographicalParameters]) {}

    /// Post-simulation elevation shaping.
    ///
    /// `elevations` holds the final elevations of the simulation, with the
    /// coast and the prominences already shaped, so water (elevation
    /// below sea level, `0`) is in its final state. `graph` is the model
    /// graph (edge weight = distance), the same one the simulation ran
    /// on. The effect is expected to modify only the elevations of the
    /// sites of `region`, but all of them are visible.
    ///
    /// The default implementation does nothing.
    fn apply(
        &self,
        _region: &Region,
        _elevations: &mut [Elevation],
        _graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionEffectError> {
        Ok(())
    }
}
