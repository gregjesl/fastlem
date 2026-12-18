use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use super::{coast::Coast, prominence::Prominence, units::{Area, Elevation, Length}};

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

    /// Shape the elevations for the coast at the edge of the map.
    ///
    /// The region between the map edge and the beach line (a band of width
    /// `coast.depth` times the smallest map dimension around a contiguous arc
    /// of the perimeter of length `coast.width` times the perimeter) is put
    /// below sea level (elevation `0`), sloping down from the beach line
    /// toward the map edge; outside the band the elevations are left as
    /// generated.
    ///
    /// The default implementation leaves the elevations unchanged.
    fn apply_coast(&self, _elevations: &mut [Elevation], _coast: &Coast) {}

    /// Shape the elevations for the mountain prominences (distinct peaks).
    ///
    /// Each prominence is placed at a random location **on land** (a site
    /// with elevation ≥ 0, with a fixed seed so it is reproducible) and a
    /// smooth radial bump of its height is added on top of the generated
    /// elevations, so the summit of each prominence is exactly its
    /// [Prominence::prominence] value higher than the surrounding base
    /// terrain.
    ///
    /// The default implementation leaves the elevations unchanged.
    fn apply_prominences(
        &self,
        _elevations: &mut [Elevation],
        _prominences: &[Prominence],
    ) {
    }
}
