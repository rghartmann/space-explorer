//! Prepares textures loaded from files for drawing at any distance.
//!
//! The engine loads pictures without mip levels (ever smaller copies). A picture drawn
//! smaller than it is then shimmers, and is slow to read. It also keeps a second copy of
//! every picture in main memory, which nothing here needs for the big ones.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use crate::surface::materials::Pixels;

/// Smaller pictures stay in main memory: leaves are recoloured there (see `scatter.rs`).
const KEEP_UP_TO: u32 = 1024;

pub struct TexturePlugin;

impl Plugin for TexturePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shrinking>().add_systems(PreUpdate, (start, finish).chain());
    }
}

#[derive(Resource, Default)]
struct Shrinking(Vec<(AssetId<Image>, Task<Option<Pixels>>)>);

/// An opaque picture without mip levels, and whether its colours are sRGB.
fn needs_mips(image: &Image) -> Option<bool> {
    let d = &image.texture_descriptor;
    let srgb = match d.format {
        TextureFormat::Rgba8UnormSrgb => true,
        TextureFormat::Rgba8Unorm => false,
        _ => return None,
    };
    let flat = d.dimension == TextureDimension::D2 && d.size.depth_or_array_layers == 1;
    let full = image.data.as_ref().is_some_and(|p| p.len() == (d.size.width * d.size.height * 4) as usize);
    (flat && full && d.mip_level_count == 1 && d.size.width.max(d.size.height) >= 256).then_some(srgb)
}

fn start(
    mut events: MessageReader<AssetEvent<Image>>,
    assets: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut work: ResMut<Shrinking>,
) {
    for event in events.read() {
        let AssetEvent::Added { id } = event else { continue };
        // Only pictures from files; the others are prepared where they are made.
        let Some(path) = assets.get_path(*id) else { continue };
        let Some(image) = images.get(*id) else { continue };
        let Some(srgb) = needs_mips(image) else { continue };
        // The sky is always drawn larger than life, so it only needs to leave main memory.
        if path.path().ends_with("space_skybox.png") {
            if let Some(mut image) = images.get_mut(*id) {
                image.asset_usage = RenderAssetUsages::RENDER_WORLD;
            }
            continue;
        }
        let (size, Some(pixels)) = (image.texture_descriptor.size, image.data.clone()) else { continue };
        let task = AsyncComputeTaskPool::get().spawn(async move {
            // Averaging see-through leaves would make distant trees go bald.
            let opaque = pixels.chunks_exact(4).all(|p| p[3] == 255);
            opaque.then(|| Pixels::with_mips(size.width, size.height, 4, pixels, srgb))
        });
        work.0.push((*id, task));
    }
}

fn finish(
    mut work: ResMut<Shrinking>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !work.0.iter().any(|(_, t)| t.is_finished()) {
        return;
    }
    let mut done = Vec::new();
    work.0.retain_mut(|(id, task)| {
        if !task.is_finished() {
            return true;
        }
        if let Some(Some(pixels)) = block_on(poll_once(task))
            && let Some(mut image) = images.get_mut(*id)
        {
            apply(&mut image, pixels);
            done.push(*id);
        }
        false
    });
    // Materials hold on to the old picture until they change themselves.
    let users: Vec<_> = materials
        .iter()
        .filter(|(_, m)| {
            [
                &m.base_color_texture,
                &m.emissive_texture,
                &m.metallic_roughness_texture,
                &m.normal_map_texture,
                &m.occlusion_texture,
            ]
            .into_iter()
            .flatten()
            .any(|t| done.contains(&t.id()))
        })
        .map(|(id, _)| id)
        .collect();
    for id in users {
        if let Some(m) = materials.get_mut(id) {
            m.into_inner(); // marks it as changed
        }
    }
}

fn apply(image: &mut Image, pixels: Pixels) {
    let mut sampler = match &image.sampler {
        ImageSampler::Descriptor(d) => d.clone(),
        ImageSampler::Default => ImageSamplerDescriptor::linear(),
    };
    sampler.mag_filter = ImageFilterMode::Linear;
    sampler.min_filter = ImageFilterMode::Linear;
    sampler.mipmap_filter = ImageFilterMode::Linear;
    sampler.anisotropy_clamp = 8;
    image.sampler = ImageSampler::Descriptor(sampler);
    image.texture_descriptor.mip_level_count = pixels.mips;
    image.data = Some(pixels.data);
    if pixels.width.max(pixels.height) > KEEP_UP_TO {
        image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::Extent3d;

    fn picture(size: u32, alpha: u8) -> Image {
        Image::new_fill(
            Extent3d { width: size, height: size / 2, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[200, 100, 50, alpha],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        )
    }

    #[test]
    fn loaded_pictures_get_mips_and_their_materials_notice() {
        let mut app = App::new();
        app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default()));
        app.init_asset::<Image>().init_asset::<StandardMaterial>().init_resource::<Shrinking>();
        app.add_systems(PreUpdate, finish);
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(picture(2048, 255));
        let mut materials = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
        let user = materials.add(StandardMaterial { base_color_texture: Some(image.clone()), ..default() });
        let other = materials.add(StandardMaterial::default());
        app.update();
        let source = app.world().resource::<Assets<Image>>().get(&image).unwrap().data.clone().unwrap();
        let task = AsyncComputeTaskPool::get().spawn(async move { Some(Pixels::with_mips(2048, 1024, 4, source, true)) });
        while !task.is_finished() {
            std::thread::yield_now();
        }
        app.world_mut().resource_mut::<Shrinking>().0.push((image.id(), task));
        let mut cursor = app.world().resource::<Messages<AssetEvent<StandardMaterial>>>().get_cursor_current();
        app.update();
        let i = app.world().resource::<Assets<Image>>().get(&image).unwrap();
        assert_eq!(i.texture_descriptor.mip_level_count, 12);
        assert_eq!(i.asset_usage, RenderAssetUsages::RENDER_WORLD);
        let changed: Vec<_> = cursor
            .read(app.world().resource::<Messages<AssetEvent<StandardMaterial>>>())
            .filter_map(|e| if let AssetEvent::Modified { id } = e { Some(*id) } else { None })
            .collect();
        assert_eq!(changed, [user.id()], "and not {:?}", other.id());
    }

    #[test]
    fn small_and_finished_pictures_are_left_alone() {
        assert_eq!(needs_mips(&picture(2048, 255)), Some(true));
        assert_eq!(needs_mips(&picture(64, 255)), None);
        let mut ready = picture(512, 255);
        ready.texture_descriptor.mip_level_count = 10;
        assert_eq!(needs_mips(&ready), None);
    }
}
