use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::VecDeque;
use thiserror::Error;
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use super::{
    traits::{Model, Site},
    units::Length,
};

/// An error that can occur when constructing or validating a [Region], or
/// when resolving a [RegionSpec] against a model.
#[derive(Error, Debug, PartialEq)]
pub enum RegionError {
    #[error("A region must contain at least one site")]
    Empty,
    #[error("Site index {0} is out of range (the model has fewer sites)")]
    IndexOutOfRange(usize),
    #[error("The disk center site index {0} is out of range")]
    CenterOutOfRange(usize),
    #[error("The disk radius must be a finite, non-negative number (got {0})")]
    InvalidRadius(Length),
    #[error("The blob size must be at least 1 and no greater than the number of sites (got {0})")]
    InvalidSize(usize),
    #[error("The sites of the region do not form a single connected component of the model graph")]
    Disconnected,
}

/// A region of the terrain: a set of node indices into [Model::sites].
///
/// A region is the model-agnostic "where" of a terrain feature: instead of
/// raw 2D geometry (bounding boxes, Euclidean disks, `elevation >= 0`
/// predicates) a feature is described by the set of sites it applies to.
/// Regions are model-agnostic by definition (they hold node indices only);
/// a geometric [RegionSpec] is resolved against a concrete model into a
/// region, and regions are validated with the model graph
/// ([`Region::is_connected`] and [`Region::has_rim`]).
///
/// ### Properties
///  - `sites` holds the node indices, sorted in ascending order
///    (duplicates are dropped by [`Region::new`]).
///  - Membership tests are O(1) (`contains`) via an internal lookup table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    sites: Vec<usize>,
    lookup: Vec<Option<usize>>,
}

impl Region {
    /// Create a region from a set of node indices.
    ///
    /// Duplicates are dropped and the remaining indices are sorted in
    /// ascending order. The indices are
    /// not checked against a model here (the region is model-agnostic);
    /// use [`Region::validate`] with the model's site count afterwards.
    /// Returns [`RegionError::Empty`] if no site is left.
    pub fn new(sites: Vec<usize>) -> Result<Self, RegionError> {
        let mut lookup: Vec<Option<usize>> = Vec::new();
        let mut result: Vec<usize> = Vec::with_capacity(sites.len());
        for &i in &sites {
            if i >= lookup.len() {
                lookup.resize(i + 1, None);
            }
            if lookup[i].is_none() {
                lookup[i] = Some(result.len());
                result.push(i);
            }
        }
        if result.is_empty() {
            return Err(RegionError::Empty);
        }
        result.sort_unstable();
        Ok(Self {
            sites: result,
            lookup,
        })
    }

    /// Create a region from a boolean mask (one entry per site).
    ///
    /// Returns [`RegionError::Empty`] when no site is masked.
    pub fn from_mask(mask: &[bool]) -> Result<Self, RegionError> {
        let sites: Vec<usize> = (0..mask.len()).filter(|&i| mask[i]).collect();
        Self::new(sites)
    }

    /// The node indices of the region.
    pub fn sites(&self) -> &[usize] {
        &self.sites
    }

    /// The number of sites of the region.
    pub fn len(&self) -> usize {
        self.sites.len()
    }

    /// Whether the region contains no site (never true for a built region,
    /// kept for readability in generic code).
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
    }

    /// Whether the site with index `i` is a member of the region. O(1).
    pub fn contains(&self, i: usize) -> bool {
        i < self.lookup.len() && self.lookup[i].is_some()
    }

    /// An iterator over the node indices of the region.
    pub fn iter(&self) -> std::slice::Iter<'_, usize> {
        self.sites.iter()
    }

    /// Validate the region against a model with `num` sites and check that
    /// it is connected in `graph` (range + non-emptiness + connectedness,
    /// in that order).
    ///
    /// This is the check that
    /// [crate::lem::generator::TerrainGenerator]
    /// runs on the regions of every region effect before any mutation.
    pub fn check(
        &self,
        num: usize,
        graph: &EdgeAttributedUndirectedGraph<Length>,
    ) -> Result<(), RegionError> {
        self.validate(num)?;
        if !self.is_connected(graph) {
            return Err(RegionError::Disconnected);
        }
        Ok(())
    }

    /// Validate the region against a model with `num` sites: all indices
    /// must be in range and the region must be non-empty.
    pub fn validate(&self, num: usize) -> Result<(), RegionError> {
        if self.sites.is_empty() {
            return Err(RegionError::Empty);
        }
        let max = *self.sites.iter().max().unwrap_or(&0);
        if max >= num {
            return Err(RegionError::IndexOutOfRange(max));
        }
        Ok(())
    }

    /// Whether the sites of the region form a single connected component
    /// of the model graph (a walk along graph edges can visit them all).
    pub fn is_connected(&self, graph: &EdgeAttributedUndirectedGraph<Length>) -> bool {
        let mut queue: VecDeque<usize> = VecDeque::new();
        let mut visited: Vec<bool> = vec![false; graph.order()];
        let start = self.sites[0];
        queue.push_back(start);
        visited[start] = true;
        let mut count = 1usize;
        while let Some(i) = queue.pop_front() {
            for &(j, _) in graph.neighbors_of(i) {
                if self.contains(j) && !visited[j] {
                    visited[j] = true;
                    count += 1;
                    queue.push_back(j);
                }
            }
        }
        count == self.sites.len()
    }

    /// Whether the region has a rim: at least one graph edge from a member
    /// site to a non-member site. A region without a rim is the whole graph
    /// (or an isolated component with no edge to the outside).
    pub fn has_rim(&self, graph: &EdgeAttributedUndirectedGraph<Length>) -> bool {
        for &i in &self.sites {
            for &(j, _) in graph.neighbors_of(i) {
                if !self.contains(j) {
                    return true;
                }
            }
        }
        false
    }

    /// The sites that are *not* in the region, as a region (the `num`-site
    /// complement). Returns [`RegionError::Empty`] when the region covers
    /// every site.
    pub fn complement(&self, num: usize) -> Result<Self, RegionError> {
        let mut mask = vec![false; num];
        for &i in &self.sites {
            mask[i] = true;
        }
        for m in mask.iter_mut() {
            *m = !*m;
        }
        Self::from_mask(&mask)
    }
}

/// A geometric intent for a region, resolved against a concrete model.
///
/// Resolution needs sites (for the geometry) and the graph (for
/// connectedness), so it is model-aware: any `M: Model<S, T>` can be the
/// target. The resolved region always validates against the model and, for
/// the provided specs, is connected.
#[derive(Debug, Clone, PartialEq)]
pub enum RegionSpec {
    /// All sites within `radius` of the site `center` (Euclidean distance,
    /// unit: L), restricted to the connected component (in the model graph)
    /// that contains the center. The radius must be a finite, non-negative
    /// number.
    Disk { center: usize, radius: Length },
    /// A random contiguous blob of `size` sites, grown from a randomly
    /// chosen start site by repeatedly adding a random neighbor of the
    /// current boundary. The RNG uses a fixed seed, so the result is
    /// reproducible. `size` must be at least 1 and no greater than the
    /// number of sites.
    Random { size: usize },
}

impl RegionSpec {
    /// Resolve the spec against the model into a concrete region.
    pub fn resolve<S, T, M>(&self, model: &M) -> Result<Region, RegionError>
    where
        S: Site,
        M: Model<S, T>,
    {
        match self {
            RegionSpec::Disk { center, radius } => {
                let num = model.num();
                if *center >= num {
                    return Err(RegionError::CenterOutOfRange(*center));
                }
                if !(radius.is_finite() && *radius >= 0.0) {
                    return Err(RegionError::InvalidRadius(*radius));
                }
                let sites = model.sites();
                let graph = model.graph();
                let c = sites[*center];
                let radius2 = radius * radius;

                // all sites inside the disk
                let mut inside: Vec<bool> =
                    sites.iter().map(|s| s.squared_distance(&c) <= radius2).collect();

                // restrict to the connected component containing the center,
                // so the result is always a proper (connected) region
                let mut visited = vec![false; num];
                let mut queue: VecDeque<usize> = VecDeque::new();
                queue.push_back(*center);
                visited[*center] = true;
                while let Some(i) = queue.pop_front() {
                    for &(j, _) in graph.neighbors_of(i) {
                        if inside[j] && !visited[j] {
                            visited[j] = true;
                            queue.push_back(j);
                        }
                    }
                }
                inside = visited;
                Region::from_mask(&inside)
            }
            RegionSpec::Random { size } => {
                let num = model.num();
                if *size == 0 || *size > num {
                    return Err(RegionError::InvalidSize(*size));
                }
                let graph = model.graph();
                let mut rng = StdRng::seed_from_u64(REGION_RNG_SEED);

                let mut mask = vec![false; num];
                let start = rng.gen_range(0..num);
                mask[start] = true;
                let mut count = 1usize;

                // grow the blob: repeatedly add a random unvisited neighbor
                // of the current boundary (deterministic: the frontier is
                // scanned in graph order and the RNG is seeded)
                while count < *size {
                    let mut frontier: Vec<usize> = Vec::new();
                    for (i, &m) in mask.iter().enumerate() {
                        if m {
                            for &(j, _) in graph.neighbors_of(i) {
                                if !mask[j] {
                                    frontier.push(j);
                                }
                            }
                        }
                    }
                    if frontier.is_empty() {
                        break; // the whole connected component is taken
                    }
                    let j = frontier[rng.gen_range(0..frontier.len())];
                    mask[j] = true;
                    count += 1;
                }
                Region::from_mask(&mask)
            }
        }
    }
}

/// The seed of the RNG that randomizes the blobs of `RegionSpec::Random`.
///
/// Kept fixed (like the other RNGs of the crate) so that generations are
/// reproducible.
pub(crate) const REGION_RNG_SEED: u64 = 0x72656769; // "regi"

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::surface::{
        builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D,
    };
    use crate::core::traits::Model;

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

    #[test]
    fn disk_spec_resolves_to_a_connected_region() {
        let model = test_model();
        let num = model.num();
        let center = 17;
        let radius = 25.0;

        let region = RegionSpec::Disk { center, radius }
            .resolve(&model)
            .unwrap();

        assert!(region.contains(center), "the center must be a member");
        region.validate(num).unwrap();
        assert!(region.len() > 1, "a 25-unit disk must contain more sites");
        assert!(
            region.is_connected(model.graph()),
            "the disk component must be connected"
        );
        assert!(region.has_rim(model.graph()), "a partial disk must have a rim");

        // every member is inside the disk
        let c = model.sites()[center];
        let radius2 = radius * radius;
        for &i in region.sites() {
            assert!(
                model.sites()[i].squared_distance(&c) <= radius2,
                "site {i} is outside the disk"
            );
        }
    }

    #[test]
    fn disk_spec_rejects_invalid_center_and_radius() {
        let model = test_model();
        let num = model.num();

        let err = RegionSpec::Disk { center: num, radius: 1.0 }
            .resolve(&model)
            .unwrap_err();
        assert_eq!(err, RegionError::CenterOutOfRange(num));

        for radius in [-1.0, f64::NAN, f64::INFINITY] {
            let err = RegionSpec::Disk { center: 0, radius }
                .resolve(&model)
                .unwrap_err();
            // NaN would fail a direct equality check, so match the variant
            assert!(
                matches!(&err, RegionError::InvalidRadius(_)),
                "expected InvalidRadius for {radius}, got {err:?}"
            );
        }
    }

    #[test]
    fn random_spec_resolves_to_a_connected_blob() {
        let model = test_model();
        let num = model.num();
        let size = 50;

        let region = RegionSpec::Random { size }.resolve(&model).unwrap();

        assert_eq!(region.len(), size);
        region.validate(num).unwrap();
        assert!(region.is_connected(model.graph()));
        assert!(region.has_rim(model.graph()), "a partial blob must have a rim");
    }

    #[test]
    fn random_spec_is_deterministic() {
        let model = test_model();
        let a = RegionSpec::Random { size: 50 }.resolve(&model).unwrap();
        let b = RegionSpec::Random { size: 50 }.resolve(&model).unwrap();
        assert_eq!(a, b, "the blob must be reproducible");
    }

    #[test]
    fn random_spec_rejects_bad_sizes() {
        let model = test_model();
        let num = model.num();

        let err = RegionSpec::Random { size: 0 }
            .resolve(&model)
            .unwrap_err();
        assert_eq!(err, RegionError::InvalidSize(0));

        let err = RegionSpec::Random { size: num + 1 }
            .resolve(&model)
            .unwrap_err();
        assert_eq!(err, RegionError::InvalidSize(num + 1));
    }

    #[test]
    fn region_new_dedupes_and_rejects_empty() {
        let region = Region::new(vec![3, 1, 3, 2]).unwrap();
        assert_eq!(region.sites(), &[1, 2, 3]);
        assert!(region.contains(3) && region.contains(1) && region.contains(2));
        assert!(!region.contains(0) && !region.contains(99));

        assert_eq!(Region::new(vec![]), Err(RegionError::Empty));
    }

    #[test]
    fn validate_catches_out_of_range_indices() {
        let region = Region::new(vec![0, 500]).unwrap();
        let err = region.validate(200).unwrap_err();
        assert_eq!(err, RegionError::IndexOutOfRange(500));
        region.validate(501).unwrap();
    }

    #[test]
    fn complement_partitions_the_sites() {
        let model = test_model();
        let num = model.num();
        let region = RegionSpec::Disk { center: 17, radius: 25.0 }
            .resolve(&model)
            .unwrap();
        assert!(region.len() < num);

        let comp = region.complement(num).unwrap();
        assert_eq!(region.len() + comp.len(), num);
        for &i in region.sites() {
            assert!(!comp.contains(i));
        }
        comp.validate(num).unwrap();
    }

    #[test]
    fn connectedness_and_rim_checks() {
        let model = test_model();
        let graph = model.graph();
        let num = model.num();

        // a single site is trivially connected and has a rim
        let single = Region::new(vec![5]).unwrap();
        assert!(single.is_connected(graph));
        assert!(single.has_rim(graph));

        // two far-apart isolated sites are not connected
        let two = Region::new(vec![5, 199]).unwrap();
        assert!(!two.is_connected(graph));
        assert!(two.has_rim(graph));

        // the whole model is connected and has no rim
        let whole = Region::from_mask(&vec![true; num]).unwrap();
        assert!(whole.is_connected(graph));
        assert!(!whole.has_rim(graph));

        // the complement of the whole model is empty
        assert_eq!(whole.complement(num), Err(RegionError::Empty));
    }
}
