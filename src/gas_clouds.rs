use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::planet_noise::PlanetNoiseProfile;

#[derive(Component)]
pub struct PlanetNavEntity;

#[derive(Component)]
#[allow(dead_code)]
pub struct CloudLayer {
    pub layer_index: usize,
    pub base_altitude: f32,
    pub scroll_speed: f32,
}

pub fn spawn_gas_cloud_layers(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<StandardMaterial>>,
    images: &mut ResMut<Assets<Image>>,
    profile: &PlanetNoiseProfile,
) {
    let total_layers = 10;
    let spacing = profile.amplitude as f32 / 10.0;
    let extent = 500_000.0;

    for i in 0..total_layers {
        let altitude = -(i as f32) * spacing;
        let opacity = compute_layer_opacity(i, total_layers, profile);

        let texture = generate_cloud_texture(profile, altitude as f64, 512);
        let texture_handle = images.add(texture);

        let mut material = StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, opacity),
            base_color_texture: Some(texture_handle),
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            cull_mode: None,
            perceptual_roughness: 0.95,
            ..default()
        };

        // Emissive glow from atmosphere_color at 20% intensity
        material.emissive = LinearRgba::new(
            profile.atmosphere_color[0] * 0.20,
            profile.atmosphere_color[1] * 0.20,
            profile.atmosphere_color[2] * 0.20,
            profile.atmosphere_color[3] * 0.20,
        );

        let mut mesh = Plane3d::default().mesh().size(extent, extent).subdivisions(48).build();
        // Curve the cloud deck with the curvature of the gas giant
        if let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        {
            for pos in positions.iter_mut() {
                let d_sq = (pos[0] * pos[0] + pos[2] * pos[2]) as f64;
                let r = 70_000.0f64; // typical gas giant radius in km
                let drop = ((r * r + d_sq).sqrt() - r) as f32;
                pos[1] -= drop;
            }
        }
        if let Some(bevy::render::mesh::VertexAttributeValues::Float32x2(uvs)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
        {
            for uv in uvs.iter_mut() {
                uv[0] *= 8.0;
                uv[1] *= 4.0;
            }
        }

        let scroll_speed = 50.0 + (i as f32 * 10.0);

        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(materials.add(material)),
            Transform::from_xyz(0.0, altitude, 0.0),
            PlanetNavEntity,
            CloudLayer {
                layer_index: i,
                base_altitude: altitude,
                scroll_speed,
            },
        ));
    }
}

fn compute_layer_opacity(index: usize, total: usize, profile: &PlanetNoiseProfile) -> f32 {
    let normalized = index as f32 / total as f32;
    let center_dist = (normalized - 0.5).abs();
    let base_opacity = (0.75 - center_dist * 0.5).max(0.15);
    (base_opacity * profile.atmosphere_density).clamp(0.1, 0.95)
}

fn generate_cloud_texture(
    profile: &PlanetNoiseProfile,
    altitude: f64,
    resolution: u32,
) -> Image {
    let width = resolution;
    let height = resolution;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let sampler = profile.create_sampler();

    for y in 0..height {
        for x in 0..width {
            let u = x as f64 / width as f64;
            let v = y as f64 / height as f64;

            // Multi-scale cloud noise with turbulent swirl and zonal jet stream stretching
            let n_macro = sampler.sample(u * 6.0, v * 2.5 + altitude * 0.0001);
            let n_turb = sampler.sample(u * 16.0 + 30.0, v * 8.0 + 30.0);
            let n_micro = sampler.sample(u * 32.0 + 70.0, v * 16.0 + 70.0);
            let combined_noise = n_macro * 0.6 + n_turb * 0.3 + n_micro * 0.1;

            let mut color = profile.height_to_color((combined_noise + 1.0) / 2.0);

            let alpha = ((0.35 + combined_noise.abs() * 0.65) * 255.0).clamp(0.0, 255.0) as u8;
            color[3] = alpha;

            pixels.extend_from_slice(&color);
        }
    }

    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Default;
    img
}

pub fn animate_cloud_layers(
    time: Res<Time>,
    nav_state: Option<Res<crate::planetary_nav::PlanetNavState>>,
    mut clouds: Query<(&CloudLayer, &mut Transform), With<PlanetNavEntity>>,
) {
    let Some(nav) = nav_state else { return };
    if !nav.is_gaseous { return; }

    for (layer, mut transform) in clouds.iter_mut() {
        // Continuous horizontal zonal cloud drift
        let drift = (layer.scroll_speed * time.elapsed_secs() * 0.1) % 50_000.0;
        transform.translation.x = drift;
        // Position layer altitude relative to ship in floating origin space
        transform.translation.y = layer.base_altitude - nav.altitude_km;
        transform.translation.z = 0.0;
    }
}

