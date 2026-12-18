use fastlem::core::coast::Coast;
use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::prominence::Prominence;
use fastlem::core::traits::{Model, Site};
use fastlem::lem::generator::{GenerationError, TerrainGenerator};
use fastlem::models::surface::{
    builder::TerrainModel2DBuilder, model::TerrainModel2D, sites::Site2D, terrain::Terrain2D,
};
mod voronoi_visualizer;
use voronoi_visualizer::voronoi_visualizer::Visualizer;
extern crate fastlem;

const BOUND_MIN: Site2D = Site2D { x: 0.0, y: 0.0 };
const BOUND_MAX: Site2D = Site2D { x: 200.0, y: 100.0 };
const NUM: usize = 10_000;
/// The tolerance of the "exactly the requested prominence" checks: the bump
/// is computed exactly at the summit, only the floating-point addition of the
/// base elevation (and the subtraction in this test) can round.
const TOL: f64 = 1e-9;

/// The peak radius (in map units) of the current model, the same formula the
/// generator uses: 4 local site spacings.
fn peak_radius() -> f64 {
    let (w, h) = (BOUND_MAX.x - BOUND_MIN.x, BOUND_MAX.y - BOUND_MIN.y);
    4.0 * (w * h / NUM as f64).sqrt()
}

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
    coast: Option<Coast>,
    prominences: &[Prominence],
) -> Terrain2D {
    let mut generator = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.to_vec());
    if let Some(coast) = coast {
        generator = generator.set_coast(coast);
    }
    if !prominences.is_empty() {
        generator = generator.set_prominences(prominences.to_vec());
    }
    generator.generate().unwrap()
}

/// The bump each site received: `with` minus `base` (generated from the same
/// model, with and without the prominences).
fn bumps(base: &[f64], with: &[f64]) -> Vec<f64> {
    base.iter().zip(with).map(|(b, w)| w - b).collect()
}

/// Whether `i` is a strict local maximum of `elevations` on the model graph.
fn is_local_max(model: &TerrainModel2D, elevations: &[f64], i: usize) -> bool {
    model
        .graph()
        .neighbors_of(i)
        .iter()
        .all(|ja| elevations[i] > elevations[ja.0])
}

/// The summit of the prominence with the given value: the (unique) site whose
/// bump is at least the requested prominence and which lies outside the disk
/// of every already-found (larger) summit. The bumps do not overlap, so this
/// is well defined.
fn find_summit(
    sites: &[Site2D],
    bumps: &[f64],
    prominence: f64,
    found_summits: &[usize],
) -> Option<usize> {
    let radius = peak_radius();
    (0..bumps.len()).find(|&i| {
        bumps[i] >= prominence - TOL
            && found_summits
                .iter()
                .all(|&s| sites[i].distance(&sites[s]) >= radius - TOL)
    })
}

#[test]
fn no_prominences_is_a_no_op() {
    let (model, parameters) = model_and_parameters();

    let plain = generate(&model, &parameters, None, &[]);
    let empty = TerrainGenerator::default()
        .set_model(model.clone())
        .set_parameters(parameters.clone())
        .set_prominences(Vec::new())
        .generate()
        .unwrap();

    assert_eq!(
        plain.elevations(),
        empty.elevations(),
        "an empty prominence list must not change the elevations"
    );
}

#[test]
fn prominence_is_a_peak_on_land_at_the_requested_height() {
    const P: f64 = 10.0;
    let (model, parameters) = model_and_parameters();

    let base_terrain = generate(&model, &parameters, None, &[]);
    let terrain = generate(&model, &parameters, None, &[Prominence::new(P)]);

    let base = base_terrain.elevations();
    let elevations = terrain.elevations();
    let sites = terrain.sites();
    let bump = bumps(base, elevations);

    // only land sites are modified, the bump is added (never subtracted),
    // and water stays water
    for i in 0..base.len() {
        if base[i] >= 0.0 {
            assert!(
                bump[i] >= 0.0,
                "site {i}: the bump must not lower the terrain (got {})",
                bump[i]
            );
        } else {
            assert_eq!(
                bump[i], 0.0,
                "site {i}: water must stay water (got bump {})",
                bump[i]
            );
        }
    }

    // the bump reaches exactly the requested prominence, at one single site
    let summit = find_summit(sites, &bump, P, &[]).expect("the summit bump must be exactly the requested prominence");
    assert!(
        (elevations[summit] - base[summit] - P).abs() <= TOL,
        "the summit must be exactly the requested prominence above its surroundings (got {})",
        elevations[summit] - base[summit]
    );

    // the summit is on land ...
    assert!(
        base[summit] >= 0.0,
        "the prominence must be placed on land (summit base elevation {})",
        base[summit]
    );
    // ... and it is a distinct peak: strictly higher than all its neighbours
    assert!(
        is_local_max(&model, elevations, summit),
        "the summit must be a local maximum of the generated terrain"
    );

    // everything outside the peak's footprint is untouched: every site with a
    // non-zero bump lies within the peak radius of the summit
    for i in 0..bump.len() {
        if bump[i] > 0.0 {
            let d = sites[i].distance(&sites[summit]);
            assert!(
                d < peak_radius() + TOL,
                "site {i} was modified but lies {d} from the summit (radius {})",
                peak_radius()
            );
        }
    }

    // determinism: generating again places the peak in the same spot
    let again = generate(&model, &parameters, None, &[Prominence::new(P)]);
    assert_eq!(
        elevations,
        again.elevations(),
        "prominence placement must be deterministic"
    );
}

#[test]
fn multiple_prominences_are_all_respected_at_distinct_peaks() {
    // the largest prominence first, so the smaller ones are not confused
    // with the skirts of the larger peaks
    let mut values: Vec<f64> = vec![12.0, 5.0, 8.0];
    values.sort_by(|a, b| b.partial_cmp(a).unwrap());
    let prominences: Vec<Prominence> = values.iter().map(|&p| Prominence::new(p)).collect();
    let (model, parameters) = model_and_parameters();

    let base_terrain = generate(&model, &parameters, None, &[]);
    let terrain = generate(&model, &parameters, None, &prominences);

    let base = base_terrain.elevations();
    let elevations = terrain.elevations();
    let sites = terrain.sites();
    let bump = bumps(base, elevations);

    let mut found: Vec<usize> = Vec::new();
    for &p in &values {
        let summit = find_summit(sites, &bump, p, &found)
            .unwrap_or_else(|| panic!("no summit with bump >= {p} outside the larger peaks"));
        assert!(
            (elevations[summit] - base[summit] - p).abs() <= TOL,
            "the summit must be exactly the requested prominence above its surroundings (got {})",
            elevations[summit] - base[summit]
        );
        assert!(
            base[summit] >= 0.0,
            "the prominence must be placed on land (summit base elevation {})",
            base[summit]
        );
        assert!(
            is_local_max(&model, elevations, summit),
            "every prominence must be a distinct peak"
        );
        found.push(summit);
    }
}

#[test]
fn prominences_work_alongside_the_coast() {
    const P: f64 = 10.0;
    let coast = Coast::new(0.5, 0.3);
    let (model, parameters) = model_and_parameters();

    // the base terrain with the coast (but without the prominence) is where
    // "on land" is measured
    let base_terrain = generate(&model, &parameters, Some(coast), &[]);
    let terrain = generate(&model, &parameters, Some(coast), &[Prominence::new(P)]);

    let base = base_terrain.elevations();
    let elevations = terrain.elevations();
    let sites = terrain.sites();
    let bump = bumps(base, elevations);

    // the coast is still there: the water sites are untouched
    for i in 0..base.len() {
        if base[i] < 0.0 {
            assert_eq!(bump[i], 0.0, "site {i}: water must stay water");
        }
    }

    let summit = find_summit(sites, &bump, P, &[]).expect("the summit bump must be exactly the requested prominence");
    assert!(
        (elevations[summit] - base[summit] - P).abs() <= TOL,
        "the summit must be exactly the requested prominence above its surroundings (got {})",
        elevations[summit] - base[summit]
    );
    // the peak is placed on land (not in the water band)
    assert!(
        base[summit] >= 0.0,
        "the prominence must be placed on land (summit base elevation {})",
        base[summit]
    );
    assert!(
        is_local_max(&model, elevations, summit),
        "the summit must be a local maximum of the generated terrain"
    );
}

#[test]
fn invalid_prominences_are_rejected() {
    let (model, parameters) = model_and_parameters();
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let result = TerrainGenerator::default()
            .set_model(model.clone())
            .set_parameters(parameters.clone())
            .set_prominences(vec![Prominence::new(value)])
            .generate();
        assert!(
            matches!(result, Err(GenerationError::InvalidProminence(_))),
            "expected an InvalidProminence error for {value}"
        );
    }
}

#[test]
fn test_prominences_visual() {
    let (model, parameters) = model_and_parameters();

    let terrain = generate(
        &model,
        &parameters,
        Some(Coast::new(0.5, 0.3)),
        &[Prominence::new(12.0), Prominence::new(8.0)],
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
