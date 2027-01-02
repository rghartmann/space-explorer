//! Seamless flight between orbit and the ground.
//!
//! While the ship is near a world, its position is kept in double precision
//! relative to that world's centre, and the world is drawn at true proportions
//! around the ship. Rendering uses `UNITS_PER_KM`, so the 20 m ship and a
//! 12,000 km planet share one consistent scale.

pub mod aphora;
pub mod bodies;
mod clouds;
mod dragons;
pub use dragons::Dragon;
mod effects;
pub mod flight;
pub mod height;
mod hud;
mod lighting;
pub mod load;
pub mod materials;
mod scatter;
mod simplify;
mod terrain;

use std::sync::Arc;

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{DynamicSkinnedMeshBounds, NoFrustumCulling};
use bevy::light::NotShadowCaster;
use bevy::math::{DQuat, DVec3, Vec3A};
use bevy::prelude::*;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::transform::TransformSystems;

use crate::components::{AtmosphereShell, Moon, PilotCamera, Planet, Ship};
use crate::resources::{AppState, AutoPilotState, FlightState};
use bodies::{Body, Ground};
use flight::Phase;
use height::HeightField;
use load::Maps;
use materials::*;
use terrain::{Terrain, TerrainPatch};

/// Render units per kilometre near a world (one unit is 10 m).
pub const UNITS_PER_KM: f64 = 100.0;
/// Altitudes, in planet radii, at which the ship enters and leaves a world's vicinity.
pub const ENTER_RADII: f64 = 2.0;
pub const LEAVE_RADII: f64 = 2.4;

/// Everything spawned for the current world; removed on departure.
#[derive(Component)]
pub struct SurfaceEntity;

#[derive(Component)]
struct AtmosphereQuad;

/// Marks the world the ship is visiting. Its spin is paused so that the ground
/// stays still under the ship.
#[derive(Component)]
pub struct Visited {
    mesh: Option<Handle<Mesh>>,
}

/// Present while the ship is near a world.
#[derive(Resource)]
pub struct Surface {
    pub body: &'static Body,
    pub entity: Entity,
    pub radius: f64,
    /// Ship position relative to the planet centre, km, in world axes.
    pub pos: DVec3,
    pub vel: DVec3,
    /// Planet frame to world axes. Kept exact: a rounding error here would shift the
    /// ground by the same fraction of the planet's radius.
    pub rotation: DQuat,
    pub to_sun: Vec3,
    pub phase: Phase,
    pub field: Option<Arc<HeightField>>,
    /// Height of the ship above the ground (or sea), km.
    pub clearance: f64,
    pub throttle: f64,
    pub look: Vec2,
    /// 0..1 while air friction heats the hull.
    pub heating: f32,
    pub landed_at: Option<flight::Place>,
    /// Direction (world axes) to the planet worth looking at from here: the Earth, on the Moon.
    pub neighbour: Option<DVec3>,
    /// Seconds the camera has been showing it after landing, until the player looks elsewhere.
    pub admiring: Option<f32>,
    load: Option<Task<(HeightField, Maps)>>,
}

impl Surface {
    pub fn up(&self) -> DVec3 {
        self.pos.normalize()
    }

    /// Converts a world-axes vector to the planet's own frame.
    pub fn to_planet(&self, v: DVec3) -> DVec3 {
        self.rotation.inverse() * v
    }

    pub fn planet_to_world(&self, v: DVec3) -> DVec3 {
        self.rotation * v
    }

    /// Altitude above the reference radius (sea level on Earth), km.
    pub fn altitude(&self) -> f64 {
        let up = self.to_planet(self.up());
        self.pos.length() - self.radius - self.body.bulge(up, self.radius)
    }

    /// How hard the engines work, 0..1, for flames and sound.
    pub fn engine_power(&self) -> f32 {
        match self.phase {
            Phase::Landed => 0.0,
            Phase::TakingOff => 1.0,
            Phase::Landing { .. } => 0.55,
            Phase::Arriving => 0.35,
            Phase::Free => 0.15 + 0.85 * self.throttle.abs() as f32,
        }
    }

    /// Sine of the sun's elevation at the ship.
    pub fn sun_height(&self) -> f32 {
        self.up().as_vec3().dot(self.to_sun)
    }
}

/// Textures shared by every world.
#[derive(Resource)]
struct Library {
    /// Ground colours, ground normals, noise.
    task: Option<Task<(bool, [Image; 3])>>,
    color: Handle<Image>,
    normal: Handle<Image>,
    noise: Handle<Image>,
    black: Handle<Image>,
    quad: Handle<Mesh>,
}

pub struct SurfacePlugin;

impl Plugin for SurfacePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<TerrainMaterial>::default(),
            MaterialPlugin::<AtmosphereMaterial>::default(),
            clouds::CloudsPlugin,
            effects::EffectsPlugin,
            hud::SurfaceHudPlugin,
            scatter::ScatterPlugin,
            dragons::DragonsPlugin,
        ))
        .add_systems(Startup, load_library)
        .add_systems(Update, finish_library.run_if(resource_exists::<Library>))
        .add_systems(
            Update,
            (
                enter_system.run_if(not(resource_exists::<Surface>)),
                (
                    flight::surface_flight_system,
                    build_world,
                    stream_terrain,
                    leave_system,
                )
                    .chain()
                    .run_if(resource_exists::<Surface>),
            )
                .chain()
                .after(crate::flight::FlightSet)
                .run_if(in_state(AppState::InGame)),
        )
        .add_systems(
            PostUpdate,
            (place_world, lighting::adapt_lighting, lighting::reflect_surroundings)
                .chain()
                .after(crate::rendering::logarithmic_distance_render_system)
                .before(TransformSystems::Propagate)
                .run_if(in_state(AppState::InGame)),
        )
        .add_systems(Update, (bound_the_boundless, hide_what_hills_cover).run_if(in_state(AppState::InGame)));
    }
}

/// Height (km) below which hills can hide a good part of the view.
const HILLS_MATTER: f64 = 15.0;

/// Near the ground, the graphics card compares the box around each object with the depth of
/// what was visible a moment ago, and skips everything that is entirely behind it.
fn hide_what_hills_cover(
    mut commands: Commands,
    surface: Option<Res<Surface>>,
    camera: Query<(Entity, Has<OcclusionCulling>), With<PilotCamera>>,
    #[cfg(feature = "autoplay")] keep_off: Option<Res<KeepOcclusionOff>>,
) {
    let Ok((camera, on)) = camera.single() else { return };
    // Switching takes some work, so do not do it back and forth around one height.
    let limit = if on { HILLS_MATTER * 1.3 } else { HILLS_MATTER };
    let wanted = surface.is_some_and(|s| !s.body.gas && s.field.is_some() && s.clearance < limit);
    #[cfg(feature = "autoplay")]
    let wanted = wanted && keep_off.is_none();
    if wanted && !on {
        commands.entity(camera).insert(OcclusionCulling);
    } else if on && !wanted {
        commands.entity(camera).remove::<OcclusionCulling>();
    }
}

/// Objects that must never be culled have no box, or one that does not fit. The comparison with
/// the depth does not know that and takes them for a single point, so they get a box around
/// everything.
#[allow(clippy::type_complexity)]
fn bound_the_boundless(
    mut commands: Commands,
    fresh: Query<Entity, (With<Mesh3d>, Without<DynamicSkinnedMeshBounds>, Added<NoFrustumCulling>)>,
) {
    for e in &fresh {
        commands.entity(e).try_insert(Aabb { center: Vec3A::ZERO, half_extents: Vec3A::splat(1.0e12) });
    }
}

fn load_library(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut meshes: ResMut<Assets<Mesh>>) {
    let task = AsyncComputeTaskPool::get().spawn(async {
        // Packing 100 MB of pixels here keeps the main thread free.
        let ground = load::load_ground();
        let images = [array_image(ground.color, true), array_image(ground.normal, false), noise_volume()];
        (ground.complete, images)
    });
    let black = images.add(map_image(Pixels::solid([0, 0, 0, 255]), true));
    commands.insert_resource(Library {
        task: Some(task),
        color: default(),
        normal: default(),
        noise: default(),
        black,
        quad: meshes.add(Rectangle::new(2.0, 2.0)),
    });
}

fn finish_library(mut library: ResMut<Library>, mut images: ResMut<Assets<Image>>) {
    let Some(task) = &mut library.task else { return };
    if !task.is_finished() {
        return;
    }
    let Some((complete, [color, normal, noise])) = block_on(poll_once(task)) else { return };
    if !complete {
        warn!("some ground textures are missing from assets/ground; using plain ones");
    }
    library.color = images.add(color);
    library.normal = images.add(normal);
    library.noise = images.add(noise);
    library.task = None;
}

/// Starts a visit when the ship comes close to a planet or moon.
pub fn enter_system(
    mut commands: Commands,
    mut flight: ResMut<FlightState>,
    mut autopilot: ResMut<AutoPilotState>,
    planets: Query<(Entity, &Planet, &Transform)>,
    moons: Query<(Entity, &Moon, &Transform)>,
) {
    let worlds = planets
        .iter()
        .map(|(e, p, t)| (e, p.name, p.radius, p.world_pos, t.rotation))
        .chain(moons.iter().map(|(e, m, t)| (e, m.name, m.radius, m.world_pos, t.rotation)));
    let near = worlds
        // On the way elsewhere, passing a world is not a visit.
        .filter(|w| !autopilot.active || w.1 == autopilot.destination_name)
        .map(|w| (flight.world_pos.distance(w.3) / w.2 as f64 - 1.0, w))
        .filter(|(d, _)| *d < ENTER_RADII)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, (entity, name, radius, centre, rotation))) = near else { return };
    let Some(body) = bodies::find(name) else { return };

    info!("approaching {name}");
    let mut pos = flight.world_pos - centre;
    if pos.length() < radius as f64 * 1.02 {
        pos = pos.try_normalize().unwrap_or(DVec3::Y) * radius as f64 * 1.02;
    }
    let neighbour = (name == "Moon")
        .then(|| planets.iter().find(|p| p.1.name == "Earth"))
        .flatten()
        .map(|(_, earth, _)| (earth.world_pos - centre).normalize());
    let guided = autopilot.active && autopilot.destination_name == name;
    let load = AsyncComputeTaskPool::try_get().map(|pool| {
        pool.spawn(async move {
            let mut maps = load::load_maps(body);
            let mut field = HeightField::new(body, radius as f64, maps.height.take());
            if body.has_ocean && !body.fantasy {
                field.cover = maps.color.shrunk(2048);
            }
            (field, maps)
        })
    });
    commands.insert_resource(Surface {
        body,
        entity,
        radius: radius as f64,
        pos,
        vel: flight.velocity.as_dvec3(),
        rotation: rotation.as_dquat().normalize(),
        to_sun: -centre.normalize_or(DVec3::NEG_X).as_vec3(),
        phase: if guided { Phase::Arriving } else { Phase::Free },
        field: None,
        clearance: pos.length() - radius as f64,
        throttle: 0.0,
        look: Vec2::ZERO,
        heating: 0.0,
        landed_at: None,
        neighbour,
        admiring: None,
        load,
    });
    commands.entity(entity).insert(Visited { mesh: None });
    autopilot.reset_all();
    flight.boost_mode = false;
    flight.rapid_decel = false;
    flight.angular_velocity = Vec3::ZERO;
    flight.reset_toggles();
}

/// Once the maps are read, creates the terrain and atmosphere.
#[allow(clippy::too_many_arguments)]
fn build_world(
    mut commands: Commands,
    mut surface: ResMut<Surface>,
    library: Option<Res<Library>>,
    mut images: ResMut<Assets<Image>>,
    mut terrains: ResMut<Assets<TerrainMaterial>>,
    mut airs: ResMut<Assets<AtmosphereMaterial>>,
    mut skies: ResMut<Assets<clouds::CloudMaterial>>,
) {
    let Some(library) = library.filter(|l| l.task.is_none()) else { return };
    let Some(task) = &mut surface.load else { return };
    if !task.is_finished() {
        return;
    }
    let Some((field, maps)) = block_on(poll_once(task)) else { return };
    surface.load = None;
    let body = surface.body;
    let field = Arc::new(field);
    surface.field = Some(field.clone());

    let gain = load::map_gain(body, &maps.color);
    let has_clouds = maps.clouds.is_some();
    let night = maps.night.map(|p| images.add(map_image(p, true)));
    let clouds = maps.clouds.map(|p| images.add(map_image(p, false)));
    let cloud_map = clouds.unwrap_or_else(|| library.black.clone());
    let material = terrains.add(TerrainMaterial {
        base: StandardMaterial::default(),
        extension: TerrainExt {
            params: TerrainParams {
                layers: UVec4::new(body.ground as u32, body.cliff as u32, body.has_ocean as u32, body.gas as u32),
                look: Vec4::new(gain, body.fallback_relief as f32, body.vivid, if body.fantasy { 2.0 } else if body.name == "Io" { 1.0 } else { 0.0 }),
                cloud_tint: body.clouds.map_or(Vec4::ONE, |c| c.color.extend(1.0)),
                misc: Vec4::new(
                    body.clouds.map_or(0.0, |c| c.altitude),
                    if has_clouds && body.has_ocean { 0.55 } else { 0.0 },
                    if night.is_some() { 1.4 } else { 0.0 },
                    UNITS_PER_KM as f32,
                ),
                ..default()
            },
            color_map: images.add(map_image(maps.color, true)),
            night_map: night.unwrap_or_else(|| library.black.clone()),
            cloud_map: cloud_map.clone(),
            ground_color: library.color.clone(),
            ground_normal: library.normal.clone(),
            noise: library.noise.clone(),
        },
    });
    commands.insert_resource(Terrain::new(field, material.clone()));
    commands.insert_resource(WorldMaterial(material));

    if let Some(air) = body.air {
        let c = body.clouds;
        let material = airs.add(AtmosphereMaterial {
            params: AtmosphereParams {
                rayleigh: air.rayleigh.extend(air.rayleigh_height),
                mie: air.mie.extend(air.mie_height),
                absorb: air.mie_absorb.extend(air.mie_g),
                cloud_color: c.map_or(Vec4::ZERO, |c| c.color.extend(c.opacity)),
                cloud: c.map_or(Vec4::ZERO, |c| {
                    Vec4::new(c.altitude, c.thickness, c.coverage, if has_clouds { 1.0 } else { 0.0 })
                }),
                shape: Vec4::new(surface.radius as f32, air.top, UNITS_PER_KM as f32, 0.0),
                ..default()
            },
            cloud_map,
            noise: library.noise.clone(),
            sun_table: images.add(sun_table(&air, surface.radius as f32)),
            cloud_picture: library.black.clone(),
        });
        if c.is_some()
            && let Some(mut m) = airs.get_mut(&material)
        {
            clouds::spawn(&mut commands, &mut images, &mut skies, library.quad.clone(), &mut m);
        }
        commands.spawn((
            Mesh3d(library.quad.clone()),
            MeshMaterial3d(material),
            Transform::default(),
            NoFrustumCulling,
            NotShadowCaster,
            AtmosphereQuad,
            SurfaceEntity,
        ));
    }
}

#[derive(Resource)]
struct WorldMaterial(Handle<TerrainMaterial>);

fn stream_terrain(
    mut commands: Commands,
    surface: Res<Surface>,
    terrain: Option<ResMut<Terrain>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut visibility: Query<&mut Visibility, With<TerrainPatch>>,
    mut visited: Query<(&mut Visited, Option<&Mesh3d>)>,
) {
    let Some(mut terrain) = terrain else { return };
    let eye = surface.to_planet(surface.pos);
    terrain::update_terrain(&mut commands, &mut meshes, &mut terrain, &mut visibility, eye);

    // Retire the simple distant globe once the detailed one is complete.
    if terrain.covers_globe()
        && let Ok((mut v, Some(mesh))) = visited.get_mut(surface.entity)
    {
        v.mesh = Some(mesh.0.clone());
        commands.entity(surface.entity).remove::<Mesh3d>();
    }
}

/// Ends the visit once the ship has climbed far enough away.
#[allow(clippy::too_many_arguments)]
pub fn leave_system(
    mut commands: Commands,
    surface: Res<Surface>,
    mut flight: ResMut<FlightState>,
    planets: Query<&Planet>,
    moons: Query<&Moon>,
    visited: Query<&Visited>,
    spawned: Query<Entity, With<SurfaceEntity>>,
    mut shells: Query<&mut Visibility, With<AtmosphereShell>>,
) {
    let centre = planets
        .get(surface.entity)
        .map(|p| p.world_pos)
        .or_else(|_| moons.get(surface.entity).map(|m| m.world_pos))
        .unwrap_or(DVec3::ZERO);
    // Other systems (labels, sunlight, collisions) read this position.
    flight.world_pos = centre + surface.pos;
    flight.previous_pos = flight.world_pos;
    flight.velocity = surface.vel.as_vec3();

    if surface.altitude() < surface.radius * LEAVE_RADII {
        return;
    }
    info!("leaving {}", surface.body.name);
    let cap = crate::flight::MANUAL_MAX_SPEED_SPACE;
    flight.velocity = flight.velocity.clamp_length_max(cap);
    let mesh = visited.get(surface.entity).ok().and_then(|v| v.mesh.clone());
    let mut e = commands.entity(surface.entity);
    e.remove::<Visited>();
    if let Some(mesh) = mesh {
        e.insert(Mesh3d(mesh));
    }
    for e in &spawned {
        commands.entity(e).try_despawn();
    }
    for mut v in &mut shells {
        *v = Visibility::Inherited;
    }
    commands.remove_resource::<Terrain>();
    commands.remove_resource::<WorldMaterial>();
    commands.remove_resource::<Surface>();
}

/// Positions the world around the ship, which always sits at the origin.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn place_world(
    time: Res<Time>,
    surface: Option<Res<Surface>>,
    world_material: Option<Res<WorldMaterial>>,
    mut terrains: ResMut<Assets<TerrainMaterial>>,
    mut airs: ResMut<Assets<AtmosphereMaterial>>,
    ship: Query<&Transform, With<Ship>>,
    camera: Query<(&Transform, &Projection), (With<PilotCamera>, Without<Ship>)>,
    mut globe: Query<&mut Transform, (With<Visited>, Without<Ship>, Without<PilotCamera>)>,
    mut patches: Query<
        (&TerrainPatch, &mut Transform, &Visibility),
        (Without<Visited>, Without<Ship>, Without<PilotCamera>, Without<AtmosphereShell>),
    >,
    mut quad: Query<
        (&mut Transform, &MeshMaterial3d<AtmosphereMaterial>),
        (With<AtmosphereQuad>, Without<TerrainPatch>, Without<Visited>, Without<Ship>, Without<PilotCamera>),
    >,
    mut shells: Query<&mut Visibility, With<AtmosphereShell>>,
    #[cfg(feature = "autoplay")] flat: Option<Res<FlatClouds>>,
) {
    #[cfg(feature = "autoplay")]
    let solid_clouds = flat.is_none();
    #[cfg(not(feature = "autoplay"))]
    let solid_clouds = true;
    let Some(s) = surface else { return };
    let rot = s.rotation;
    let turned = rot.as_quat();
    let centre = (-s.pos * UNITS_PER_KM).as_vec3();
    if let Ok(mut t) = globe.get_mut(s.entity) {
        t.translation = centre;
        t.rotation = turned;
        t.scale = s.body.shape.as_vec3() * UNITS_PER_KM as f32;
    }
    // Hundreds of patches wait unseen in the cache; they are placed when they are shown.
    for (patch, mut t, v) in &mut patches {
        if *v != Visibility::Hidden {
            let translation = ((rot * patch.centre - s.pos) * UNITS_PER_KM).as_vec3();
            t.set_if_neq(Transform { translation, rotation: turned, ..*t });
        }
    }
    for mut v in &mut shells {
        v.set_if_neq(Visibility::Hidden);
    }

    let now = time.elapsed_secs_wrapped();
    let to_planet = Mat3::from_quat(turned.inverse());
    // Changing a material makes the engine prepare every patch again for the camera and each
    // shadow map, so nothing in here may vary from frame to frame.
    if let Some(mut m) = world_material.as_ref().and_then(|w| terrains.get_mut(&w.0)) {
        let sun = s.to_sun.extend(s.radius as f32);
        if m.extension.params.to_planet != to_planet || m.extension.params.sun != sun {
            m.extension.params.to_planet = to_planet;
            m.extension.params.sun = sun;
        }
    }
    if let (Ok((mut t, m)), Ok(ship), Ok((cam, lens))) = (quad.single_mut(), ship.single(), camera.single()) {
        // Sorts the air behind the ship's own transparent effects.
        t.translation = centre;
        if let Some(mut m) = airs.get_mut(&m.0) {
            let eye = s.pos + (ship.rotation * cam.translation).as_dvec3() / UNITS_PER_KM;
            let p = &mut m.params;
            p.eye = eye.as_vec3().extend((eye.length() - s.radius) as f32);
            p.sun = s.to_sun.extend(lighting::SUN_LUX);
            p.shape.w = now;
            p.fx.x = s.heating;
            p.fx.y = if s.body.gas { 3.0 } else { 1.0 };
            p.fx.z = if s.body.fantasy { 1.0 } else { 0.0 };
            p.fx.w = if solid_clouds { 1.0 } else { 0.0 };
            p.to_planet = to_planet;
            if let Projection::Perspective(lens) = lens {
                let turn = ship.rotation * cam.rotation;
                let tall = (lens.fov * 0.5).tan();
                p.right = (turn * Vec3::X * tall * lens.aspect_ratio).extend(p.right.w);
                p.above = (turn * Vec3::Y * tall).extend(tall);
                p.ahead = (turn * Vec3::NEG_Z).extend(0.0);
            }
        }
    }
}

/// Drops the current visit at once, for jumping elsewhere.
#[cfg(feature = "autoplay")]
pub fn abandon(world: &mut World) {
    let Some(s) = world.remove_resource::<Surface>() else { return };
    let spawned: Vec<Entity> = world.query_filtered::<Entity, With<SurfaceEntity>>().iter(world).collect();
    for e in spawned {
        world.despawn(e);
    }
    let mut globe = world.entity_mut(s.entity);
    if let Some(mesh) = globe.take::<Visited>().and_then(|v| v.mesh) {
        globe.insert(Mesh3d(mesh));
    }
    world.remove_resource::<Terrain>();
    world.remove_resource::<WorldMaterial>();
}

/// Lets the autoplay tool measure the cost of shadows.
#[cfg(feature = "autoplay")]
#[derive(Resource)]
pub struct KeepShadowsOff;

/// Lets the autoplay tool compare with and without skipping hidden objects.
#[cfg(feature = "autoplay")]
#[derive(Resource)]
pub struct KeepOcclusionOff;

/// Lets the autoplay tool compare solid clouds with the thin layer.
#[cfg(feature = "autoplay")]
#[derive(Resource)]
pub struct FlatClouds;

/// Lets the autoplay tool compare with full detail at any distance.
#[cfg(feature = "autoplay")]
#[derive(Resource)]
pub struct FullDetail;

/// Whether streaming has caught up, and how many patches are drawn.
#[cfg(feature = "autoplay")]
pub fn terrain_status(world: &World) -> Option<(bool, usize)> {
    world.get_resource::<Terrain>().map(|t| (t.is_settled(), t.patch_count()))
}

/// Colour of what the engines blow up when landing here: the ground, but paler.
fn dust_color(body: &Body) -> Color {
    let c = match body.ground {
        Ground::Grass => Vec3::new(0.40, 0.34, 0.24),
        _ => body.tone / body.tone.max_element().max(0.01) * 0.85,
    };
    let c = c.lerp(Vec3::splat(c.element_sum() / 3.0), 0.25);
    Color::linear_rgb(c.x, c.y, c.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_spin_does_not_stretch_the_world() {
        // Half a minute of flight at 100 frames per second, as on the way to Mars.
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<AutoPilotState>().insert_resource(FlightState {
            world_pos: DVec3::new(1.0e8, 6000.0, 0.0),
            ..default()
        });
        app.world_mut().spawn((
            Planet {
                name: "Mars",
                index: 4,
                radius: 3389.5,
                orbit_radius: 1.0e8,
                orbit_speed: 0.0,
                orbit_angle: 0.0,
                rotation_speed: 0.002,
                world_pos: DVec3::new(1.0e8, 0.0, 0.0),
            },
            Transform::default(),
        ));
        let mut spin = Schedule::default();
        spin.add_systems(crate::flight::orbit_planets_system);
        for _ in 0..3000 {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(10));
            spin.run(app.world_mut());
        }
        app.add_systems(Update, enter_system);
        app.update();
        let s = app.world().resource::<Surface>();
        let ground = DVec3::new(0.3, 0.5, -0.8).normalize() * s.radius;
        let error = (s.planet_to_world(ground).length() - s.radius).abs() * 1000.0;
        assert!(error < 0.01, "ground is displaced by {error:.2} m");
    }

    #[test]
    fn a_visit_starts_near_a_world_and_ends_when_far_away() {
        let mut app = App::new();
        let centre = DVec3::new(1.0e8, 0.0, 0.0);
        let radius = 1737.4;
        let globe = Handle::<Mesh>::default();
        app.init_resource::<AutoPilotState>().insert_resource(FlightState {
            world_pos: centre + DVec3::Y * radius as f64 * 4.0,
            ..default()
        });
        let moon = app
            .world_mut()
            .spawn((
                Moon {
                    name: "Moon",
                    parent_index: 3,
                    radius,
                    orbit_radius: 384_400.0,
                    orbit_speed: 0.0,
                    orbit_angle: 0.0,
                    rotation_speed: 0.0,
                    world_pos: centre,
                },
                Transform::default(),
            ))
            .id();
        app.add_systems(Update, enter_system.run_if(not(resource_exists::<Surface>)));
        app.add_systems(PostUpdate, leave_system.run_if(resource_exists::<Surface>));

        app.update();
        assert!(!app.world().contains_resource::<Surface>(), "still in open space");

        app.world_mut().resource_mut::<FlightState>().world_pos = centre + DVec3::Y * radius as f64 * 2.0;
        app.update();
        assert!(app.world().contains_resource::<Surface>());
        // Pretend the detailed terrain replaced the simple globe.
        app.world_mut().entity_mut(moon).insert(Visited { mesh: Some(globe) });

        app.world_mut().resource_mut::<Surface>().pos = DVec3::Y * radius as f64 * 3.6;
        app.update();
        assert!(!app.world().contains_resource::<Surface>());
        assert!(app.world().entity(moon).contains::<Mesh3d>(), "distant globe is restored");
        assert!(!app.world().entity(moon).contains::<Visited>());
    }

    #[derive(Resource, Default)]
    struct Changes {
        patches: usize,
        materials: usize,
    }

    #[test]
    fn flying_does_not_rebuild_the_ground_material_or_move_hidden_patches() {
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::time::TimePlugin));
        app.init_asset::<TerrainMaterial>().init_asset::<AtmosphereMaterial>().init_resource::<Changes>();
        let material = app.world_mut().resource_mut::<Assets<TerrainMaterial>>().add(TerrainMaterial {
            base: StandardMaterial::default(),
            extension: TerrainExt {
                params: TerrainParams::default(),
                color_map: default(),
                night_map: default(),
                cloud_map: default(),
                ground_color: default(),
                ground_normal: default(),
                noise: default(),
            },
        });
        app.insert_resource(WorldMaterial(material));
        let entity = app.world_mut().spawn((Visited { mesh: None }, Transform::default())).id();
        app.insert_resource(Surface {
            body: bodies::find("Mars").unwrap(),
            entity,
            radius: 3389.5,
            pos: DVec3::Y * 3400.0,
            vel: DVec3::ZERO,
            rotation: DQuat::from_rotation_y(0.4),
            to_sun: Vec3::X,
            phase: Phase::Free,
            field: None,
            clearance: 10.0,
            throttle: 0.0,
            look: Vec2::ZERO,
            heating: 0.0,
            landed_at: None,
            neighbour: None,
            admiring: None,
            load: None,
        });
        for i in 0..20 {
            let v = if i < 5 { Visibility::Inherited } else { Visibility::Hidden };
            app.world_mut().spawn((TerrainPatch { centre: DVec3::Y * 3390.0 }, Transform::default(), v));
        }
        app.add_systems(PostUpdate, place_world);
        app.add_systems(
            Last,
            |mut n: ResMut<Changes>,
             moved: Query<(), (With<TerrainPatch>, Changed<Transform>)>,
             mut events: MessageReader<AssetEvent<TerrainMaterial>>| {
                n.patches = moved.iter().count();
                n.materials = events.read().filter(|e| matches!(e, AssetEvent::Modified { .. })).count();
            },
        );
        for _ in 0..4 {
            app.update();
        }
        let n = app.world().resource::<Changes>();
        assert_eq!((n.patches, n.materials), (0, 0), "standing still");
        for _ in 0..4 {
            app.world_mut().resource_mut::<Surface>().pos.x += 0.1;
            app.update();
            let n = app.world().resource::<Changes>();
            assert_eq!((n.patches, n.materials), (5, 0), "in flight, only visible patches move");
        }
    }
}
