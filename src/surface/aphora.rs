//! Aphora, the make-believe world. Nothing about it is real, so its landscape is
//! invented here: continents, mountain ranges, lakes, winding rivers and fields of
//! table mountains, plus where its forests and crystals grow and what colour they are.

use bevy::math::DVec3;

use super::height::noise;

/// Height (km) above which the mountains carry snow. Matches terrain.wesl.
pub const SNOW_LINE: f64 = 3.3;
/// Wavelength (km) at which the generic small-scale detail takes over.
pub const DETAIL_FROM: f64 = 30.0;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fbm(p: DVec3, wavelength: f64, octaves: u32, seed: u32) -> f64 {
    let (mut sum, mut amp, mut total, mut wl) = (0.0, 1.0, 0.0, wavelength);
    for i in 0..octaves {
        sum += noise(p / wl, seed.wrapping_add(i)) * amp;
        total += amp;
        amp *= 0.5;
        wl *= 0.49;
    }
    sum / total
}

/// The broad shape of the land at a point, before any fine detail.
#[derive(Clone, Copy, Debug)]
pub struct Land {
    /// Positive on the continents, negative in the seas.
    pub continent: f64,
    /// Elevation in km.
    pub height: f64,
    /// 0..1 inside the mountain ranges.
    pub mountain: f64,
    /// Local relief in km, which scales the fine detail.
    pub rough: f64,
}

pub fn land(p: DVec3, seed: u32) -> Land {
    let continent = fbm(p, 17000.0, 6, seed) * 2.3 + 0.13;
    let shore = smooth(continent / 0.22);
    let range = smooth((noise(p / 5600.0, seed + 20) + 0.5 * noise(p / 2300.0, seed + 21)) * 1.5 + 0.2);
    let mut ridge = 0.0;
    let (mut amp, mut wl, mut total) = (1.0, 1150.0, 0.0);
    for i in 0..5 {
        ridge += (1.0 - 2.2 * noise(p / wl, seed + 30 + i).abs()).max(-0.3) * amp;
        total += amp;
        amp *= 0.5;
        wl *= 0.48;
    }
    let ridge = (ridge / total).clamp(0.0, 1.0);
    let mountain = range * shore;
    let mut height = if continent > 0.0 { 0.22 * continent + 0.8 * continent * continent } else { 2.6 * continent };
    height += mountain * (0.35 + 8.0 * ridge * ridge);
    height += fbm(p, 240.0, 3, seed + 40) * 0.55 * (0.25 + mountain) * shore;
    Land { continent, height, mountain, rough: 0.03 + 1.7 * mountain * ridge }
}

/// How much the ground at this broad height counts as lowland, 0..1. Lakes, rivers
/// and table mountains belong to the lowlands.
fn lowland(l: &Land) -> f64 {
    1.0 - smooth((l.height - 0.5) / 0.7)
}

/// Lakes large enough to see from space, 0..1.
pub fn great_lake(p: DVec3, l: &Land, seed: u32) -> f64 {
    let n = noise(p / 420.0, seed + 62) + 0.4 * noise(p / 130.0, seed + 63);
    smooth((-0.47 - n) / 0.1) * lowland(l) * smooth(l.continent / 0.1)
}

/// Adds the features that make Aphora special to elevation `h` (km), which already
/// includes the fine detail. `spacing` is the mesh resolution in km.
pub fn shape(p: DVec3, mut h: f64, l: &Land, spacing: f64, seed: u32) -> f64 {
    let keep = |wavelength: f64, cells: f64| (wavelength / (cells * spacing) - 1.0).clamp(0.0, 1.0);
    let low = lowland(l);
    if low <= 0.0 || l.continent < -0.05 {
        return h;
    }

    // Fields of table mountains: flat-topped towers of rock with sheer sides.
    let k = keep(0.8, 2.0);
    if k > 0.0 {
        let region = smooth((noise(p / 640.0, seed + 50) - 0.2) / 0.18) * low * smooth(l.continent / 0.1);
        if region > 0.0 {
            let n = noise(p / 1.1, seed + 51) + 0.4 * noise(p / 0.37, seed + 52);
            let top = smooth((n - 0.3) / 0.08);
            let tall = 0.1 + 0.24 * (noise(p / 5.0, seed + 53) * 0.5 + 0.5);
            h += top * tall * region * k;
        }
    }

    // Lakes fill the hollows of two sizes of basin; their shores are flat beaches.
    let lakes = keep(14.0, 2.0);
    let small = noise(p / 36.0, seed + 60) + 0.45 * noise(p / 11.0, seed + 61);
    let basin = smooth((-0.34 - small) / 0.2) * low * lakes;
    let core = smooth((-0.52 - small) / 0.08) * low * lakes;
    h = h * (1.0 - 0.97 * basin) - 0.03 * core;
    let great = great_lake(p, l, seed) * keep(120.0, 2.0);
    if great > 0.0 {
        h = h * (1.0 - 0.97 * smooth(great / 0.5)) - 0.09 * smooth((great - 0.4) / 0.6);
    }

    // Rivers follow the winding lines where a noise field crosses zero.
    let warp = DVec3::new(
        noise(p / 19.0, seed + 70),
        noise(p / 19.0 + DVec3::splat(9.3), seed + 71),
        noise(p / 19.0 - DVec3::splat(5.7), seed + 72),
    );
    for (wl, width, s) in [(70.0, 0.045, 80u32), (540.0, 0.26, 81)] {
        // From far away a river is drawn wider than it is, then fades out.
        let wide = f64::max(width, spacing * 1.4);
        let fade = 1.0 - smooth((wide / width - 10.0) / 10.0);
        if fade <= 0.0 {
            continue;
        }
        let r = noise((p + warp * wl * 0.13) / wl, seed + s).abs();
        // Rough distance to the middle of the river, km.
        let d = r * wl / 1.4;
        if d > wide + 1.4 + width * 5.0 {
            continue;
        }
        let valley = (1.0 - smooth((d - wide) / (1.4 + width * 5.0))) * low * fade;
        let channel = (1.0 - smooth((d - 0.5 * wide) / (0.5 * wide))) * low * fade;
        h = h * (1.0 - 0.96 * valley) - (0.007 + width * 0.07) * channel;
    }
    h
}

/// How likely a tree is to grow here, 0..1. `ground` is the elevation in km.
pub fn forest(p: DVec3, ground: f64, seed: u32) -> f64 {
    if !(0.003..2.7).contains(&ground) {
        return 0.0;
    }
    let woods = woods(p, ground, seed);
    let groves = (noise(p / 0.33, seed + 91) * 1.7 + 0.6).clamp(0.0, 1.0);
    woods * groves
}

/// Where the forests are, leaving out the clearings between groups of trees.
fn woods(p: DVec3, ground: f64, seed: u32) -> f64 {
    (noise(p / 7.0, seed + 90) * 1.6 + 0.45).clamp(0.0, 1.0) * (1.0 - smooth((ground - 1.9) / 0.8))
}

/// Forest cover and leaf colour as drawn on ground `spacing` km coarse.
pub fn canopy(p: DVec3, ground: f64, spacing: f64, seed: u32) -> (f64, f64) {
    let fine = (7.0 / (2.0 * spacing) - 1.0).clamp(0.0, 1.0);
    let cover = if ground > 0.003 && fine > 0.0 { woods(p, ground, seed) * fine } else { 0.0 };
    (cover, noise(p / 48.0, seed + 92) * 0.9 + 0.5)
}

/// Which colours the trees of a region have, 0..1 along the list of leaf colours.
pub fn leaf_hue(p: DVec3, seed: u32) -> f64 {
    (noise(p / 48.0, seed + 92) * 0.9 + 0.5 + 0.22 * noise(p / 3.0, seed + 93)).clamp(0.0, 0.999)
}

/// How likely glowing crystals are here, 0..1.
pub fn crystals(p: DVec3, seed: u32) -> f64 {
    smooth((noise(p / 9.0, seed + 94) - 0.22) / 0.2) * 0.85 + 0.04
}

/// Colours of the leaves, chosen so that neighbours in the list go well together.
pub const LEAVES: [[f32; 3]; 8] = [
    [1.0, 0.55, 0.78],  // cherry blossom
    [0.95, 0.2, 0.62],  // magenta
    [0.62, 0.3, 0.95],  // violet
    [0.25, 0.42, 1.0],  // sapphire
    [0.1, 0.85, 0.82],  // turquoise
    [0.55, 0.95, 0.35], // spring green
    [1.0, 0.82, 0.2],   // gold
    [1.0, 0.42, 0.18],  // flame
];

const MEADOWS: [[f64; 3]; 8] = [
    [0.34, 0.7, 0.5],   // mint
    [0.6, 0.64, 0.17],  // golden-green
    [0.26, 0.62, 0.3],  // emerald
    [0.16, 0.56, 0.42], // sea-green
    [0.2, 0.55, 0.62],  // aqua moss
    [0.36, 0.4, 0.76],  // bluebell
    [0.52, 0.33, 0.74], // lavender
    [0.78, 0.34, 0.54], // rose heather
];

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Colour (sRGB, 0..1) of the land seen from far away, also defined under water so
/// that coasts do not smear, and of the whole globe including its seas.
pub fn colors(dir: DVec3, radius: f64, seed: u32) -> ([f64; 3], [f64; 3]) {
    let p = dir * radius;
    let l = land(p, seed);
    let t = ((noise(p / 12000.0, seed + 100) * 1.05 + 0.48 + 0.2 * noise(p / 2600.0, seed + 101)
        + 0.07 * noise(p / 420.0, seed + 102))
        .clamp(0.0, 0.9999))
        * (MEADOWS.len() - 1) as f64;
    let i = t as usize;
    let mut c = lerp3(MEADOWS[i], MEADOWS[i + 1], smooth(t - i as f64));
    // Light and dark patches of meadow and woodland.
    let shade = 1.0 + 0.22 * noise(p / 520.0, seed + 103) + 0.12 * noise(p / 140.0, seed + 104);
    c = c.map(|v| v * shade);
    let rock = [0.47, 0.41, 0.55];
    let bare = smooth((l.height - 1.5) / 1.4) * (0.4 + 0.6 * l.mountain);
    c = lerp3(c, rock, bare);
    let frost = smooth((dir.y.abs() - 0.93 + 0.05 * noise(p / 5000.0, seed + 105) + 0.015 * noise(p / 700.0, seed + 106)) / 0.03);
    let snow = smooth((l.height - SNOW_LINE + 0.4) / 0.9).max(frost);
    c = lerp3(c, [0.96, 0.95, 1.0], snow);
    let ground = c.map(|v| v.clamp(0.0, 1.0));

    let lake = great_lake(p, &l, seed);
    let depth = (-l.height).max(if lake > 0.5 { 0.05 } else { -1.0 });
    let mut globe = ground;
    if depth > 0.0 {
        let deep = 1.0 - (-depth / 0.7).exp();
        globe = lerp3([0.12, 0.78, 0.74], [0.1, 0.09, 0.42], deep);
        globe = lerp3(globe, [0.9, 0.94, 1.0], frost * 0.9);
    } else {
        // A pale rim of sand along the coasts.
        globe = lerp3(globe, [0.93, 0.84, 0.7], (1.0 - smooth(l.continent / 0.03)) * 0.6);
    }
    (ground, globe)
}

/// Writes Aphora's maps into the asset folder: `cargo run -- --bake-aphora`.
pub fn bake() {
    use std::sync::Arc;
    let body = super::bodies::find("Aphora").expect("Aphora is listed");
    let radius = 52000.0;
    let seed = super::height::HeightField::new(body, radius, None).seed();
    let (w, h) = (4096usize, 2048usize);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rows: Arc<Vec<usize>> = Arc::new((0..h).collect());
    let mut parts = Vec::new();
    for t in 0..threads {
        let rows = rows.clone();
        parts.push(std::thread::spawn(move || {
            let mut out = Vec::new();
            for &y in rows.iter().skip(t).step_by(threads) {
                let lat = 90.0 - (y as f64 + 0.5) / h as f64 * 180.0;
                let mut row = Vec::with_capacity(w * 6);
                for x in 0..w {
                    let lon = (x as f64 + 0.5) / w as f64 * 360.0 - 180.0;
                    let (ground, globe) = colors(super::bodies::direction(lat, lon), radius, seed);
                    row.extend(ground.iter().chain(&globe).map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
                }
                out.push((y, row));
            }
            out
        }));
    }
    let mut ground = image::RgbImage::new(w as u32, h as u32);
    let mut globe = image::RgbImage::new(w as u32, h as u32);
    for part in parts {
        for (y, row) in part.join().expect("baking thread") {
            for x in 0..w {
                let px = &row[x * 6..x * 6 + 6];
                ground.put_pixel(x as u32, y as u32, image::Rgb([px[0], px[1], px[2]]));
                globe.put_pixel(x as u32, y as u32, image::Rgb([px[3], px[4], px[5]]));
            }
        }
    }
    let assets = super::load::asset_dir();
    let save = |img: &image::RgbImage, path: std::path::PathBuf| match img.save(&path) {
        Ok(()) => println!("wrote {}", path.display()),
        Err(e) => eprintln!("could not write {}: {e}", path.display()),
    };
    save(&ground, assets.join("planets/aphora_color.jpg"));
    let small = image::imageops::resize(&globe, 2048, 1024, image::imageops::FilterType::Triangle);
    save(&small, assets.join("textures/aphora.png"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::bodies::{direction, find};
    use crate::surface::height::HeightField;

    fn field() -> HeightField {
        HeightField::new(find("Aphora").unwrap(), 52000.0, None)
    }

    #[test]
    fn aphora_has_land_seas_lakes_rivers_and_mountains() {
        let f = field();
        let (mut land, mut sea, mut inland, mut peaks, n) = (0, 0, 0, 0, 6000);
        for i in 0..n {
            let d = direction((i as f64 * 0.618_034).rem_euclid(1.0) * 150.0 - 75.0, i as f64 * 137.508);
            let l = super::land(d * f.radius, f.seed());
            let s = f.surface(d);
            if l.continent < 0.0 {
                sea += 1;
            } else {
                land += 1;
                inland += (s.ground < 0.0) as i32;
                peaks += (s.ground > SNOW_LINE) as i32;
            }
            assert!(s.ground > -9.0 && s.ground < 10.5, "{}", s.ground);
        }
        let share = |a: i32, b: i32| a as f64 / b as f64;
        assert!((0.4..0.8).contains(&share(land, n)), "land {land} sea {sea}");
        assert!((0.03..0.25).contains(&share(inland, land)), "lakes and rivers cover {inland} of {land}");
        assert!((0.005..0.15).contains(&share(peaks, land)), "snowy peaks {peaks} of {land}");
    }

    #[test]
    fn water_is_level_and_shores_are_gentle() {
        let f = field();
        for i in 0..3000 {
            let d = direction((i as f64 * 0.37).rem_euclid(1.0) * 120.0 - 60.0, i as f64 * 97.3);
            let s = f.surface(d);
            assert!(s.height >= 0.0);
            if s.ground < 0.0 {
                assert_eq!(s.height, 0.0);
            }
        }
    }

    /// Prints places worth visiting: `cargo test scenic -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn scenic_places() {
        let f = field();
        let seed = f.seed();
        let mut found: Vec<(f64, String)> = Vec::new();
        for i in 0..400_000u64 {
            let lat = (i as f64 * 0.618_034).rem_euclid(1.0) * 100.0 - 50.0;
            let lon = (i as f64 * 0.754_877).rem_euclid(1.0) * 360.0 - 180.0;
            let d = direction(lat, lon);
            let p = d * f.radius;
            let l = super::land(p, seed);
            if l.continent < 0.05 || l.height > 0.6 {
                continue;
            }
            let s = f.surface(d);
            if s.ground < 0.004 || forest(p, s.ground, seed) < 0.25 {
                continue;
            }
            let (e, n) = crate::surface::height::tangents(d);
            let ring = |km: f64, count: usize| -> Vec<f64> {
                (0..count)
                    .map(|k| {
                        let a = k as f64 / count as f64 * std::f64::consts::TAU;
                        let q = (d + (e * a.cos() + n * a.sin()) * (km / f.radius)).normalize();
                        f.surface(q).ground
                    })
                    .collect()
            };
            let close = ring(0.25, 12);
            let water = close.iter().filter(|g| **g < 0.0).count() as f64 / 12.0;
            if !(0.15..0.6).contains(&water) {
                continue;
            }
            let mid = ring(1.2, 16);
            let towers = mid.iter().filter(|g| **g > s.ground + 0.08).count() as f64 / 16.0;
            let far: f64 = ring(45.0, 12).into_iter().fold(0.0, f64::max);
            let glitter = crystals(p, seed);
            let score = water + towers.min(0.5) * 2.0 + (far / 4.0).min(1.0) + glitter * 0.5 + forest(p, s.ground, seed);
            found.push((score, format!("{score:.2} lat {lat:.3} lon {lon:.3}: water {water:.2} towers {towers:.2} peaks {far:.1} km crystals {glitter:.2} h {:.3}", s.ground)));
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, line) in found.iter().take(25) {
            println!("{line}");
        }
    }
}
