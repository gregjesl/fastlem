/// Controls the water at the edge of the map.
///
/// A coast is a *contiguous* arc of the map's perimeter; its location is
/// randomized at generation time with a fixed seed, so it is reproducible.
///
/// ### Properties
///  - `width` is the fraction of the map's perimeter that is coast (unit: -).
///    It must be in the range `[0, 1]`.
///    `0` produces a pure land map; `1` makes an island.
///
///  - `depth` is how far the beach (the land-water boundary) should be from
///    the edge of the map (unit: -), as a fraction of the map's smallest
///    dimension. It must be in the range `[0, 1]`.
///    Water fills the band between the map edge and the beach line.
///
/// Water is below sea level (elevation `0`) and slopes down from the beach
/// line toward the map edge; outside the band the elevations are left as
/// generated (see [fastlem::lem::generator::TerrainGenerator::set_coast]).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Coast {
    pub width: f64,
    pub depth: f64,
}

impl Coast {
    /// Create a coast with the given width and depth (fractions in `[0, 1]`).
    pub fn new(width: f64, depth: f64) -> Self {
        Self { width, depth }
    }
}

/// The seed of the RNG that randomizes the location of the coast.
///
/// Kept fixed (like the other RNGs of the crate) so that generations are
/// reproducible.
pub(crate) const COAST_RNG_SEED: u64 = 0x636F617374; // "coast"
