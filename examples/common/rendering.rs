//! Hillshaded base-map rendering shared by the examples.
//!
//! This is the rendering style of `terrain_generation_advanced`: a
//! warm/dry colormap mixed by a Perlin "climate" field, directional
//! hillshading, and the color math underneath.

use fastlem::models::surface::sites::Site2D;
use noise::Perlin;

use super::advanced::{apply_fault, bound_range, octaved_perlin, BOUND_MIN};

/// The warm-climate colormap: (RGB stops, elevation stops).
fn warm_colormap() -> (Vec<[u8; 3]>, Vec<f64>) {
    (
        vec![
            [50, 110, 150],
            [200, 200, 180],
            [100, 150, 70],
            [90, 120, 65],
            [210, 210, 210],
        ],
        vec![0.0, 0.2, 0.6, 25.0, 35.0],
    )
}

/// The dry-climate colormap: (RGB stops, elevation stops).
fn dry_colormap() -> (Vec<[u8; 3]>, Vec<f64>) {
    (
        vec![
            [50, 110, 150],
            [200, 200, 180],
            [200, 190, 140],
            [140, 110, 80],
            [60, 60, 30],
            [210, 210, 210],
        ],
        vec![0.0, 0.2, 0.6, 10.0, 25.0, 35.0],
    )
}

/// The climate-mixed colormap table: `(colormaps, climate stops)` — the
/// warm and dry colormaps blended across the climate values in
/// `[0.35, 0.55]` (see [`base_map_color`]).
pub fn colormap_table() -> (Vec<(Vec<[u8; 3]>, Vec<f64>)>, Vec<f64>) {
    (vec![warm_colormap(), dry_colormap()], vec![0.35, 0.55])
}

/// The base-map color at `site` for `elevation`: the warm and dry
/// colormaps interpolated at `elevation`, blended by the Perlin climate
/// value evaluated at the fault-warped position of `site`.
pub fn base_map_color(perlin: &Perlin, site: Site2D, elevation: f64) -> [u8; 3] {
    let colormap_table = colormap_table();
    let climate_scale = 75.0;
    let site = apply_fault(perlin, &site);
    let noise_climate =
        octaved_perlin(perlin, site.x / climate_scale, site.y / climate_scale, 7, 0.6, 2.4) + 0.5;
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
}

/// Directional hillshading parameters for the render loops.
///
/// Each pixel samples the elevation at its (light-shifted) center and at a
/// second point offset by `shadow_dist` toward the sun azimuth
/// `shadow_angle`; the slope between them drives the brightness.
pub struct Hillshade {
    /// Length (world units) of the shadow offset vector.
    pub shadow_dist: f64,
    /// Sun azimuth (radians) of the shadow offset vector.
    pub shadow_angle: f64,
    /// Elevation difference that maps to full shadow (see [`Hillshade::brightness`]).
    pub shadow_elevation: f64,
}

impl Hillshade {
    /// The canonical hillshading settings shared by the examples:
    /// `shadow_dist = 0.3`, `shadow_angle = 3.14 * 0.25` (the original
    /// `terrain_generation_advanced` value — deliberately `3.14`, not
    /// `std::f64::consts::PI`, so the reference image hash of
    /// `terrain_generation_advanced` stays stable), `shadow_elevation = 50.0`.
    pub fn default_settings() -> Self {
        Self {
            shadow_dist: 0.3,
            shadow_angle: 3.14 * 0.25,
            shadow_elevation: 50.0,
        }
    }

    /// The shadow offset vector (world units).
    pub fn shadow_offset(&self) -> Site2D {
        Site2D {
            x: self.shadow_dist * self.shadow_angle.cos(),
            y: self.shadow_dist * self.shadow_angle.sin(),
        }
    }

    /// The two world-space sample points for a pixel: the light-shifted
    /// pixel center `site` and the shadowed point `site2` behind it.
    pub fn pixel_sites(
        &self,
        imgx: u32,
        imgy: u32,
        width: u32,
        height: u32,
    ) -> (Site2D, Site2D) {
        let bound_range = bound_range();
        let offset = self.shadow_offset();
        let x = (bound_range.x - offset.x) * ((imgx as f64 + 0.5) / width as f64) + BOUND_MIN.x;
        let y = (bound_range.y - offset.y) * ((imgy as f64 + 0.5) / height as f64) + BOUND_MIN.y;
        let site = Site2D { x, y };
        let site2 = Site2D {
            x: x + offset.x,
            y: y + offset.y,
        };
        (site, site2)
    }

    /// The brightness multiplier for a pixel whose two shadow-sampled
    /// elevations are `elevation` and `elevation2` (1.0 on flat ground,
    /// darker where the slope faces away from the light).
    pub fn brightness(&self, elevation: f64, elevation2: f64) -> f64 {
        1.0 - ((elevation - elevation2) / self.shadow_elevation).atan().sin()
    }
}

/// Linearly interpolate between two RGB colors by `prop` (clamped to 0–1
/// by the caller only where needed).
pub fn lerp_color(c1: [u8; 3], c2: [u8; 3], prop: f64) -> [u8; 3] {
    [
        (c1[0] as f64 + (c2[0] as f64 - c1[0] as f64) * prop) as u8,
        (c1[1] as f64 + (c2[1] as f64 - c1[1] as f64) * prop) as u8,
        (c1[2] as f64 + (c2[2] as f64 - c1[2] as f64) * prop) as u8,
    ]
}

/// Scale an RGB color by `brightness` (the hillshade multiplier).
pub fn apply_brightness(color: [u8; 3], brightness: f64) -> [u8; 3] {
    [
        (color[0] as f64 * brightness) as u8,
        (color[1] as f64 * brightness) as u8,
        (color[2] as f64 * brightness) as u8,
    ]
}

/// The bracketing indices `(index_a, index_b)` of `target` in the sorted
/// stops `props` (equal when `target` is outside the range).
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

/// Interpolate the color table (`colors` at `elevations`) at `elevation`.
fn get_interporated_color(colors: &Vec<[u8; 3]>, elevations: &Vec<f64>, elevation: f64) -> [u8; 3] {
    let (index_a, index_b) = get_surounding_index(elevations, elevation);
    let color_a = colors[index_a];
    let color_b = colors[index_b];
    let prop = (elevation - elevations[index_a]) / (elevations[index_b] - elevations[index_a]);
    lerp_color(color_a, color_b, prop.min(1.0).max(0.0))
}
