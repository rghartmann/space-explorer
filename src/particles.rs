use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::components::{EmitterType, PilotCamera, Ship, ThrusterEmitter, ThrusterLight, ThrusterParticle};
use crate::resources::{AppState, AutoPilotState, FlightState};

pub struct ParticlePlugin;

impl Plugin for ParticlePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(AppState::InGame), setup_particle_assets)
            .add_systems(Update, light_plumes.run_if(resource_exists::<ParticleAssets>))
            .add_systems(
                Update,
                (thruster_particle_system, update_thruster_particles_system, animate_plumes, hide_dark_lamps)
                    .run_if(in_state(AppState::InGame)),
            );
    }
}

struct PseudoRng(u32);

impl PseudoRng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 123456789 } else { seed })
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn gen_range(&mut self, range: std::ops::Range<f32>) -> f32 {
        let norm = (self.next_u32() as f64 / 4294967295.0) as f32;
        range.start + norm * (range.end - range.start)
    }

    fn gen_bool(&mut self, p: f32) -> bool {
        self.gen_range(0.0..1.0) < p
    }
}

#[derive(Resource)]
pub struct ParticleAssets {
    pub quad_mesh: Handle<Mesh>,
    pub ring_mesh: Handle<Mesh>,
    pub normal_mat: Handle<StandardMaterial>,
    pub boost_mat: Handle<StandardMaterial>,
    pub core_mat: Handle<StandardMaterial>,
    pub boost_ring_mat: Handle<StandardMaterial>,
}

pub fn setup_particle_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let puff = images.add(soft_puff());
    // Colours above 1.0 make the bloom effect pick the flames up.
    let mut glow = |r: f32, g: f32, b: f32, a: f32, textured: bool| {
        materials.add(StandardMaterial {
            base_color: Color::linear_rgba(r, g, b, a),
            base_color_texture: textured.then(|| puff.clone()),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        })
    };
    commands.insert_resource(ParticleAssets {
        quad_mesh: meshes.add(Rectangle::new(0.85, 0.85)),
        ring_mesh: meshes.add(Torus::new(0.05, 0.35).mesh()),
        normal_mat: glow(0.3, 1.4, 3.8, 0.36, true),
        core_mat: glow(4.0, 5.5, 7.5, 0.5, true),
        boost_mat: glow(5.0, 0.9, 5.5, 0.6, true),
        boost_ring_mat: glow(2.2, 0.8, 3.0, 0.5, false),
    });
}

/// White disc that fades smoothly to transparent.
pub fn soft_puff() -> Image {
    const N: u32 = 64;
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / N as f32 * 2.0 - 1.0;
            let a = (1.0 - p.length()).clamp(0.0, 1.0);
            data.extend([255, 255, 255, (a * a * (3.0 - 2.0 * a) * 255.0) as u8]);
        }
    }
    Image::new(
        Extent3d { width: N, height: N, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

pub fn spawn_thruster_emitters(commands: &mut Commands, ship_entity: Entity) {
    // Twin rear engine nozzles + central boost core offset precisely aligned with 0.14 scaled spaceship GLTF exhaust ports
    // Nose points -Z, back of ship is +Z
    let left_offset = Vec3::new(-0.144, 0.025, 0.75);
    let right_offset = Vec3::new(0.144, 0.025, 0.75);
    let center_offset = Vec3::new(0.0, 0.030, 0.73);

    // Left Thruster Emitter & Light
    let left_emitter = commands
        .spawn((
            ThrusterEmitter {
                emitter_type: EmitterType::LeftEngine,
            },
            Transform::from_translation(left_offset),
            Visibility::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                ThrusterLight {
                    emitter_type: EmitterType::LeftEngine,
                },
                PointLight {
                    intensity: 0.0,
                    color: Color::srgb(0.2, 0.8, 1.0),
                    range: 6.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::IDENTITY,
            ));
        })
        .id();

    // Right Thruster Emitter & Light
    let right_emitter = commands
        .spawn((
            ThrusterEmitter {
                emitter_type: EmitterType::RightEngine,
            },
            Transform::from_translation(right_offset),
            Visibility::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                ThrusterLight {
                    emitter_type: EmitterType::RightEngine,
                },
                PointLight {
                    intensity: 0.0,
                    color: Color::srgb(0.2, 0.8, 1.0),
                    range: 6.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::IDENTITY,
            ));
        })
        .id();

    // Center FTL Boost Emitter & Light
    let center_emitter = commands
        .spawn((
            ThrusterEmitter {
                emitter_type: EmitterType::CenterBoost,
            },
            Transform::from_translation(center_offset),
            Visibility::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                ThrusterLight {
                    emitter_type: EmitterType::CenterBoost,
                },
                PointLight {
                    intensity: 0.0,
                    color: Color::srgb(0.9, 0.3, 1.0),
                    range: 10.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::IDENTITY,
            ));
        })
        .id();

    commands.entity(ship_entity).add_child(left_emitter);
    commands.entity(ship_entity).add_child(right_emitter);
    commands.entity(ship_entity).add_child(center_emitter);
}

#[allow(clippy::too_many_arguments)]
pub fn thruster_particle_system(
    mut commands: Commands,
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    flight_state: Res<FlightState>,
    autopilot: Res<AutoPilotState>,
    particle_assets: Option<Res<ParticleAssets>>,
    ship_query: Query<Entity, With<Ship>>,
    emitter_query: Query<(&ThrusterEmitter, &Transform)>,
    mut light_query: Query<(&ThrusterLight, &mut PointLight)>,
) {
    let Some(assets) = particle_assets else {
        return;
    };
    let Ok(ship_entity) = ship_query.single() else {
        return;
    };

    let dt = time.delta_secs();
    let is_boosting = flight_state.boost_mode;
    let speed = flight_state.velocity.length();
    let is_moving = speed > 0.1;
    let is_accelerating = flight_state.accel_active
        || flight_state.land_active
        || flight_state.orbit_active
        || keyboard.pressed(KeyCode::KeyW)
        || autopilot.active;

    if !is_boosting && !is_moving && !is_accelerating {
        for (_, mut light) in &mut light_query {
            light.intensity = light.intensity.lerp(0.0, (10.0 * dt).min(1.0));
        }
        return;
    }

    let speed_cap = crate::flight::MAX_SPEED_CAP;
    let speed_factor = (speed / crate::flight::MANUAL_MAX_SPEED_SPACE).clamp(0.1, 1.0);
    let boost_factor = (speed / speed_cap).clamp(0.0, 1.0);

    // Dynamic light intensities and colors for thruster nozzles
    for (light_tag, mut light) in &mut light_query {
        if is_boosting {
            light.color = Color::srgb(0.95, 0.3, 1.0);
            let target_intensity = if light_tag.emitter_type == EmitterType::CenterBoost {
                1_800.0
            } else {
                1_000.0
            };
            light.intensity = light.intensity.lerp(
                target_intensity * (0.5 + 0.5 * boost_factor),
                (15.0 * dt).min(1.0),
            );
            light.range = 8.0;
        } else if is_moving || is_accelerating {
            if light_tag.emitter_type == EmitterType::CenterBoost {
                light.intensity = light.intensity.lerp(0.0, (15.0 * dt).min(1.0));
            } else {
                light.color = Color::srgb(0.2, 0.8, 1.0);
                let target_intensity = 300.0 + speed_factor * 600.0;
                light.intensity = light.intensity.lerp(target_intensity, (15.0 * dt).min(1.0));
                light.range = 3.0 + speed_factor * 2.0;
            }
        } else {
            light.intensity = light.intensity.lerp(0.0, (10.0 * dt).min(1.0));
        }
    }

    let seed = (time.elapsed_secs_f64() * 100000.0) as u32;
    let mut rng = PseudoRng::new(seed);

    for (emitter, emitter_transform) in &emitter_query {
        // Center emitter only fires in boost mode
        if emitter.emitter_type == EmitterType::CenterBoost && !is_boosting {
            continue;
        }

        let origin_pos = emitter_transform.translation;

        // The steady flame is a plume (see below); loose sparks only appear in warp.
        let spawn_count = match (is_boosting, emitter.emitter_type) {
            (false, _) => 0,
            (true, EmitterType::CenterBoost) => 6,
            (true, _) => 5,
        };

        for _ in 0..spawn_count {
            let offset_jitter = Vec3::new(
                rng.gen_range(-0.012..0.012),
                rng.gen_range(-0.012..0.012),
                rng.gen_range(-0.01..0.01),
            );
            let spawn_pos = origin_pos + offset_jitter;

            let (
                mesh_handle,
                mat_handle,
                particle_speed,
                lifetime,
                initial_scale,
                target_scale,
                is_ring,
            ) = {
                let is_core = rng.gen_bool(0.3);
                let is_ring = rng.gen_bool(0.15);

                if is_ring {
                    (
                        assets.ring_mesh.clone(),
                        assets.boost_ring_mat.clone(),
                        rng.gen_range(16.0..28.0),
                        rng.gen_range(0.2..0.4),
                        0.08,
                        0.50,
                        true,
                    )
                } else if is_core {
                    (
                        assets.quad_mesh.clone(),
                        assets.core_mat.clone(),
                        rng.gen_range(18.0..32.0),
                        rng.gen_range(0.1..0.22),
                        0.14,
                        0.02,
                        false,
                    )
                } else {
                    (
                        assets.quad_mesh.clone(),
                        assets.boost_mat.clone(),
                        rng.gen_range(14.0..28.0),
                        rng.gen_range(0.18..0.35),
                        0.18,
                        0.04,
                        false,
                    )
                }
            };

            let spread_x = rng.gen_range(-0.045..0.045);
            let spread_y = rng.gen_range(-0.045..0.045);
            let local_vel = Vec3::new(
                spread_x * particle_speed,
                spread_y * particle_speed,
                particle_speed,
            );

            let particle_entity = commands
                .spawn((
                    Mesh3d(mesh_handle),
                    MeshMaterial3d(mat_handle),
                    Transform::from_translation(spawn_pos).with_scale(Vec3::splat(initial_scale)),
                    NotShadowCaster,
                    ThrusterParticle {
                        velocity: local_vel,
                        lifetime: 0.0,
                        max_lifetime: lifetime,
                        initial_scale,
                        target_scale,
                        is_ring,
                    },
                ))
                .id();

            commands.entity(ship_entity).add_child(particle_entity);
        }
    }
}

pub fn update_thruster_particles_system(
    mut commands: Commands,
    time: Res<Time>,
    camera: Query<&Transform, (With<PilotCamera>, Without<ThrusterParticle>)>,
    mut particle_query: Query<(Entity, &mut Transform, &mut ThrusterParticle)>,
) {
    let dt = time.delta_secs();
    // Particles and camera are both attached to the ship.
    let facing = camera.single().map_or(Quat::IDENTITY, |c| c.rotation);

    for (entity, mut transform, mut particle) in &mut particle_query {
        particle.lifetime += dt;
        if particle.lifetime >= particle.max_lifetime {
            commands.entity(entity).despawn();
            continue;
        }

        let progress = (particle.lifetime / particle.max_lifetime).clamp(0.0, 1.0);

        // Move particle backward in local space
        transform.translation += particle.velocity * dt;

        // Scale interpolation (rings expand, plasma shrinks)
        let current_scale =
            particle.initial_scale + (particle.target_scale - particle.initial_scale) * progress;

        if particle.is_ring {
            // FTL Shockwave rings expand horizontally/vertically while retaining thin profile
            transform.scale = Vec3::new(current_scale * 1.5, current_scale * 1.5, 0.3);
        } else {
            transform.rotation = facing;
            transform.scale = Vec3::splat(current_scale);
        }
    }
}

/// One soft blob of an engine flame. Overlapping blobs read as a smooth plume.
#[derive(Component)]
pub struct Plume {
    /// 0 at the nozzle, 1 at the tip.
    along: f32,
    origin: Vec3,
    core: bool,
}

const PLUME_BLOBS: usize = 26;

/// Adds the flames once the ship and its materials exist.
fn light_plumes(
    mut commands: Commands,
    assets: Res<ParticleAssets>,
    ship: Query<Entity, With<Ship>>,
    plumes: Query<(), With<Plume>>,
    emitters: Query<(&ThrusterEmitter, &Transform)>,
) {
    let Ok(ship) = ship.single() else { return };
    if !plumes.is_empty() {
        return;
    }
    for (emitter, at) in &emitters {
        if emitter.emitter_type == EmitterType::CenterBoost {
            continue;
        }
        for core in [false, true] {
            for i in 0..PLUME_BLOBS {
                let blob = commands
                    .spawn((
                        Plume { along: i as f32 / (PLUME_BLOBS - 1) as f32, origin: at.translation, core },
                        Mesh3d(assets.quad_mesh.clone()),
                        MeshMaterial3d(if core { assets.core_mat.clone() } else { assets.normal_mat.clone() }),
                        Transform::from_scale(Vec3::ZERO),
                        NotShadowCaster,
                    ))
                    .id();
                commands.entity(ship).add_child(blob);
            }
        }
    }
}

/// Even a dark lamp is worked out for every pixel in its reach.
fn hide_dark_lamps(mut lamps: Query<(&PointLight, &mut Visibility), With<ThrusterLight>>) {
    for (lamp, mut shown) in &mut lamps {
        shown.set_if_neq(if lamp.intensity > 1.0 { Visibility::Inherited } else { Visibility::Hidden });
    }
}

fn animate_plumes(
    time: Res<Time>,
    flight: Res<FlightState>,
    autopilot: Res<AutoPilotState>,
    surface: Option<Res<crate::surface::Surface>>,
    camera: Query<&Transform, (With<PilotCamera>, Without<Plume>)>,
    mut power: Local<f32>,
    mut plumes: Query<(&Plume, &mut Transform)>,
) {
    let target = if let Some(s) = &surface {
        s.engine_power()
    } else if flight.boost_mode {
        1.6
    } else if flight.accel_active || flight.land_active || flight.orbit_active || autopilot.active {
        1.0
    } else if flight.velocity.length() > 0.1 {
        0.3
    } else {
        0.0
    };
    *power += (target - *power) * (1.0 - (-5.0 * time.delta_secs()).exp());
    let facing = camera.single().map_or(Quat::IDENTITY, |c| c.rotation);
    let t = time.elapsed_secs();
    for (p, mut at) in &mut plumes {
        if *power < 0.02 && at.scale == Vec3::ZERO {
            continue;
        }
        let flicker = 1.0 + 0.1 * (t * 47.0 + p.along * 9.0).sin() + 0.07 * (t * 83.0 + p.origin.x * 40.0).sin();
        let length = if p.core { 0.45 } else { 1.0 } * *power * flicker;
        let width = if p.core { 0.13 } else { 0.27 } * (0.5 + 0.5 * power.min(1.0));
        at.translation = p.origin + Vec3::Z * (0.02 + p.along * length);
        at.rotation = facing;
        at.scale = Vec3::splat(if *power < 0.02 { 0.0 } else { width * (1.0 - p.along * 0.72) * flicker });
    }
}
