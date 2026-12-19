use fastlem::core::parameters::TopographicalParameters;
use fastlem::core::traits::Model;
use fastlem::lem::generator::TerrainGenerator;
use fastlem::models::surface::{builder::TerrainModel2DBuilder, sites::Site2D};
use noise::{NoiseFn, Perlin};
use rand::{rngs::StdRng, Rng, SeedableRng};
use terrain_graph::edge_attributed_undirected::EdgeAttributedUndirectedGraph;
use voronoice::{BoundingBox, Point, VoronoiBuilder};

extern crate fastlem;

// A probe example: generate the *same* terrain as `terrain_generation_advanced`
// (one seeded Perlin field drives fault/reef warp, plate-vs-continent outlets
// and erodibility; 100x100 domain), then — strictly after generation, with no
// re-generation — detect biomes as clean Voronoi polygons:
//
//   1. classify every site into a biome from its elevation,
//   2. randomly sample ~`SAMPLE_TARGET` sites (guaranteeing at least one site
//      per biome that exists on the map),
//   3. build a Voronoi diagram over the sampled sites (each site owns a cell),
//   4. join adjacent cells that share a biome (no boundary between them), and
//      draw the resulting region outlines on top of the usual hillshaded map.
//
// Rendering the boundaries as Voronoi edges (not per-site dots) keeps the
// overlay crisp and non-pixelated even though the underlying terrain is ~80k
// sites. All detection logic lives in this example (public library API +
// dev-deps only), so the biome definitions can be iterated freely before any
// of it is designed into the core API.
//
// The result is written to `images/out/biomes/biomes.png`.

// --- biome thresholds (all tunable) ---------------------------------------

// The advanced map's elevation distribution is strongly skewed (after the
// lake-removal regression fix: min 0, median ~6.8, p75 ~12.3, p90 ~18.3,
// p95 ~22.4, p99 ~30.1, max ~49.1 — no water for this seed). The four band
// thresholds sit at the natural breakpoints of that distribution (roughly the
// 25th, 60th and 92nd percentiles) so coast / lowlands / highlands / mountains
// are each a coherent band. Re-tune if the seed or the generation setup
// changes.
/// Top of the coast band: land in `[0, COAST_MAX)` is coast (the low coastal
/// fringe near sea level; this seed has no water, so coast is land, not sea).
const COAST_MAX: f64 = 4.0;
/// Top of the lowlands band: land in `[COAST_MAX, LOWLAND_MAX)` is lowlands.
const LOWLAND_MAX: f64 = 10.0;
/// Top of the highlands band: land in `[LOWLAND_MAX, HIGHLAND_MAX)` is
/// highlands, land at `>= HIGHLAND_MAX` is mountains.
const HIGHLAND_MAX: f64 = 20.0;
/// How many sites to sample for the Voronoi diagram (the coarser the sample,
/// the smoother/larger the resulting biome polygons).
const SAMPLE_TARGET: usize = 100;
/// How strongly each biome tints the base map (0 = no tint, 1 = opaque).
const TINT_ALPHA: f64 = 0.35;
/// Fixed seed for the site sampling, so the overlay is reproducible.
const SAMPLE_RNG_SEED: u64 = 0x62696f6d; // "biom"

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Biome {
    Coast,
    Lowlands,
    Highlands,
    Mountains,
}

const NUM_BIOMES: usize = 4;

fn biome_from_index(i: usize) -> Biome {
    match i {
        0 => Biome::Coast,
        1 => Biome::Lowlands,
        2 => Biome::Highlands,
        _ => Biome::Mountains,
    }
}

fn biome_name(b: Biome) -> &'static str {
    match b {
        Biome::Coast => "coast",
        Biome::Lowlands => "lowlands",
        Biome::Highlands => "highlands",
        Biome::Mountains => "mountains",
    }
}

/// Per-biome tint color, blended over the hillshaded base map at `TINT_ALPHA`.
const TINT: [[u8; 3]; NUM_BIOMES] = [
    [225, 210, 160], // coast
    [60, 160, 70], // lowlands
    [190, 140, 50], // highlands
    [170, 170, 210], // mountains
];

/// The dark halo and bright core used to draw the crisp region outlines, so
/// they stay legible over both dark (lowland) and light (mountain) terrain.
const OUTLINE_HALO: [u8; 3] = [40, 40, 40];
const OUTLINE_CORE: [u8; 3] = [255, 255, 255];

fn main() {
    std::fs::create_dir_all("images/out/biomes").unwrap();

    // === generation (copied verbatim from terrain_generation_advanced) =====
    let bound_min = Site2D { x: 0.0, y: 0.0 };
    let bound_max = Site2D { x: 100.0, y: 100.0 };
    let seed = 0;
    let perlin = Perlin::new(seed);
    let num_per_square = 8.0;

    let num = ((bound_max.x - bound_min.x) * (bound_max.y - bound_min.y) * num_per_square) as usize;
    let bound_range = Site2D {
        x: bound_max.x - bound_min.x,
        y: bound_max.y - bound_min.y,
    };

    println!("creating a model...");
    let model = TerrainModel2DBuilder::from_random_sites(num, bound_min, bound_max)
        .relaxate_sites(1)
        .unwrap()
        .add_edge_sites(None, None)
        .unwrap()
        .build()
        .unwrap();

    println!("distributing params...");
    let sites = model.sites().to_vec();

    let max_fault_radius = 35.0;
    let get_fault = |site: &Site2D| -> (f64, f64) {
        let scale = 100.0;
        let modulus = octaved_perlin(&perlin, site.x / scale, site.y / scale, 3, 0.5, 2.0).abs()
            * 2.0
            * max_fault_radius;
        let direction_x = octaved_perlin(
            &perlin,
            (site.x + bound_range.x) / scale,
            (site.y + bound_range.y) / scale,
            4,
            0.6,
            2.2,
        ) * 2.0;
        let direction_y = octaved_perlin(
            &perlin,
            (site.x - bound_range.x) / scale,
            (site.y - bound_range.y) / scale,
            4,
            0.6,
            2.2,
        ) * 2.0;
        (direction_x * modulus, direction_y * modulus)
    };

    let max_reef_radius = 5.0;
    let get_reef = |site: &Site2D| -> (f64, f64) {
        let scale_scale = 800.0;
        let min_scale = 7.5;
        let max_scale = 20.0;
        let scale = octaved_perlin(
            &perlin,
            site.x / scale_scale,
            site.y / scale_scale,
            2,
            0.5,
            2.0,
        )
        .abs()
            * 2.0
            * (max_scale - min_scale)
            + min_scale;
        let modulus_rt =
            octaved_perlin(&perlin, site.x / scale, site.y / scale, 3, 0.5, 2.0).abs() * 2.0;
        let modulus = modulus_rt.powf(3.5) * max_reef_radius;
        let direction_x = octaved_perlin(
            &perlin,
            (site.x + bound_range.x) / scale,
            (site.y + bound_range.y) / scale,
            4,
            0.6,
            2.2,
        );
        let direction_y = octaved_perlin(
            &perlin,
            (site.x - bound_range.x) / scale,
            (site.y - bound_range.y) / scale,
            4,
            0.6,
            2.2,
        );
        (direction_x * modulus, direction_y * modulus)
    };
    let apply_fault = |site: &Site2D| -> Site2D {
        let fault = get_fault(site);
        Site2D { x: site.x + fault.0, y: site.y + fault.1 }
    };
    let apply_reef = |site: &Site2D| -> Site2D {
        let reef = get_reef(site);
        Site2D { x: site.x + reef.0, y: site.y + reef.1 }
    };

    let base_is_outlet = sites
        .iter()
        .map(|site| {
            let site = apply_reef(&apply_fault(site));
            let persistence_scale = 50.;
            let plate_scale = 50.;
            let noise_persistence =
                octaved_perlin(&perlin, site.x / persistence_scale, site.y / persistence_scale, 2, 0.5, 2.0)
                    .abs()
                    * 0.7
                    + 0.3;
            let noise_plate =
                octaved_perlin(&perlin, site.x / plate_scale, site.y / plate_scale, 8, noise_persistence, 2.4) * 0.5
                    + 0.5;
            let continent_scale = 200.;
            let noise_continent =
                octaved_perlin(&perlin, site.x / continent_scale, site.y / continent_scale, 3, 0.5, 1.8) * 0.7
                    + 0.5;
            let ocean_bias = 0.035;
            noise_plate > noise_continent - ocean_bias
        })
        .collect::<Vec<bool>>();

    let start_index = (num + 1..sites.len()).collect::<Vec<_>>();
    let graph = model.graph();
    let is_outlet = determine_outlets(&sites, base_is_outlet, start_index, graph).unwrap();

    println!("generating...");
    let parameters = sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            let site = apply_reef(&apply_fault(site));
            let erodibility_scale = 75.0;
            let noise_erodibility =
                octaved_perlin(&perlin, site.x / erodibility_scale, site.y / erodibility_scale, 5, 0.7, 2.2)
                    .abs()
                    * 4.0
                    + 0.1;
            TopographicalParameters::default()
                .set_erodibility(noise_erodibility)
                .set_is_outlet(is_outlet[i])
        })
        .collect::<Vec<TopographicalParameters>>();

    let terrain = TerrainGenerator::default()
        .set_model(model)
        .set_parameters(parameters)
        .generate()
        .unwrap();

    // === detection: sample sites -> biomes -> Voronoi -> merge =============
    println!("detecting biomes...");
    let elevations: Vec<f64> = terrain.elevations().to_vec();
    let tsites = terrain.sites().to_vec();
    let n = elevations.len();

    // elevation distribution (keeps the thresholds above grounded in data)
    let mut sorted = elevations.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |q: f64| sorted[((sorted.len().saturating_sub(1)) as f64 * q).round() as usize];
    println!(
        "elevation: min {:.2}, p10 {:.2}, p25 {:.2}, p50 {:.2}, p75 {:.2}, p90 {:.2}, p95 {:.2}, max {:.2}",
        sorted[0],
        pct(0.10),
        pct(0.25),
        pct(0.50),
        pct(0.75),
        pct(0.90),
        pct(0.95),
        sorted[sorted.len() - 1],
    );

    // 1. classify every site into a biome from its elevation
    let biome_of: Vec<Biome> = elevations.iter().map(|&e| classify(e)).collect();
    let present_biomes: Vec<Biome> = (0..NUM_BIOMES)
        .map(biome_from_index)
        .filter(|b| biome_of.iter().any(|&x| x == *b))
        .collect();

    // 2. sample ~SAMPLE_TARGET sites, guaranteeing >= 1 per present biome
    let mut rng = StdRng::seed_from_u64(SAMPLE_RNG_SEED);
    let mut chosen_mask = vec![false; n];
    let mut sample: Vec<usize> = Vec::with_capacity(SAMPLE_TARGET);
    // one anchor per present biome (so rare classes are never missed)
    for &biome in &present_biomes {
        let candidates: Vec<usize> = (0..n).filter(|&i| biome_of[i] == biome).collect();
        let idx = candidates[rng.gen_range(0..candidates.len())];
        if !chosen_mask[idx] {
            chosen_mask[idx] = true;
            sample.push(idx);
        }
    }
    // fill the rest randomly until we reach the target
    while sample.len() < SAMPLE_TARGET && sample.len() < n {
        let idx = rng.gen_range(0..n);
        if !chosen_mask[idx] {
            chosen_mask[idx] = true;
            sample.push(idx);
        }
    }

    // 3. build the Voronoi diagram over the sampled sites
    let sample_pts: Vec<Point> = sample
        .iter()
        .map(|&i| Point { x: tsites[i].x, y: tsites[i].y })
        .collect();
    let sample_biome: Vec<Biome> = sample.iter().map(|&i| biome_of[i]).collect();

    let voronoi = VoronoiBuilder::default()
        .set_sites(sample_pts.clone())
        .set_bounding_box(BoundingBox::new(
            Point { x: bound_range.x / 2.0, y: bound_range.y / 2.0 },
            bound_range.x,
            bound_range.y,
        ))
        .build()
        .expect("failed to build the Voronoi diagram");

    // map each Voronoi cell (by site position) to its biome, so the cell order
    // matches `sample` even if the builder drops/reorders border sites
    let voronoi_sites = voronoi.sites().clone();
    let v = voronoi_sites.len();
    let mut cell_biome: Vec<Biome> = vec![Biome::Lowlands; v];
    for (i, p) in voronoi_sites.iter().enumerate() {
        let si = sample_pts
            .iter()
            .position(|q| (q.x - p.x).abs() < 1e-6 && (q.y - p.y).abs() < 1e-6)
            .expect("sampled site must be present in the diagram");
        cell_biome[i] = sample_biome[si];
    }

    // 4. merge adjacent cells of the same biome (connected components), and
    //    collect the inter-biome edges to draw as outlines
    let cell_vertices = voronoi.cells().clone();
    let all_vertices = voronoi.vertices().clone();
    let mut visited = vec![false; v];
    let mut region_sizes: Vec<Vec<usize>> = vec![Vec::new(); NUM_BIOMES];
    for i in 0..v {
        if visited[i] {
            continue;
        }
        let biome = cell_biome[i];
        let mut size = 0usize;
        let mut stack = vec![i];
        visited[i] = true;
        while let Some(k) = stack.pop() {
            size += 1;
            for nb in voronoi.cell(k).iter_neighbors() {
                if !visited[nb] && cell_biome[nb] == biome {
                    visited[nb] = true;
                    stack.push(nb);
                }
            }
        }
        region_sizes[biome as usize].push(size);
    }

    println!(
        "sampled {} sites; present biomes: {}",
        sample.len(),
        present_biomes
            .iter()
            .map(|&b| biome_name(b))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for &biome in &present_biomes {
        let sizes = &region_sizes[biome as usize];
        let min = sizes.iter().min().copied().unwrap_or(0);
        let max = sizes.iter().max().copied().unwrap_or(0);
        let cells = sizes.iter().sum::<usize>();
        println!(
            "  {:<10}: {} cells, {} merged region(s), size [{min}, {max}] cells ({:.1}%)",
            biome_name(biome),
            cells,
            sizes.len(),
            cells as f64 / v as f64 * 100.0,
        );
    }

    // === rendering: hillshaded base map + biome tint + crisp outlines ======
    println!("rendering...");
    let colormap_warm: (Vec<[u8; 3]>, Vec<f64>) = (
        vec![[50, 110, 150], [200, 200, 180], [100, 150, 70], [90, 120, 65], [210, 210, 210]],
        vec![0.0, 0.2, 0.6, 25.0, 35.0],
    );
    let colormap_dry: (Vec<[u8; 3]>, Vec<f64>) = (
        vec![[50, 110, 150], [200, 200, 180], [200, 190, 140], [140, 110, 80], [60, 60, 30], [210, 210, 210]],
        vec![0.0, 0.2, 0.6, 10.0, 25.0, 35.0],
    );
    let colormap_table = (vec![colormap_warm, colormap_dry], vec![0.35, 0.55]);

    let get_color = |site: Site2D, elevation: f64| -> [u8; 3] {
        let climate_scale = 75.0;
        let site = apply_fault(&site);
        let noise_climate =
            octaved_perlin(&perlin, site.x / climate_scale, site.y / climate_scale, 7, 0.6, 2.4) + 0.5;
        let (colormap_a, colormap_b) = get_surounding_index(&colormap_table.1, noise_climate);
        if colormap_a == colormap_b {
            return get_interporated_color(
                &colormap_table.0[colormap_a].0,
                &colormap_table.0[colormap_a].1,
                elevation,
            );
        }
        let (color_a, color_b) = (
            get_interporated_color(
                &colormap_table.0[colormap_a].0,
                &colormap_table.0[colormap_a].1,
                elevation,
            ),
            get_interporated_color(
                &colormap_table.0[colormap_b].0,
                &colormap_table.0[colormap_b].1,
                elevation,
            ),
        );
        let prop = (noise_climate - colormap_table.1[colormap_a])
            / (colormap_table.1[colormap_b] - colormap_table.1[colormap_a]);
        lerp_color(color_a, color_b, prop)
    };

    let img_width = 500;
    let img_height = (img_width as f64 * bound_range.y / bound_range.x) as u32;

    let shadow_dist = 0.3;
    let shadow_angle: f64 = std::f64::consts::PI * 0.25;
    let shadow_dist_x = shadow_dist * shadow_angle.cos();
    let shadow_dist_y = shadow_dist * shadow_angle.sin();
    let shadow_elevation = 50.0;

    let mut image_buf = image::RgbImage::new(img_width, img_height);

    for imgx in 0..img_width {
        for imgy in 0..img_height {
            let x = (bound_range.x - shadow_dist_x) * ((imgx as f64 + 0.5) / img_width as f64) + bound_min.x;
            let y = (bound_range.y - shadow_dist_y) * ((imgy as f64 + 0.5) / img_height as f64) + bound_min.y;
            let site = Site2D { x, y };
            let site2 = Site2D { x: x + shadow_dist_x, y: y + shadow_dist_y };
            let (elevation, elevation2) = (terrain.get_elevation(&site), terrain.get_elevation(&site2));

            if let (Some(elevation), Some(elevation2)) = (elevation, elevation2) {
                let brightness = 1.0 - ((elevation - elevation2) / shadow_elevation).atan().sin();
                let color = apply_brightness(get_color(site, elevation), brightness);

                // nearest sampled site -> which Voronoi cell (and biome) tints this pixel
                let wx = bound_min.x + ((imgx as f64 + 0.5) / img_width as f64) * bound_range.x;
                let wy = bound_min.y + ((imgy as f64 + 0.5) / img_height as f64) * bound_range.y;
                let ns = nearest_sampled_site(&sample_pts, wx, wy);
                let tinted = blend(color, TINT[sample_biome[ns] as usize], TINT_ALPHA);
                image_buf.put_pixel(imgx as u32, imgy as u32, image::Rgb(tinted));
            }
        }
    }

    // draw the merged-region outlines: for every pair of adjacent cells of
    // different biomes, stroke the Voronoi edge they share (their common
    // vertices, in cell order)
    let mut outline_segments = 0usize;
    for i in 0..v {
        for nb in voronoi.cell(i).iter_neighbors() {
            if nb <= i || cell_biome[i] == cell_biome[nb] {
                continue; // only draw each edge once, and only across biomes
            }
            // shared vertices of the two cells (kept in cell i's ring order)
            let shared: Vec<usize> = cell_vertices[i]
                .iter()
                .cloned()
                .filter(|&vert| cell_vertices[nb].contains(&vert))
                .collect();
            for w in 0..shared.len().saturating_sub(1) {
                let a = &all_vertices[shared[w]];
                let b = &all_vertices[shared[w + 1]];
                draw_segment(&mut image_buf, a.x, a.y, b.x, b.y, bound_range.x, bound_range.y, img_width, img_height, OUTLINE_HALO, 1);
                draw_segment(&mut image_buf, a.x, a.y, b.x, b.y, bound_range.x, bound_range.y, img_width, img_height, OUTLINE_CORE, 0);
                outline_segments += 1;
            }
        }
    }
    println!("drew {outline_segments} outline segment(s)");

    image_buf.save("images/out/biomes/biomes.png").unwrap();
    println!("saved images/out/biomes/biomes.png");
}

/// Classify a site into a biome from its elevation alone.
fn classify(e: f64) -> Biome {
    if e < COAST_MAX {
        Biome::Coast
    } else if e < LOWLAND_MAX {
        Biome::Lowlands
    } else if e < HIGHLAND_MAX {
        Biome::Highlands
    } else {
        Biome::Mountains
    }
}

/// Index of the sampled site nearest to the world point `(wx, wy)`.
fn nearest_sampled_site(sites: &[Point], wx: f64, wy: f64) -> usize {
    let mut best = 0usize;
    let mut bestd = f64::INFINITY;
    for (i, s) in sites.iter().enumerate() {
        let dx = s.x - wx;
        let dy = s.y - wy;
        let d = dx * dx + dy * dy;
        if d < bestd {
            bestd = d;
            best = i;
        }
    }
    best
}

/// Alpha-blend `over` on top of `base`.
fn blend(base: [u8; 3], over: [u8; 3], alpha: f64) -> [u8; 3] {
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] = (base[c] as f64 * (1.0 - alpha) + over[c] as f64 * alpha).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// World -> pixel coordinate.
fn world_to_px(
    wx: f64,
    wy: f64,
    range_x: f64,
    range_y: f64,
    width: u32,
    height: u32,
) -> (i64, i64) {
    (
        (wx / range_x * width as f64).round() as i64,
        (wy / range_y * height as f64).round() as i64,
    )
}

/// Stamp a filled disk of radius `r` centered at pixel `(px, py)`.
fn stamp(img: &mut image::RgbImage, px: i64, py: i64, r: i64, color: [u8; 3]) {
    let w = img.width() as i64;
    let h = img.height() as i64;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy > r * r {
                continue;
            }
            let x = px + dx;
            let y = py + dy;
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            img.put_pixel(x as u32, y as u32, image::Rgb(color));
        }
    }
}

/// Stroke a world-space segment as a short, thick, anti-aliased-by-stamping
/// line (a small disk is stamped along it every pixel).
fn draw_segment(
    img: &mut image::RgbImage,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    range_x: f64,
    range_y: f64,
    width: u32,
    height: u32,
    color: [u8; 3],
    radius: i64,
) {
    let (x0, y0) = world_to_px(ax, ay, range_x, range_y, width, height);
    let (x1, y1) = world_to_px(bx, by, range_x, range_y, width, height);
    let dist = ((x1 - x0) as f64).powi(2) + ((y1 - y0) as f64).powi(2);
    let steps = dist.sqrt().max(1.0).ceil() as i64;
    for s in 0..=steps {
        let t = (s as f64) / (steps as f64);
        let px = (x0 as f64 + (x1 - x0) as f64 * t).round() as i64;
        let py = (y0 as f64 + (y1 - y0) as f64 * t).round() as i64;
        stamp(img, px, py, radius, color);
    }
}

fn octaved_perlin(
    perlin: &Perlin,
    x: f64,
    y: f64,
    octaves: usize,
    persistence: f64,
    lacunarity: f64,
) -> f64 {
    let mut value = 0.0;
    let mut amplitude = 1.0;
    let mut frequency = 1.0;
    let mut max_value = 0.0;

    for _ in 0..octaves {
        value += perlin.get([x * frequency, y * frequency, 0.0]) * amplitude;
        max_value += amplitude;
        amplitude *= persistence;
        frequency *= lacunarity;
    }

    value / max_value
}

fn determine_outlets(
    sites: &Vec<Site2D>,
    base_is_outlet: Vec<bool>,
    start_index: Vec<usize>,
    graph: &EdgeAttributedUndirectedGraph<f64>,
) -> Option<Vec<bool>> {
    let mut queue = start_index
        .into_iter()
        .filter(|i| base_is_outlet[*i])
        .collect::<Vec<_>>();
    if queue.is_empty() {
        return None;
    }
    let mut outlets = vec![false; sites.len()];
    while let Some(i) = queue.pop() {
        if outlets[i] {
            continue;
        }
        outlets[i] = true;
        graph.neighbors_of(i).iter().for_each(|(j, _)| {
            if !outlets[*j] && base_is_outlet[*j] {
                queue.push(*j);
            }
        });
    }

    let is_outlet = outlets.iter().map(|&b| b).collect::<Vec<_>>();
    Some(is_outlet)
}

fn lerp_color(c1: [u8; 3], c2: [u8; 3], prop: f64) -> [u8; 3] {
    [
        (c1[0] as f64 + (c2[0] as f64 - c1[0] as f64) * prop) as u8,
        (c1[1] as f64 + (c2[1] as f64 - c1[1] as f64) * prop) as u8,
        (c1[2] as f64 + (c2[2] as f64 - c1[2] as f64) * prop) as u8,
    ]
}

fn apply_brightness(color: [u8; 3], brightness: f64) -> [u8; 3] {
    [
        (color[0] as f64 * brightness) as u8,
        (color[1] as f64 * brightness) as u8,
        (color[2] as f64 * brightness) as u8,
    ]
}

fn get_surounding_index(props: &Vec<f64>, target: f64) -> (usize, usize) {
    if target <= props[0] {
        (0, 0)
    } else if target >= props[props.len() - 1] {
        (props.len() - 1, props.len() - 1)
    } else {
        let mut index = 1;
        for i in 1..props.len() {
            if target < props[i] {
                index = i;
                break;
            }
        }
        (index - 1, index)
    }
}

fn get_interporated_color(colors: &Vec<[u8; 3]>, elevations: &Vec<f64>, elevation: f64) -> [u8; 3] {
    let (index_a, index_b) = get_surounding_index(elevations, elevation);
    let color_a = colors[index_a];
    let color_b = colors[index_b];
    let prop = (elevation - elevations[index_a]) / (elevations[index_b] - elevations[index_a]);
    lerp_color(color_a, color_b, prop.min(1.0).max(0.0))
}
