use crate::core::units::{Area, Length};

/// A river in the generated terrain: a chain of sites that follows the
/// steepest-descent flow path from its source to an outlet.
#[derive(Debug, Clone)]
pub struct River {
    /// The indices of the sites along the river, ordered from the source
    /// (upstream) to the outlet (downstream).
    pub sites: Vec<usize>,
    /// The total length of the river (the sum of the edge lengths along the path).
    pub length: Length,
    /// The cumulative drainage area at each site of the river (the same order as
    /// [River::sites]).
    pub drainage_areas: Vec<Area>,
}

impl River {
    /// The discharge at each site of the river (the same order as [River::sites]).
    ///
    /// In this model, the discharge is proportional to the cumulative drainage area:
    /// `discharge = runoff_rate * drainage_area`, where `runoff_rate` is the amount
    /// of water produced per unit area (unit: L/T per L^2).
    pub fn discharge(&self, runoff_rate: f64) -> Vec<f64> {
        self.drainage_areas.iter().map(|&a| runoff_rate * a).collect()
    }
}
