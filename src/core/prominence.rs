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

/// The smooth bell of a mountain bump as a function of the normalized
/// distance `t` to the summit (`t = 0` at the summit):
/// `1` at `t = 0`, `0` at `t = 1`, in between a smooth cosine falloff.
///
/// Shared by the seeded-random peaks of `Model::apply_prominences` and the
/// region-targeted recipes in `fastlem::lem::effects`, so every peak in the
/// crate has the same blend character. For `t` outside `[0, 1]` the value
/// wraps (the callers clamp or restrict `t` to that range).
pub(crate) fn mountain_bell(t: f64) -> f64 {
    0.5 * (1.0 + (std::f64::consts::PI * t).cos())
}

/// The seed of the RNG that randomizes the locations of the prominences.
///
/// Kept fixed (like the other RNGs of the crate) so that generations are
/// reproducible.
pub(crate) const PROMINENCE_RNG_SEED: u64 = 0x70726F6D; // "prom"

#[cfg(test)]
mod tests {
    use super::mountain_bell;

    #[test]
    fn the_bell_is_one_at_the_summit_and_zero_at_the_edge() {
        assert_eq!(mountain_bell(0.0), 1.0, "full prominence at the summit");
        assert_eq!(mountain_bell(1.0), 0.0, "no bump past the radius");
        assert!((mountain_bell(0.5) - 0.5).abs() < 1e-12);

        // strictly decreasing and non-negative on [0, 1]
        let mut t = 0.0;
        let mut previous = mountain_bell(0.0);
        while t < 1.0 {
            t += 0.001;
            let value = mountain_bell(t);
            assert!(value <= previous, "the bell must decay toward the edge");
            assert!(value >= 0.0, "the bell must not dig a depression");
            previous = value;
        }
    }
}
