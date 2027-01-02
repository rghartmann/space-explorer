//! Ground and atmosphere materials plus the CPU-side image preparation they need.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};

use bevy::math::DVec3;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, CompareFunction, Extent3d, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::shader::ShaderRef;

use super::bodies::Air;
use super::height::noise;

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExt>;

#[derive(ShaderType, Clone, Copy, Debug, Default, Reflect)]
pub struct TerrainParams {
    /// Render frame to planet frame.
    pub to_planet: Mat3,
    /// Direction to the sun; w = planet radius in km.
    pub sun: Vec4,
    /// Ground layer, cliff layer, ocean flag, gas flag.
    pub layers: UVec4,
    /// Brightness correction for the colour map, cloud-top relief in km, colour strength.
    pub look: Vec4,
    /// Colour of sunlit cloud on the giant planets.
    pub cloud_tint: Vec4,
    /// Cloud altitude (km), cloud-shadow strength, night-light strength, render units per km.
    pub misc: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TerrainExt {
    #[uniform(100)]
    pub params: TerrainParams,
    #[texture(101)]
    #[sampler(102)]
    pub color_map: Handle<Image>,
    #[texture(103)]
    pub night_map: Handle<Image>,
    #[texture(104)]
    pub cloud_map: Handle<Image>,
    #[texture(105, dimension = "2d_array")]
    #[sampler(106)]
    pub ground_color: Handle<Image>,
    #[texture(107, dimension = "2d_array")]
    pub ground_normal: Handle<Image>,
    #[texture(108, dimension = "3d")]
    pub noise: Handle<Image>,
}

impl MaterialExtension for TerrainExt {
    fn fragment_shader() -> ShaderRef {
        "shaders/terrain.wesl".into()
    }
}

#[derive(ShaderType, Clone, Copy, Debug, Default, Reflect)]
pub struct AtmosphereParams {
    /// Camera position relative to the planet centre (km); w = altitude above the reference radius.
    pub eye: Vec4,
    /// Direction to the sun; w = illuminance in lux.
    pub sun: Vec4,
    pub rayleigh: Vec4, // w = scale height
    pub mie: Vec4,      // w = scale height
    pub absorb: Vec4,   // w = phase anisotropy
    /// Planet radius, top of atmosphere, render units per km, time.
    pub shape: Vec4,
    /// rgb colour, w = opacity
    pub cloud_color: Vec4,
    /// altitude, thickness, coverage, has map
    pub cloud: Vec4,
    /// Entry-heating glow 0..1, size of the clouds relative to Earth's, rainbow, solid clouds.
    pub fx: Vec4,
    pub to_planet: Mat3,
    /// Camera axes, for the clouds' own picture: right and up reach to its edge.
    /// w of the first: size of a pixel at distance 1.
    pub right: Vec4,
    pub above: Vec4,
    pub ahead: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct AtmosphereMaterial {
    #[uniform(0)]
    pub params: AtmosphereParams,
    #[texture(1)]
    #[sampler(2)]
    pub cloud_map: Handle<Image>,
    #[texture(3, dimension = "3d")]
    #[sampler(4)]
    pub noise: Handle<Image>,
    #[texture(5)]
    pub sun_table: Handle<Image>,
    /// The solid clouds, drawn beforehand (see `clouds.rs`).
    #[texture(6)]
    pub cloud_picture: Handle<Image>,
}

impl Material for AtmosphereMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/atmosphere.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/atmosphere.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_compare = Some(CompareFunction::Always);
            depth.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

/// 8-bit pixels with a full mip chain, ready to become a GPU texture.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub data: Vec<u8>,
    pub mips: u32,
}

impl Pixels {
    /// Appends box-filtered mip levels. Colour data is averaged in linear light.
    pub fn with_mips(width: u32, height: u32, channels: usize, base: Vec<u8>, srgb: bool) -> Self {
        let to_linear: Vec<f32> = (0..256)
            .map(|v| {
                let c = v as f32 / 255.0;
                if srgb { c.powf(2.2) } else { c }
            })
            .collect();
        let back: Vec<u8> = (0..4096)
            .map(|v| {
                let c = v as f32 / 4095.0;
                ((if srgb { c.powf(1.0 / 2.2) } else { c }) * 255.0 + 0.5) as u8
            })
            .collect();
        let mut data = base;
        let (mut w, mut h) = (width as usize, height as usize);
        let mut start = 0;
        let mut mips = 1;
        while w > 1 || h > 1 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut next = Vec::with_capacity(nw * nh * channels);
            for y in 0..nh {
                let (y0, y1) = ((y * 2).min(h - 1), (y * 2 + 1).min(h - 1));
                for x in 0..nw {
                    let (x0, x1) = ((x * 2).min(w - 1), (x * 2 + 1).min(w - 1));
                    for c in 0..channels {
                        let g = |x: usize, y: usize| to_linear[data[start + (y * w + x) * channels + c] as usize];
                        let m = (g(x0, y0) + g(x1, y0) + g(x0, y1) + g(x1, y1)) * 0.25;
                        next.push(back[(m * 4095.0) as usize]);
                    }
                }
            }
            start = data.len();
            data.extend(next);
            (w, h) = (nw, nh);
            mips += 1;
        }
        Self { width, height, channels, data, mips }
    }

    /// The mip level closest to `width` pixels wide, without alpha.
    pub fn shrunk(&self, width: u32) -> Option<(usize, usize, Vec<[u8; 3]>)> {
        let (mut w, mut h, mut start) = (self.width as usize, self.height as usize, 0);
        while w > width as usize {
            start += w * h * self.channels;
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        let end = start + w * h * self.channels;
        (self.channels == 4 && h > 1)
            .then(|| (w, h, self.data[start..end].chunks(4).map(|p| [p[0], p[1], p[2]]).collect()))
    }

    /// Average brightness in linear light, read from the smallest mip level.
    pub fn mean_luminance(&self) -> f32 {
        let last = &self.data[self.data.len() - self.channels..];
        let c = |i: usize| (last[i.min(self.channels - 1)] as f32 / 255.0).powf(2.2);
        0.2126 * c(0) + 0.7152 * c(1) + 0.0722 * c(2)
    }

    pub fn solid(color: [u8; 4]) -> Self {
        Self { width: 1, height: 1, channels: 4, data: color.to_vec(), mips: 1 }
    }
}

fn sampler(wrap_v: ImageAddressMode) -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: wrap_v,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    })
}

fn format(channels: usize, srgb: bool) -> TextureFormat {
    match (channels, srgb) {
        (1, _) => TextureFormat::R8Unorm,
        (_, true) => TextureFormat::Rgba8UnormSrgb,
        _ => TextureFormat::Rgba8Unorm,
    }
}

pub fn map_image(p: Pixels, srgb: bool) -> Image {
    let mut img = Image::new_uninit(
        Extent3d { width: p.width, height: p.height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        format(p.channels, srgb),
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = p.mips;
    img.data = Some(p.data);
    img.sampler = sampler(ImageAddressMode::ClampToEdge);
    img
}

pub fn array_image(layers: Vec<Pixels>, srgb: bool) -> Image {
    let (w, h, mips, n) = (layers[0].width, layers[0].height, layers[0].mips, layers.len() as u32);
    let mut img = Image::new_uninit(
        Extent3d { width: w, height: h, depth_or_array_layers: n },
        TextureDimension::D2,
        format(4, srgb),
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = mips;
    img.data = Some(layers.into_iter().map(|l| l.data).collect::<Vec<_>>().concat());
    img.sampler = sampler(ImageAddressMode::Repeat);
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    img
}

const SUN_TABLE: (usize, usize) = (128, 32);

/// Fraction of sunlight that reaches a given altitude for a given sun height.
/// Must match `sun_transmittance` in atmosphere.wesl.
pub fn sun_table(air: &Air, radius: f32) -> Image {
    let (w, h) = SUN_TABLE;
    let mut data = Vec::with_capacity(w * h * 8);
    for j in 0..h {
        let alt = air.top * (j as f32 / (h - 1) as f32).powi(2);
        for i in 0..w {
            let c = sunlight(air, radius, alt, i as f32 / (w - 1) as f32);
            for v in [c.x, c.y, c.z, 1.0] {
                data.extend(half(v));
            }
        }
    }
    let mut img = Image::new(
        Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = sampler(ImageAddressMode::ClampToEdge);
    img
}

/// Sunlight at the given altitude and sine of the sun's elevation.
pub fn daylight(air: &Air, radius: f32, alt: f32, mu: f32) -> Vec3 {
    let r = radius / (radius + alt.max(0.0));
    let horizon = -(1.0 - r * r).max(0.0).sqrt();
    if mu < horizon - 0.02 {
        return Vec3::ZERO;
    }
    sunlight(air, radius, alt.max(0.0), ((mu - horizon) / (1.0 - horizon)).clamp(0.0, 1.0).sqrt())
}

/// `x` runs from the horizon (0) to straight up (1).
fn sunlight(air: &Air, radius: f32, alt: f32, x: f32) -> Vec3 {
    let r0 = (radius + alt) as f64;
    let ratio = radius as f64 / r0;
    let horizon = -(1.0 - ratio * ratio).max(0.0).sqrt();
    let mu = horizon + (1.0 - horizon) * (x as f64).powi(2);
    let top = (radius + air.top) as f64;
    let b = r0 * mu;
    let length = -b + (b * b + top * top - r0 * r0).max(0.0).sqrt();
    const N: usize = 96;
    let (mut dr, mut dm) = (0.0, 0.0);
    for k in 0..N {
        let t = length * (k as f64 + 0.5) / N as f64;
        let a = ((r0 * r0 + 2.0 * r0 * mu * t + t * t).sqrt() - radius as f64).max(0.0);
        dr += (-a / air.rayleigh_height as f64).exp();
        dm += (-a / air.mie_height as f64).exp();
    }
    let step = length / N as f64;
    let depth = air.rayleigh * (dr * step) as f32 + (air.mie + air.mie_absorb) * (dm * step) as f32;
    (-depth).exp()
}

/// 32-bit to 16-bit float, for positive in-range values.
pub fn half(v: f32) -> [u8; 2] {
    let bits = v.clamp(6.2e-5, 65000.0).to_bits();
    ((((bits >> 23) as i32 - 112) << 10) as u16 | ((bits >> 13) & 0x3ff) as u16).to_le_bytes()
}

/// Tileable 3D noise: r = billowy shapes, g = fine wisps.
pub fn noise_volume() -> Image {
    const N: usize = 64;
    let tiled = |p: DVec3, freq: f64, seed: u32| {
        // Blend opposite copies so the volume repeats without seams.
        let mut sum = 0.0;
        let mut total = 0.0;
        for k in 0..8 {
            let o = DVec3::new((k & 1) as f64, ((k >> 1) & 1) as f64, (k >> 2) as f64);
            let w = (DVec3::ONE - o) * (DVec3::ONE - p) + o * p;
            let w = w.x * w.y * w.z;
            sum += noise((p - o + 7.0) * freq, seed) * w;
            total += w * w;
        }
        sum / total.sqrt()
    };
    let mut data = Vec::with_capacity(N * N * N * 4);
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                let p = DVec3::new(x as f64, y as f64, z as f64) / N as f64;
                let a = tiled(p, 4.0, 1) + 0.5 * tiled(p, 8.0, 2) + 0.25 * tiled(p, 16.0, 3);
                let b = tiled(p, 12.0, 4) + 0.5 * tiled(p, 24.0, 5);
                let q = |v: f64| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                data.extend([q(a * 0.9), q(b), 0, 255]);
            }
        }
    }
    // Seen from far away, neighbouring pixels are many texels apart. Without smaller copies
    // that is slow to read and gives meaningless speckles.
    let (mut start, mut n) = (0, N);
    while n > 1 {
        let half = n / 2;
        for z in 0..half {
            for y in 0..half {
                for x in 0..half {
                    for c in 0..4 {
                        let sum: u32 = (0..8)
                            .map(|k| {
                                let (x, y, z) = (x * 2 + (k & 1), y * 2 + (k >> 1 & 1), z * 2 + (k >> 2));
                                data[start + ((z * n + y) * n + x) * 4 + c] as u32
                            })
                            .sum();
                        data.push(((sum + 4) / 8) as u8);
                    }
                }
            }
        }
        start += n * n * n * 4;
        n = half;
    }
    let mut img = Image::new_uninit(
        Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: N as u32 },
        TextureDimension::D3,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = N.ilog2() + 1;
    img.data = Some(data);
    img.sampler = sampler(ImageAddressMode::Repeat);
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_encode_correctly() {
        assert_eq!(half(1.0), 0x3C00u16.to_le_bytes());
        assert_eq!(half(2600.0), 0x6914u16.to_le_bytes());
    }

    #[test]
    fn sunsets_are_red() {
        let air = crate::surface::bodies::find("Earth").unwrap().air.unwrap();
        let noon = sunlight(&air, 6371.0, 0.0, 1.0);
        let dusk = sunlight(&air, 6371.0, 0.0, 0.0);
        assert!(noon.min_element() > 0.7, "{noon}");
        assert!(dusk.x > 3.0 * dusk.z && dusk.x < 0.5 * noon.x, "{dusk}");
    }

    #[test]
    fn distant_noise_is_calm() {
        let img = noise_volume();
        let data = img.data.unwrap();
        let sizes: Vec<usize> = (0..7).map(|m| (64usize >> m).pow(3) * 4).collect();
        assert_eq!(img.texture_descriptor.mip_level_count, 7);
        assert_eq!(data.len(), sizes.iter().sum::<usize>());
        // The smallest copy is the average of everything, about half way.
        let last = &data[data.len() - 4..];
        assert!(last[..2].iter().all(|v| (118..=137).contains(v)), "{last:?}");
    }

    #[test]
    fn mip_chain_has_the_size_the_gpu_expects() {
        let p = Pixels::with_mips(8, 4, 4, vec![128; 8 * 4 * 4], true);
        assert_eq!(p.mips, 4);
        assert_eq!(p.data.len(), (32 + 8 + 2 + 1) * 4);
        assert!(p.data.iter().all(|&v| (v as i32 - 128).abs() <= 2));
    }
}
