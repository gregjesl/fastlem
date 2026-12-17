use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use crate::core::{
    traits::Site,
    units::{Elevation, Length},
};

/// A closed depression (lake) in the terrain: a set of sites whose water cannot
/// flow out of the depression (no downhill neighbour exists on the rim).
///
/// The lake is kept as a closed depression: the stream tree does **not** remove it
/// (no flow-flipping), so the lowest site remains a self-loop root.
pub(crate) struct Lake {
    /// The lowest site of the lake basin (a local minimum of the elevation).
    pub(crate) bottom: usize,
    /// All sites of the lake basin (the sites that drain into the depression).
    pub(crate) sites: Vec<usize>,
}

/// Tree structure for representing the flow of water.
///  - `next` is the next site of each site in the flow.
///  - `lakes` are the closed depressions found in the terrain.
///    Their sites keep a self-loop flow (`next[bottom] == bottom`) so that the
///    depression is preserved as a lake instead of being filled.
pub struct StreamTree {
    pub next: Vec<usize>,
    /// Lakes (closed depressions) found in the terrain.
    pub(crate) lakes: Vec<Lake>,
}

impl StreamTree {
    /// Constructs a stream tree from a given terrain data.
    ///
    /// Each site flows to its steepest downhill neighbour. Sites without a downhill
    /// neighbour form closed depressions (lakes), which are recorded in
    /// [StreamTree::lakes] and **kept** as they are (the flow is not flipped), so
    /// the generator can anchor their elevations at the lake level.
    pub fn construct<S: Site>(
        sites: &[S],
        elevations: &[Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
        outlets: &[usize],
    ) -> Self {
        let num = sites.len();

        // `is_outlet` is a table that indicates whether a site is an outlet or not.
        let is_outlet = Self::create_outlet_table(sites, outlets);

        // `next` is the next site of each site in the flow.
        // A site without a downhill neighbour keeps a self-loop: it is the bottom of a lake.
        let next = Self::construct_initial_stream_tree(num, elevations, graph, &is_outlet);

        // `subroot` is the root of each site in the flow.
        let (subroot, lake_roots) = Self::find_roots(num, &is_outlet, &next);

        // collect the lakes: all sites that drain into a lake root
        let mut lakes = Vec::with_capacity(lake_roots.len());
        lake_roots.iter().for_each(|&root| {
            let sites = (0..num)
                .filter(|&i| subroot[i] == root)
                .collect::<Vec<_>>();
            lakes.push(Lake { bottom: root, sites });
        });

        StreamTree { next, lakes }
    }

    fn create_outlet_table<S: Site>(sites: &[S], outlets: &[usize]) -> Vec<bool> {
        let mut is_outlet = vec![false; sites.len()];
        outlets.iter().for_each(|&i| {
            is_outlet[i] = true;
        });
        is_outlet
    }

    fn construct_initial_stream_tree(
        num: usize,
        elevations: &[Elevation],
        graph: &EdgeAttributedUndirectedGraph<Length>,
        is_outlet: &[bool],
    ) -> Vec<usize> {
        let mut next: Vec<usize> = (0..num).collect();

        (0..num).for_each(|i| {
            if is_outlet[i] {
                return;
            }

            let mut steepest_slope = 0.0;
            graph.neighbors_of(i).iter().for_each(|ja| {
                let j = ja.0;
                if elevations[i] > elevations[j] {
                    let distance = ja.1;
                    let down_hill_slope = (elevations[i] - elevations[j]) / distance;
                    if down_hill_slope > steepest_slope {
                        steepest_slope = down_hill_slope;
                        next[i] = j;
                    }
                }
            });
        });

        next
    }

    /// Finds the root of each site in the flow.
    /// Returns the root table and the list of lake roots
    /// (self-loop sites that are not outlets).
    fn find_roots(num: usize, is_outlet: &[bool], next: &[usize]) -> (Vec<usize>, Vec<usize>) {
        let mut subroot: Vec<Option<usize>> = (0..num)
            .map(|i| if is_outlet[i] { Some(i) } else { None })
            .collect();

        (0..num).for_each(|i| {
            if subroot[i].is_some() {
                return;
            }
            let mut iv = i;
            while subroot[iv].is_none() && iv != next[iv] {
                iv = next[iv];
            }

            // `iv` is either an outlet (subroot set) or a self-loop site (a lake root)
            let ir = subroot[iv].unwrap_or(iv);

            let mut iv = i;
            while subroot[iv].is_none() && iv != next[iv] {
                subroot[iv] = Some(ir);
                iv = next[iv];
            }
            subroot[iv] = Some(ir);
        });

        let subroot: Vec<usize> = subroot.iter().map(|&r| r.unwrap()).collect();
        let lake_roots = (0..num)
            .filter(|&i| next[i] == i && !is_outlet[i])
            .collect::<Vec<_>>();

        (subroot, lake_roots)
    }
}
