use super::units::Elevation;

/// A mountain prominence (a distinct peak) to add to the generated terrain.
///
/// Each prominence is placed at a random location **on land** (a site with
/// elevation ≥ 0, after the coast has been shaped) and a smooth radial bump of
/// height `prominence` is added on top of the generated elevations: the summit
/// site is exactly `prominence` higher than the surrounding base terrain, and
/// the bump decays smoothly to zero over a radius of a few local site
/// spacings.
///
/// Placement uses a fixed seed (like the coast location), so it is
/// reproducible.
///
/// ### Properties
///  - `prominence` is the height of the peak above the surrounding terrain
///    (unit: L). It must be a finite, positive number (see
///    [fastlem::lem::generator::GenerationError::InvalidProminence]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prominence {
    pub prominence: Elevation,
}

impl Prominence {
    /// Create a prominence with the given height above the surrounding terrain.
    pub fn new(prominence: Elevation) -> Self {
        Self { prominence }
    }
}

/// The seed of the RNG that randomizes the locations of the prominences.
///
/// Kept fixed (like the other RNGs of the crate) so that generations are
/// reproducible.
pub(crate) const PROMINENCE_RNG_SEED: u64 = 0x70726F6D; // "prom"
