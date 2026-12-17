use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use super::units::{Area, Elevation, Length};

pub trait Site: Copy + Clone + Default {
    /// Calculate the distance between two sites.
    fn distance(&self, other: &Self) -> Length;

    /// Calculate the squared distance between two sites.
    fn squared_distance(&self, other: &Self) -> Length;
}

pub trait Model<S: Site, T> {
    fn num(&self) -> usize;
    fn sites(&self) -> &[S];
    fn areas(&self) -> &[Area];
    fn default_outlets(&self) -> &[usize];
    fn graph(&self) -> &EdgeAttributedUndirectedGraph<Length>;
    fn create_terrain_from_result(&self, elevation: &[Elevation]) -> T;
    /// Create a terrain from the result elevations and the outlets that were
    /// actually used during the generation.
    ///
    /// The default implementation ignores the outlets and delegates to
    /// [Model::create_terrain_from_result].
    fn create_terrain_with_outlets(&self, elevation: &[Elevation], _outlets: &[usize]) -> T {
        self.create_terrain_from_result(elevation)
    }
}
