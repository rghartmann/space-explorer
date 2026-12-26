//! Reads maps and ground textures from disk off the main thread.

use std::path::PathBuf;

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
