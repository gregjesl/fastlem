//! Edge-length-weighted shortest paths (Dijkstra) on the model graph.
//!
//! These helpers are the graph counterpart of Euclidean distance: terrain
//! features that shape sites by distance should use them so the distance
//! follows the actual connections of the model (water can only flow along
//! graph edges).

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;

use super::units::Length;

/// The shortest graph distance from one seed site to every site of the
/// graph (edge-length-weighted Dijkstra).
///
/// Unreachable sites (disconnected graphs) have distance
/// `f64::INFINITY`. If `seed` is out of range, all distances are
/// `f64::INFINITY`.
pub fn graph_distance(graph: &EdgeAttributedUndirectedGraph<Length>, seed: usize) -> Vec<Length> {
    graph_distances(graph, std::slice::from_ref(&seed))
}

/// The shortest graph distance from a set of seed sites to every site of
/// the graph (multi-source, edge-length-weighted Dijkstra).
///
/// Each site's distance is the minimum over the seed sites. Out-of-range
/// seeds are ignored. Unreachable sites have distance `f64::INFINITY`.
pub fn graph_distances(
    graph: &EdgeAttributedUndirectedGraph<Length>,
    seeds: &[usize],
) -> Vec<Length> {
    let num = graph.order();
    let mut dist = vec![f64::INFINITY; num];
    let mut heap: BinaryHeap<HeapEntry> = BinaryHeap::new();

    for &seed in seeds {
        if seed < num && dist[seed] > 0.0 {
            dist[seed] = 0.0;
            heap.push(HeapEntry(0.0, seed));
        }
    }

    while let Some(HeapEntry(d, i)) = heap.pop() {
        if d > dist[i] {
            continue; // a stale entry
        }
        for &(j, w) in graph.neighbors_of(i) {
            let nd = d + w;
            if nd < dist[j] {
                dist[j] = nd;
                heap.push(HeapEntry(nd, j));
            }
        }
    }
    dist
}

/// A min-heap entry: `(distance, node)`, ordered by distance (then node,
/// so entries are comparable even for equal distances).
#[derive(Clone, Copy)]
struct HeapEntry(Length, usize);

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // `BinaryHeap` is a max-heap, so invert the order to pop the
        // smallest distance first
        self.0
            .partial_cmp(&other.0)
            .unwrap_or(Ordering::Equal)
            .reverse()
            .then_with(|| self.1.cmp(&other.1).reverse())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::surface::{
        builder::TerrainModel2DBuilder, sites::Site2D,
    };
    use crate::core::traits::Model;

    /// A small, deterministic test model (same construction convention as
    /// the other unit tests of the crate).
    fn test_graph() -> EdgeAttributedUndirectedGraph<Length> {
        let model = TerrainModel2DBuilder::from_random_sites(
            200,
            Site2D { x: 0.0, y: 0.0 },
            Site2D { x: 100.0, y: 100.0 },
        )
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
        model.graph().clone()
    }

    #[test]
    fn distances_from_a_seed_are_consistent() {
        let graph = test_graph();
        let seed = 3;
        let dist = graph_distance(&graph, seed);

        assert_eq!(dist[seed], 0.0);
        assert!(
            dist.iter().all(|&d| d.is_finite()),
            "a connected graph must be fully reachable"
        );

        // the triangle inequality holds on every edge
        for i in 0..dist.len() {
            for &(j, w) in graph.neighbors_of(i) {
                assert!(
                    (dist[i] - dist[j]).abs() <= w + 1e-12,
                    "edge ({i}, {j}): |{:.4} - {:.4}| > {w}",
                    dist[i],
                    dist[j]
                );
            }
        }
    }

    #[test]
    fn multi_source_is_the_min_of_single_sources() {
        let graph = test_graph();
        let seeds = [3, 17, 100];
        let multi = graph_distances(&graph, &seeds);
        let singles: Vec<Vec<Length>> = seeds
            .iter()
            .map(|&s| graph_distance(&graph, s))
            .collect();

        assert_eq!(multi[seeds[0]], 0.0);
        assert_eq!(multi[seeds[1]], 0.0);
        assert_eq!(multi[seeds[2]], 0.0);
        for i in 0..graph.order() {
            let expected = singles.iter().map(|d| d[i]).fold(f64::INFINITY, f64::min);
            assert!((multi[i] - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn out_of_range_seeds_are_ignored() {
        let graph = test_graph();
        let num = graph.order();
        let dist = graph_distances(&graph, &[num, num + 1]);
        assert!(dist.iter().all(|&d| d.is_infinite()));
    }
}
