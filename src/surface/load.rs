//! Reads maps and ground textures from disk off the main thread.

use std::path::PathBuf;

use bevy::prelude::*;

use super::bodies::{Body, GROUND_LAYERS};
use super::height::HeightMap;
use super::materials::Pixels;

/// The game's asset folder, found the same way Bevy finds it.
pub fn asset_dir() -> PathBuf {
    for var in ["BEVY_ASSET_ROOT", "CARGO_MANIFEST_DIR"] {
        if let Some(root) = std::env::var_os(var) {
            return PathBuf::from(root).join("assets");
        }
    }
    PathBuf::from("assets")
}

pub struct Maps {
    pub height: Option<HeightMap>,
    pub color: Pixels,
    pub night: Option<Pixels>,
    pub clouds: Option<Pixels>,
}

fn open(path: PathBuf) -> Option<image::DynamicImage> {
    let bytes = std::fs::read(&path).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.no_limits();
    match reader.decode() {
        Ok(i) => Some(i),
        Err(e) => {
            bevy::log::warn!("could not read {}: {e}", path.display());
            None
        }
    }
}

fn color(path: PathBuf) -> Option<Pixels> {
    let i = open(path)?.into_rgba8();
    Some(Pixels::with_mips(i.width(), i.height(), 4, i.into_raw(), true))
}

fn gray(path: PathBuf) -> Option<Pixels> {
    let i = open(path)?.into_luma8();
    Some(Pixels::with_mips(i.width(), i.height(), 1, i.into_raw(), false))
}

pub fn load_maps(body: &'static Body) -> Maps {
    let planets = asset_dir().join("planets");
    let file = |suffix: &str| planets.join(format!("{}_{suffix}", body.key));
    let height = if body.height_range.1 > body.height_range.0 {
        open(file("height.png")).map(|i| {
            let i = i.into_luma16();
            HeightMap::new(i.width() as usize, i.height() as usize, i.as_raw(), body.height_range)
        })
    } else {
        None
    };
    let textures = asset_dir().join("textures");
    let color = color(file("color.jpg"))
        .or_else(|| color(textures.join(format!("{}.jpg", body.key))))
        .or_else(|| color(textures.join(format!("{}.png", body.key))))
        .unwrap_or_else(|| Pixels::solid([150, 145, 140, 255]));
    Maps {
        height,
        color,
        night: self::color(file("night.jpg")),
        clouds: gray(file("clouds.jpg")),
    }
}

pub struct GroundTextures {
    pub color: Vec<Pixels>,
    pub normal: Vec<Pixels>,
    pub complete: bool,
}

pub fn load_ground() -> GroundTextures {
    const SIZE: u32 = 1024;
    let dir = asset_dir().join("ground");
    let mut complete = true;
    let mut layer = |name: &str, fallback: [u8; 4]| {
        let img = open(dir.join(name)).map(|i| i.into_rgba8());
        match img {
            Some(i) if i.dimensions() == (SIZE, SIZE) => i.into_raw(),
            _ => {
                complete = false;
                fallback.repeat((SIZE * SIZE) as usize)
            }
        }
    };
    let color = GROUND_LAYERS
        .iter()
        .map(|n| Pixels::with_mips(SIZE, SIZE, 4, layer(&format!("{n}_color.jpg"), [128, 128, 128, 255]), true))
        .collect();
    // Beside each normal go the layer's roughness (blue) and ambient occlusion (alpha).
    let normal = GROUND_LAYERS
        .iter()
        .map(|n| {
            let mut raw = layer(&format!("{n}_normal.jpg"), [128, 128, 255, 255]);
            let light = open(dir.join(format!("{n}_light.jpg"))).map(|i| i.into_rgba8()).filter(|i| i.dimensions() == (SIZE, SIZE));
            match light {
                Some(l) => {
                    for (px, l) in raw.chunks_exact_mut(4).zip(l.as_raw().chunks_exact(4)) {
                        px[2] = l[1];
                        px[3] = l[0];
                    }
                }
                None => {
                    for px in raw.chunks_exact_mut(4) {
                        px[2] = 200;
                        px[3] = 255;
                    }
                }
            }
            Pixels::with_mips(SIZE, SIZE, 4, raw, false)
        })
        .collect();
    GroundTextures { color, normal, complete }
}

/// Brightness correction for a world's colour map. Published maps are often brightened;
/// this brings them back to the real albedo.
pub fn map_gain(body: &Body, map: &Pixels) -> f32 {
    let tone = body.tone.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    (tone / map.mean_luminance().max(0.01)).clamp(0.3, 2.4)
}

/// Redraws the globes seen from open space out of the detailed maps, with the colours the
/// ground has during a visit, so that nothing changes on arrival.
/// Run with `cargo run --release -- --bake-globes`.
pub fn bake_globes() {
    for body in super::bodies::BODIES {
        // Earth's map has black seas, which need its air; Aphora is drawn by `--bake-aphora`.
        if body.has_ocean {
            continue;
        }
        let Some(map) = color(asset_dir().join("planets").join(format!("{}_color.jpg", body.key))) else {
            println!("{}: no map", body.name);
            continue;
        };
        let gain = map_gain(body, &map);
        // Venus shows only the top of its unbroken clouds.
        let deck = body.clouds.filter(|c| c.coverage >= 0.99 && !body.gas).and_then(|c| {
            Some((c, color(asset_dir().join("planets").join(format!("{}_clouds.jpg", body.key)))?))
        });
        let Some((w, h, pixels)) = deck.as_ref().map_or(&map, |d| &d.1).shrunk(4096) else { continue };
        let mut out = Vec::with_capacity(w * h * 3);
        for px in pixels {
            // The same sums as in terrain.wesl.
            let c = Color::srgb_u8(px[0], px[1], px[2]).to_linear().to_vec3() * gain;
            let gray = Vec3::splat(c.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
            let mut c = gray.lerp(c, body.vivid).clamp(Vec3::ZERO, Vec3::ONE);
            if let Some((clouds, _)) = &deck {
                // As in atmosphere.wesl.
                c = Vec3::new(0.62, 0.47, 0.33).lerp(Vec3::ONE, px[0] as f32 / 255.0) * clouds.color * 0.75;
            }
            out.extend(Color::linear_rgb(c.x, c.y, c.z).to_srgba().to_u8_array_no_alpha());
        }
        let path = asset_dir().join("textures").join(format!("{}.jpg", body.key));
        let saved = std::fs::File::create(&path).map_err(image::ImageError::IoError).and_then(|f| {
            image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 90)
                .encode(&out, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        });
        println!("{}: {w} x {h}, brightness x{gain:.2}, {saved:?}", body.name);
    }
}
