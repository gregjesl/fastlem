use crate::core::units::{Area, Elevation};

/// A lake in the generated terrain: a closed depression whose water cannot flow out.
///
/// The bottom of the lake is the lowest site of the depression. The water surface
/// is at the level of the spillway, the lowest point of the rim of the depression.
#[derive(Debug, Clone)]
pub struct Lake {
    /// The index of the lowest site of the lake (a local minimum of the elevation).
    pub bottom: usize,
    /// The indices of all sites of the lake basin (the sites that drain into the depression).
    pub sites: Vec<usize>,
    /// The index of the site where the lake spills over its rim (the lowest rim crossing).
    pub spillway: Option<usize>,
    /// The elevation of the water surface (the lowest rim crossing of the depression).
    pub water_level: Elevation,
    /// The surface area of the lake (the total area of all sites of the lake basin).
    pub area: Area,
    /// The volume of the lake (the amount of water stored up to the water surface).
    /// The unit is L^3.
    pub volume: f64,
}
