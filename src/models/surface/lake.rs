use crate::core::{region::Region, units::{Area, Elevation}};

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

impl Lake {
    /// The sites of the lake basin as a [`Region`] (duplicate indices are
    /// dropped). Returns `None` for a lake without sites.
    pub fn region(&self) -> Option<Region> {
        Region::new(self.sites.clone()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_lake(sites: Vec<usize>) -> Lake {
        Lake {
            bottom: sites.first().copied().unwrap_or(0),
            sites,
            spillway: None,
            water_level: 0.0,
            area: 0.0,
            volume: 0.0,
        }
    }

    #[test]
    fn lake_region_dedupes_the_basin_sites() {
        let lake = test_lake(vec![0, 1, 1, 2, 2, 0, 3]);
        let region = lake.region().unwrap();
        assert_eq!(region.sites(), &[0, 1, 2, 3]);
    }

    #[test]
    fn lake_without_sites_has_no_region() {
        assert!(test_lake(vec![]).region().is_none());
    }
}
