//! Exposure, sky light, shadows and headlights that follow the ship's surroundings.

use bevy::camera::Exposure;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, EnvironmentMapLight};
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

use super::Surface;
use super::materials::{daylight, half};
use crate::components::{PilotCamera, Ship, SunDirectionalLight};

pub const SUN_LUX: f32 = 35_000.0;
const SPACE_EV: f32 = 12.3;
/// Colour of unfiltered sunlight.
const SUN_WHITE: Vec3 = Vec3::new(1.0, 0.97, 0.92);

#[derive(Component)]
pub(super) struct Headlight;

#[allow(clippy::type_complexity)]
pub fn adapt_lighting(
    mut commands: Commands,
    time: Res<Time>,
    surface: Option<Res<Surface>>,
    camera: Query<Entity, With<PilotCamera>>,
    mut exposure: Query<&mut Exposure, With<PilotCamera>>,
    mut ambient: Query<&mut AmbientLight, With<PilotCamera>>,
    mut sun: Query<(&mut DirectionalLight, &mut CascadeShadowConfig), With<SunDirectionalLight>>,
    ship: Query<Entity, With<Ship>>,
    mut headlight: Query<(&mut SpotLight, &mut Visibility), With<Headlight>>,
    #[cfg(feature = "autoplay")] keep_off: Option<Res<super::KeepShadowsOff>>,
) {
    #[cfg(feature = "autoplay")]
    let shadows_off = keep_off.is_some();
    #[cfg(not(feature = "autoplay"))]
    let shadows_off = false;
    let Ok(cam) = camera.single() else { return };
    let (Ok(mut exposure), Ok(mut ambient)) = (exposure.single_mut(), ambient.single_mut()) else {
        commands.entity(cam).insert((
            Exposure { ev100: SPACE_EV },
            AmbientLight { color: Color::BLACK, brightness: 0.0, ..default() },
        ));
        return;
    };

    let mut ev = SPACE_EV;
    let mut lamp = 0.0;
    let mut sunshine = Vec3::ONE;
    if let Some(s) = &surface {
        let mu = s.sun_height();
        let day = ((mu + 0.12) / 0.35).clamp(0.0, 1.0);
        let day = day * day * (3.0 - 2.0 * day);
        // From high up the lit globe dominates the view, whatever is below.
        let high = (s.altitude() / (s.radius * 0.3)).clamp(0.0, 1.0) as f32;
        ev = (9.2 + 3.0 * day).max(9.2 + 3.3 * high);

        if let Some(a) = &s.body.air {
            // Low sun shines through more air and turns golden, then red.
            let alt = s.altitude() as f32;
            sunshine = daylight(a, s.radius as f32, alt, mu).lerp(Vec3::ONE, (alt / a.top).clamp(0.0, 1.0));
            if let Some(c) = s.body.clouds.filter(|c| c.coverage >= 0.99) {
                // Under an unbroken deck the day is dim, and eyes adapt.
                let under = 1.0 - ((alt - c.altitude) / c.thickness + 0.5).clamp(0.0, 1.0);
                sunshine *= 1.0 - 0.72 * under;
                ev -= 1.2 * under;
            }
        }
        // Bright ice and dark rock both end up comfortably exposed.
        ev += (s.body.tone.max_element() / 0.2).log2().clamp(-1.0, 1.5) * 0.5;
        if mu < 0.06 && s.clearance < 3.0 {
            lamp = 1.0 - (s.clearance as f32 / 3.0);
        }
    }

    let k = 1.0 - (-1.8 * time.delta_secs()).exp();
    exposure.ev100 += (ev - exposure.ev100) * k;
    // Starlight, so that nothing is ever completely black.
    ambient.color = Color::srgb(0.8, 0.88, 1.0);
    ambient.brightness = 10.0;

    let near_ground = surface.as_ref().is_some_and(|s| s.clearance < 60.0) && !shadows_off;
    for (mut light, mut cascades) in &mut sun {
        light.illuminance = SUN_LUX * sunshine.max_element().max(1e-4);
        let c = SUN_WHITE * sunshine / sunshine.max_element().max(1e-4);
        light.color = Color::linear_rgb(c.x, c.y, c.z);
        if light.shadow_maps_enabled != near_ground {
            light.shadow_maps_enabled = near_ground;
            *cascades = CascadeShadowConfigBuilder {
                num_cascades: 3,
                minimum_distance: 0.5,
                first_cascade_far_bound: 22.0,
                maximum_distance: 2500.0,
                overlap_proportion: 0.2,
            }
            .build();
        }
    }

    match headlight.single_mut() {
        Ok((mut l, mut shown)) => {
            l.intensity += (lamp * 9.0e6 - l.intensity) * k;
            // Even a dark lamp is worked out for every pixel in its reach.
            let on = l.intensity > 50.0;
            shown.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
        }
        Err(_) => {
            if let Ok(ship) = ship.single() {
                let id = commands
                    .spawn((
                        Headlight,
                        SpotLight {
                            intensity: 0.0,
                            color: Color::srgb(1.0, 0.96, 0.88),
                            range: 120.0,
                            outer_angle: 0.75,
                            inner_angle: 0.35,
                            shadow_maps_enabled: false,
                            ..default()
                        },
                        Transform::from_xyz(0.0, 0.1, -0.9).looking_to(Vec3::new(0.0, -0.35, -1.0), Vec3::Y),
                    ))
                    .id();
                commands.entity(ship).add_child(id);
            }
        }
    }
}

/// What the hull and the ground see around them: planet below, sky above, sun glare.
#[derive(Resource, Default)]
pub struct Surroundings {
    image: Handle<Image>,
    last: [f32; 6],
    wait: f32,
}

const FACE: u32 = 32;

pub fn reflect_surroundings(
    mut commands: Commands,
    time: Res<Time>,
    mut state: Local<Surroundings>,
    surface: Option<Res<Surface>>,
    flight: Res<crate::resources::FlightState>,
    camera: Query<Entity, With<PilotCamera>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok(camera) = camera.single() else { return };
    state.wait -= time.delta_secs();
    if state.wait > 0.0 {
        return;
    }
    state.wait = 0.4;

    let mut up = Vec3::Y;
    let mut sun = -flight.world_pos.as_vec3().normalize_or(Vec3::Z);
    let mut ground = Vec3::ZERO;
    let mut sky = Vec3::ZERO;
    let mut horizon = -2.0;
    if let Some(s) = &surface {
        up = s.up().as_vec3();
        sun = s.to_sun;
        let mu = s.sun_height();
        let lit = (mu * 0.95 + 0.05).clamp(0.0, 1.0);
        let r = s.radius / s.pos.length().max(s.radius);
        horizon = -(1.0 - r * r).sqrt() as f32;
        ground = s.body.tone * (SUN_LUX / std::f32::consts::PI * lit);
        if let Some(a) = s.body.air {
            let depth = (-s.altitude().max(0.0) as f32 / a.rayleigh_height).exp();
            let day = ((mu + 0.12) / 0.4).clamp(0.0, 1.0);
            let c = a.rayleigh + a.mie * 0.8;
            let hue = Vec3::splat(0.4) + c / c.max_element() * 0.6;
            sky = hue * 2600.0 * depth * day * day * (3.0 - 2.0 * day);
        }
    }
    let now = [up.x + sun.x * 3.0, up.y + sun.y * 3.0, up.z + sun.z * 3.0, ground.x / 3000.0, sky.z / 1500.0, horizon * 4.0];
    let moved = now.iter().zip(&state.last).any(|(a, b)| (a - b).abs() > 0.02);
    if !moved && images.contains(&state.image) {
        return;
    }
    state.last = now;

    let look = |d: Vec3| -> Vec3 {
        let h = d.dot(up);
        let below = 1.0 - ((h - horizon) / 0.05).clamp(0.0, 1.0);
        // Skies are paler near the horizon.
        let air = sky * (1.0 + 0.9 * (1.0 - h.clamp(0.0, 1.0)).powi(4));
        // A broad, soft glare around the sun gives the metal its shape.
        let glare = d.dot(sun).max(0.0).powi(24) * 5200.0;
        let rim = d.dot(sun.any_orthonormal_vector()).abs().powi(6) * 260.0;
        let above = air + Vec3::splat(glare + 60.0) + Vec3::new(0.6, 0.8, 1.0) * rim;
        above.lerp(ground, below)
    };
    // Mirror reflections, then ever blurrier copies for rougher metal.
    let mut levels = vec![cube(FACE, look)];
    let mut n = FACE as usize;
    while n > 1 {
        let last = &levels[levels.len() - 1];
        let mut next = Vec::with_capacity(6 * (n / 2) * (n / 2));
        for f in 0..6 {
            for y in 0..n / 2 {
                for x in 0..n / 2 {
                    let at = |x: usize, y: usize| last[f * n * n + y * n + x];
                    let (x, y) = (x * 2, y * 2);
                    next.push((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) * 0.25);
                }
            }
        }
        levels.push(next);
        n /= 2;
    }
    // Soft light arriving on a surface from its whole hemisphere.
    let directions = cube(8, |d| d);
    let radiance = cube(8, look);
    let soft = cube(8, |normal| {
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
        for (d, c) in directions.iter().zip(&radiance) {
            let w = normal.dot(*d).max(0.0);
            sum += *c * w;
            weight += w;
        }
        sum / weight
    });

    state.image = images.add(cube_image(FACE, &levels));
    commands.entity(camera).insert(EnvironmentMapLight {
        diffuse_map: images.add(cube_image(8, &[soft])),
        specular_map: state.image.clone(),
        intensity: 1.0,
        ..default()
    });
}

/// Evaluates `f` for every texel direction of a cube map.
fn cube(size: u32, f: impl Fn(Vec3) -> Vec3) -> Vec<Vec3> {
    let mut out = Vec::with_capacity((size * size * 6) as usize);
    for face in 0..6 {
        for y in 0..size {
            for x in 0..size {
                let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let d = match face {
                    0 => Vec3::new(1.0, -v, -u),
                    1 => Vec3::new(-1.0, -v, u),
                    2 => Vec3::new(u, 1.0, v),
                    3 => Vec3::new(u, -1.0, -v),
                    4 => Vec3::new(u, -v, 1.0),
                    _ => Vec3::new(-u, -v, -1.0),
                };
                // Cube maps are left-handed.
                out.push(f(Vec3::new(d.x, d.y, -d.z).normalize()));
            }
        }
    }
    out
}

fn cube_image(size: u32, levels: &[Vec<Vec3>]) -> Image {
    let mut data = Vec::new();
    for face in 0..6 {
        for level in levels {
            let n = level.len() / 6;
            for c in &level[face * n..(face + 1) * n] {
                for v in [c.x, c.y, c.z, 1.0] {
                    data.extend(half(v));
                }
            }
        }
    }
    let mut image = Image::new_uninit(
        Extent3d { width: size, height: size, depth_or_array_layers: 6 },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = levels.len() as u32;
    image.data = Some(data);
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image
}
