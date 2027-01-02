//! Elevation of a world: real maps where they exist, with procedural detail
//! continuing below the map's resolution down to a few metres.

use bevy::math::DVec3;

use super::bodies::{Body, map_uv};

/// Finest detail wavelength, km.
const MIN_WAVELENGTH: f64 = 0.006;
/// Sample spacing used for collision, matching the finest terrain mesh.
pub const FINEST_SPACING: f64 = 0.002;

pub struct HeightMap {
    pub width: usize,
    pub height: usize,
    /// km relative to the reference radius.
    pub km: Vec<f32>,
    /// Relief between neighbouring cells in km, used to scale the detail.
    pub rough: Vec<f32>,
}

impl HeightMap {
    pub fn new(width: usize, height: usize, raw: &[u16], range: (f64, f64)) -> Self {
        let (lo, hi) = range;
        let km: Vec<f32> = raw
            .iter()
            .map(|&r| ((lo + (hi - lo) * r as f64 / 65535.0) / 1000.0) as f32)
            .collect();
        let mut rough = vec![0.0f32; km.len()];
        for y in 0..height {
            for x in 0..width {
                let c = km[y * width + x];
                let mut m = 0.0f32;
                for (dx, dy) in [(1, 0), (width - 1, 0), (0, 1), (0, usize::MAX)] {
                    let yy = y.wrapping_add(dy);
                    let yy = if yy >= height { y } else { yy };
                    m = m.max((km[yy * width + (x + dx) % width] - c).abs());
                }
                rough[y * width + x] = m;
            }
        }
        Self { width, height, km, rough }
    }

    fn at(&self, data: &[f32], x: i64, y: i64) -> f64 {
        let y = y.clamp(0, self.height as i64 - 1) as usize;
        let x = x.rem_euclid(self.width as i64) as usize;
        data[y * self.width + x] as f64
    }

    /// Smooth (Catmull-Rom) elevation and bilinear roughness.
    fn sample(&self, dir: DVec3) -> (f64, f64) {
        let (u, v) = map_uv(dir);
        let fx = u * self.width as f64 - 0.5;
        let fy = v * self.height as f64 - 0.5;
        let (x, y) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        let (wx, wy) = (catmull(tx), catmull(ty));
        let mut h = 0.0;
        for (j, w) in wy.iter().enumerate() {
            let row = y + j as i64 - 1;
            let mut r = 0.0;
            for (i, wi) in wx.iter().enumerate() {
                r += wi * self.at(&self.km, x + i as i64 - 1, row);
            }
            h += w * r;
        }
        let r = &self.rough;
        let a = self.at(r, x, y) * (1.0 - tx) + self.at(r, x + 1, y) * tx;
        let b = self.at(r, x, y + 1) * (1.0 - tx) + self.at(r, x + 1, y + 1) * tx;
        (h, a * (1.0 - ty) + b * ty)
    }
}

fn catmull(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

pub fn hash(x: i64, y: i64, z: i64, seed: u32) -> u64 {
    let mut h = (x as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
        .wrapping_add((z as u64).wrapping_mul(0x1656_67B1_9E37_79F9))
        .wrapping_add(seed as u64);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

fn unit(h: u64) -> f64 {
    (h & 0xF_FFFF) as f64 / 0x10_0000 as f64
}

/// Gradient noise in roughly -1..1.
pub fn noise(p: DVec3, seed: u32) -> f64 {
    let i = p.floor();
    let f = p - i;
    let (ix, iy, iz) = (i.x as i64, i.y as i64, i.z as i64);
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (fade(f.x), fade(f.y), fade(f.z));
    let g = |dx: i64, dy: i64, dz: i64| {
        let (x, y, z) = (f.x - dx as f64, f.y - dy as f64, f.z - dz as f64);
        match hash(ix + dx, iy + dy, iz + dz, seed) % 12 {
            0 => x + y,
            1 => y - x,
            2 => x - y,
            3 => -x - y,
            4 => x + z,
            5 => z - x,
            6 => x - z,
            7 => -x - z,
            8 => y + z,
            9 => z - y,
            10 => y - z,
            _ => -y - z,
        }
    };
    let l = |a: f64, b: f64, t: f64| a + (b - a) * t;
    l(
        l(l(g(0, 0, 0), g(1, 0, 0), u), l(g(0, 1, 0), g(1, 1, 0), u), v),
        l(l(g(0, 0, 1), g(1, 0, 1), u), l(g(0, 1, 1), g(1, 1, 1), u), v),
        w,
    )
}

/// Distance between the largest of the added hills, km.
const HILLS_FROM: f64 = 2.4;

/// One size class of craters; `cell` is the grid spacing in km.
fn craters(p: DVec3, cell: f64, seed: u32, density: f64) -> f64 {
    let q = p / cell;
    let b = (q - 0.5).floor();
    let mut h = 0.0;
    for k in 0..8 {
        let c = b + DVec3::new((k & 1) as f64, ((k >> 1) & 1) as f64, (k >> 2) as f64);
        let r0 = hash(c.x as i64, c.y as i64, c.z as i64, seed);
        if unit(r0) > density * 0.6 {
            continue;
        }
        let r1 = hash(c.x as i64, c.y as i64, c.z as i64, seed ^ 0x55AA);
        let centre = c + DVec3::new(unit(r0 >> 20), unit(r0 >> 40), unit(r1));
        // Many small craters, few large ones.
        let radius = 0.07 + 0.27 * unit(r1 >> 20).powi(3);
        let x = (q - centre).length() / radius;
        if x >= 1.45 {
            continue;
        }
        let fresh = 0.2 + 0.8 * unit(r1 >> 40).powi(2);
        let (depth, rim) = (0.34 * radius * fresh, 0.07 * radius * fresh);
        h += if x < 1.0 {
            // Bowl with a slightly flattened floor.
            let s = x * x * (3.0 - 2.0 * x) * 0.5 + x * x * 0.5;
            -depth + (depth + rim) * s
        } else {
            let t = (1.45 - x) / 0.45;
            rim * t * t
        };
    }
    h * cell
}

pub struct HeightField {
    pub body: &'static Body,
    pub radius: f64,
    pub map: Option<HeightMap>,
    /// Small copy of the colour map (width, height, sRGB pixels) for plant cover.
    pub cover: Option<(usize, usize, Vec<[u8; 3]>)>,
    seed: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Surface elevation in km (sea level where there is an ocean).
    pub height: f64,
    /// Elevation of the solid ground; negative under oceans.
    pub ground: f64,
}

impl HeightField {
    pub fn new(body: &'static Body, radius: f64, map: Option<HeightMap>) -> Self {
        let seed = body.name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
        Self { body, radius, map, cover: None, seed }
    }

    /// Elevation at `dir` (unit vector in the planet's frame), leaving out detail
    /// finer than `spacing` km can represent.
    pub fn sample(&self, dir: DVec3, spacing: f64) -> Sample {
        let p = dir * self.radius;
        // Fades an octave out as it approaches the mesh resolution.
        let keep = |wavelength: f64, cells: f64| (wavelength / (cells * spacing) - 1.0).clamp(0.0, 1.0);

        if self.body.gas {
            return self.cloud_tops(p, keep);
        }

        let land = self.body.fantasy.then(|| super::aphora::land(p, self.seed));
        let (mut h, rough, cell) = match &self.map {
            _ if land.is_some() => {
                let l = land.as_ref().unwrap();
                (l.height, l.rough, super::aphora::DETAIL_FROM)
            }
            Some(m) => {
                let (h, r) = m.sample(dir);
                (h, r, std::f64::consts::TAU * self.radius / m.width as f64)
            }
            None => {
                let relief = self.body.fallback_relief;
                let mut h = 0.0;
                let (mut wl, mut amp) = (self.radius * 0.9, relief * 0.6);
                while wl > 30.0 {
                    h += noise(p / wl, self.seed) * amp;
                    wl *= 0.5;
                    amp *= 0.56;
                }
                (h, amp * 2.0, 30.0)
            }
        };

        let strength = self.body.base_roughness * (cell / 10.0).min(3.0) + rough * 0.55;
        // Mountains get sharp ridges; plains get soft rolling ground.
        let ridged = (rough / cell * 14.0).clamp(0.0, 0.85);
        let mut wl = cell * 0.9;
        let mut i = 0u32;
        let mut calm = 1.0;
        while wl > MIN_WAVELENGTH {
            let k = keep(wl, 2.0);
            if k <= 0.0 {
                break;
            }
            let n = noise(p / wl, self.seed.wrapping_add(101 + i));
            let ridge = 0.55 - 1.5 * n.abs();
            let v = n * (1.0 - ridged) + ridge * ridged;
            // Valleys collect sediment: small detail is weaker in low ground.
            h += v * strength * (wl / cell).powf(0.93) * calm * k;
            if i < 5 {
                calm *= (0.82 + 0.5 * v).clamp(0.35, 1.1);
            }
            wl *= 0.47;
            i += 1;
        }

        // Shores stay where the map has them, and the sea stays level.
        let dry = if self.body.has_ocean { (h / 0.08).clamp(0.0, 1.0) } else { 1.0 };
        if dry > 0.0 {
            h += self.hills(p, keep) * dry * (1.0 - ridged * 0.8);
        }

        if self.body.craters > 0.0 {
            // Larger craters are already in the elevation maps.
            let mut c = (cell * 1.5).min(24.0);
            let mut s = 900;
            while c > 0.03 {
                let k = keep(c, 6.0);
                if k <= 0.0 {
                    break;
                }
                h += craters(p, c, self.seed.wrapping_add(s), self.body.craters) * k;
                c *= 0.4;
                s += 1;
            }
        }

        if let Some(l) = &land {
            h = super::aphora::shape(p, h, l, spacing, self.seed);
        }
        h += self.body.bulge(dir, self.radius);
        let height = if self.body.has_ocean { h.max(0.0) } else { h };
        Sample { height, ground: h }
    }

    /// Rolling hills, km. The maps are too coarse to have them, which makes plains look flat.
    /// Mountains are rugged enough already.
    fn hills(&self, p: DVec3, keep: impl Fn(f64, f64) -> f64) -> f64 {
        let (mut wl, mut amp) = (HILLS_FROM, HILLS_FROM * 0.055);
        if keep(wl, 2.0) <= 0.0 {
            return 0.0;
        }
        // Some regions are hillier than others, but none is perfectly flat.
        let region = (noise(p / 17.0, self.seed.wrapping_add(700)) * 1.1 + 0.65).clamp(0.3, 1.2);
        let mut h = 0.0;
        for i in 0..4 {
            let k = keep(wl, 2.0);
            if k <= 0.0 {
                break;
            }
            h += noise(p / wl, self.seed.wrapping_add(701 + i)) * amp * k;
            wl *= 0.34;
            amp *= 0.33;
        }
        h * region
    }

    fn cloud_tops(&self, p: DVec3, keep: impl Fn(f64, f64) -> f64) -> Sample {
        let mut h = 0.0;
        let (mut wl, mut amp) = (170.0, self.body.fallback_relief * 0.75);
        // Stretch along lines of latitude, like the real cloud bands.
        let q = DVec3::new(p.x * 0.55, p.y, p.z * 0.55);
        let mut i = 0;
        while wl > 0.8 {
            let k = keep(wl, 2.0);
            if k <= 0.0 {
                break;
            }
            h += (noise(q / wl, self.seed + i).abs() * 1.6 - 0.4) * amp * k;
            wl *= 0.46;
            amp *= 0.57;
            i += 1;
        }
        Sample { height: h, ground: h }
    }

    /// How likely trees are here, 0..1, judged by the satellite colour.
    pub fn greenery(&self, dir: DVec3, height: f64) -> f64 {
        let Some((w, h, px)) = &self.cover else { return 0.0 };
        if height > 2.4 {
            return 0.0;
        }
        let (u, v) = map_uv(dir);
        let c = px[((v * *h as f64) as usize).min(h - 1) * w + ((u * *w as f64) as usize).min(w - 1)];
        let [r, g, b] = c.map(|v| v as f64 / 255.0);
        let bright = (r + g + b) / 3.0;
        let green = ((g - r) * 9.0 + (g - b) * 3.0 + 0.35).clamp(0.0, 1.0);
        // Dark green is forest; meadows have scattered groups of trees.
        let dense = ((0.42 - bright) / 0.2).clamp(0.0, 1.0);
        let groups = (noise(dir * self.radius / 0.35, self.seed ^ 9) * 1.8 + 0.5).clamp(0.0, 1.0);
        green * dense * groups
    }

    pub fn seed(&self) -> u32 {
        self.seed
    }

    /// How much forest covers the ground here (0..1) and which colour its leaves
    /// have (0..1), for painting woods too far away to show single trees.
    pub fn canopy(&self, dir: DVec3, ground: f64, spacing: f64) -> [f32; 2] {
        if !self.body.fantasy {
            return [0.0, 0.0];
        }
        let (cover, hue) = super::aphora::canopy(dir * self.radius, ground, spacing, self.seed);
        [cover as f32, hue as f32]
    }

    /// Elevation used for flying and landing.
    pub fn surface(&self, dir: DVec3) -> Sample {
        self.sample(dir, FINEST_SPACING)
    }

    /// Surface normal over a footprint of `size` km.
    pub fn normal(&self, dir: DVec3, size: f64) -> DVec3 {
        let (e, n) = tangents(dir);
        let a = size / self.radius;
        let at = |d: DVec3| {
            let d = d.normalize();
            d * (self.radius + self.surface(d).height)
        };
        let de = at(dir + e * a) - at(dir - e * a);
        let dn = at(dir + n * a) - at(dir - n * a);
        let nrm = de.cross(dn).normalize();
        if nrm.dot(dir) < 0.0 { -nrm } else { nrm }
    }

    /// Finds the flattest dry spot within `reach` km of `dir`.
    #[cfg(any(test, feature = "autoplay"))]
    pub fn flattest_near(&self, dir: DVec3, reach: f64) -> DVec3 {
        self.flattest_with_view(dir, reach, None)
    }

    /// Whether nothing stands in the way when looking from the ground at `dir` towards `far`,
    /// something in the sky (both in the planet's frame).
    fn sees(&self, dir: DVec3, far: DVec3) -> bool {
        let eye = dir * (self.radius + self.surface(dir).height + 0.003);
        // Steps grow with the distance, and so does the margin for what lies between them.
        (0..36).map(|i| 0.03 * 1.27f64.powi(i)).all(|t| {
            let p = eye + far * t;
            let d = p.normalize();
            p.length() > self.radius + self.sample(d, (t * 0.02).max(FINEST_SPACING)).height + t * 0.012
        })
    }

    /// Finds the flattest dry spot within `reach` km of `dir`, preferably one from where
    /// `view` can be seen, if given.
    pub fn flattest_with_view(&self, dir: DVec3, reach: f64, view: Option<DVec3>) -> DVec3 {
        let (e, n) = tangents(dir);
        let mut best = (f64::MIN, dir);
        // Over a lake or the sea, look further and further away for a shore.
        for wider in [1.0, 5.0, 25.0, 125.0, 600.0] {
            let reach = reach * wider;
            for i in 0..160 {
                let r = reach * (i as f64 / 160.0).sqrt() / self.radius;
                let a = i as f64 * 2.399_963;
                let d = (dir + e * (r * a.cos()) + n * (r * a.sin())).normalize();
                let wet = self.body.has_ocean && self.surface(d).ground <= 0.004;
                let flat = self.normal(d, 0.012).dot(d) + self.normal(d, 0.06).dot(d);
                let blocked = view.is_some_and(|v| !self.sees(d, v));
                let score = flat - if blocked { 0.3 } else { 0.0 } - if wet { 1.0 } else { 0.0 } - i as f64 * 0.0002;
                if score > best.0 {
                    best = (score, d);
                }
            }
            if best.0 > 0.5 || !self.body.has_ocean || reach == 0.0 {
                break;
            }
        }
        best.1
    }
}

/// East and north unit vectors at `dir`.
pub fn tangents(dir: DVec3) -> (DVec3, DVec3) {
    let pole = if dir.y.abs() > 0.999 { DVec3::X } else { DVec3::Y };
    let e = pole.cross(dir).normalize();
    (e, dir.cross(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::bodies::{direction, find};

    #[test]
    fn detail_is_deterministic_and_bounded() {
        for name in ["Moon", "Mars", "Earth", "Jupiter", "Europa"] {
            let f = HeightField::new(find(name).unwrap(), 2000.0, None);
            for i in 0..200 {
                let d = direction((i as f64 * 7.3) % 170.0 - 85.0, i as f64 * 31.7);
                let a = f.surface(d);
                assert_eq!(a.height, f.surface(d).height);
                assert!(a.height.abs() < 40.0, "{name}: {}", a.height);
            }
        }
    }

    #[test]
    fn neighbouring_points_have_no_cliffs_at_landing_scale() {
        let f = HeightField::new(find("Moon").unwrap(), 1737.4, None);
        let d = f.flattest_near(direction(1.0, 23.0), 1.0);
        assert!(f.normal(d, 0.012).dot(d) > 0.97, "landing spot too steep");
    }

    #[test]
    fn plains_have_rolling_hills() {
        // A map without any relief, 200 m above the sea.
        let map = || HeightMap::new(64, 32, &vec![33_587u16; 64 * 32], (-8000.0, 8000.0));
        for (name, radius) in [("Earth", 6371.0), ("Mars", 3389.5), ("Moon", 1737.4)] {
            let f = HeightField::new(find(name).unwrap(), radius, Some(map()));
            let mut rise = 0.0;
            for i in 0..40 {
                // Highest minus lowest point along 3 km.
                let (start, (e, _)) = (direction(i as f64, i as f64 * 9.0), tangents(direction(i as f64, i as f64 * 9.0)));
                let line = (0..60).map(|k| f.surface((start + e * (k as f64 * 0.05 / radius)).normalize()).height);
                let (low, high) = line.fold((f64::MAX, f64::MIN), |(a, b), h| (a.min(h), b.max(h)));
                rise += (high - low) * 1000.0 / 40.0;
                let spot = f.flattest_near(start, 1.5);
                assert!(f.normal(spot, 0.012).dot(spot) > 0.97, "{name}: nowhere to land");
            }
            println!("{name}: {rise:.0} m");
            assert!((40.0..400.0).contains(&rise), "{name}: {rise:.0} m");
        }
    }

    #[test]
    fn oceans_are_level() {
        let raw = vec![0u16; 64 * 32];
        let map = HeightMap::new(64, 32, &raw, (-4000.0, 4000.0));
        let f = HeightField::new(find("Earth").unwrap(), 6371.0, Some(map));
        let s = f.surface(direction(10.0, 20.0));
        assert_eq!(s.height, 0.0);
        assert!(s.ground < -3.0);
    }

    #[test]
    fn coarse_and_fine_meshes_agree_on_the_large_shape() {
        let f = HeightField::new(find("Mars").unwrap(), 3389.5, None);
        for i in 0..50 {
            let d = direction(i as f64 - 25.0, i as f64 * 13.0);
            let diff = (f.sample(d, 5.0).height - f.surface(d).height).abs();
            assert!(diff < 3.0, "{diff}");
        }
    }

    /// How long the main thread is busy; run with `--ignored --nocapture`.
    #[test]
    #[ignore = "prints timings"]
    fn timings() {
        for name in ["Earth", "Moon", "Pluto", "Aphora"] {
            let body = find(name).unwrap();
            let radius = 2000.0;
            let maps = crate::surface::load::load_maps(body);
            let mut f = HeightField::new(body, radius, maps.height);
            f.cover = maps.color.shrunk(2048);
            let best = |run: &mut dyn FnMut()| {
                (0..5).map(|_| { let t = std::time::Instant::now(); run(); t.elapsed().as_secs_f64() * 1000.0 }).fold(f64::MAX, f64::min)
            };
            let d = direction(10.0, 20.0);
            let one = best(&mut || for i in 0..1000 { std::hint::black_box(f.surface(direction(10.0 + i as f64 * 1e-5, 20.0))); });
            let flat = best(&mut || { std::hint::black_box(f.flattest_near(d, 1.5)); });
            let sea = best(&mut || { std::hint::black_box(f.flattest_near(direction(0.0, -140.0), 1.5)); });
            println!("{name}: one sample {one:.2} us, landing search {flat:.1} ms, over the Pacific {sea:.1} ms");
        }
    }
}
