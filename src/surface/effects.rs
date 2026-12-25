//! Dust thrown up by the engines near the ground, and the sound of rushing air.

use bevy::audio::Volume;
use bevy::light::NotShadowCaster;
use bevy::math::DVec3;
use bevy::prelude::*;

use super::flight::{GEAR_HEIGHT, Phase};
use super::height::tangents;
use super::{Surface, SurfaceEntity, UNITS_PER_KM, dust_color};
use crate::components::PilotCamera;
use crate::resources::AppState;

pub struct EffectsPlugin;

impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup)
            .add_systems(OnEnter(AppState::InGame), start_wind)
            .add_systems(Update, blow.run_if(in_state(AppState::InGame)))
            .add_systems(
            Update,
            (emit_dust, move_dust)
                .chain()
                .run_if(in_state(AppState::InGame))
                .run_if(resource_exists::<Surface>),
        );
    }
}

#[derive(Resource)]
struct DustAssets {
    quad: Handle<Mesh>,
    puff: Handle<Image>,
    /// One material per opacity step, rebuilt per world.
    materials: Vec<Handle<StandardMaterial>>,
    world: &'static str,
    seed: u32,
}

#[derive(Component)]
struct Dust {
    /// km from the planet centre, world axes.
    pos: DVec3,
    vel: DVec3,
    age: f32,
    life: f32,
    size: f32,
}

const STEPS: usize = 8;

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut images: ResMut<Assets<Image>>) {
    let puff = images.add(crate::particles::soft_puff());
    commands.insert_resource(DustAssets {
        quad: meshes.add(Rectangle::new(1.0, 1.0)),
        puff,
        materials: Vec::new(),
        world: "",
        seed: 1,
    });
}

fn emit_dust(
    mut commands: Commands,
    time: Res<Time>,
    surface: Res<Surface>,
    mut assets: ResMut<DustAssets>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let s = &surface;
    let working = matches!(s.phase, Phase::Landing { .. } | Phase::TakingOff) || s.throttle > 0.05;
    if s.body.gas || !working || s.clearance > 0.05 || s.field.is_none() {
        return;
    }
    if assets.world != s.body.name {
        assets.world = s.body.name;
        // Unlit, because many overlapping lit sheets are slow to draw; the current
        // daylight is baked into the colour instead.
        let light = (s.sun_height() * 1.3 + 0.2).clamp(0.06, 1.0);
        let c = dust_color(s.body).to_linear() * light;
        assets.materials = (0..STEPS)
            .map(|i| {
                materials.add(StandardMaterial {
                    base_color: Color::LinearRgba(c.with_alpha(0.3 * (1.0 - i as f32 / STEPS as f32))),
                    base_color_texture: Some(assets.puff.clone()),
                    alpha_mode: AlphaMode::Blend,
                    unlit: true,
                    cull_mode: None,
                    ..default()
                })
            })
            .collect();
    }
    let strength = 1.0 - s.clearance.max(0.0) / 0.05;
    let count = (strength * 75.0 * time.delta_secs_f64()).ceil() as u32;
    let up = s.up();
    let (e, n) = tangents(up);
    let foot = up * (s.pos.length() - s.clearance.max(0.0) - GEAR_HEIGHT + 0.0004);
    let mut rand = || {
        assets.seed = assets.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (assets.seed >> 8) as f64 / (1u32 << 24) as f64
    };
    let mut born = Vec::new();
    for _ in 0..count {
        let a = rand() * std::f64::consts::TAU;
        let out = e * a.cos() + n * a.sin();
        born.push(Dust {
            pos: foot + out * (0.002 + 0.006 * rand()),
            vel: out * (0.008 + 0.02 * rand()) * strength + up * 0.004 * rand(),
            age: 0.0,
            life: 1.2 + 1.8 * rand() as f32,
            size: 0.5 + 0.8 * rand() as f32,
        });
    }
    for d in born {
        commands.spawn((
            Mesh3d(assets.quad.clone()),
            MeshMaterial3d(assets.materials[0].clone()),
            Transform::from_scale(Vec3::ZERO),
            NotShadowCaster,
            SurfaceEntity,
            d,
        ));
    }
}

fn move_dust(
    mut commands: Commands,
    time: Res<Time>,
    surface: Res<Surface>,
    assets: Res<DustAssets>,
    camera: Query<&GlobalTransform, With<PilotCamera>>,
    mut dust: Query<(Entity, &mut Dust, &mut Transform, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let Ok(cam) = camera.single() else { return };
    let dt = time.delta_secs();
    // Without air, dust flies in straight arcs and does not billow.
    let drag = if surface.body.air.is_some() { 1.6 } else { 0.25 };
    let facing = cam.rotation();
    for (e, mut d, mut t, mut m) in &mut dust {
        d.age += dt;
        if d.age > d.life {
            commands.entity(e).despawn();
            continue;
        }
        let slow = (-drag * dt as f64).exp();
        d.vel *= slow;
        d.pos = d.pos + d.vel * dt as f64;
        let f = d.age / d.life;
        t.translation = ((d.pos - surface.pos) * UNITS_PER_KM).as_vec3();
        t.rotation = facing;
        t.scale = Vec3::splat(d.size * (0.5 + 2.6 * f));
        let i = ((f * STEPS as f32) as usize).min(STEPS - 1);
        if m.0 != assets.materials[i] {
            m.0 = assets.materials[i].clone();
        }
    }
}

#[derive(Component)]
struct Wind;

fn start_wind(mut commands: Commands, assets: Res<AssetServer>) {
    commands.spawn((
        Wind,
        AudioPlayer::new(assets.load::<AudioSource>("audio/wind_loop.wav")),
        PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
    ));
}

/// Loud when plunging through thick air, a breeze after landing, silent without air.
fn blow(surface: Option<Res<Surface>>, time: Res<Time>, mut wind: Query<&mut AudioSink, With<Wind>>, mut now: Local<f32>) {
    let target = surface.and_then(|s| s.body.air.map(|a| (s, a))).map_or(0.0, |(s, a)| {
        let density = (-s.altitude().max(0.0) as f32 / (a.rayleigh_height * 1.8)).exp();
        let thickness = ((a.rayleigh + a.mie).max_element() * 60.0).clamp(0.15, 1.0);
        let rush = (s.vel.length() as f32 * 1.4).clamp(0.0, 1.0);
        density * thickness * (0.1 + 0.6 * rush)
    });
    *now += (target - *now) * (1.0 - (-2.0 * time.delta_secs()).exp());
    for mut sink in &mut wind {
        sink.set_volume(Volume::Linear(*now));
        sink.set_speed(0.8 + 0.5 * *now);
    }
}
