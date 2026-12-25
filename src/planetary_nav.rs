//! Planetary Navigation mode state machine.
//!
//! Manages automatic entry/exit transitions, terrain/cloud lifecycle,
//! atmospheric effects, and the navigation HUD overlay. Entry is triggered
//! automatically when the ship descends below a body's atmosphere threshold.
//! Exit is triggered when the ship ascends above the exit altitude.
//!
//! The Sun is excluded from planetary navigation.

use bevy::prelude::*;

use crate::components::{Moon, Planet, Sun};
use crate::gas_clouds::{self, PlanetNavEntity};
use crate::planet_noise::PlanetNoiseProfile;
use crate::procedural_tiles::{self, ProceduralTerrain};
use crate::resources::{AppState, AutoPilotState, FlightState};
use crate::terrain_bridge;

// ---------------------------------------------------------------------------
// Resources
// ---------------------------------------------------------------------------

/// Resource present only while in planetary navigation mode.
/// Its existence drives all nav-mode systems via `resource_exists` run conditions.
#[derive(Resource)]
pub struct PlanetNavState {
    /// Name of the planet/moon being navigated.
    pub planet_name: String,
    /// ECS entity of the planet/moon (to hide/show its space-scale mesh).
    pub planet_entity: Entity,
    /// Planet's real radius in km.
    pub planet_radius: f32,
    /// Planet's world position at entry time (km, absolute solar system coords).
    pub planet_world_pos: Vec3,
    /// Current altitude above the nominal surface in km.
    pub altitude_km: f32,
    /// Noise profile driving terrain generation / cloud appearance.
    pub noise_profile: PlanetNoiseProfile,
    /// Whether this body uses gas cloud layers instead of solid terrain.
    pub is_gaseous: bool,
    /// Exit altitude threshold (km from surface). Ascending above this exits nav mode.
    pub exit_altitude: f32,
    /// Whether terrain/clouds have been spawned.
    pub terrain_spawned: bool,
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

pub struct PlanetaryNavPlugin;

impl Plugin for PlanetaryNavPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // Entry detection — runs when NOT in nav mode
                planet_nav_entry_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(not(resource_exists::<PlanetNavState>)),
                // Nav-mode systems — run only when PlanetNavState exists, chained in deterministic order
                (
                    planet_nav_sync_frame_and_altitude_system,
                    planet_nav_spawn_terrain_system,
                    planet_nav_atmosphere_system,
                    gas_clouds::animate_cloud_layers,
                    procedural_tiles::procedural_terrain_system,
                    terrain_bridge::sync_terrain_positions_system,
                    planet_nav_exit_system,
                )
                    .chain()
                    .run_if(in_state(AppState::InGame))
                    .run_if(resource_exists::<PlanetNavState>),
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// Entry system
// ---------------------------------------------------------------------------

pub fn planet_nav_entry_system(
    mut commands: Commands,
    mut flight: ResMut<FlightState>,
    mut autopilot: ResMut<AutoPilotState>,
    planets: Query<(Entity, &Planet), Without<Sun>>,
    moons: Query<(Entity, &Moon)>,
) {
    // Check planets
    for (entity, planet) in &planets {
        if try_enter_nav(&mut commands, &flight, entity, planet.name, planet.radius, planet.world_pos)
        {
            autopilot.reset_all();
            flight.boost_mode = false;
            flight.rapid_decel = false;
            flight.angular_velocity = Vec3::ZERO;
            return;
        }
    }

    // Check moons
    for (entity, moon) in &moons {
        if try_enter_nav(&mut commands, &flight, entity, moon.name, moon.radius, moon.world_pos) {
            autopilot.reset_all();
            flight.boost_mode = false;
            flight.rapid_decel = false;
            flight.angular_velocity = Vec3::ZERO;
            return;
        }
    }
}

/// Attempt to enter nav mode for a given body. Returns true if entry was triggered.
fn try_enter_nav(
    commands: &mut Commands,
    flight: &FlightState,
    entity: Entity,
    name: &str,
    radius: f32,
    world_pos: Vec3,
) -> bool {
    let distance = flight.world_pos.distance(world_pos);
    let surface_dist = distance - radius;
    let profile = PlanetNoiseProfile::for_planet(name);
    let entry_altitude = radius * profile.entry_altitude_factor;

    if surface_dist < entry_altitude && surface_dist > -radius * 0.5 {
        let exit_altitude = radius * profile.exit_altitude_factor;

        info!(
            "Entering planetary navigation: {} (radius={:.0} km, alt={:.0} km, exit_alt={:.0} km)",
            name, radius, surface_dist.max(0.0), exit_altitude
        );

        commands.insert_resource(PlanetNavState {
            planet_name: name.to_string(),
            planet_entity: entity,
            planet_radius: radius,
            planet_world_pos: world_pos,
            altitude_km: surface_dist.max(0.0),
            noise_profile: profile.clone(),
            is_gaseous: profile.is_gaseous,
            exit_altitude,
            terrain_spawned: false,
        });

        return true;
    }

    false
}

// ---------------------------------------------------------------------------
// Terrain spawning
// ---------------------------------------------------------------------------

/// Spawns terrain tiles or cloud layers on the first frame after entry.
fn planet_nav_spawn_terrain_system(
    mut commands: Commands,
    mut nav_state: ResMut<PlanetNavState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    if nav_state.terrain_spawned {
        return;
    }
    nav_state.terrain_spawned = true;

    if nav_state.is_gaseous {
        // Gas giant: spawn cloud layers
        info!(
            "Spawning gas cloud layers for {}",
            nav_state.planet_name
        );
        gas_clouds::spawn_gas_cloud_layers(
            &mut commands,
            &mut meshes,
            &mut materials,
            &mut images,
            &nav_state.noise_profile,
        );
    } else {
        // Rocky/icy body: initialize procedural terrain tile system
        info!(
            "Initializing procedural terrain for {}",
            nav_state.planet_name
        );
        let terrain = ProceduralTerrain::new(
            nav_state.noise_profile.clone(),
            nav_state.planet_radius,
            4,
            &mut images,
            &mut materials,
        );
        commands.insert_resource(terrain);
    }
}

// ---------------------------------------------------------------------------
// Frame & Altitude synchronization
// ---------------------------------------------------------------------------

/// Synchronizes the ship's world position with the moving orbital frame of the
/// planet/moon and updates the surface altitude reading every frame.
pub fn planet_nav_sync_frame_and_altitude_system(
    mut nav_state: ResMut<PlanetNavState>,
    mut flight: ResMut<FlightState>,
    planets: Query<&Planet>,
    moons: Query<&Moon>,
) {
    let current_world_pos = if let Some(planet) = planets.iter().find(|p| p.name == nav_state.planet_name) {
        planet.world_pos
    } else if let Some(moon) = moons.iter().find(|m| m.name == nav_state.planet_name) {
        moon.world_pos
    } else {
        nav_state.planet_world_pos
    };

    let delta_planet = current_world_pos - nav_state.planet_world_pos;
    if delta_planet.length_squared() > 0.0 {
        flight.world_pos += delta_planet;
        flight.previous_pos += delta_planet;
        nav_state.planet_world_pos = current_world_pos;
    }

    nav_state.altitude_km = terrain_bridge::compute_surface_altitude(&flight, &nav_state);
}

// ---------------------------------------------------------------------------
// Exit system
// ---------------------------------------------------------------------------

/// Altitude-based exit: when ship ascends above exit_altitude, leave nav mode.
pub fn planet_nav_exit_system(
    mut commands: Commands,
    nav_state: Res<PlanetNavState>,
    nav_entities: Query<Entity, With<PlanetNavEntity>>,
    camera_query: Query<Entity, With<crate::components::PilotCamera>>,
) {
    if nav_state.altitude_km <= nav_state.exit_altitude {
        return;
    }

    info!(
        "Exiting planetary navigation: {} (altitude={:.0} km > exit={:.0} km)",
        nav_state.planet_name, nav_state.altitude_km, nav_state.exit_altitude
    );

    // Restore planet visibility
    commands
        .entity(nav_state.planet_entity)
        .insert(Visibility::Inherited);

    // Despawn all terrain/cloud entities
    for entity in &nav_entities {
        commands.entity(entity).try_despawn();
    }

    // Remove atmospheric distance fog from camera
    for cam_entity in &camera_query {
        commands.entity(cam_entity).remove::<DistanceFog>();
    }

    // Remove terrain system resource if rocky body
    if !nav_state.is_gaseous {
        commands.remove_resource::<ProceduralTerrain>();
    }

    commands.remove_resource::<PlanetNavState>();
}

// ---------------------------------------------------------------------------
// Atmospheric effects
// ---------------------------------------------------------------------------

/// Manages atmospheric fog effects attached directly to the PilotCamera.
fn planet_nav_atmosphere_system(
    mut commands: Commands,
    nav_state: Res<PlanetNavState>,
    mut camera_query: Query<
        (Entity, Option<&mut DistanceFog>),
        With<crate::components::PilotCamera>,
    >,
) {
    let profile = &nav_state.noise_profile;

    let Ok((cam_entity, fog_opt)) = camera_query.single_mut() else {
        return;
    };

    if profile.atmosphere_density < 0.01 {
        if fog_opt.is_some() {
            commands.entity(cam_entity).remove::<DistanceFog>();
        }
        return;
    }

    // Visibility range scaling for realistic horizon atmospheric haze
    let max_vis = 250.0 / profile.atmosphere_density.max(0.05);
    let fog_start = (max_vis * 0.25).clamp(20.0, 150.0);
    let fog_end = max_vis.clamp(100.0, 600.0);

    let fog_color = Color::srgba(
        profile.atmosphere_color[0],
        profile.atmosphere_color[1],
        profile.atmosphere_color[2],
        1.0,
    );
    let fog_falloff = FogFalloff::Linear {
        start: fog_start,
        end: fog_end,
    };

    if let Some(mut fog) = fog_opt {
        fog.color = fog_color;
        fog.falloff = fog_falloff;
    } else {
        commands.entity(cam_entity).insert(DistanceFog {
            color: fog_color,
            falloff: fog_falloff,
            ..default()
        });
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn test_entry_and_exit_thresholds() {
        let earth_profile = PlanetNoiseProfile::for_planet("Earth");
        let radius = 6371.0;
        let entry_alt = radius * earth_profile.entry_altitude_factor;
        let exit_alt = radius * earth_profile.exit_altitude_factor;

        assert!(exit_alt > entry_alt, "Exit altitude must be strictly greater than entry altitude to provide hysteresis");
        assert!(entry_alt > 0.0);
        assert!(entry_alt < radius * 0.1, "Earth entry altitude should be realistic low atmosphere (found {entry_alt} km)");
    }

    #[test]
    fn test_gas_giant_entry_and_exit_thresholds() {
        let jupiter_profile = PlanetNoiseProfile::for_planet("Jupiter");
        let radius = 69911.0;
        let entry_alt = radius * jupiter_profile.entry_altitude_factor;
        let exit_alt = radius * jupiter_profile.exit_altitude_factor;

        assert!(exit_alt > entry_alt);
        assert!(jupiter_profile.is_gaseous);
        assert!(entry_alt < radius * 0.02, "Jupiter entry altitude should be upper cloud deck (found {entry_alt} km)");
    }

    #[test]
    fn test_frame_sync_with_orbiting_planet() {
        let mut app = App::new();
        app.init_resource::<Time>();

        let initial_planet_pos = Vec3::new(100_000.0, 0.0, 0.0);
        let ship_pos = Vec3::new(100_000.0, 100.0 + 6371.0, 0.0);

        let flight_state = FlightState {
            world_pos: ship_pos,
            previous_pos: ship_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let planet_profile = PlanetNoiseProfile::for_planet("Earth");
        let planet_entity = app.world_mut().spawn(Planet {
            index: 3,
            name: "Earth",
            radius: 6371.0,
            orbit_radius: 100_000.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: initial_planet_pos,
        }).id();

        app.insert_resource(PlanetNavState {
            planet_name: "Earth".to_string(),
            planet_entity,
            planet_radius: 6371.0,
            planet_world_pos: initial_planet_pos,
            altitude_km: 100.0,
            exit_altitude: 6371.0 * planet_profile.exit_altitude_factor,
            noise_profile: planet_profile,
            is_gaseous: false,
            terrain_spawned: false,
        });

        // Move planet 50 km in orbit
        let moved_planet_pos = Vec3::new(100_050.0, 0.0, 0.0);
        app.world_mut().entity_mut(planet_entity).get_mut::<Planet>().unwrap().world_pos = moved_planet_pos;

        let mut schedule = Schedule::default();
        schedule.add_systems(planet_nav_sync_frame_and_altitude_system);
        schedule.run(app.world_mut());

        let updated_nav = app.world().resource::<PlanetNavState>();
        let updated_flight = app.world().resource::<FlightState>();

        assert_eq!(updated_nav.planet_world_pos, moved_planet_pos);
        assert_eq!(updated_flight.world_pos, Vec3::new(100_050.0, 100.0 + 6371.0, 0.0));
        assert!((updated_nav.altitude_km - 100.0).abs() < 1e-3);
    }

    #[test]
    fn test_gas_giant_navigation_lifecycle() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();

        let jupiter_pos = Vec3::new(500_000.0, 0.0, 0.0);
        let jupiter_radius = 69911.0;
        let ship_pos = jupiter_pos + Vec3::new(0.0, jupiter_radius + 200.0, 0.0);

        let flight_state = FlightState {
            world_pos: ship_pos,
            previous_pos: ship_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.init_resource::<AutoPilotState>();

        let _jupiter_entity = app.world_mut().spawn((
            Planet {
                index: 5,
                name: "Jupiter",
                radius: jupiter_radius,
                orbit_radius: 500_000.0,
                orbit_speed: 0.0,
                rotation_speed: 0.0,
                orbit_angle: 0.0,
                world_pos: jupiter_pos,
            },
            Visibility::Inherited,
        )).id();

        let _cam_entity = app.world_mut().spawn((
            crate::components::PilotCamera,
            Transform::IDENTITY,
        )).id();

        // 1. Enter nav mode
        let mut entry_schedule = Schedule::default();
        entry_schedule.add_systems(planet_nav_entry_system);
        entry_schedule.run(app.world_mut());

        assert!(app.world().contains_resource::<PlanetNavState>());
        let nav_state = app.world().resource::<PlanetNavState>();
        assert_eq!(nav_state.planet_name, "Jupiter");
        assert!(nav_state.is_gaseous);

        // 2. Run chained nav systems (spawns cloud layers)
        let mut nav_schedule = Schedule::default();
        nav_schedule.add_systems((
            planet_nav_sync_frame_and_altitude_system,
            planet_nav_spawn_terrain_system,
            planet_nav_atmosphere_system,
            gas_clouds::animate_cloud_layers,
            planet_nav_exit_system,
        ).chain());
        nav_schedule.run(app.world_mut());

        assert!(app.world().resource::<PlanetNavState>().terrain_spawned);
        let cloud_entities_count = app.world_mut().query::<&gas_clouds::CloudLayer>().iter(app.world()).count();
        assert_eq!(cloud_entities_count, 10, "Should spawn 10 gas cloud layers for Jupiter");

        // 3. Ascend above exit altitude and trigger clean exit
        let exit_alt = app.world().resource::<PlanetNavState>().exit_altitude;
        app.world_mut().resource_mut::<FlightState>().world_pos = jupiter_pos + Vec3::new(0.0, jupiter_radius + exit_alt + 1000.0, 0.0);

        nav_schedule.run(app.world_mut());

        assert!(!app.world().contains_resource::<PlanetNavState>(), "Nav state should be removed on exit");
        let cloud_count_after = app.world_mut().query::<&gas_clouds::CloudLayer>().iter(app.world()).count();
        assert_eq!(cloud_count_after, 0, "Cloud entities should be despawned on exit");
    }

    #[test]
    fn test_terrestrial_planet_navigation_lifecycle() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();

        let earth_pos = Vec3::new(150_000.0, 0.0, 0.0);
        let earth_radius = 6371.0;
        let ship_pos = earth_pos + Vec3::new(0.0, earth_radius + 50.0, 0.0);

        let flight_state = FlightState {
            world_pos: ship_pos,
            previous_pos: ship_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.init_resource::<AutoPilotState>();

        let _earth_entity = app.world_mut().spawn((
            Planet {
                index: 3,
                name: "Earth",
                radius: earth_radius,
                orbit_radius: 150_000.0,
                orbit_speed: 0.0,
                rotation_speed: 0.0,
                orbit_angle: 0.0,
                world_pos: earth_pos,
            },
            Visibility::Inherited,
        )).id();

        app.world_mut().spawn((
            crate::components::PilotCamera,
            Transform::IDENTITY,
        ));

        // 1. Enter nav mode
        let mut entry_schedule = Schedule::default();
        entry_schedule.add_systems(planet_nav_entry_system);
        entry_schedule.run(app.world_mut());

        assert!(app.world().contains_resource::<PlanetNavState>());
        assert!(!app.world().resource::<PlanetNavState>().is_gaseous);

        // 2. Run chained nav systems
        let mut nav_schedule = Schedule::default();
        nav_schedule.add_systems((
            planet_nav_sync_frame_and_altitude_system,
            planet_nav_spawn_terrain_system,
            planet_nav_atmosphere_system,
            procedural_tiles::procedural_terrain_system,
            terrain_bridge::sync_terrain_positions_system,
            planet_nav_exit_system,
        ).chain());
        nav_schedule.run(app.world_mut());

        assert!(app.world().resource::<PlanetNavState>().terrain_spawned);
        assert!(app.world().contains_resource::<procedural_tiles::ProceduralTerrain>());

        // 3. Ascend above exit altitude and trigger exit
        let exit_alt = app.world().resource::<PlanetNavState>().exit_altitude;
        app.world_mut().resource_mut::<FlightState>().world_pos = earth_pos + Vec3::new(0.0, earth_radius + exit_alt + 500.0, 0.0);

        nav_schedule.run(app.world_mut());

        assert!(!app.world().contains_resource::<PlanetNavState>());
        assert!(!app.world().contains_resource::<procedural_tiles::ProceduralTerrain>());
    }
}

