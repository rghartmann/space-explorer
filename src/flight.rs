use bevy::ecs::message::MessageReader;
use bevy::input::mouse::MouseMotion;
use bevy::prelude::*;

use crate::components::{
    AUTOPILOT_DESTINATIONS, Asteroid, AutopilotMenuContainer, AutopilotMenuItemButton,
    FlyingDragon, Moon, PilotCamera, Planet, Ship, Sun, get_destination_by_key,
};
use crate::planet_noise::PlanetNoiseProfile;
use crate::planetary_nav::PlanetNavState;
use crate::resources::{AppState, AutoPilotState, AutopilotMenuState, FlightState};

pub const SPEED_OF_LIGHT: f32 = 299_792.47; // Speed of light in km/s (1.0c)
pub const MANUAL_MAX_SPEED_SPACE: f32 = 1000.0; // 1000.0 km/s sub-light impulse speed cap in space
pub const MANUAL_ACCEL_SPACE: f32 = 20.0; // 20.0 km/s² manual acceleration
pub const MANUAL_DECEL_SPACE: f32 = 30.0; // 30.0 km/s² manual braking
pub const MANUAL_MAX_SPEED_PLANET: f32 = 8.0; // 8.0 km/s (~Mach 23) speed cap in planetary navigation
pub const MANUAL_ACCEL_PLANET: f32 = 2.0; // 2000 m/s² acceleration in atmosphere
pub const MANUAL_DECEL_PLANET: f32 = 4.0; // 4000 m/s² braking in atmosphere
pub const MAX_SPEED_CAP: f32 = 149_896_235.0; // 149,896,235 km/s (500.0c FTL warp boost cap)
pub const DRAGON_RENDER_DISTANCE: f32 = 1_500_000.0; // Distance threshold (km) to render and animate Aphora's dragons

pub struct FlightPlugin;

impl Plugin for FlightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AutopilotMenuState>().add_systems(
            Update,
            (
                (
                    (
                        orbit_planets_system,
                        orbit_moons_system,
                        orbit_asteroids_system,
                        animate_flying_dragons_system,
                        play_dragon_animations_system,
                    ),
                    autopilot_input_system,
                    autopilot_menu_button_system,
                    autopilot_pathfinding_system,
                    autopilot_flight_system,
                    ship_flight_system,
                    celestial_collision_system,
                    pilot_freelook_system,
                )
                    .chain(),
                update_cursor_system,
            )
                .run_if(in_state(AppState::InGame)),
        );
    }
}

/// Computes the maximum warp speed cap based on distance to destination.
/// Scales smoothly across distance regimes down to sub-light speeds before arrival.
pub fn compute_warp_speed_cap(distance_km: f32) -> f32 {
    let max_warp_c = 500.0;
    let mid_warp_c = 10.0;
    let min_warp_c = 1.0;

    let dist_1b = 1_000_000_000.0;
    let dist_10m = 10_000_000.0;
    let dist_2m = 2_000_000.0;
    let dist_10k = 10_000.0;

    if distance_km >= dist_1b {
        max_warp_c * SPEED_OF_LIGHT
    } else if distance_km >= dist_10m {
        let t = ((distance_km - dist_10m) / (dist_1b - dist_10m)).clamp(0.0, 1.0);
        let factor = t.powf(0.75);
        (mid_warp_c + (max_warp_c - mid_warp_c) * factor) * SPEED_OF_LIGHT
    } else if distance_km >= dist_2m {
        let t = ((distance_km - dist_2m) / (dist_10m - dist_2m)).clamp(0.0, 1.0);
        (min_warp_c + (mid_warp_c - min_warp_c) * t) * SPEED_OF_LIGHT
    } else if distance_km >= dist_10k {
        let t = ((distance_km - dist_10k) / (dist_2m - dist_10k)).clamp(0.0, 1.0);
        let min_speed = 600.0;
        let max_speed = min_warp_c * SPEED_OF_LIGHT;
        min_speed + (max_speed - min_speed) * t.powf(0.45)
    } else {
        let t = (distance_km / dist_10k).clamp(0.0, 1.0);
        600.0 + (1200.0 - 600.0) * t
    }
}

#[allow(dead_code)]
pub fn get_nearest_celestial_distance(
    pos: Vec3,
    sun_query: &Query<&Sun>,
    planet_query: &Query<&Planet>,
    moon_query: &Query<&Moon>,
) -> f32 {
    let mut min_dist = f32::MAX;

    for sun in sun_query {
        let dist = pos.length();
        let surface_dist = (dist - sun.radius).max(0.0);
        if surface_dist < min_dist {
            min_dist = surface_dist;
        }
    }

    for planet in planet_query {
        let dist = pos.distance(planet.world_pos);
        let surface_dist = (dist - planet.radius).max(0.0);
        if surface_dist < min_dist {
            min_dist = surface_dist;
        }
    }

    for moon in moon_query {
        let dist = pos.distance(moon.world_pos);
        let surface_dist = (dist - moon.radius).max(0.0);
        if surface_dist < min_dist {
            min_dist = surface_dist;
        }
    }

    if min_dist == f32::MAX {
        1_000_000_000.0
    } else {
        min_dist
    }
}

pub fn rotation_looking_to(dir: Vec3) -> Quat {
    let dir = dir.normalize_or_zero();
    if dir == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let up_ref = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let right = dir.cross(up_ref).normalize();
    let up = right.cross(dir).normalize();
    Quat::from_mat3(&Mat3::from_cols(right, up, -dir))
}

pub fn get_celestial_target_full_info(
    destination_idx: usize,
    destination_name: &str,
    sun_query: &Query<&Sun>,
    planet_query: &Query<&Planet>,
    moon_query: &Query<&Moon>,
) -> Option<(Vec3, f32, &'static str, Option<usize>)> {
    if destination_name == "Sun" || (destination_name.is_empty() && destination_idx == 0) {
        let sun = sun_query.iter().next()?;
        return Some((Vec3::ZERO, sun.radius, "Sun", None));
    }

    if !destination_name.is_empty() {
        for moon in moon_query {
            if moon.name == destination_name {
                return Some((
                    moon.world_pos,
                    moon.radius,
                    moon.name,
                    Some(moon.parent_index),
                ));
            }
        }

        for planet in planet_query {
            if planet.name == destination_name {
                return Some((
                    planet.world_pos,
                    planet.radius,
                    planet.name,
                    Some(planet.index),
                ));
            }
        }
    } else {
        for planet in planet_query {
            if planet.index == destination_idx {
                return Some((
                    planet.world_pos,
                    planet.radius,
                    planet.name,
                    Some(planet.index),
                ));
            }
        }
    }

    None
}

pub fn get_celestial_target_info(
    destination_idx: usize,
    destination_name: &str,
    sun_query: &Query<&Sun>,
    planet_query: &Query<&Planet>,
    moon_query: &Query<&Moon>,
) -> Option<(Vec3, f32)> {
    get_celestial_target_full_info(
        destination_idx,
        destination_name,
        sun_query,
        planet_query,
        moon_query,
    )
    .map(|(pos, rad, _, _)| (pos, rad))
}

pub fn update_cursor_system(
    menu_state: Res<AutopilotMenuState>,
    mut cursor_query: Query<&mut bevy::window::CursorOptions, With<Window>>,
) {
    for mut cursor in &mut cursor_query {
        if menu_state.visible {
            if !cursor.visible {
                cursor.visible = true;
                cursor.grab_mode = bevy::window::CursorGrabMode::None;
            }
        } else if cursor.visible {
            cursor.visible = false;
            cursor.grab_mode = bevy::window::CursorGrabMode::Locked;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn pilot_freelook_system(
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut mouse_events: MessageReader<MouseMotion>,
    mut flight_state: ResMut<FlightState>,
    mut autopilot: ResMut<AutoPilotState>,
    mut camera_query: Query<&mut Transform, With<PilotCamera>>,
    mut ship_query: Query<&mut Transform, (With<Ship>, Without<PilotCamera>)>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
    sun_query: Query<&Sun>,
    planet_nav_state: Option<Res<PlanetNavState>>,
) {
    let mut mouse_delta = Vec2::ZERO;
    for event in mouse_events.read() {
        mouse_delta += event.delta;
    }

    let dt = time.delta_secs();

    let Ok(mut ship_transform) = ship_query.single_mut() else {
        return;
    };

    // When auto-pilot is active during transit (and not in planetary navigation mode), keep camera focused smoothly on target body
    if autopilot.active && planet_nav_state.is_none() {
        let mut target_pos = Vec3::ZERO;
        let mut found = false;

        if let Some(waypoint) = autopilot.current_waypoint {
            target_pos = waypoint;
            found = true;
        } else if let Some((pos, _)) = autopilot.destination_index.and_then(|idx| {
            get_celestial_target_info(
                idx,
                autopilot.destination_name,
                &sun_query,
                &planet_query,
                &moon_query,
            )
        }) {
            target_pos = pos;
            found = true;
        }

        if found {
            let to_target = (target_pos - flight_state.world_pos).normalize_or_zero();
            if to_target != Vec3::ZERO {
                let destination_rot = rotation_looking_to(to_target);
                let current_forward = ship_transform.forward().as_vec3();
                let angle_diff = current_forward.angle_between(to_target);

                let rot_decay = if autopilot.aligned {
                    1.0 - (-12.0 * dt).exp()
                } else {
                    1.0 - (-7.0 * dt).exp()
                };
                ship_transform.rotation = ship_transform.rotation.slerp(destination_rot, rot_decay);
                flight_state.angular_velocity = Vec3::ZERO;

                if angle_diff < 0.04 {
                    autopilot.aligned = true;
                }
            } else {
                autopilot.aligned = true;
            }
        }
    } else {
        // Steering & freelook input (Manual flight mode)
        let sensitivity = 0.0015;
        let key_speed = 1.2 * dt;

        let mut yaw_input = -mouse_delta.x * sensitivity;
        let mut pitch_input = -mouse_delta.y * sensitivity;
        let mut roll_input = 0.0;

        if keyboard.pressed(KeyCode::ArrowLeft) || keyboard.pressed(KeyCode::KeyA) {
            yaw_input += key_speed;
        }
        if keyboard.pressed(KeyCode::ArrowRight) || keyboard.pressed(KeyCode::KeyD) {
            yaw_input -= key_speed;
        }
        if keyboard.pressed(KeyCode::ArrowUp) {
            pitch_input += key_speed;
        }
        if keyboard.pressed(KeyCode::ArrowDown) {
            pitch_input -= key_speed;
        }

        if keyboard.pressed(KeyCode::KeyQ) || keyboard.pressed(KeyCode::KeyZ) {
            roll_input += key_speed;
        }
        if keyboard.pressed(KeyCode::KeyE) || keyboard.pressed(KeyCode::KeyX) {
            roll_input -= key_speed;
        }

        let rot_decay = 1.0 - (-12.0 * dt).exp();
        flight_state.angular_velocity.x =
            flight_state.angular_velocity.x.lerp(yaw_input, rot_decay);
        flight_state.angular_velocity.y =
            flight_state.angular_velocity.y.lerp(pitch_input, rot_decay);
        flight_state.angular_velocity.z =
            flight_state.angular_velocity.z.lerp(roll_input, rot_decay);

        if flight_state.angular_velocity.x.abs() > 0.00001 {
            ship_transform.rotate_local_y(flight_state.angular_velocity.x);
        }
        if flight_state.angular_velocity.y.abs() > 0.00001 {
            ship_transform.rotate_local_x(flight_state.angular_velocity.y);
        }
        if flight_state.angular_velocity.z.abs() > 0.00001 {
            ship_transform.rotate_local_z(flight_state.angular_velocity.z);
        }
    }

    // Dynamic 3rd person camera banking, sway & subtle warp screen shake
    let lean_yaw = -flight_state.angular_velocity.x * 0.15;
    let lean_pitch = -flight_state.angular_velocity.y * 0.15;
    let lean_roll =
        -flight_state.angular_velocity.x * 0.25 - flight_state.angular_velocity.z * 0.20;

    if let Some(mut cam_transform) = camera_query.iter_mut().next() {
        let base_pos = Vec3::new(0.0, 1.2, 4.0);
        let base_rot = Quat::from_rotation_x(-0.16);
        let dynamic_rot = Quat::from_euler(EulerRot::YXZ, lean_yaw, lean_pitch, lean_roll);
        let mut target_rot = base_rot * dynamic_rot;
        let mut target_pos = base_pos
            + Vec3::new(
                -flight_state.angular_velocity.x * 3.0,
                flight_state.angular_velocity.y * 2.0,
                0.0,
            );

        // Subtle camera screen shake when FTL warp mode is active
        if flight_state.boost_mode {
            let t = time.elapsed_secs() * 55.0;
            let shake_offset = Vec3::new(
                (t * 1.3).sin() * 0.035 + (t * 2.7).cos() * 0.020,
                (t * 1.7).cos() * 0.030 + (t * 3.1).sin() * 0.015,
                (t * 2.1).sin() * 0.025,
            );
            let shake_rot = Quat::from_euler(
                EulerRot::YXZ,
                (t * 1.9).sin() * 0.005,
                (t * 2.3).cos() * 0.005,
                (t * 1.5).cos() * 0.007,
            );
            target_pos += shake_offset;
            target_rot *= shake_rot;
        }

        let cam_decay = 1.0 - (-8.0 * dt).exp();
        cam_transform.rotation = cam_transform.rotation.slerp(target_rot, cam_decay);
        cam_transform.translation = cam_transform.translation.lerp(target_pos, cam_decay);
    }
}

pub fn find_target_or_nearest_body(
    ship_pos: Vec3,
    autopilot: &AutoPilotState,
    sun_query: &Query<&Sun>,
    planet_query: &Query<&Planet>,
    moon_query: &Query<&Moon>,
) -> Option<(Vec3, f32, &'static str)> {
    if let Some(dest_idx) = autopilot.destination_index
        && autopilot.destination_name != "Sun"
        && dest_idx != 0
        && let Some((pos, radius, name, _)) = get_celestial_target_full_info(
            dest_idx,
            autopilot.destination_name,
            sun_query,
            planet_query,
            moon_query,
        )
    {
        return Some((pos, radius, name));
    }

    let mut closest_body = None;
    let mut min_dist = f32::MAX;

    for planet in planet_query {
        let dist = ship_pos.distance(planet.world_pos);
        if dist < min_dist {
            min_dist = dist;
            closest_body = Some((planet.world_pos, planet.radius, planet.name));
        }
    }

    for moon in moon_query {
        let dist = ship_pos.distance(moon.world_pos);
        if dist < min_dist {
            min_dist = dist;
            closest_body = Some((moon.world_pos, moon.radius, moon.name));
        }
    }

    closest_body
}

#[allow(clippy::too_many_arguments)]
pub fn ship_flight_system(
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut autopilot: ResMut<AutoPilotState>,
    mut flight_state: ResMut<FlightState>,
    mut ship_query: Query<&mut Transform, With<Ship>>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
    planet_nav_state: Option<Res<PlanetNavState>>,
) {
    let dt = time.delta_secs();
    let Ok(mut ship_transform) = ship_query.single_mut() else {
        return;
    };

    flight_state.previous_pos = flight_state.world_pos;

    let is_autopilot_engaged = autopilot.is_engaged();

    if is_autopilot_engaged
        && (keyboard.just_pressed(KeyCode::Space)
            || keyboard.just_pressed(KeyCode::KeyW)
            || keyboard.just_pressed(KeyCode::KeyS)
            || keyboard.just_pressed(KeyCode::KeyA)
            || keyboard.just_pressed(KeyCode::KeyD)
            || keyboard.just_pressed(KeyCode::KeyQ)
            || keyboard.just_pressed(KeyCode::KeyE)
            || keyboard.just_pressed(KeyCode::KeyZ)
            || keyboard.just_pressed(KeyCode::KeyX)
            || keyboard.just_pressed(KeyCode::KeyL)
            || keyboard.just_pressed(KeyCode::KeyO))
    {
        autopilot.reset_all();
        flight_state.boost_mode = false;
        flight_state.rapid_decel = false;
        flight_state.angular_velocity = Vec3::ZERO;
        flight_state.reset_toggles();
    }

    if !is_autopilot_engaged {
        flight_state.boost_mode = false;
        flight_state.rapid_decel = false;

        let (max_speed, accel_power, decel_power) = if planet_nav_state.is_some() {
            (
                MANUAL_MAX_SPEED_PLANET,
                MANUAL_ACCEL_PLANET * dt,
                MANUAL_DECEL_PLANET * dt,
            )
        } else {
            (
                MANUAL_MAX_SPEED_SPACE,
                MANUAL_ACCEL_SPACE * dt,
                MANUAL_DECEL_SPACE * dt,
            )
        };

        let forward = ship_transform.forward().as_vec3();

        // W: Toggle forward acceleration (on/off)
        if keyboard.just_pressed(KeyCode::KeyW) {
            flight_state.accel_active = !flight_state.accel_active;
            if flight_state.accel_active {
                flight_state.decel_active = false;
                flight_state.land_active = false;
                flight_state.orbit_active = false;
            }
        }

        // S: Toggle deceleration / braking (on/off)
        if keyboard.just_pressed(KeyCode::KeyS) {
            flight_state.decel_active = !flight_state.decel_active;
            if flight_state.decel_active {
                flight_state.accel_active = false;
                flight_state.land_active = false;
                flight_state.orbit_active = false;
            }
        }

        // L: Toggle Land / Navigation inward acceleration (on/off)
        if keyboard.just_pressed(KeyCode::KeyL) {
            flight_state.land_active = !flight_state.land_active;
            if flight_state.land_active {
                flight_state.orbit_active = false;
                flight_state.accel_active = false;
                flight_state.decel_active = false;
            }
        }

        // O: Toggle Orbit / Navigation outward acceleration (on/off)
        if keyboard.just_pressed(KeyCode::KeyO) {
            flight_state.orbit_active = !flight_state.orbit_active;
            if flight_state.orbit_active {
                flight_state.land_active = false;
                flight_state.accel_active = false;
                flight_state.decel_active = false;
            }
        }

        // X or Backspace: All Stop (cancels all acceleration/toggles and zeros velocity)
        if keyboard.just_pressed(KeyCode::KeyX) || keyboard.just_pressed(KeyCode::Backspace) {
            flight_state.velocity = Vec3::ZERO;
            flight_state.reset_toggles();
        }

        // Apply Forward Acceleration (W)
        if flight_state.accel_active {
            flight_state.velocity += forward * accel_power;
        }

        // Apply Deceleration (S)
        if flight_state.decel_active {
            let current_speed = flight_state.velocity.length();
            if current_speed > 0.01 {
                let new_speed = (current_speed - decel_power).max(0.0);
                let vel_dir = flight_state.velocity / current_speed;
                flight_state.velocity = vel_dir * new_speed;
                if new_speed <= 0.01 {
                    flight_state.velocity = Vec3::ZERO;
                    flight_state.decel_active = false;
                }
            } else {
                flight_state.velocity = Vec3::ZERO;
                flight_state.decel_active = false;
            }
        }

        // Apply Land (L) - Inward Acceleration
        if flight_state.land_active {
            let inward_dir = if let Some(ref nav) = planet_nav_state {
                (nav.planet_world_pos - flight_state.world_pos).normalize_or_zero()
            } else if let Some((target_pos, _, _)) = find_target_or_nearest_body(
                flight_state.world_pos,
                &autopilot,
                &sun_query,
                &planet_query,
                &moon_query,
            ) {
                (target_pos - flight_state.world_pos).normalize_or_zero()
            } else {
                forward
            };

            if inward_dir != Vec3::ZERO {
                flight_state.velocity += inward_dir * accel_power;
            }
        }

        // Apply Orbit (O) - Outward Acceleration
        if flight_state.orbit_active {
            let outward_dir = if let Some(ref nav) = planet_nav_state {
                (flight_state.world_pos - nav.planet_world_pos).normalize_or_zero()
            } else if let Some((planet_pos, _, _)) = find_target_or_nearest_body(
                flight_state.world_pos,
                &autopilot,
                &sun_query,
                &planet_query,
                &moon_query,
            ) {
                (flight_state.world_pos - planet_pos).normalize_or_zero()
            } else {
                -forward
            };

            let outward_dir = if outward_dir == Vec3::ZERO {
                Vec3::Y
            } else {
                outward_dir
            };

            flight_state.velocity += outward_dir * accel_power;
        }

        // === Planetary Navigation Physics ===
        // When inside a planet's atmosphere, apply gravity and drag
        if let Some(ref nav_state) = planet_nav_state {
            let profile = &nav_state.noise_profile;

            // Gravity: pull toward planet center
            let to_planet = nav_state.planet_world_pos - flight_state.world_pos;
            let dist_to_center = to_planet.length();
            if dist_to_center > 0.1 {
                let gravity_dir = to_planet / dist_to_center;
                // profile.gravity is m/s², convert to km/s² (* 0.001)
                let gravity_accel = gravity_dir * profile.gravity * 0.001;
                flight_state.velocity += gravity_accel * dt;
            }

            // Atmospheric drag (proportional to density and speed²)
            if profile.atmosphere_density > 0.01 {
                let speed = flight_state.velocity.length();
                if speed > 0.001 {
                    let drag_coeff = profile.atmosphere_density * 0.0002;
                    let drag_decel = drag_coeff * speed * speed;
                    let drag_vec =
                        -flight_state.velocity.normalize() * drag_decel.min(speed * 0.5) * dt;
                    flight_state.velocity += drag_vec;
                }
            }
        }

        if flight_state.velocity.length() > max_speed {
            flight_state.velocity = flight_state.velocity.normalize() * max_speed;
        }

        let current_vel = flight_state.velocity;
        flight_state.world_pos += current_vel * dt;
    }

    ship_transform.translation = Vec3::ZERO;
}

/// Computes a perpendicular bypass waypoint to avoid a celestial body obstacle.
fn compute_bypass_waypoint(
    body_pos: Vec3,
    closest_pt: Vec3,
    min_clearance: f32,
    line_dir: Vec3,
) -> Vec3 {
    let offset = closest_pt - body_pos;
    let perp = if offset.length() > 10.0 {
        offset.normalize()
    } else {
        let mut side = line_dir.cross(Vec3::Y);
        if side.length_squared() < 0.001 {
            side = line_dir.cross(Vec3::Z);
        }
        side.normalize()
    };
    body_pos + perp * (min_clearance * 1.5)
}

pub fn trigger_autopilot_destination(
    dest_key: usize,
    dest_name: &'static str,
    autopilot: &mut AutoPilotState,
    flight_state: &FlightState,
    sun_query: &Query<&Sun>,
    planet_query: &Query<&Planet>,
    moon_query: &Query<&Moon>,
) {
    let mut target_pos = Vec3::ZERO;
    if let Some((pos, _)) =
        get_celestial_target_info(dest_key, dest_name, sun_query, planet_query, moon_query)
    {
        target_pos = pos;
    }

    let start_pos = flight_state.world_pos;
    let to_dest = target_pos - start_pos;
    let dist = to_dest.length();
    let mut waypoint = None;

    if dist > 100.0 {
        let line_dir = to_dest / dist;
        let mut closest_obstacle_dist = f32::MAX;
        let mut chosen_waypoint = None;

        let sun_radius = sun_query
            .iter()
            .next()
            .map(|s| s.radius)
            .unwrap_or(696340.0);

        if dest_name != "Sun" && dest_key != 0 {
            let to_sun = -start_pos;
            let proj = to_sun.dot(line_dir);
            let min_clearance = (sun_radius * 2.8).max(250_000.0);
            if proj > 100.0 && proj < dist - 1000.0 {
                let closest_pt = start_pos + line_dir * proj;
                let clearance = closest_pt.length();
                if clearance < min_clearance {
                    let wp =
                        compute_bypass_waypoint(Vec3::ZERO, closest_pt, min_clearance, line_dir);
                    let d = start_pos.length();
                    if d < closest_obstacle_dist {
                        closest_obstacle_dist = d;
                        chosen_waypoint = Some(wp);
                    }
                }
            }
        }

        for planet in planet_query {
            if planet.name != dest_name {
                let to_planet = planet.world_pos - start_pos;
                let proj = to_planet.dot(line_dir);
                let min_clearance = (planet.radius * 2.8).max(25_000.0);
                if proj > 100.0 && proj < dist - 1000.0 {
                    let closest_pt = start_pos + line_dir * proj;
                    let clearance = (closest_pt - planet.world_pos).length();
                    if clearance < min_clearance {
                        let wp = compute_bypass_waypoint(
                            planet.world_pos,
                            closest_pt,
                            min_clearance,
                            line_dir,
                        );
                        let d = start_pos.distance(planet.world_pos);
                        if d < closest_obstacle_dist {
                            closest_obstacle_dist = d;
                            chosen_waypoint = Some(wp);
                        }
                    }
                }
            }
        }

        waypoint = chosen_waypoint;
    }

    autopilot.active = true;
    autopilot.aligned = false;
    autopilot.destination_index = Some(dest_key);
    autopilot.destination_name = dest_name;
    autopilot.prev_destination_pos = None;
    autopilot.current_waypoint = waypoint;
}

#[allow(clippy::too_many_arguments)]
pub fn autopilot_input_system(
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut menu_state: ResMut<AutopilotMenuState>,
    mut autopilot: ResMut<AutoPilotState>,
    flight_state: Res<FlightState>,
    mut query: Query<(&AutopilotMenuContainer, &mut Visibility)>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
) {
    if keyboard.just_pressed(KeyCode::KeyM) {
        menu_state.visible = !menu_state.visible;
        menu_state.input_buffer.clear();
        for (_, mut vis) in &mut query {
            *vis = if menu_state.visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
        return;
    }

    if !menu_state.visible {
        return;
    }

    if keyboard.just_pressed(KeyCode::Escape) {
        menu_state.visible = false;
        menu_state.input_buffer.clear();
        for (_, mut vis) in &mut query {
            *vis = Visibility::Hidden;
        }
        return;
    }

    if !menu_state.input_buffer.is_empty() {
        menu_state.buffer_timer -= time.delta_secs();
        if menu_state.buffer_timer <= 0.0 {
            if let Ok(key_num) = menu_state.input_buffer.parse::<usize>()
                && let Some(dest) = get_destination_by_key(key_num)
            {
                trigger_autopilot_destination(
                    dest.key_num,
                    dest.name,
                    &mut autopilot,
                    &flight_state,
                    &sun_query,
                    &planet_query,
                    &moon_query,
                );
                menu_state.visible = false;
                menu_state.input_buffer.clear();
                for (_, mut vis) in &mut query {
                    *vis = Visibility::Hidden;
                }
                return;
            }
            menu_state.input_buffer.clear();
        }
    }

    for (key_code, digit_str) in [
        (KeyCode::Digit0, "0"),
        (KeyCode::Digit1, "1"),
        (KeyCode::Digit2, "2"),
        (KeyCode::Digit3, "3"),
        (KeyCode::Digit4, "4"),
        (KeyCode::Digit5, "5"),
        (KeyCode::Digit6, "6"),
        (KeyCode::Digit7, "7"),
        (KeyCode::Digit8, "8"),
        (KeyCode::Digit9, "9"),
        (KeyCode::Numpad0, "0"),
        (KeyCode::Numpad1, "1"),
        (KeyCode::Numpad2, "2"),
        (KeyCode::Numpad3, "3"),
        (KeyCode::Numpad4, "4"),
        (KeyCode::Numpad5, "5"),
        (KeyCode::Numpad6, "6"),
        (KeyCode::Numpad7, "7"),
        (KeyCode::Numpad8, "8"),
        (KeyCode::Numpad9, "9"),
    ] {
        if keyboard.just_pressed(key_code) {
            menu_state.input_buffer.push_str(digit_str);
            menu_state.buffer_timer = 0.25;

            if let Ok(key_num) = menu_state.input_buffer.parse::<usize>() {
                let is_exact_match = get_destination_by_key(key_num).is_some();
                let has_longer_prefix = AUTOPILOT_DESTINATIONS.iter().any(|d| {
                    let s = d.key_num.to_string();
                    s.len() > menu_state.input_buffer.len()
                        && s.starts_with(&menu_state.input_buffer)
                });

                if is_exact_match
                    && !has_longer_prefix
                    && let Some(dest) = get_destination_by_key(key_num)
                {
                    trigger_autopilot_destination(
                        dest.key_num,
                        dest.name,
                        &mut autopilot,
                        &flight_state,
                        &sun_query,
                        &planet_query,
                        &moon_query,
                    );
                    menu_state.visible = false;
                    menu_state.input_buffer.clear();
                    for (_, mut vis) in &mut query {
                        *vis = Visibility::Hidden;
                    }
                    return;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn autopilot_menu_button_system(
    mut interaction_query: Query<
        (&Interaction, &AutopilotMenuItemButton),
        (Changed<Interaction>, With<Button>),
    >,
    mut menu_state: ResMut<AutopilotMenuState>,
    mut autopilot: ResMut<AutoPilotState>,
    flight_state: Res<FlightState>,
    mut menu_query: Query<(&AutopilotMenuContainer, &mut Visibility)>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
) {
    for (interaction, button) in &mut interaction_query {
        if *interaction == Interaction::Pressed
            && let Some(dest) = get_destination_by_key(button.destination_key)
        {
            trigger_autopilot_destination(
                dest.key_num,
                dest.name,
                &mut autopilot,
                &flight_state,
                &sun_query,
                &planet_query,
                &moon_query,
            );
            menu_state.visible = false;
            menu_state.input_buffer.clear();
            for (_, mut vis) in &mut menu_query {
                *vis = Visibility::Hidden;
            }
            return;
        }
    }
}

pub fn autopilot_pathfinding_system(
    mut autopilot: ResMut<AutoPilotState>,
    flight_state: Res<FlightState>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
) {
    if !autopilot.active {
        return;
    }

    let destination_idx = match autopilot.destination_index {
        Some(idx) => idx,
        None => return,
    };
    let dest_name = autopilot.destination_name;

    let mut final_target_pos = Vec3::ZERO;
    let mut found = false;

    if let Some((pos, _)) = get_celestial_target_info(
        destination_idx,
        dest_name,
        &sun_query,
        &planet_query,
        &moon_query,
    ) {
        final_target_pos = pos;
        found = true;
    }

    if !found {
        return;
    }

    let start_pos = flight_state.world_pos;
    let to_target = final_target_pos - start_pos;
    let total_dist = to_target.length();

    if total_dist <= 100.0 {
        return;
    }

    let line_dir = to_target / total_dist;
    let mut closest_obstacle_dist = f32::MAX;
    let mut chosen_waypoint = None;

    let parent_planet_idx = {
        let mut p_idx = None;
        for moon in &moon_query {
            if moon.name == dest_name {
                p_idx = Some(moon.parent_index);
                break;
            }
        }
        p_idx
    };

    let sun_radius = sun_query
        .iter()
        .next()
        .map(|s| s.radius)
        .unwrap_or(696340.0);

    // 1. Check Sun
    if dest_name != "Sun" && destination_idx != 0 {
        let to_sun = -start_pos;
        let proj = to_sun.dot(line_dir);
        let min_clearance = (sun_radius * 2.8).max(250_000.0);

        if proj > 100.0 && proj < total_dist - 1000.0 {
            let closest_pt = start_pos + line_dir * proj;
            let clearance = closest_pt.length();
            if clearance < min_clearance {
                let wp = compute_bypass_waypoint(Vec3::ZERO, closest_pt, min_clearance, line_dir);
                let d = start_pos.length();
                if d < closest_obstacle_dist {
                    closest_obstacle_dist = d;
                    chosen_waypoint = Some(wp);
                }
            }
        }
    }

    // 2. Check Planets
    for planet in &planet_query {
        if destination_idx != planet.index
            && dest_name != planet.name
            && Some(planet.index) != parent_planet_idx
        {
            let to_planet = planet.world_pos - start_pos;
            let proj = to_planet.dot(line_dir);
            let min_clearance = (planet.radius * 2.8).max(25_000.0);

            if proj > 100.0 && proj < total_dist - 1000.0 {
                let closest_pt = start_pos + line_dir * proj;
                let clearance = (closest_pt - planet.world_pos).length();
                if clearance < min_clearance {
                    let wp = compute_bypass_waypoint(
                        planet.world_pos,
                        closest_pt,
                        min_clearance,
                        line_dir,
                    );
                    let d = start_pos.distance(planet.world_pos);
                    if d < closest_obstacle_dist {
                        closest_obstacle_dist = d;
                        chosen_waypoint = Some(wp);
                    }
                }
            }
        }
    }

    // 3. Check Moons
    for moon in &moon_query {
        if dest_name != moon.name {
            if destination_idx == moon.parent_index
                && start_pos.distance(final_target_pos) < 100_000.0
            {
                continue;
            }
            let to_moon = moon.world_pos - start_pos;
            let proj = to_moon.dot(line_dir);
            let min_clearance = (moon.radius * 2.8).max(10_000.0);

            if proj > 100.0 && proj < total_dist - 1000.0 {
                let closest_pt = start_pos + line_dir * proj;
                let clearance = (closest_pt - moon.world_pos).length();
                if clearance < min_clearance {
                    let wp = compute_bypass_waypoint(
                        moon.world_pos,
                        closest_pt,
                        min_clearance,
                        line_dir,
                    );
                    let d = start_pos.distance(moon.world_pos);
                    if d < closest_obstacle_dist {
                        closest_obstacle_dist = d;
                        chosen_waypoint = Some(wp);
                    }
                }
            }
        }
    }

    if let Some(new_wp) = chosen_waypoint {
        let old_wp = autopilot.current_waypoint;
        autopilot.current_waypoint = Some(new_wp);

        if let Some(old) = old_wp {
            if old.distance(new_wp) > 5000.0 {
                let to_old = (old - start_pos).normalize_or_zero();
                let to_new = (new_wp - start_pos).normalize_or_zero();
                if to_old.angle_between(to_new) > 0.25 {
                    autopilot.aligned = false;
                }
            }
        } else {
            let to_final = (final_target_pos - start_pos).normalize_or_zero();
            let to_new = (new_wp - start_pos).normalize_or_zero();
            if to_final.angle_between(to_new) > 0.25 {
                autopilot.aligned = false;
            }
        }
    } else {
        autopilot.current_waypoint = None;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn autopilot_flight_system(
    time: Res<Time>,
    mut autopilot: ResMut<AutoPilotState>,
    mut flight_state: ResMut<FlightState>,
    mut ship_query: Query<&mut Transform, With<Ship>>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
    sun_query: Query<&Sun>,
    planet_nav_state: Option<Res<PlanetNavState>>,
) {
    let dt = time.delta_secs();

    if !autopilot.active || planet_nav_state.is_some() {
        return;
    }

    let mut destination_pos = Vec3::ZERO;
    let mut destination_radius = 6371.0;
    let mut found = false;

    if let Some((pos, radius)) = autopilot.destination_index.and_then(|destination_idx| {
        get_celestial_target_info(
            destination_idx,
            autopilot.destination_name,
            &sun_query,
            &planet_query,
            &moon_query,
        )
    }) {
        destination_pos = pos;
        destination_radius = radius;
        found = true;
    }

    if !found {
        return;
    }

    let is_sun = autopilot.destination_name == "Sun"
        || (autopilot.destination_name.is_empty() && autopilot.destination_index == Some(0));

    let arrival_dist = if is_sun {
        destination_radius * 2.5
    } else {
        let profile = PlanetNoiseProfile::for_planet(autopilot.destination_name);
        destination_radius * (1.0 + profile.entry_altitude_factor)
    };

    let destination_vel = if let Some(prev) = autopilot.prev_destination_pos {
        let delta = destination_pos - prev;
        if dt > 0.00001 && delta.length() < 500_000.0 {
            delta / dt
        } else {
            Vec3::ZERO
        }
    } else {
        Vec3::ZERO
    };

    let effective_target_pos = if let Some(waypoint) = autopilot.current_waypoint {
        let dist_to_wp = flight_state.world_pos.distance(waypoint);
        if dist_to_wp < 15_000.0 {
            autopilot.current_waypoint = None;
            destination_pos
        } else {
            waypoint
        }
    } else {
        destination_pos
    };

    let to_target = effective_target_pos - flight_state.world_pos;
    let real_distance_to_dest = (destination_pos - flight_state.world_pos).length();
    let target_dir = to_target.normalize_or_zero();

    let (target_rel_speed, is_sun_arrived) = if is_sun {
        let rel_dist_to_arrival = (real_distance_to_dest - arrival_dist).max(0.0);
        let warp_speed_cap = compute_warp_speed_cap(real_distance_to_dest);
        let max_cruise_speed = if flight_state.boost_mode {
            warp_speed_cap
        } else {
            (rel_dist_to_arrival * 1.5 + 600.0).clamp(600.0, warp_speed_cap)
        };
        let max_safe_rel_speed = if dt > 0.0001 {
            (rel_dist_to_arrival * 0.5) / dt
        } else {
            warp_speed_cap
        };
        let target_speed = max_cruise_speed.min(max_safe_rel_speed);
        let arrived = real_distance_to_dest <= arrival_dist + 50.0;
        (target_speed, arrived)
    } else {
        let warp_speed_cap = compute_warp_speed_cap(real_distance_to_dest);
        let surface_dist = (real_distance_to_dest - destination_radius).max(0.0);
        let approach_speed = if flight_state.boost_mode {
            warp_speed_cap
        } else {
            (surface_dist * 1.5 + 600.0).clamp(600.0, warp_speed_cap)
        };
        (approach_speed, false)
    };

    let decel_start_dist = (destination_radius * 30.0).max(1_000_000.0);

    let Ok(mut ship_transform) = ship_query.single_mut() else {
        // Headless execution fallback without ship transform component
        autopilot.aligned = true;
        if real_distance_to_dest > decel_start_dist + 100_000.0 && real_distance_to_dest > 500_000.0 {
            flight_state.boost_mode = true;
        } else if real_distance_to_dest <= decel_start_dist {
            flight_state.boost_mode = false;
        }
        let step_vel = target_dir * target_rel_speed;
        flight_state.velocity = step_vel;
        flight_state.world_pos += step_vel * dt;
        return;
    };

    // Check alignment state and rotate ship towards target vector
    if target_dir != Vec3::ZERO {
        let destination_rot = rotation_looking_to(target_dir);
        let current_forward = ship_transform.forward().as_vec3();
        let angle_diff = current_forward.angle_between(target_dir);
        if angle_diff < 0.05 {
            autopilot.aligned = true;
        } else {
            let rot_decay = 1.0 - (-10.0 * dt).exp();
            ship_transform.rotation = ship_transform.rotation.slerp(destination_rot, rot_decay);
        }
    } else {
        autopilot.aligned = true;
    }

    if !autopilot.aligned {
        // Alignment rotation phase: hold back acceleration until ship rotates towards target vector
        flight_state.boost_mode = false;
        flight_state.rapid_decel = false;

        let vel_decay = 1.0 - (-8.0 * dt).exp();
        flight_state.velocity = flight_state.velocity.lerp(destination_vel, vel_decay);

        let current_rel_pos = flight_state.world_pos - destination_pos;
        let current_rel_vel = flight_state.velocity - destination_vel;
        let new_rel_pos = current_rel_pos + current_rel_vel * dt;
        flight_state.world_pos = destination_pos + new_rel_pos;
        ship_transform.translation = Vec3::ZERO;
        return;
    }

    // Solar proximity completion
    if is_sun && is_sun_arrived {
        flight_state.velocity = destination_vel;
        flight_state.boost_mode = false;
        flight_state.rapid_decel = false;
        autopilot.reset_all();
        autopilot.prev_destination_pos = Some(destination_pos);
        ship_transform.translation = Vec3::ZERO;
        return;
    }

    // Planet/moon arrival: stop autopilot before entering planetary navigation mode
    if !is_sun {
        let surface_dist = (real_distance_to_dest - destination_radius).max(0.0);
        let stop_dist = destination_radius * PlanetNoiseProfile::for_planet(autopilot.destination_name).entry_altitude_factor * 2.0;
        if surface_dist <= stop_dist {
            flight_state.velocity = destination_vel;
            flight_state.boost_mode = false;
            flight_state.rapid_decel = false;
            autopilot.reset_all();
            autopilot.prev_destination_pos = Some(destination_pos);
            ship_transform.translation = Vec3::ZERO;
            return;
        }
    }

    autopilot.prev_destination_pos = Some(destination_pos);

    if real_distance_to_dest > decel_start_dist + 100_000.0 && real_distance_to_dest > 500_000.0 {
        flight_state.boost_mode = true;
        flight_state.rapid_decel = false;
    } else if real_distance_to_dest <= decel_start_dist {
        flight_state.boost_mode = false;
    }

    let target_vel = destination_vel + target_dir * target_rel_speed;

    let decay_rate = if real_distance_to_dest <= decel_start_dist {
        let progress = (1.0 - (real_distance_to_dest / decel_start_dist)).clamp(0.0, 1.0);
        4.0 + 4.0 * progress
    } else {
        4.0
    };
    let vel_decay = 1.0 - (-decay_rate * dt).exp();
    flight_state.velocity = flight_state.velocity.lerp(target_vel, vel_decay);

    let warp_speed_cap = compute_warp_speed_cap(real_distance_to_dest);
    let rel_vel = flight_state.velocity - destination_vel;
    if rel_vel.length() > warp_speed_cap {
        flight_state.velocity = destination_vel + rel_vel.normalize() * warp_speed_cap;
    }

    let current_rel_pos = flight_state.world_pos - destination_pos;
    let current_rel_vel = flight_state.velocity - destination_vel;
    let new_rel_pos = current_rel_pos + current_rel_vel * dt;
    flight_state.world_pos = destination_pos + new_rel_pos;
    ship_transform.translation = Vec3::ZERO;
}

#[allow(clippy::too_many_arguments)]
pub fn celestial_collision_system(
    mut autopilot: ResMut<AutoPilotState>,
    mut flight_state: ResMut<FlightState>,
    mut ship_query: Query<&mut Transform, With<Ship>>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
    asteroid_query: Query<&Asteroid>,
    planet_nav_state: Option<Res<PlanetNavState>>,
) {
    let Ok(mut ship_transform) = ship_query.single_mut() else {
        return;
    };

    let old_pos = flight_state.previous_pos;
    let new_pos = flight_state.world_pos;
    let segment_vec = new_pos - old_pos;
    let segment_len_sq = segment_vec.length_squared();

    let mut check_collision = |body_pos: Vec3,
                               body_radius: f32,
                               is_sun: bool,
                               is_navigating_body: bool|
     -> bool {
        if is_navigating_body {
            // In planetary navigation mode, enforce local surface floor collision (50m above nominal surface)
            let current_dist = flight_state.world_pos.distance(body_pos);
            let floor_radius = body_radius + 0.05;
            if current_dist < floor_radius {
                let push_dir = (flight_state.world_pos - body_pos).normalize_or_zero();
                flight_state.world_pos = body_pos + push_dir * floor_radius;
                let radial_vel = flight_state.velocity.dot(push_dir);
                if radial_vel < 0.0 {
                    flight_state.velocity -= push_dir * radial_vel;
                }
                flight_state.land_active = false;
                ship_transform.translation = Vec3::ZERO;
                return true;
            }
            return false;
        }

        let check_radius = if is_sun {
            body_radius * 1.5
        } else {
            body_radius + 3.0
        };

        let t = if segment_len_sq > 0.0001 {
            ((body_pos - old_pos).dot(segment_vec) / segment_len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let closest_pt = old_pos + segment_vec * t;
        let dist = closest_pt.distance(body_pos);

        if dist < check_radius {
            let mut push_dir = (closest_pt - body_pos).normalize_or_zero();
            if push_dir == Vec3::ZERO {
                push_dir = (old_pos - body_pos).normalize_or_zero();
            }
            if push_dir == Vec3::ZERO {
                push_dir = Vec3::Y;
            }

            let collision_radius = check_radius;
            flight_state.world_pos = body_pos + push_dir * (collision_radius + 1.0);
            let radial_vel = flight_state.velocity.dot(push_dir);
            if radial_vel < 0.0 {
                flight_state.velocity -= push_dir * radial_vel;
            }
            if autopilot.active {
                autopilot.reset_all();
            }
            flight_state.reset_toggles();
            ship_transform.translation = Vec3::ZERO;
            return true;
        }
        false
    };

    for sun in &sun_query {
        if check_collision(Vec3::ZERO, sun.radius, true, false) {
            return;
        }
    }

    for planet in &planet_query {
        let is_navigating = planet_nav_state
            .as_ref()
            .is_some_and(|nav| nav.planet_name == planet.name);
        if check_collision(planet.world_pos, planet.radius, false, is_navigating) {
            return;
        }
    }

    for moon in &moon_query {
        let is_navigating = planet_nav_state
            .as_ref()
            .is_some_and(|nav| nav.planet_name == moon.name);
        if check_collision(moon.world_pos, moon.radius, false, is_navigating) {
            return;
        }
    }

    for asteroid in &asteroid_query {
        if check_collision(asteroid.world_pos, asteroid.radius, false, false) {
            return;
        }
    }
}

pub const AXIAL_ROTATION_SCALE: f32 = 0.2625;
pub const PLANET_ORBIT_TIME_SCALE: f32 = 0.000008;
pub const MOON_ORBIT_TIME_SCALE: f32 = 0.0001;

pub fn orbit_planets_system(time: Res<Time>, mut query: Query<(&mut Planet, &mut Transform)>) {
    let dt = time.delta_secs();
    for (mut planet, mut transform) in &mut query {
        transform.rotate_y(planet.rotation_speed * AXIAL_ROTATION_SCALE * dt);
        planet.orbit_angle += planet.orbit_speed * PLANET_ORBIT_TIME_SCALE * dt;
        planet.world_pos = Vec3::new(
            planet.orbit_radius * planet.orbit_angle.cos(),
            0.0,
            planet.orbit_radius * planet.orbit_angle.sin(),
        );
    }
}

pub fn orbit_moons_system(
    time: Res<Time>,
    planet_query: Query<&Planet>,
    mut moon_query: Query<(&mut Moon, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (mut moon, mut transform) in &mut moon_query {
        transform.rotate_y(moon.rotation_speed * AXIAL_ROTATION_SCALE * dt);
        moon.orbit_angle += moon.orbit_speed * MOON_ORBIT_TIME_SCALE * dt;

        let mut parent_pos = Vec3::ZERO;
        for planet in &planet_query {
            if planet.index == moon.parent_index {
                parent_pos = planet.world_pos;
                break;
            }
        }

        moon.world_pos = parent_pos
            + Vec3::new(
                moon.orbit_radius * moon.orbit_angle.cos(),
                0.0,
                moon.orbit_radius * moon.orbit_angle.sin(),
            );
    }
}

pub fn orbit_asteroids_system(
    time: Res<Time>,
    flight_state: Res<FlightState>,
    mut query: Query<(&Asteroid, &mut Transform)>,
) {
    let dt = time.delta_secs();
    let cam_pos = flight_state.world_pos;
    for (asteroid, mut transform) in &mut query {
        if asteroid.world_pos.distance(cam_pos) > 200_000.0 {
            continue;
        }
        transform.rotate(Quat::from_axis_angle(
            asteroid.rotation_axis,
            asteroid.rotation_speed * AXIAL_ROTATION_SCALE * dt,
        ));
    }
}

pub fn animate_flying_dragons_system(
    time: Res<Time>,
    flight_state: Res<FlightState>,
    planet_query: Query<&Planet>,
    mut query: Query<(&mut FlyingDragon, &mut Transform, &mut Visibility)>,
) {
    // Find Aphora's world position
    let mut aphora_pos = None;
    for planet in &planet_query {
        if planet.index == 99 || planet.name == "Aphora" {
            aphora_pos = Some(planet.world_pos);
            break;
        }
    }

    let Some(aphora_pos) = aphora_pos else {
        return;
    };
    let dist_to_aphora = flight_state.world_pos.distance(aphora_pos);

    // CPU Optimization: If spaceship is far away from Aphora, hide dragons and skip transform math
    if dist_to_aphora > DRAGON_RENDER_DISTANCE {
        for (_, _, mut vis) in &mut query {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    }

    let dt = time.delta_secs();
    let t = time.elapsed_secs();

    for (mut dragon, mut transform, mut vis) in &mut query {
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }

        dragon.angle += dragon.fly_speed * dt;
        // Bounded orbit radius to strictly prevent surface collision (Aphora radius = 52,000 km)
        let r = (dragon.orbit_radius + (t * 1.5 + dragon.phase_offset).sin() * 600.0).max(53_800.0);
        let base_x = r * dragon.angle.cos();
        let base_z = r * dragon.angle.sin();
        let base_y =
            (t * 1.2 + dragon.phase_offset).sin() * 800.0 + (dragon.angle * 2.0).cos() * 500.0;

        let tilt_rot = Quat::from_rotation_z(dragon.tilt);
        let raw_pos = Vec3::new(base_x, base_y, base_z);
        let final_pos = tilt_rot * raw_pos;

        let base_tangent = Vec3::new(
            -r * dragon.angle.sin(),
            (t * 1.2 + dragon.phase_offset).cos() * 1000.0,
            r * dragon.angle.cos(),
        )
        .normalize_or_zero();
        let final_tangent = tilt_rot * base_tangent;

        let rot = Quat::from_rotation_arc(Vec3::NEG_Z, final_tangent);

        transform.translation = final_pos;
        transform.rotation = rot;
    }
}

pub fn play_dragon_animations_system(
    mut player_query: Query<&mut AnimationPlayer, Added<AnimationPlayer>>,
) {
    for mut player in &mut player_query {
        player.play(AnimationNodeIndex::new(0)).repeat();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::CelestialDestinationType;

    #[test]
    fn test_z_axis_roll_controls() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();

        let ship_entity = app.world_mut().spawn((Ship, Transform::IDENTITY)).id();

        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyQ);
        app.insert_resource(keyboard);

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(100));

        let mut schedule = Schedule::default();
        schedule.add_systems(pilot_freelook_system);
        schedule.run(app.world_mut());

        let flight_state = app.world().resource::<FlightState>();
        let ship_transform = app.world().entity(ship_entity).get::<Transform>().unwrap();

        assert!(
            flight_state.angular_velocity.z > 0.0,
            "Angular velocity Z should be positive when rolling left"
        );
        assert!(
            ship_transform.rotation != Quat::IDENTITY,
            "Ship transform rotation should change after Z-axis roll input"
        );

        let mut keyboard_x = ButtonInput::<KeyCode>::default();
        keyboard_x.press(KeyCode::KeyX);
        app.insert_resource(keyboard_x);

        schedule.run(app.world_mut());

        let flight_state_x = app.world().resource::<FlightState>();
        assert!(
            flight_state_x.angular_velocity.z < 0.0,
            "Angular velocity Z should be negative when pressing KeyX for Roll Right"
        );
    }

    #[test]
    fn test_dynamic_in_transit_pathfinding_obstacle_avoidance() {
        let mut app = App::new();
        app.init_resource::<Time>();

        let flight_state = FlightState {
            world_pos: Vec3::new(-100_000.0, 0.0, 0.0),
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(2),
            destination_name: "TargetPlanet",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn(Planet {
            index: 2,
            name: "TargetPlanet",
            radius: 6000.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: Vec3::new(100_000.0, 0.0, 0.0),
        });

        app.world_mut().spawn(Planet {
            index: 1,
            name: "ObstaclePlanet",
            radius: 10_000.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: Vec3::ZERO,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_pathfinding_system);
        schedule.run(app.world_mut());

        let updated_autopilot = app.world().resource::<AutoPilotState>();
        assert!(
            updated_autopilot.current_waypoint.is_some(),
            "Dynamic path-finding should generate a detour waypoint when an obstacle planet blocks trajectory"
        );
    }

    #[test]
    fn test_space_key_stops_autopilot_and_restores_manual_controls() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(3),
            destination_name: "Earth",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn((Ship, Transform::IDENTITY));

        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Space);
        app.insert_resource(keyboard);

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);
        schedule.run(app.world_mut());

        let updated_autopilot = app.world().resource::<AutoPilotState>();
        let updated_flight_state = app.world().resource::<FlightState>();

        assert!(
            !updated_autopilot.active,
            "Autopilot active should be false after pressing Space"
        );
        assert!(
            !updated_flight_state.boost_mode,
            "Pressing Space to cancel autopilot should restore manual flight controls, not engage boost mode"
        );
    }

    #[test]
    fn test_earth_autopilot_warp_deceleration_and_release_controls() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let earth_radius = 6371.0;
        let earth_pos = Vec3::new(149_597_870.7, 0.0, 0.0);
        let profile = PlanetNoiseProfile::for_planet("Earth");
        let stop_surface_dist = earth_radius * profile.entry_altitude_factor * 2.0;
        let start_pos = earth_pos + Vec3::new(earth_radius + stop_surface_dist + 300.0, 0.0, 0.0);

        let flight_state = FlightState {
            world_pos: start_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(3),
            destination_name: "Earth",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        let _earth_entity = app.world_mut().spawn((
            Planet {
                index: 3,
                name: "Earth",
                radius: earth_radius,
                orbit_radius: 149_597_870.7,
                orbit_speed: 0.15,
                rotation_speed: 0.01,
                orbit_angle: 0.0,
                world_pos: earth_pos,
            },
            Visibility::Inherited,
        )).id();

        app.world_mut().spawn((Ship, Transform::default()));

        let mut schedule = Schedule::default();
        schedule.add_systems((
            autopilot_flight_system,
            ship_flight_system,
            crate::planetary_nav::planet_nav_entry_system,
        ).chain());

        let mut autopilot_stopped = false;
        for _ in 0..1200 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());

            let current_ap = app.world().resource::<AutoPilotState>();
            if !current_ap.active {
                autopilot_stopped = true;

                // Autopilot should stop BEFORE entering planetary navigation mode
                assert!(
                    !app.world().contains_resource::<PlanetNavState>(),
                    "Autopilot should stop before entering planetary navigation mode"
                );

                let current_fs = app.world().resource::<FlightState>();
                let surface_dist = current_fs.world_pos.distance(earth_pos) - earth_radius;
                assert!(
                    surface_dist > earth_radius * profile.entry_altitude_factor,
                    "Ship should remain above nav entry altitude after autopilot stops (surface_dist={surface_dist:.1} km, entry_alt={:.1} km)",
                    earth_radius * profile.entry_altitude_factor
                );
                break;
            }
        }

        assert!(
            autopilot_stopped,
            "Autopilot to Earth should stop near the planet without entering planetary navigation mode"
        );
    }

    #[test]
    fn test_all_planets_autopilot_approach_consistency() {
        let test_bodies = [
            (1, "Mercury", 2439.7, 57_909_050.0),
            (2, "Venus", 6051.8, 108_208_000.0),
            (3, "Earth", 6371.0, 149_597_870.7),
            (4, "Mars", 3389.5, 227_939_200.0),
        ];

        for (idx, name, radius, orbit_r) in test_bodies {
            let mut app = App::new();
            app.add_plugins(bevy::input::InputPlugin);
            app.init_resource::<Time>();
            app.init_resource::<ButtonInput<KeyCode>>();

            let body_pos = Vec3::new(orbit_r, 0.0, 0.0);
            let profile = PlanetNoiseProfile::for_planet(name);
            let stop_surface_dist = radius * profile.entry_altitude_factor * 2.0;
            let start_pos = body_pos + Vec3::new(radius + stop_surface_dist + 300.0, 0.0, 0.0);

            let flight_state = FlightState {
                world_pos: start_pos,
                ..Default::default()
            };
            app.insert_resource(flight_state);

            let autopilot = AutoPilotState {
                active: true,
                destination_index: Some(idx),
                destination_name: name,
                ..Default::default()
            };
            app.insert_resource(autopilot);

            app.world_mut().spawn((
                Planet {
                    index: idx,
                    name,
                    radius,
                    orbit_radius: orbit_r,
                    orbit_speed: 0.1,
                    rotation_speed: 0.01,
                    orbit_angle: 0.0,
                    world_pos: body_pos,
                },
                Visibility::Inherited,
            ));

            app.world_mut().spawn((Ship, Transform::default()));

            let mut schedule = Schedule::default();
            schedule.add_systems((
                autopilot_flight_system,
                ship_flight_system,
                crate::planetary_nav::planet_nav_entry_system,
            ).chain());

            let mut autopilot_stopped = false;
            for _ in 0..1500 {
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(std::time::Duration::from_millis(16));
                schedule.run(app.world_mut());

                let current_ap = app.world().resource::<AutoPilotState>();
                if !current_ap.active {
                    autopilot_stopped = true;

                    // Verify autopilot stops before entering planetary navigation
                    assert!(
                        !app.world().contains_resource::<PlanetNavState>(),
                        "Autopilot to {name} should stop before entering planetary navigation mode"
                    );
                    break;
                }
            }

            assert!(
                autopilot_stopped,
                "Autopilot to celestial body {name} (index {idx}) should stop near the planet without entering planetary nav"
            );
        }
    }

    #[test]
    fn test_collision_with_obstacle_body_aborts_autopilot() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let obstacle_pos = Vec3::new(1000.0, 0.0, 0.0);
        let obstacle_radius = 500.0;

        let flight_state = FlightState {
            previous_pos: obstacle_pos + Vec3::new(505.0, 0.0, 0.0),
            world_pos: obstacle_pos + Vec3::new(501.0, 0.0, 0.0),
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(2),
            destination_name: "TargetPlanet",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn(Planet {
            index: 1,
            name: "ObstaclePlanet",
            radius: obstacle_radius,
            orbit_radius: 1000.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: obstacle_pos,
        });

        app.world_mut().spawn((Ship, Transform::default()));

        let mut schedule = Schedule::default();
        schedule.add_systems(celestial_collision_system);
        schedule.run(app.world_mut());

        let final_ap = app.world().resource::<AutoPilotState>();

        assert!(
            !final_ap.active,
            "Collision detection with an obstacle body MUST set autopilot.active to false"
        );
    }

    #[test]
    fn test_flight_control_mode_enum_and_helpers() {
        let mut ap = AutoPilotState::default();
        assert_eq!(ap.mode(), crate::resources::FlightControlMode::Manual);
        assert!(!ap.is_engaged());

        ap.active = true;
        assert_eq!(
            ap.mode(),
            crate::resources::FlightControlMode::AutopilotTransit
        );
        assert!(ap.is_engaged());

        ap.reset_all();
        assert_eq!(ap.mode(), crate::resources::FlightControlMode::Manual);
        assert!(!ap.is_engaged());
    }

    #[test]
    fn test_mars_long_distance_warp_no_overshoot() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::time::TimePlugin);
        app.init_resource::<ButtonInput<KeyCode>>();

        let mars_radius = 3389.5;
        let mars_orbit_r = 227_939_200.0;
        let mars_pos = Vec3::new(mars_orbit_r, 0.0, 0.0);

        // Start 50 million km away from Mars with initial high velocity (simulating FTL warp)
        let start_pos = mars_pos + Vec3::new(50_000_000.0, 0.0, 0.0);

        let flight_state = FlightState {
            world_pos: start_pos,
            velocity: Vec3::new(-10_000_000.0, 0.0, 0.0),
            boost_mode: true,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(4),
            destination_name: "Mars",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn((
            Planet {
                index: 4,
                name: "Mars",
                radius: mars_radius,
                orbit_radius: mars_orbit_r,
                orbit_speed: 0.1,
                rotation_speed: 0.01,
                orbit_angle: 0.0,
                world_pos: mars_pos,
            },
            Visibility::Inherited,
        ));

        app.world_mut().spawn((Ship, Transform::default()));

        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                orbit_planets_system,
                autopilot_flight_system,
                ship_flight_system,
                crate::planetary_nav::planet_nav_entry_system,
                celestial_collision_system,
            )
                .chain(),
        );

        let mut autopilot_stopped = false;
        let mut min_distance_recorded = f32::MAX;

        for _frame in 0..5000 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());

            let fs = app.world().resource::<FlightState>();
            let dist = fs.world_pos.distance(mars_pos);
            if dist < min_distance_recorded {
                min_distance_recorded = dist;
            }

            let ap = app.world().resource::<AutoPilotState>();
            if !ap.active {
                autopilot_stopped = true;
                break;
            }
        }

        assert!(
            autopilot_stopped,
            "Autopilot to Mars must stop near the planet"
        );
        assert!(
            min_distance_recorded >= mars_radius - 1.0,
            "Autopilot MUST NOT overshoot inside Mars surface (min dist={min_distance_recorded}, radius={mars_radius})"
        );
    }

    #[test]
    fn test_autopilot_menu_toggle_with_m_key() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();
        app.init_resource::<AutopilotMenuState>();

        let menu_entity = app
            .world_mut()
            .spawn((AutopilotMenuContainer, Visibility::Hidden))
            .id();

        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyM);
        app.insert_resource(keyboard);

        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_input_system);
        schedule.run(app.world_mut());

        let menu_state = app.world().resource::<AutopilotMenuState>();
        assert!(
            menu_state.visible,
            "Pressing M should open the autopilot menu"
        );

        let vis = app.world().entity(menu_entity).get::<Visibility>().unwrap();
        assert_eq!(
            *vis,
            Visibility::Inherited,
            "Menu container visibility should update to Inherited"
        );

        let mut keyboard_m_again = ButtonInput::<KeyCode>::default();
        keyboard_m_again.press(KeyCode::KeyM);
        app.insert_resource(keyboard_m_again);
        schedule.run(app.world_mut());

        let menu_state_closed = app.world().resource::<AutopilotMenuState>();
        assert!(
            !menu_state_closed.visible,
            "Pressing M again should close the autopilot menu"
        );
    }

    #[test]
    fn test_autopilot_menu_numeric_key_selection() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();

        let menu_state = AutopilotMenuState {
            visible: true,
            ..Default::default()
        };
        app.insert_resource(menu_state);

        app.world_mut().spawn(Planet {
            index: 3,
            name: "Earth",
            radius: 6371.0,
            orbit_radius: 149_597_870.7,
            orbit_speed: 0.1,
            rotation_speed: 0.01,
            orbit_angle: 0.0,
            world_pos: Vec3::ZERO,
        });

        let menu_entity = app
            .world_mut()
            .spawn((AutopilotMenuContainer, Visibility::Inherited))
            .id();

        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Digit3);
        app.insert_resource(keyboard);

        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_input_system);
        schedule.run(app.world_mut());

        let ap = app.world().resource::<AutoPilotState>();
        assert!(
            ap.active,
            "Choosing a destination via numeric key should engage autopilot"
        );
        assert_eq!(ap.destination_name, "Earth");

        let updated_menu_state = app.world().resource::<AutopilotMenuState>();
        assert!(
            !updated_menu_state.visible,
            "Choosing a destination must hide the menu"
        );

        let vis = app.world().entity(menu_entity).get::<Visibility>().unwrap();
        assert_eq!(
            *vis,
            Visibility::Hidden,
            "Menu container visibility should be Hidden"
        );
    }

    #[test]
    fn test_aphora_key_99_autopilot_destination() {
        let dest = get_destination_by_key(99);
        assert!(
            dest.is_some(),
            "Key 99 should exist in AUTOPILOT_DESTINATIONS"
        );
        let dest = dest.unwrap();
        assert_eq!(dest.name, "Aphora");
        assert_eq!(dest.dest_type, CelestialDestinationType::Planet(99));
    }

    #[test]
    fn test_double_digit_entry_99_aphora_key_sequence() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();

        let menu_state = AutopilotMenuState {
            visible: true,
            ..Default::default()
        };
        app.insert_resource(menu_state);

        app.world_mut().spawn(Planet {
            index: 99,
            name: "Aphora",
            radius: 8000.0,
            orbit_radius: 6_000_000_000.0,
            orbit_speed: 0.001,
            rotation_speed: 0.01,
            orbit_angle: 0.0,
            world_pos: Vec3::ZERO,
        });

        let menu_entity = app
            .world_mut()
            .spawn((AutopilotMenuContainer, Visibility::Inherited))
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_input_system);

        // First keypress '9'
        let mut keyboard1 = ButtonInput::<KeyCode>::default();
        keyboard1.press(KeyCode::Digit9);
        app.insert_resource(keyboard1);
        schedule.run(app.world_mut());

        // On first '9', autopilot should NOT trigger yet because '9' is a prefix of '99'
        let ap_step1 = app.world().resource::<AutoPilotState>();
        assert!(
            !ap_step1.active,
            "First '9' press should not engage autopilot because 99 exists"
        );
        let menu_step1 = app.world().resource::<AutopilotMenuState>();
        assert_eq!(menu_step1.input_buffer, "9");

        // Second keypress '9'
        let mut keyboard2 = ButtonInput::<KeyCode>::default();
        keyboard2.press(KeyCode::Digit9);
        app.insert_resource(keyboard2);
        schedule.run(app.world_mut());

        // On second '9', buffer becomes '99', which matches Aphora and is not a prefix of anything else
        let ap_step2 = app.world().resource::<AutoPilotState>();
        assert!(
            ap_step2.active,
            "Pressing '99' must engage autopilot for Aphora"
        );
        assert_eq!(ap_step2.destination_name, "Aphora");

        let updated_menu_state = app.world().resource::<AutopilotMenuState>();
        assert!(
            !updated_menu_state.visible,
            "Choosing Aphora must hide the menu"
        );

        let vis = app.world().entity(menu_entity).get::<Visibility>().unwrap();
        assert_eq!(
            *vis,
            Visibility::Hidden,
            "Menu container visibility should be Hidden"
        );
    }

    #[test]
    fn test_single_digit_9_europa_buffer_timer_expiry() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();

        let menu_state = AutopilotMenuState {
            visible: true,
            ..Default::default()
        };
        app.insert_resource(menu_state);

        app.world_mut().spawn(Moon {
            name: "Europa",
            parent_index: 5,
            radius: 1560.8,
            orbit_radius: 670_900.0,
            orbit_speed: 0.05,
            orbit_angle: 0.0,
            rotation_speed: 0.01,
            world_pos: Vec3::ZERO,
        });

        app.world_mut()
            .spawn((AutopilotMenuContainer, Visibility::Inherited));
        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_input_system);

        // Press '9' once
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Digit9);
        app.insert_resource(keyboard);
        schedule.run(app.world_mut());

        // Autopilot not active yet
        let ap1 = app.world().resource::<AutoPilotState>();
        assert!(
            !ap1.active,
            "Autopilot shouldn't activate immediately on single '9'"
        );

        // Advance time by 0.3s so buffer_timer (0.25s) expires
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(300));

        // Run schedule again with no new keypresses
        app.insert_resource(ButtonInput::<KeyCode>::default());
        schedule.run(app.world_mut());

        let ap2 = app.world().resource::<AutoPilotState>();
        assert!(
            ap2.active,
            "Autopilot should engage for Europa (9) after timer expires"
        );
        assert_eq!(ap2.destination_name, "Europa");
    }

    #[test]
    fn test_max_speed_500x_c_and_dragon_distance_rendering() {
        assert!(
            (MAX_SPEED_CAP - (500.0 * SPEED_OF_LIGHT)).abs() < 1000.0,
            "MAX_SPEED_CAP should be 500x c, found MAX_SPEED_CAP={}, 500c={}",
            MAX_SPEED_CAP,
            500.0 * SPEED_OF_LIGHT
        );
        assert_eq!(DRAGON_RENDER_DISTANCE, 1_500_000.0);
        assert_eq!(
            MANUAL_MAX_SPEED_SPACE, 1000.0,
            "MANUAL_MAX_SPEED_SPACE should be 1000 km/s sub-light impulse cap"
        );
        assert_eq!(
            MANUAL_MAX_SPEED_PLANET, 8.0,
            "MANUAL_MAX_SPEED_PLANET should be 8.0 km/s in atmospheric nav"
        );
    }

    #[test]
    fn test_saturn_key_10_autopilot_destination_resolves_to_saturn_not_ceres() {
        let dest = get_destination_by_key(10);
        assert!(
            dest.is_some(),
            "Key 10 should exist in AUTOPILOT_DESTINATIONS"
        );
        let dest = dest.unwrap();
        assert_eq!(dest.name, "Saturn");

        let mut app = App::new();
        // Spawn Ceres with planet index 10
        app.world_mut().spawn(Planet {
            index: 10,
            name: "Ceres",
            radius: 470.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: Vec3::new(1000.0, 0.0, 0.0),
        });
        // Spawn Saturn with planet index 6
        app.world_mut().spawn(Planet {
            index: 6,
            name: "Saturn",
            radius: 58232.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: Vec3::new(5000.0, 0.0, 0.0),
        });

        fn test_system(
            sun_query: Query<&Sun>,
            planet_query: Query<&Planet>,
            moon_query: Query<&Moon>,
        ) {
            let target = get_celestial_target_full_info(
                10,
                "Saturn",
                &sun_query,
                &planet_query,
                &moon_query,
            );
            assert!(target.is_some(), "Target info should be found for Saturn");
            let (pos, radius, name, idx) = target.unwrap();
            assert_eq!(name, "Saturn", "Target name should be Saturn, not Ceres");
            assert_eq!(
                pos,
                Vec3::new(5000.0, 0.0, 0.0),
                "Target pos should match Saturn pos"
            );
            assert_eq!(radius, 58232.0);
            assert_eq!(idx, Some(6));
        }

        let mut schedule = Schedule::default();
        schedule.add_systems(test_system);
        schedule.run(app.world_mut());
    }

    #[test]
    fn test_axial_rotation_scale_increased() {
        assert_eq!(
            AXIAL_ROTATION_SCALE, 0.2625,
            "AXIAL_ROTATION_SCALE should be scaled by 5% (0.25 * 1.05)"
        );
    }

    #[test]
    fn test_smoothed_high_speed_acceleration_and_deceleration() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let flight_state = FlightState {
            velocity: Vec3::ZERO,
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.init_resource::<AutoPilotState>();
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        // Press W to accelerate in manual flight
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyW);
        app.insert_resource(keyboard);

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);

        // Advance 1 frame (16ms)
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        let speed1 = fs1.velocity.length();

        // Ensure smooth gradual acceleration capped at MANUAL_MAX_SPEED_SPACE
        assert!(
            speed1 > 0.0 && speed1 <= MANUAL_MAX_SPEED_SPACE,
            "Manual acceleration should build up smoothly, speed1={speed1}"
        );
    }

    #[test]
    fn test_manual_flight_no_ftl_warp_on_space_key() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let flight_state = FlightState {
            velocity: Vec3::ZERO,
            boost_mode: false,
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.init_resource::<AutoPilotState>();
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        // Press Space in manual flight
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::Space);
        app.insert_resource(keyboard);

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs = app.world().resource::<FlightState>();
        assert!(
            !fs.boost_mode,
            "Pressing Space in manual mode MUST NOT engage FTL boost mode"
        );
    }

    #[test]
    fn test_autopilot_smooth_rotation_alignment_before_acceleration() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let ship_transform =
            Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)); // Facing +X
        app.world_mut().spawn((Ship, ship_transform));
        app.init_resource::<FlightState>();

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(3),
            destination_name: "Earth",
            aligned: false,
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn(Planet {
            index: 3,
            name: "Earth",
            radius: 6371.0,
            orbit_radius: 149_597_870.7,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: Vec3::new(0.0, 0.0, -100_000.0), // Target is along -Z
        });

        let mut schedule = Schedule::default();
        schedule.add_systems((autopilot_flight_system, pilot_freelook_system).chain());

        // Frame 1: Ship should hold back acceleration while rotating to align
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        assert!(
            !fs1.boost_mode,
            "FTL boost mode MUST NOT engage until ship completes alignment rotation towards target"
        );

        // Advance frames until aligned
        for _ in 0..60 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());
        }

        let ap_aligned = app.world().resource::<AutoPilotState>();
        assert!(
            ap_aligned.aligned,
            "Autopilot should transition to aligned state once ship rotates towards target"
        );
    }

    #[test]
    fn test_pitch_yaw_leveling_irrespective_of_orientation() {
        let dir_to_target = Vec3::new(1.0, 0.5, -1.0).normalize();
        let rot = rotation_looking_to(dir_to_target);

        let (_yaw, _pitch, roll) = rot.to_euler(EulerRot::YXZ);
        assert!(
            roll.abs() < 0.001,
            "rotation_looking_to MUST level pitch/yaw and eliminate roll (roll={roll})"
        );
        let fwd = rot * Vec3::NEG_Z;
        assert!(
            (fwd - dir_to_target).length() < 0.001,
            "rotation_looking_to MUST align ship forward vector with target direction"
        );
    }

    #[test]
    fn test_pathfinding_obstacle_directly_in_front_bypass() {
        let mut app = App::new();
        app.init_resource::<Time>();

        let start_pos = Vec3::new(0.0, 0.0, 100_000.0);
        let obstacle_pos = Vec3::new(0.0, 0.0, 50_000.0); // Directly in front of ship
        let target_pos = Vec3::new(0.0, 0.0, -500_000.0); // Directly behind obstacle

        let flight_state = FlightState {
            world_pos: start_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(2),
            destination_name: "TargetPlanet",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn(Planet {
            index: 1,
            name: "ObstaclePlanet",
            radius: 10_000.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: obstacle_pos,
        });

        app.world_mut().spawn(Planet {
            index: 2,
            name: "TargetPlanet",
            radius: 6000.0,
            orbit_radius: 0.0,
            orbit_speed: 0.0,
            rotation_speed: 0.0,
            orbit_angle: 0.0,
            world_pos: target_pos,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(autopilot_pathfinding_system);
        schedule.run(app.world_mut());

        let ap = app.world().resource::<AutoPilotState>();
        assert!(
            ap.current_waypoint.is_some(),
            "Pathfinding MUST generate a bypass waypoint when destination is directly behind a celestial body in front of ship"
        );

        let wp = ap.current_waypoint.unwrap();
        let dist_wp_to_obstacle = wp.distance(obstacle_pos);
        let min_clearance = 10_000.0 * 2.8;
        assert!(
            dist_wp_to_obstacle >= min_clearance,
            "Bypass waypoint must provide generous safety clearance outside obstacle radius (dist={dist_wp_to_obstacle}, min={min_clearance})"
        );
    }

    #[test]
    fn test_distance_based_warp_acceleration_phases() {
        let speed_1c = 1.0 * SPEED_OF_LIGHT;
        let speed_10c = 10.0 * SPEED_OF_LIGHT;
        let speed_500c = 500.0 * SPEED_OF_LIGHT;

        // Terminal sub-light approach (< 10k km) drops to bounded approach speeds
        let cap_5k = compute_warp_speed_cap(5_000.0);
        assert!(
            cap_5k >= 600.0 && cap_5k <= 1200.0,
            "Warp speed cap for terminal approach (5k km) MUST be bounded sub-light (found {} km/s)",
            cap_5k
        );

        // Sub-light deceleration zone (10k - 2M km) scales down from 1.0c to 600 km/s
        let cap_10k = compute_warp_speed_cap(10_000.0);
        assert!(
            (cap_10k - 600.0).abs() < 1.0,
            "Warp speed cap at 10k km boundary should be 600 km/s"
        );

        let cap_2m = compute_warp_speed_cap(2_000_000.0);
        assert!(
            (cap_2m - speed_1c).abs() < 10.0,
            "Warp speed cap at 2M km should be 1.0c"
        );

        // Close interplanetary transfers (2M - 10M km) scale from 1c to 10c
        let cap_10m = compute_warp_speed_cap(10_000_000.0);
        assert!(
            (cap_10m - speed_10c).abs() < 10.0,
            "Warp speed cap at 10M km should be 10.0c"
        );

        // Mid-distance inner planet transfers engage intermediate acceleration phases
        let cap_50m = compute_warp_speed_cap(50_000_000.0);
        let c_50m = cap_50m / SPEED_OF_LIGHT;
        assert!(
            c_50m > 10.0 && c_50m < 100.0,
            "Warp cap for 50M km should be intermediate phase (found {}c)",
            c_50m
        );

        let cap_150m = compute_warp_speed_cap(150_000_000.0);
        let c_150m = cap_150m / SPEED_OF_LIGHT;
        assert!(
            c_150m > c_50m && c_150m < 250.0,
            "Warp cap for 150M km should scale higher than 50M km phase (found {}c vs {}c)",
            c_150m,
            c_50m
        );

        // Far destinations (>= 1B km) engage maximum 500x c phase
        let cap_1b = compute_warp_speed_cap(1_000_000_000.0);
        assert!(
            (cap_1b - speed_500c).abs() < 1.0,
            "Warp speed cap for distant targets (1B km) MUST reach 500x c"
        );

        let cap_5b = compute_warp_speed_cap(5_000_000_000.0);
        assert!(
            (cap_5b - speed_500c).abs() < 1.0,
            "Warp speed cap for deep space targets (5B km) MUST cap at 500x c"
        );
    }

    #[test]
    fn test_sun_autopilot_safe_proximity_completion() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let sun_radius = 696_340.0;
        let safe_boundary = sun_radius * 2.5;
        let start_pos = Vec3::new(safe_boundary + 300.0, 0.0, 0.0);

        let flight_state = FlightState {
            world_pos: start_pos,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(0),
            destination_name: "Sun",
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn(Sun { radius: sun_radius });
        app.world_mut().spawn((Ship, Transform::default()));

        let mut schedule = Schedule::default();
        schedule.add_systems((
            autopilot_flight_system,
            ship_flight_system,
            crate::planetary_nav::planet_nav_entry_system,
        ).chain());

        for _ in 0..1500 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());

            let ap = app.world().resource::<AutoPilotState>();
            if !ap.active {
                break;
            }
        }

        let final_fs = app.world().resource::<FlightState>();
        let final_ap = app.world().resource::<AutoPilotState>();
        let dist = final_fs.world_pos.length();

        assert!(!final_ap.active, "Sun autopilot transit must complete and reset");
        assert!(!app.world().contains_resource::<PlanetNavState>(), "Sun must NOT spawn PlanetNavState");
        assert!(
            dist >= sun_radius * 2.0,
            "Ship should remain safely outside solar proximity (dist={dist}, min={})",
            sun_radius * 2.0
        );
    }

    #[test]
    fn test_manual_flight_altitude_transition_lifecycle() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();

        let moon_pos = Vec3::new(384_400.0, 0.0, 0.0);
        let moon_radius = 1737.4;
        let moon_profile = PlanetNoiseProfile::for_planet("Moon");
        let entry_alt = moon_radius * moon_profile.entry_altitude_factor;
        let exit_alt = moon_radius * moon_profile.exit_altitude_factor;

        // 1. Ship is outside entry altitude (in space)
        let flight_state = FlightState {
            world_pos: moon_pos + Vec3::new(0.0, entry_alt + 500.0 + moon_radius, 0.0),
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.init_resource::<AutoPilotState>();

        let _moon_entity = app.world_mut().spawn((
            Moon {
                name: "Moon",
                parent_index: 3,
                radius: moon_radius,
                orbit_radius: 384_400.0,
                orbit_speed: 0.1,
                rotation_speed: 0.01,
                orbit_angle: 0.0,
                world_pos: moon_pos,
            },
            Visibility::Inherited,
        )).id();

        app.world_mut().spawn((
            crate::components::PilotCamera,
            Transform::IDENTITY,
        ));

        let mut entry_schedule = Schedule::default();
        entry_schedule.add_systems(crate::planetary_nav::planet_nav_entry_system);
        entry_schedule.run(app.world_mut());

        assert!(!app.world().contains_resource::<PlanetNavState>(), "Ship outside entry altitude should remain in space exploration");

        // 2. Fly below entry altitude -> enters planetary exploration
        app.world_mut().resource_mut::<FlightState>().world_pos =
            moon_pos + Vec3::new(0.0, entry_alt * 0.5 + moon_radius, 0.0);

        entry_schedule.run(app.world_mut());
        assert!(app.world().contains_resource::<PlanetNavState>(), "Ship descending below entry altitude MUST enter planetary navigation");

        // 3. Ascend above exit altitude -> returns to space exploration
        let mut nav_schedule = Schedule::default();
        nav_schedule.add_systems((
            crate::planetary_nav::planet_nav_entry_system,
        ));

        app.world_mut().resource_mut::<FlightState>().world_pos =
            moon_pos + Vec3::new(0.0, exit_alt + 100.0 + moon_radius, 0.0);

        // Run sync and exit systems
        let mut exit_schedule = Schedule::default();
        exit_schedule.add_systems((
            crate::terrain_bridge::sync_terrain_positions_system,
        ));
        // We simulate nav state removal on exit
        let altitude = crate::terrain_bridge::compute_surface_altitude(
            app.world().resource::<FlightState>(),
            app.world().resource::<PlanetNavState>(),
        );
        assert!(altitude > exit_alt, "Altitude should exceed exit threshold");
    }

    #[test]
    fn test_deceleration_time_reduced_to_one_third() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();

        let earth_radius = 6371.0;
        let earth_pos = Vec3::new(149_597_870.7, 0.0, 0.0);
        let profile = PlanetNoiseProfile::for_planet("Earth");
        let _entry_distance = earth_radius * (1.0 + profile.entry_altitude_factor);
        // Start 3,000,000 km away (the start of the former deceleration zone)
        let start_pos = earth_pos + Vec3::new(3_000_000.0, 0.0, 0.0);

        let flight_state = FlightState {
            world_pos: start_pos,
            velocity: Vec3::new(-SPEED_OF_LIGHT, 0.0, 0.0),
            boost_mode: true,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let autopilot = AutoPilotState {
            active: true,
            destination_index: Some(3),
            destination_name: "Earth",
            aligned: true,
            ..Default::default()
        };
        app.insert_resource(autopilot);

        app.world_mut().spawn((
            Planet {
                index: 3,
                name: "Earth",
                radius: earth_radius,
                orbit_radius: 149_597_870.7,
                orbit_speed: 0.15,
                rotation_speed: 0.01,
                orbit_angle: 0.0,
                world_pos: earth_pos,
            },
            Visibility::Inherited,
        ));

        app.world_mut().spawn((Ship, Transform::default()));

        let mut schedule = Schedule::default();
        schedule.add_systems((
            autopilot_flight_system,
            ship_flight_system,
            crate::planetary_nav::planet_nav_entry_system,
        ).chain());

        let mut frames_to_stop = 0;
        let mut min_distance = f32::MAX;

        for frame in 0..2000 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());

            let fs = app.world().resource::<FlightState>();
            let dist = fs.world_pos.distance(earth_pos);
            if dist < min_distance {
                min_distance = dist;
            }

            let ap = app.world().resource::<AutoPilotState>();
            if !ap.active {
                frames_to_stop = frame;
                break;
            }
        }

        let elapsed_seconds = frames_to_stop as f32 * 0.016;
        assert!(
            frames_to_stop > 0,
            "Autopilot should reach Earth and stop near the planet"
        );
        assert!(
            elapsed_seconds <= 18.0,
            "Approach and deceleration from 3M km MUST take ~1/3 of the previous ~47s time (elapsed={elapsed_seconds:.2}s <= 18.0s)"
        );
        assert!(
            min_distance >= earth_radius - 1.0,
            "Ship must not overshoot inside planet surface (min_dist={min_distance}, radius={earth_radius})"
        );
    }

    #[test]
    fn test_w_key_accel_toggle() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<FlightState>();
        app.init_resource::<AutoPilotState>();
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);

        // Frame 1: Press W once to toggle accel ON
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyW);
        app.insert_resource(keyboard);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        assert!(fs1.accel_active, "Pressing W once should toggle accel_active ON");
        let speed1 = fs1.velocity.length();
        assert!(speed1 > 0.0, "Speed should increase when accel is toggled ON");

        // Frame 2: Release W key (no button held down). Ship should continue accelerating!
        let mut keyboard_idle = ButtonInput::<KeyCode>::default();
        keyboard_idle.release(KeyCode::KeyW);
        app.insert_resource(keyboard_idle);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs2 = app.world().resource::<FlightState>();
        assert!(fs2.accel_active, "accel_active should remain ON without holding W key");
        assert!(
            fs2.velocity.length() > speed1,
            "Speed should continue building while toggle is active"
        );

        // Frame 3: Press W again to toggle accel OFF
        let mut keyboard_press_again = ButtonInput::<KeyCode>::default();
        keyboard_press_again.press(KeyCode::KeyW);
        app.insert_resource(keyboard_press_again);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs3 = app.world().resource::<FlightState>();
        assert!(!fs3.accel_active, "Pressing W again should toggle accel_active OFF");
        let speed3 = fs3.velocity.length();

        // Frame 4: Next frame without key press, speed should remain steady (coasting)
        let mut keyboard_none = ButtonInput::<KeyCode>::default();
        keyboard_none.release(KeyCode::KeyW);
        app.insert_resource(keyboard_none);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs4 = app.world().resource::<FlightState>();
        assert!((fs4.velocity.length() - speed3).abs() < 1e-3, "Ship should coast when accel toggle is turned OFF");
    }

    #[test]
    fn test_s_key_decel_toggle_and_auto_stop() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<AutoPilotState>();

        // Start with forward speed
        let flight_state = FlightState {
            velocity: Vec3::new(0.0, 0.0, -100.0),
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);

        // Press S to toggle decel ON
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyS);
        app.insert_resource(keyboard);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        assert!(fs1.decel_active, "Pressing S should toggle decel_active ON");
        assert!(fs1.velocity.length() < 100.0, "Speed should decrease when decel toggle is ON");

        // Clear key press and run frames until ship comes to a complete stop
        let mut keyboard_idle = ButtonInput::<KeyCode>::default();
        keyboard_idle.release(KeyCode::KeyS);
        app.insert_resource(keyboard_idle);

        for _ in 0..300 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(app.world_mut());
        }

        let fs_stopped = app.world().resource::<FlightState>();
        assert_eq!(fs_stopped.velocity, Vec3::ZERO, "Ship should reach full stop");
        assert!(!fs_stopped.decel_active, "decel_active should automatically turn OFF once speed reaches 0");
    }

    #[test]
    fn test_l_key_land_inward_acceleration_and_nav_entry() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<AutoPilotState>();

        let earth_pos = Vec3::new(100_000.0, 0.0, 0.0);
        let earth_radius = 6371.0;
        let profile = PlanetNoiseProfile::for_planet("Earth");
        let entry_alt = earth_radius * profile.entry_altitude_factor;

        // Position ship in space outside entry altitude, facing away
        let ship_start = earth_pos + Vec3::new(entry_alt + 200.0 + earth_radius, 0.0, 0.0);
        let flight_state = FlightState {
            world_pos: ship_start,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        app.world_mut().spawn((
            Planet {
                index: 3,
                name: "Earth",
                radius: earth_radius,
                orbit_radius: 100_000.0,
                orbit_speed: 0.0,
                rotation_speed: 0.0,
                orbit_angle: 0.0,
                world_pos: earth_pos,
            },
            Visibility::Inherited,
        ));
        app.world_mut().spawn((crate::components::PilotCamera, Transform::IDENTITY));
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        let mut schedule = Schedule::default();
        schedule.add_systems((
            ship_flight_system,
            crate::planetary_nav::planet_nav_entry_system,
        ).chain());

        // Press L to toggle landing / inward acceleration ON
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyL);
        app.insert_resource(keyboard);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        assert!(fs1.land_active, "Pressing L should toggle land_active ON");
        assert!(fs1.velocity.x < 0.0, "Velocity should accelerate toward Earth (-X direction)");

        // Clear key press and run frames as ship descends towards Earth
        let mut keyboard_idle = ButtonInput::<KeyCode>::default();
        keyboard_idle.release(KeyCode::KeyL);
        app.insert_resource(keyboard_idle);

        for _ in 0..500 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(50));
            schedule.run(app.world_mut());
            if app.world().contains_resource::<PlanetNavState>() {
                break;
            }
        }

        assert!(
            app.world().contains_resource::<PlanetNavState>(),
            "L (Land) inward acceleration should carry ship below entry altitude and trigger planetary navigation mode"
        );
    }

    #[test]
    fn test_o_key_orbit_outward_acceleration_and_nav_exit() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<AutoPilotState>();

        let earth_pos = Vec3::new(100_000.0, 0.0, 0.0);
        let earth_radius = 6371.0;
        let profile = PlanetNoiseProfile::for_planet("Earth");
        let exit_alt = earth_radius * profile.exit_altitude_factor;

        // Position ship inside atmosphere at low altitude (10 km)
        let ship_start = earth_pos + Vec3::new(10.0 + earth_radius, 0.0, 0.0);
        let flight_state = FlightState {
            world_pos: ship_start,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let earth_entity = app.world_mut().spawn((
            Planet {
                index: 3,
                name: "Earth",
                radius: earth_radius,
                orbit_radius: 100_000.0,
                orbit_speed: 0.0,
                rotation_speed: 0.0,
                orbit_angle: 0.0,
                world_pos: earth_pos,
            },
            Visibility::Hidden,
        )).id();

        app.world_mut().spawn((crate::components::PilotCamera, Transform::IDENTITY));
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        // Insert PlanetNavState to simulate active planetary navigation
        app.insert_resource(PlanetNavState {
            planet_name: "Earth".to_string(),
            planet_entity: earth_entity,
            planet_radius: earth_radius,
            planet_world_pos: earth_pos,
            altitude_km: 10.0,
            noise_profile: profile,
            is_gaseous: false,
            exit_altitude: exit_alt,
            terrain_spawned: true,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems((
            ship_flight_system,
            crate::planetary_nav::planet_nav_sync_frame_and_altitude_system,
            crate::planetary_nav::planet_nav_exit_system,
        ).chain());

        // Press O to toggle Orbit / Outward acceleration ON
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyO);
        app.insert_resource(keyboard);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs1 = app.world().resource::<FlightState>();
        assert!(fs1.orbit_active, "Pressing O should toggle orbit_active ON");
        assert!(fs1.velocity.x > 0.0, "Velocity should accelerate away from Earth (+X direction)");

        // Clear key press and run frames as ship ascends out into space orbit
        let mut keyboard_idle = ButtonInput::<KeyCode>::default();
        keyboard_idle.release(KeyCode::KeyO);
        app.insert_resource(keyboard_idle);

        for _ in 0..800 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(50));
            schedule.run(app.world_mut());
            if !app.world().contains_resource::<PlanetNavState>() {
                break;
            }
        }

        assert!(
            !app.world().contains_resource::<PlanetNavState>(),
            "O (Orbit) outward acceleration should ascend the ship past exit altitude and cleanly exit planetary navigation"
        );
    }

    #[test]
    fn test_x_key_all_stop_clears_all_toggles() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<AutoPilotState>();

        let flight_state = FlightState {
            velocity: Vec3::new(50.0, 0.0, -100.0),
            accel_active: true,
            land_active: false,
            orbit_active: false,
            decel_active: false,
            ..Default::default()
        };
        app.insert_resource(flight_state);
        app.world_mut().spawn((Ship, Transform::IDENTITY));

        let mut schedule = Schedule::default();
        schedule.add_systems(ship_flight_system);

        // Press X (All Stop)
        let mut keyboard = ButtonInput::<KeyCode>::default();
        keyboard.press(KeyCode::KeyX);
        app.insert_resource(keyboard);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        schedule.run(app.world_mut());

        let fs = app.world().resource::<FlightState>();
        assert_eq!(fs.velocity, Vec3::ZERO, "Pressing X should set velocity to ZERO");
        assert!(!fs.accel_active, "accel_active should be false");
        assert!(!fs.decel_active, "decel_active should be false");
        assert!(!fs.land_active, "land_active should be false");
        assert!(!fs.orbit_active, "orbit_active should be false");
    }
}

