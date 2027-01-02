//! Draws the solid clouds into a picture of their own, half as wide and high as the scene.
//! They are soft, so nobody can tell, and it takes a quarter of the work. The atmosphere
//! shader then puts them behind and in front of everything else at full sharpness.

use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::camera::{CameraUpdateSystems, Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureFormat,
};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{Material2d, Material2dKey, Material2dPipeline, Material2dPlugin};

use super::SurfaceEntity;
use super::materials::{AtmosphereMaterial, AtmosphereParams};
use crate::components::PilotCamera;

/// Keeps the cloud picture out of the other cameras' views.
const LAYER: usize = 7;

/// Same inputs as [`AtmosphereMaterial`], except for the picture it draws.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct CloudMaterial {
    #[uniform(0)]
    params: AtmosphereParams,
    #[texture(1)]
    #[sampler(2)]
    cloud_map: Handle<Image>,
    #[texture(3, dimension = "3d")]
    #[sampler(4)]
    noise: Handle<Image>,
    #[texture(5)]
    sun_table: Handle<Image>,
}

impl Material2d for CloudMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/atmosphere.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/atmosphere.wesl".into()
    }
    fn specialize(
        _: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.shader_defs.push("CLOUD_PASS".into());
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.push("CLOUD_PASS".into());
        }
        Ok(())
    }
}

pub struct CloudsPlugin;

impl Plugin for CloudsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(Material2dPlugin::<CloudMaterial>::default()).add_systems(
            PostUpdate,
            (fit.before(CameraUpdateSystems), copy_params.after(super::place_world)),
        );
    }
}

#[derive(Component)]
struct CloudCamera {
    picture: Handle<Image>,
}

/// Sets up the picture for a new world and hands it to its atmosphere.
pub fn spawn(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    skies: &mut Assets<CloudMaterial>,
    quad: Handle<Mesh>,
    air: &mut AtmosphereMaterial,
) {
    // The right size follows in `fit`.
    let picture = images.add(Image::new_target_texture(16, 16, TextureFormat::Rgba16Float, None));
    air.cloud_picture = picture.clone();
    commands.spawn((
        CloudCamera { picture: picture.clone() },
        Camera2d,
        Camera { order: -1, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
        RenderTarget::Image(picture.into()),
        // These are measurements rather than colours; nothing may touch them up.
        (Hdr, Tonemapping::None, Msaa::Off),
        RenderLayers::layer(LAYER),
        SurfaceEntity,
    ));
    commands.spawn((
        Mesh2d(quad),
        MeshMaterial2d(skies.add(CloudMaterial {
            params: air.params,
            cloud_map: air.cloud_map.clone(),
            noise: air.noise.clone(),
            sun_table: air.sun_table.clone(),
        })),
        NoFrustumCulling,
        RenderLayers::layer(LAYER),
        SurfaceEntity,
    ));
}

/// Keeps the picture at half the size of the scene, which changes with the speed of the computer.
fn fit(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    clouds: Query<(Entity, &CloudCamera)>,
    scene: Query<&RenderTarget, With<PilotCamera>>,
) {
    let (Ok((entity, clouds)), Ok(RenderTarget::Image(scene))) = (clouds.single(), scene.single()) else { return };
    let Some(size) = images.get(&scene.handle).map(|i| (i.size() / 2).max(UVec2::splat(16))) else { return };
    if images.get(&clouds.picture).is_some_and(|i| i.size() != size) {
        if let Some(mut image) = images.get_mut(&clouds.picture) {
            image.resize(Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 });
        }
        let target = ImageRenderTarget { handle: clouds.picture.clone(), scale_factor: 1.0 };
        commands.entity(entity).insert(RenderTarget::Image(target));
    }
}

/// The clouds are drawn with the same numbers as the air around them.
fn copy_params(
    airs: Res<Assets<AtmosphereMaterial>>,
    mut skies: ResMut<Assets<CloudMaterial>>,
    images: Res<Assets<Image>>,
    air: Query<&MeshMaterial3d<AtmosphereMaterial>>,
    sky: Query<&MeshMaterial2d<CloudMaterial>>,
) {
    let (Ok(air), Ok(sky)) = (air.single(), sky.single()) else { return };
    let (Some(air), Some(mut sky)) = (airs.get(&air.0), skies.get_mut(&sky.0)) else { return };
    sky.params = air.params;
    if let Some(picture) = images.get(&air.cloud_picture) {
        sky.params.right.w = 2.0 * air.params.above.w / picture.size().y as f32;
    }
}
