use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::region::{Region, RegionError, RegionSpec};
use fastlem::core::region_effect::{RegionEffect, RegionEffectError};
use fastlem::core::traits::Model;
use fastlem::core::units::Elevation;
use fastlem::core::graph_distance::graph_distances;
use fastlem::lem::effects::mountain::Mountain;
use fastlem::lem::effects::plateau::{Plateau, BLEND_WIDTH_FRACTION};
use fastlem::lem::generator::{GenerationError, TerrainGenerator};
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};
mod voronoi_visualizer;
use voronoi_visualizer::voronoi_visualizer::Visualizer;
extern crate fastlem;

const BOUND_MIN: Site2D = Site2D { x: 0.0, y: 0.0 };
const BOUND_MAX: Site2D = Site2D { x: 100.0, y: 100.0 };
const NUM: usize = 200;
/// The tolerance of the "exactly the requested prominence" checks: the bump
/// is computed exactly at the summit, only the floating-point addition of
/// the base elevation (and the subtraction in this test) can round.
const TOL: f64 = 1e-9;

fn model_and_parameters() -> (TerrainModel2D, Vec<TopographicalParameters>) {
    let model = TerrainModel2DBuilder::from_random_sites(NUM, BOUND_MIN, BOUND_MAX)
        .relaxate_sites(1)
        .unwrap()
        .build()
        .unwrap();
    let parameters = (0..model.num())
        .map(|_| TopographicalParameters::default().set_erodibility(1.0))
        .collect::<Vec<_>>();
    (model, parameters)
}

fn generate(
    model: &TerrainModel2D,
    parameters: &[TopographicalParameters],
    region_effects: Vec<(Region, Box<dyn RegionEffect>)>,
) -> Terrain2D {
    TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.to_vec())
        .set_region_effects(region_effects)
        .generate()
        .unwrap()
}

/// A trivial test effect for `prepare`: it lowers the erodibility of the
/// sites of its region (slower celerity, longer response times), so the
/// final elevations of the region are higher.
struct SetErodibility {
    erodibility: Elevation,
}

impl RegionEffect for SetErodibility {
    fn prepare(&self, region: &Region, parameters: &mut [TopographicalParameters]) {
        for &i in region.sites() {
            parameters[i] = parameters[i].clone().set_erodibility(self.erodibility);
        }
    }
}

/// A trivial test effect for `apply`: it overwrites the elevation of one
/// site (when the site lies in the region), so "later entry wins" and the
/// insertion order can be observed directly.
#[derive(Clone, Copy)]
struct FlatSet {
    site: usize,
    value: Elevation,
}

impl RegionEffect for FlatSet {
    fn apply(
        &self,
        region: &Region,
        elevations: &mut [Elevation],
        _graph: &terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph<f64>,
    ) -> Result<(), RegionEffectError> {
        if region.contains(self.site) {
            elevations[self.site] = self.value;
        }
        Ok(())
    }
}

/// The "deepest" land site of the region, computed the way `Mountain` does:
/// the land site with the largest graph distance to the rim (the nearest
/// non-member), ties broken by the lowest index. `base` holds the elevations
/// the effect sees (the simulation result).
fn deepest_land_site(
    model: &TerrainModel2D,
    region: &Region,
    base: &[Elevation],
) -> Option<usize> {
    let graph = model.graph();
    let num = model.num();
    let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
    let rim_distance = graph_distances(graph, &rim);

    region
        .iter()
        .filter(|&&i| base[i] >= 0.0)
        .max_by(|a, b| {
            let da = rim_distance[**a];
            let db = rim_distance[**b];
            da.partial_cmp(&db).unwrap().then_with(|| b.cmp(a))
        })
        .copied()
}

/// Whether `i` is a strict local maximum of `elevations` on the model graph.
fn is_local_max(model: &TerrainModel2D, elevations: &[f64], i: usize) -> bool {
    model
        .graph()
        .neighbors_of(i)
        .iter()
        .all(|ja| elevations[i] > elevations[ja.0])
}

#[test]
fn no_effects_is_a_no_op() {
    let (model, parameters) = model_and_parameters();

    let plain = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .generate()
        .unwrap();
    let empty = generate(&model, &parameters, Vec::new());

    assert_eq!(
        plain.elevations(),
        empty.elevations(),
        "an empty region-effect list must not change the elevations"
    );
}

#[test]
fn mountain_is_a_peak_in_the_region_at_the_requested_height() {
    const P: f64 = 10.0;
    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();
    region.check(model.num(), model.graph()).unwrap();

    let base_terrain = generate(&model, &parameters, Vec::new());
    let terrain = generate(
        &model,
        &parameters,
        vec![(region.clone(), Box::new(Mountain::new(P)))],
    );

    let base = base_terrain.elevations();
    let elevations = terrain.elevations();

    // the summit is the deterministic deepest land site of the region
    let summit = deepest_land_site(&model, &region, base)
        .expect("the test region must contain a land site");
    assert!(
        region.contains(summit),
        "the summit must lie in the region"
    );
    assert!(
        base[summit] >= 0.0,
        "the summit must be placed on land (base elevation {})",
        base[summit]
    );
    assert!(
        (elevations[summit] - base[summit] - P).abs() <= TOL,
        "the summit must be exactly the requested prominence above its surroundings (got {})",
        elevations[summit] - base[summit]
    );
    assert!(
        is_local_max(&model, elevations, summit),
        "the summit must be a distinct local maximum"
    );

    // only the sites of the region are modified
    for i in 0..base.len() {
        if !region.contains(i) {
            assert_eq!(
                elevations[i], base[i],
                "site {i} is outside the region and must be untouched"
            );
        } else if base[i] >= 0.0 {
            assert!(
                elevations[i] >= base[i] - TOL,
                "site {i}: the mountain must not lower the terrain"
            );
        } else {
            assert_eq!(
                elevations[i], base[i],
                "site {i}: water must stay water"
            );
        }
    }

    // determinism: generating again places the peak in the same spot
    let again = generate(
        &model,
        &parameters,
        vec![(region.clone(), Box::new(Mountain::new(P)))],
    );
    assert_eq!(
        elevations,
        again.elevations(),
        "the Mountain recipe must be deterministic"
    );
}

#[test]
fn mountain_works_alongside_the_coast() {
    const P: f64 = 10.0;
    use fastlem::core::coast::Coast;

    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();

    let with_coast = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_coast(Coast::new(0.5, 0.3));
    let base_terrain = with_coast.generate().unwrap();

    let with_coast_and_mountain = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_coast(Coast::new(0.5, 0.3))
        .set_region_effects(vec![(region.clone(), Box::new(Mountain::new(P)))]);
    let terrain = with_coast_and_mountain.generate().unwrap();

    let base = base_terrain.elevations();
    let elevations = terrain.elevations();

    // the coast is still there: the water sites are untouched
    for i in 0..base.len() {
        if base[i] < 0.0 {
            assert_eq!(
                elevations[i], base[i],
                "site {i}: water must stay water"
            );
        }
    }

    // the summit is placed on land (not in the water band)
    let summit = deepest_land_site(&model, &region, base)
        .expect("the test region must contain a land site");
    assert!(
        base[summit] >= 0.0,
        "the summit must be placed on land (base elevation {})",
        base[summit]
    );
    assert!(
        (elevations[summit] - base[summit] - P).abs() <= TOL,
        "the summit must be exactly the requested prominence above its surroundings (got {})",
        elevations[summit] - base[summit]
    );
    assert!(
        is_local_max(&model, elevations, summit),
        "the summit must be a local maximum"
    );
}

#[test]
fn invalid_regions_are_rejected() {
    let (model, parameters) = model_and_parameters();
    let num = model.num();

    // an empty region cannot even be built
    assert_eq!(Region::new(vec![]), Err(RegionError::Empty));

    // an out-of-range region is rejected before any mutation
    let out_of_range = Region::new(vec![0, num + 5]).unwrap();
    let result = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_region_effects(vec![(
            out_of_range,
            Box::new(FlatSet { site: 0, value: 1.0 }),
        )])
        .generate();
    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("expected an out-of-range region error, got Ok(terrain)"),
    };
    assert!(
        matches!(err, GenerationError::InvalidRegion(0, RegionError::IndexOutOfRange(_))),
        "expected an out-of-range region error, got {err:?}"
    );

    // two far-apart isolated sites are not a single connected region
    let disconnected = Region::new(vec![5, num - 1]).unwrap();
    let result = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_region_effects(vec![(
            disconnected,
            Box::new(FlatSet { site: 5, value: 1.0 }),
        )])
        .generate();
    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("expected a disconnected region error, got Ok(terrain)"),
    };
    assert!(
        matches!(err, GenerationError::InvalidRegion(0, RegionError::Disconnected)),
        "expected a disconnected region error, got {err:?}"
    );

    // the error carries the index of the offending effect
    let valid = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();
    let result = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_region_effects(vec![
            (
                valid,
                Box::new(FlatSet { site: 17, value: 1.0 }),
            ),
            (
                Region::new(vec![num + 1]).unwrap(),
                Box::new(FlatSet { site: 0, value: 1.0 }),
            ),
        ])
        .generate();
    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("expected InvalidRegion for the second effect, got Ok(terrain)"),
    };
    assert!(
        matches!(err, GenerationError::InvalidRegion(1, _)),
        "the second (invalid) effect must be reported with index 1, got {err:?}"
    );
}

#[test]
fn effects_run_in_insertion_order_and_later_entries_win() {
    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();
    let site = region.sites()[0];

    let a = FlatSet {
        site,
        value: 100.0,
    };
    let b = FlatSet {
        site,
        value: 200.0,
    };

    // (a, b): b runs last and wins
    let terrain = generate(
        &model,
        &parameters,
        vec![
            (region.clone(), Box::new(a)),
            (region.clone(), Box::new(b)),
        ],
    );
    assert_eq!(
        terrain.elevations()[site], 200.0,
        "the effect inserted later must win"
    );

    // (b, a): a runs last and wins
    let terrain = generate(
        &model,
        &parameters,
        vec![
            (region.clone(), Box::new(b)),
            (region.clone(), Box::new(a)),
        ],
    );
    assert_eq!(terrain.elevations()[site], 100.0, "the effect inserted later must win");
}

#[test]
fn prepare_runs_before_the_simulation_and_rewrites_the_parameters() {
    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();

    let base_terrain = generate(&model, &parameters, Vec::new());
    let lowered_terrain = generate(
        &model,
        &parameters,
        vec![(region.clone(), Box::new(SetErodibility { erodibility: 0.01 }))],
    );

    let base = base_terrain.elevations();
    let lowered = lowered_terrain.elevations();

    // a lower erodibility in the region slows the celerity, lengthens the
    // response times and lifts the final elevations there: if `prepare`
    // had not run (or had run after the simulation), the terrain would be
    // identical
    let mean = |e: &[f64]| region.iter().map(|&i| e[i]).sum::<f64>() / region.len() as f64;
    assert!(
        mean(lowered) > mean(base),
        "prepare must be able to rewrite the parameters (lowered-erodibility mean {} vs. base mean {})",
        mean(lowered),
        mean(base)
    );
    assert_ne!(
        lowered, base,
        "the rewritten parameters must change the generated terrain"
    );
}

#[test]
fn overlapping_regions_apply_the_effects_sequentially() {
    const P1: f64 = 8.0;
    const P2: f64 = 5.0;
    let (model, parameters) = model_and_parameters();
    // two nested disks: the regions overlap (the smaller is inside the
    // larger one, same center, same connected component)
    let inner = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();
    let outer = RegionSpec::Disk { center: 17, radius: 40.0 }
        .resolve(&model)
        .unwrap();
    let overlap: Vec<usize> = outer
        .iter()
        .copied()
        .filter(|&i| inner.contains(i))
        .collect();
    assert!(
        !overlap.is_empty(),
        "the test regions must overlap"
    );

    let base_terrain = generate(&model, &parameters, Vec::new());
    let inner_only = generate(
        &model,
        &parameters,
        vec![(inner.clone(), Box::new(Mountain::new(P1)))],
    );
    let both = generate(
        &model,
        &parameters,
        vec![
            (inner.clone(), Box::new(Mountain::new(P1))),
            (outer.clone(), Box::new(Mountain::new(P2))),
        ],
    );

    let base = base_terrain.elevations();
    let inner_only = inner_only.elevations();
    let both = both.elevations();

    // the inner mountain is applied first: its summit is exactly P1 above
    // the base terrain, the same as without the outer mountain
    let summit_inner = deepest_land_site(&model, &inner, base).unwrap();
    assert!(
        (inner_only[summit_inner] - base[summit_inner] - P1).abs() <= TOL,
        "the first effect must be applied exactly as if it ran alone"
    );

    // the outer mountain is applied on top (insertion order): its summit is
    // exactly P2 above the terrain shaped by the inner mountain
    let summit_outer = deepest_land_site(&model, &outer, base).unwrap();
    assert!(
        (both[summit_outer] - inner_only[summit_outer] - P2).abs() <= TOL,
        "the second effect must run on top of the first (got {})",
        both[summit_outer] - inner_only[summit_outer]
    );
}

/// The blend width of the region (the same computation `Plateau::apply`
/// does): `BLEND_WIDTH_FRACTION` times the region's graph radius (the
/// largest distance from a member to the rim).
fn blend_width(model: &TerrainModel2D, region: &Region) -> f64 {
    let graph = model.graph();
    let num = model.num();
    let rim: Vec<usize> = (0..num).filter(|&i| !region.contains(i)).collect();
    let rim_distance = graph_distances(graph, &rim);
    let radius = region.iter().fold(0.0_f64, |acc, &i| acc.max(rim_distance[i]));
    BLEND_WIDTH_FRACTION * radius
}

#[test]
fn plateau_flattens_the_region_to_the_clamped_mean() {
    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 25.0 }
        .resolve(&model)
        .unwrap();

    // a non-default regime, so `prepare` rewrites the parameters for real
    let regime = TopographicalParameters::default().set_erodibility(0.3);

    // the pre-apply elevations: the simulation result of the same model
    // with the uniform regime written to the region (what `prepare`
    // produces, with the `apply` phase skipped)
    let pre_apply_parameters: Vec<_> = (0..model.num())
        .map(|i| {
            if region.contains(i) {
                regime.clone()
            } else {
                parameters[i].clone()
            }
        })
        .collect();
    let pre_apply = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(pre_apply_parameters)
        .generate()
        .unwrap();

    let base_terrain = generate(&model, &parameters, Vec::new());
    let terrain = generate(
        &model,
        &parameters,
        vec![(region.clone(), Box::new(Plateau::new(regime)))],
    );

    let pre = pre_apply.elevations();
    let base = base_terrain.elevations();
    let elevations = terrain.elevations();

    // `prepare` actually rewrote the pre-simulation parameters: the
    // pre-apply terrain differs from the no-plateau terrain
    assert_ne!(
        pre, base,
        "the rewritten regime must change the generated terrain"
    );

    // the target: the clamped mean of the region's pre-apply elevations
    let mean = region.iter().map(|&i| pre[i]).sum::<f64>() / region.len() as f64;
    let target = mean.max(0.0);

    // the whole region is flattened exactly to the target (a flat top)
    for &i in region.sites() {
        assert!(
            (elevations[i] - target).abs() <= TOL,
            "site {i}: the plateau top must be the clamped pre-apply mean (got {}, expected {})",
            elevations[i], target
        );
    }

    // no new water: a negative elevation can only come from a negative
    // pre-apply elevation (the target is >= 0 and the blend is a convex
    // combination, so the blend can only lift water, never create it)
    for i in 0..elevations.len() {
        if elevations[i] < 0.0 {
            assert!(
                pre[i] < 0.0,
                "site {i}: no new water may be created (pre-apply {}, got {})",
                pre[i], elevations[i]
            );
        }
    }

    // bit-identical outside the blend band (weight 0 <=> d > w)
    let to_region = graph_distances(model.graph(), region.sites());
    let width = blend_width(&model, &region);
    for i in 0..model.num() {
        if to_region[i] > width {
            assert_eq!(
                elevations[i], pre[i],
                "site {i} is outside the blend band and must be bit-identical"
            );
        } else if !region.contains(i) {
            // inside the band, outside the region: a convex combination of
            // the pre-apply elevation and the target
            assert!(
                elevations[i] >= pre[i].min(target) - 1e-12
                    && elevations[i] <= pre[i].max(target) + 1e-12,
                "site {i}: the band must blend between the pre-apply elevation and the target (got {})",
                elevations[i]
            );
        }
    }

    // determinism: generating again produces the same elevations
    let again = generate(
        &model,
        &parameters,
        vec![(region, Box::new(Plateau::new(TopographicalParameters::default().set_erodibility(0.3))))],
    );
    assert_eq!(
        elevations,
        again.elevations(),
        "the Plateau recipe must be deterministic"
    );
}

#[test]
fn overlapping_plateaus_follow_the_insertion_order() {
    let (model, parameters) = model_and_parameters();
    // two nested disks: the regions overlap (the smaller is inside the
    // larger one, same center, same connected component)
    let inner = RegionSpec::Disk { center: 17, radius: 15.0 }
        .resolve(&model)
        .unwrap();
    let outer = RegionSpec::Disk { center: 17, radius: 40.0 }
        .resolve(&model)
        .unwrap();
    let overlap: Vec<usize> = outer
        .iter()
        .copied()
        .filter(|&i| inner.contains(i))
        .collect();
    assert!(
        !overlap.is_empty(),
        "the test regions must overlap"
    );

    let regime = TopographicalParameters::default().set_erodibility(0.3);

    // the pre-apply state of the `both` run: both `prepare` phases run
    // before the simulation (the inner one writes the regime to the inner
    // sites, then the outer one overwrites it across the whole outer
    // region — inner ⊆ outer, so the union is the outer region), and both
    // `apply` phases run afterwards, in insertion order
    let pre_apply_parameters: Vec<_> = (0..model.num())
        .map(|i| {
            if outer.contains(i) {
                regime.clone()
            } else {
                parameters[i].clone()
            }
        })
        .collect();
    let pre_apply = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(pre_apply_parameters)
        .generate()
        .unwrap();

    let both = generate(
        &model,
        &parameters,
        vec![
            (inner.clone(), Box::new(Plateau::new(regime.clone()))),
            (outer.clone(), Box::new(Plateau::new(regime.clone()))),
        ],
    );

    let both = both.elevations();

    // the state before the outer `apply`: the pre-apply elevations with
    // the inner plateau applied (the insertion order of the `apply` phase)
    let mut state_after_inner = pre_apply.elevations().to_vec();
    Plateau::new(regime.clone())
        .apply(&inner, &mut state_after_inner, model.graph())
        .unwrap();

    // the second (outer) plateau runs last: every site of the outer region
    // ends up exactly at the clamped mean of the terrain shaped by the
    // first plateau (the inner region's flat top is overwritten on the
    // overlap)
    let mean = outer
        .iter()
        .map(|&i| state_after_inner[i])
        .sum::<f64>()
        / outer.len() as f64;
    let target = mean.max(0.0);
    for &i in outer.sites() {
        assert!(
            (both[i] - target).abs() <= TOL,
            "site {i}: the outer plateau must win on the overlap (got {}, expected {})",
            both[i], target
        );
    }
}

#[test]
fn plateau_regions_validate_through_the_shared_machinery() {
    let (model, parameters) = model_and_parameters();
    let num = model.num();

    // an out-of-range region is rejected before any mutation
    let out_of_range = Region::new(vec![num + 3]).unwrap();
    let result = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_region_effects(vec![(
            out_of_range,
            Box::new(Plateau::new(TopographicalParameters::default())),
        )])
        .generate();
    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("expected an out-of-range region error, got Ok(terrain)"),
    };
    assert!(
        matches!(err, GenerationError::InvalidRegion(0, RegionError::IndexOutOfRange(_))),
        "expected an out-of-range region error, got {err:?}"
    );

    // a disconnected region is rejected as well (the same error path as
    // for every other effect)
    let disconnected = Region::new(vec![5, num - 1]).unwrap();
    let result = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_region_effects(vec![(
            disconnected,
            Box::new(Plateau::new(TopographicalParameters::default())),
        )])
        .generate();
    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("expected a disconnected region error, got Ok(terrain)"),
    };
    assert!(
        matches!(err, GenerationError::InvalidRegion(0, RegionError::Disconnected)),
        "expected a disconnected region error, got {err:?}"
    );
}

#[test]
fn test_region_effects_visual() {
    let (model, parameters) = model_and_parameters();
    let region = RegionSpec::Disk { center: 17, radius: 30.0 }
        .resolve(&model)
        .unwrap();

    let terrain = generate(
        &model,
        &parameters,
        vec![(region, Box::new(Mountain::new(12.0)))],
    );

    let sites = terrain.sites();
    let elevations = terrain.elevations();

    let image = Visualizer::new(
        sites
            .iter()
            .enumerate()
            .map(|(i, n)| (Site2D { x: n.x, y: n.y }, elevations[i]))
            .collect::<Vec<(Site2D, f64)>>(),
    )
    .set_x_range(BOUND_MIN.x, BOUND_MAX.x)
    .set_y_range(BOUND_MIN.y, BOUND_MAX.y);

    image
        .render_image(Some(500), None)
        .unwrap()
        .save("image.png")
        .unwrap();
}
