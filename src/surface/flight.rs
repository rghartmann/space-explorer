//! Flying, landing and taking off near a world.

use std::f32::consts::{PI, TAU};

use bevy::input::mouse::MouseMotion;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;

use super::Surface;
use super::bodies::{Site, direction};
use crate::components::{PilotCamera, Ship};
use crate::resources::{AutopilotMenuState, FlightState};

/// Distance from the ship's origin to its lowest point, km.
pub const GEAR_HEIGHT: f64 = 0.0018;
/// Orbit altitude, in radii, where a guided arrival settles.
const PARKING_RADII: f64 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Gliding in from interplanetary flight.
    Arriving,
    /// The player is steering.
    Free,
    /// Automatic descent towards `target` (unit vector, planet frame).
    Landing { target: DVec3, refined: bool },
    Landed,
    TakingOff,
}

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub site: Option<&'static Site>,
}

/// Fastest sensible speed at a given height, so the view always moves at a
/// comfortable rate and the ship cannot slam into the ground.
pub fn speed_limit(clearance: f64) -> f64 {
    (clearance * 0.45).max(0.12)
}

/// Nearby places score higher, and so do those with a low sun, whose long
/// shadows bring out the landscape.
fn appeal(site: DVec3, up: DVec3, sun: DVec3) -> f64 {
    site.dot(up) * 0.5 - (site.dot(sun) - 0.4).abs()
}

/// Sine of the lowest and highest position in the sky where the neighbour planet and the
/// landed ship fit into one view.
const LOW_IN_THE_SKY: std::ops::Range<f64> = 0.08..0.3;

/// Picks where to land: a famous place on the sunlit side when high up,
/// otherwise the ground just ahead.
pub fn choose_target(s: &Surface) -> (DVec3, Option<&'static Site>) {
    let up = s.to_planet(s.up());
    let sun = s.to_planet(s.to_sun.as_dvec3());
    if s.altitude() < s.radius * 0.03 {
        let ahead = s.to_planet(s.vel).normalize_or_zero() * (s.clearance * 1.5 / s.radius).min(0.05);
        return ((up + ahead).normalize(), None);
    }
    let neighbour = s.neighbour.map(|n| s.to_planet(n));
    let score = |site: DVec3| {
        let view = neighbour.is_some_and(|n| LOW_IN_THE_SKY.contains(&site.dot(n)));
        appeal(site, up, sun) + if view { 2.0 } else { 0.0 }
    };
    let lit = s
        .body
        .sites
        .iter()
        .map(|site| (direction(site.lat, site.lon), site))
        .filter(|(d, _)| d.dot(sun) > 0.2 && neighbour.is_none_or(|n| d.dot(n) > LOW_IN_THE_SKY.start))
        .max_by(|a, b| score(a.0).total_cmp(&score(b.0)));
    match lit {
        Some((d, site)) => (d, Some(site)),
        // No famous place in daylight: head for the sunlit side.
        None => {
            if let Some(n) = neighbour {
                // Where the neighbour stands low, on the side with the sun.
                let side = (sun - n * sun.dot(n)).normalize_or(n.any_orthonormal_vector());
                return ((side + n * 0.15).normalize(), None);
            }
            let side = (up - sun * up.dot(sun)).normalize_or(sun.any_orthonormal_vector());
            ((sun * 0.42 + side * 0.9).normalize(), None)
        }
    }
}

fn nearest_site(s: &Surface) -> Option<&'static Site> {
    let up = s.to_planet(s.up());
    s.body.sites.iter().find(|site| {
        direction(site.lat, site.lon).angle_between(up) * s.radius < (s.radius * 0.03).max(30.0)
    })
}

/// Ship attitude with the nose along `forward` and the roof towards `up`.
fn attitude(forward: DVec3, up: DVec3) -> Quat {
    let f = forward.normalize_or(DVec3::NEG_Z);
    let side = f.cross(up);
    let r = if side.length_squared() < 1e-6 { f.any_orthonormal_vector() } else { side.normalize() };
    let u = r.cross(f);
    DQuat::from_mat3(&bevy::math::DMat3::from_cols(r, u, -f)).as_quat()
}

fn ease(rate: f64, dt: f64) -> f64 {
    1.0 - (-rate * dt).exp()
}

#[allow(clippy::too_many_arguments)]
pub fn surface_flight_system(
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut mouse: MessageReader<MouseMotion>,
    menu: Res<AutopilotMenuState>,
    autopilot: Res<crate::resources::AutoPilotState>,
    mut surface: ResMut<Surface>,
    mut flight: ResMut<FlightState>,
    mut ship: Query<&mut Transform, (With<Ship>, Without<PilotCamera>)>,
    mut camera: Query<&mut Transform, (With<PilotCamera>, Without<Ship>)>,
    obstacles: Option<Res<super::scatter::Obstacles>>,
) {
    let s = &mut *surface;
    let dt = time.delta_secs_f64().min(0.05);
    let Ok(mut ship) = ship.single_mut() else { return };
    let mut mouse_delta: Vec2 = mouse.read().map(|m| m.delta).sum();
    if menu.visible {
        mouse_delta = Vec2::ZERO;
    }

    // Trees and the like count as ground, so the ship rises over them.
    let over = |pos: DVec3| obstacles.as_ref().map_or(0.0, |o| o.lift(pos));
    let ground = s.field.as_ref().map_or(0.0, |f| f.surface(s.to_planet(s.up())).height) + over(s.pos);
    s.clearance = s.pos.length() - s.radius - ground - GEAR_HEIGHT;

    // A new destination was chosen in the menu: climb out first.
    if autopilot.active && s.phase != Phase::TakingOff {
        s.phase = Phase::TakingOff;
        s.landed_at = None;
    }

    let key = |k: KeyCode| keyboard.just_pressed(k);
    let thrust = key(KeyCode::KeyW) || key(KeyCode::Space) || key(KeyCode::KeyO);
    match s.phase {
        Phase::Arriving if thrust || key(KeyCode::KeyS) || key(KeyCode::KeyX) => s.phase = Phase::Free,
        Phase::Landed if thrust => {
            s.phase = Phase::TakingOff;
            s.landed_at = None;
        }
        Phase::Landing { .. } | Phase::TakingOff
            if !autopilot.active && (key(KeyCode::KeyW) || key(KeyCode::KeyX) || key(KeyCode::Space)) =>
        {
            s.phase = Phase::Free;
        }
        Phase::Free if key(KeyCode::KeyO) => s.phase = Phase::TakingOff,
        _ => {}
    }
    if key(KeyCode::KeyL) && matches!(s.phase, Phase::Free | Phase::Arriving | Phase::TakingOff) && !autopilot.active {
        let (target, _) = choose_target(s);
        s.phase = Phase::Landing { target, refined: false };
        s.throttle = 0.0;
    }

    let up = s.up();
    let forward = ship.forward().as_vec3().as_dvec3();
    let flat = (forward - up * forward.dot(up)).normalize_or(up.any_orthonormal_vector());

    match s.phase {
        Phase::Arriving => {
            let gap = s.altitude() - s.radius * PARKING_RADII;
            let want = -up * gap.clamp(-s.radius, s.radius * 2.0) * 0.8;
            s.vel = s.vel.lerp(want, ease(5.0, dt));
            // Settle into a view with the planet filling the lower half.
            let gaze = attitude(-up * 0.8 + flat * 0.45, up);
            ship.rotation = ship.rotation.slerp(gaze, ease(1.0, dt) as f32);
            if gap.abs() < s.radius * 0.01 {
                s.phase = Phase::Free;
            }
        }
        Phase::Free => {
            let level = 1.0 - (s.altitude() / (s.radius * 0.25)).clamp(0.0, 1.0);
            steer(&keyboard, mouse_delta, dt, level, up, &mut ship, &mut flight);

            if keyboard.pressed(KeyCode::KeyW) {
                s.throttle += dt * 0.7;
            }
            if keyboard.pressed(KeyCode::KeyS) {
                s.throttle -= dt * 1.0;
            }
            if key(KeyCode::KeyX) || key(KeyCode::Backspace) {
                s.throttle = 0.0;
            }
            s.throttle = s.throttle.clamp(-0.25, 1.0);
            let boost = if keyboard.pressed(KeyCode::ShiftLeft) { 2.5 } else { 1.0 };
            let nose = ship.forward().as_vec3().as_dvec3();
            let mut want = nose * s.throttle * speed_limit(s.clearance.max(0.0)) * boost;
            // Sinking slows to nothing as the ground gets close.
            let sink = -want.dot(up);
            let allowed = ((s.clearance - 0.012) * 0.8).max(0.0);
            if sink > allowed {
                want += up * (sink - allowed);
            }
            s.vel = s.vel.lerp(want, ease(1.6, dt));
        }
        Phase::Landing { mut target, mut refined } => {
            let dir = s.to_planet(up);
            // Close in, pick a flat and dry patch of ground.
            let arc = dir.angle_between(target) * s.radius;
            if !refined
                && arc < 30.0
                && s.clearance < 25.0
                && let Some(f) = &s.field
            {
                let view = s.neighbour.map(|n| s.to_planet(n));
                target = f.flattest_with_view(target, if s.body.gas { 0.0 } else { 1.5 }, view);
                refined = true;
            }
            s.phase = Phase::Landing { target, refined };

            let goal = s.planet_to_world(target);
            let arc = up.angle_between(goal) * s.radius;
            let along = (goal - up * goal.dot(up)).normalize_or_zero();
            let floor = if s.body.gas { 6.0 } else { 0.0 };
            let height = (s.clearance - floor).max(0.0);
            // Follow a glide path: far out stay high, close in come down steeply.
            let path = arc * 0.32;
            let sink = if height > path {
                ((height - path) * 0.5).min(height * 0.32).max(if arc < 0.02 { 0.0035 } else { 0.0 })
            } else {
                -((path - height) * 0.2).min(height * 0.1)
            };
            let cruise = (arc * 0.34).min((height + 0.05) * 1.6);
            let want = along * cruise - up * sink;
            s.vel = s.vel.lerp(want, ease(2.2, dt));

            // Nose down on the way in, level for touchdown.
            let dive = (height / 12.0).clamp(0.0, 1.0) * 0.5 + (height / s.radius).clamp(0.0, 0.5);
            let heading = if arc > 0.05 && along != DVec3::ZERO { along } else { flat };
            let settle = ((height - 0.02) / 0.15).clamp(0.0, 1.0);
            let roof = s
                .field
                .as_ref()
                .filter(|_| settle < 1.0 && !s.body.gas)
                .map_or(up, |f| up.lerp(s.planet_to_world(f.normal(dir, 0.012)), 1.0 - settle));
            let level = heading - roof * heading.dot(roof);
            let gaze = attitude(level - up * dive, roof);
            ship.rotation = ship.rotation.slerp(gaze, ease(1.3, dt) as f32);

            if s.body.gas {
                if height < 0.4 && arc < 5.0 {
                    s.phase = Phase::Free;
                    s.throttle = 0.12;
                    s.landed_at = Some(Place { site: None });
                }
            } else if s.clearance < 0.0006 && arc < 0.05 && s.field.is_some() {
                s.vel = DVec3::ZERO;
                s.landed_at = Some(Place { site: nearest_site(s) });
                s.phase = Phase::Landed;
                s.look = Vec2::ZERO;
                s.admiring = s.neighbour.filter(|n| n.dot(up) > 0.03).map(|_| 0.0);
            }
        }
        Phase::Landed => {
            s.vel = DVec3::ZERO;
            s.pos = up * (s.radius + ground + GEAR_HEIGHT);
        }
        Phase::TakingOff => {
            let rise = (s.clearance * 0.42).clamp(0.012, s.radius * 0.8);
            let tilt = (s.clearance / 2.0).clamp(0.0, 1.0);
            let want = up * rise + flat * rise * 0.9 * tilt;
            s.vel = s.vel.lerp(want, ease(1.4, dt));
            let gaze = attitude(flat + up * 0.75 * tilt, up);
            ship.rotation = ship.rotation.slerp(gaze, ease(1.0, dt) as f32);
            if !autopilot.active && s.altitude() > s.radius * PARKING_RADII {
                s.phase = Phase::Free;
                s.throttle = 0.0;
            }
        }
    }

    let step = s.vel * dt;
    s.pos += step;

    // Never go below the ground, whatever happened above.
    if let Some(f) = &s.field {
        let d = s.pos.normalize();
        let floor = s.radius + f.surface(s.to_planet(d)).height + over(s.pos) + GEAR_HEIGHT;
        if s.pos.length() < floor {
            s.pos = d * floor;
            let into = s.vel.dot(d).min(0.0);
            s.vel -= d * into;
        }
    } else {
        // Hold off until the ground is known.
        let floor = s.radius * s.body.shape.max_element() * 1.02;
        if s.pos.length() < floor {
            s.pos = s.pos.normalize() * floor;
        }
    }

    // Air friction: strongest when fast in moderately thick air.
    let target = s.body.air.map_or(0.0, |a| {
        let density = (-s.altitude() / (a.rayleigh_height as f64 * 1.6)).exp();
        let v = s.vel.length();
        ((density * v * v * 0.02) as f32).clamp(0.0, 1.0)
    });
    // The craft slows below re-entry speed in the lowest air.
    let calm = if s.body.gas { 0.35 } else { 1.0 };
    let target = target * calm * ((s.altitude() - 18.0) / 25.0).clamp(0.0, 1.0) as f32;
    s.heating += (target - s.heating) * ease(2.0, dt) as f32;

    // Drive the existing thruster effects.
    flight.accel_active = matches!(s.phase, Phase::TakingOff | Phase::Landing { .. }) || s.throttle > 0.02;
    flight.land_active = false;
    flight.orbit_active = false;
    flight.decel_active = false;
    ship.translation = Vec3::ZERO;

    if let Ok(mut cam) = camera.single_mut() {
        follow(s, &time, mouse_delta, dt, &flight, ship.rotation, &mut cam);
    }
}

fn steer(
    keyboard: &ButtonInput<KeyCode>,
    mouse: Vec2,
    dt: f64,
    level: f64,
    up: DVec3,
    ship: &mut Transform,
    flight: &mut FlightState,
) {
    let axis = |a: &[KeyCode], b: &[KeyCode]| {
        (keyboard.any_pressed(a.iter().copied()) as i32 - keyboard.any_pressed(b.iter().copied()) as i32) as f32
    };
    let rate = 1.1 * dt as f32;
    let yaw = -mouse.x * 0.0014 + axis(&[KeyCode::KeyA, KeyCode::ArrowLeft], &[KeyCode::KeyD, KeyCode::ArrowRight]) * rate;
    // As with a control stick: up lowers the nose, down raises it.
    let pitch = -mouse.y * 0.0014 + axis(&[KeyCode::ArrowDown], &[KeyCode::ArrowUp]) * rate;
    let roll = axis(&[KeyCode::KeyQ], &[KeyCode::KeyE]) * rate;
    let k = ease(9.0, dt) as f32;
    let w = &mut flight.angular_velocity;
    *w = w.lerp(Vec3::new(yaw, pitch, roll), k);
    let w = *w;

    // Near the ground, turn around the local vertical and keep the horizon level.
    let vertical = up.as_vec3();
    let own = *ship.up();
    let yaw_axis = own.lerp(vertical, level as f32).normalize_or(own);
    ship.rotate(Quat::from_axis_angle(yaw_axis, w.x));
    ship.rotate_local_x(w.y);
    ship.rotate_local_z(w.z);
    if level > 0.0 {
        let mut f = ship.forward().as_vec3().as_dvec3();
        let steep = f.dot(up);
        if steep.abs() > 0.97 {
            f = (f - up * (steep - 0.97 * steep.signum())).normalize();
        }
        let flat = attitude(f, up);
        ship.rotation = ship.rotation.slerp(flat, (ease(2.0, dt) * level) as f32);
    }
    ship.rotation = ship.rotation.normalize();
}

/// Lowest the camera swings around the ship; looking further up tilts it instead.
const LOWEST: f32 = -0.12;

/// Where to look (as in `Surface::look`) to see the direction `d`, given in the ship's axes,
/// beside the ship rather than behind it.
fn look_towards(d: Vec3) -> Vec2 {
    let high = d.y.clamp(-1.0, 1.0).asin();
    Vec2::new((-d.x).atan2(-d.z) + 0.3, LOWEST - (high - 0.19).max(0.0))
}

fn follow(s: &mut Surface, time: &Time, mouse: Vec2, dt: f64, flight: &FlightState, ship: Quat, cam: &mut Transform) {
    let hands_off = !matches!(s.phase, Phase::Free);
    if hands_off {
        s.look -= mouse * 0.003;
        if s.phase != Phase::Landed || mouse != Vec2::ZERO {
            s.admiring = None;
        }
        if let (Some(t), Some(n)) = (s.admiring, s.neighbour) {
            let mut want = look_towards(ship.inverse() * n.as_vec3());
            // Hardly moving, so that it stays in view.
            want.x += 0.1 * (t * 0.15).sin();
            let turn = (want.x - s.look.x + PI).rem_euclid(TAU) - PI;
            s.look += Vec2::new(turn, want.y - s.look.y) * ease(0.9, dt) as f32;
            s.admiring = Some(t + dt as f32);
        } else if s.phase == Phase::Landed && mouse == Vec2::ZERO {
            // A slow look around the landing site.
            s.look.x += 0.05 * dt as f32;
        }
        // On the ground there is time to look up at the sky.
        let least = if s.phase == Phase::Landed { -1.5 } else { LOWEST };
        s.look.y = s.look.y.clamp(least, 1.2);
    } else {
        s.look *= 1.0 - ease(3.0, dt) as f32;
    }
    let w = flight.angular_velocity;
    let distance = if s.phase == Phase::Landed { 5.2 } else { 4.4 };
    let orbit = Quat::from_rotation_y(s.look.x) * Quat::from_rotation_x(-s.look.y.max(LOWEST));
    let raise = Quat::from_rotation_x((LOWEST - s.look.y).max(0.0));
    let base = Vec3::new(0.0, 1.0, distance);
    let mut pos = orbit * base + Vec3::new(-w.x * 3.0, w.y * 2.0, 0.0);
    let bank = Quat::from_euler(EulerRot::YXZ, -w.x * 1.5, 0.0, -w.x * 4.0);
    let mut rot = Transform::from_translation(pos).looking_at(Vec3::new(0.0, 0.4, 0.0), Vec3::Y).rotation * raise * bank;

    if s.heating > 0.01 {
        let t = time.elapsed_secs() * 50.0;
        let a = s.heating * 0.03;
        pos += Vec3::new((t * 1.3).sin(), (t * 1.7).cos(), (t * 0.9).sin()) * a;
        rot *= Quat::from_rotation_z((t * 1.1).sin() * a * 0.15);
    }
    let k = ease(6.0, dt) as f32;
    cam.translation = cam.translation.lerp(pos, k);
    cam.rotation = cam.rotation.slerp(rot, k);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::AutoPilotState;
    use crate::surface::bodies::find;
    use crate::surface::height::HeightField;
    use std::sync::Arc;
    use std::time::Duration;

    fn world(name: &str, radius: f64, altitude: f64) -> App {
        let mut app = App::new();
        let body = find(name).unwrap();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<MouseMotion>()
            .init_resource::<AutopilotMenuState>()
            .init_resource::<AutoPilotState>()
            .init_resource::<FlightState>();
        let entity = app.world_mut().spawn_empty().id();
        app.world_mut().spawn((Ship, Transform::default()));
        app.insert_resource(Surface {
            body,
            entity,
            radius,
            pos: DVec3::new(0.3, 0.4, 0.8).normalize() * (radius + altitude),
            vel: DVec3::ZERO,
            rotation: DQuat::from_rotation_y(0.7),
            to_sun: Vec3::X,
            phase: Phase::Free,
            field: Some(Arc::new(HeightField::new(body, radius, None))),
            clearance: altitude,
            throttle: 0.0,
            look: Vec2::ZERO,
            heating: 0.0,
            landed_at: None,
            neighbour: None,
            admiring: None,
            load: None,
        });
        app.add_systems(Update, surface_flight_system);
        app
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        step(app);
        let mut k = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        k.release(key);
        k.clear();
    }

    fn step(app: &mut App) {
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(16));
        app.update();
    }

    /// Runs until `done`, returning the seconds of flight it took.
    fn fly(app: &mut App, limit: f64, done: impl Fn(&Surface) -> bool) -> f64 {
        let mut t = 0.0;
        while !done(app.world().resource::<Surface>()) {
            step(app);
            t += 0.016;
            assert!(t < limit, "still {:?} after {t:.0} s, {:.4} km up", app.world().resource::<Surface>().phase, app.world().resource::<Surface>().clearance);
        }
        t
    }

    #[test]
    fn one_key_lands_from_orbit_and_another_returns() {
        for (name, radius) in [
            ("Moon", 1737.4), ("Mars", 3389.5), ("Earth", 6371.0), ("Ceres", 473.0), ("Haumea", 1050.0), ("Pluto", 1188.3),
            ("Europa", 1560.8), ("Io", 1821.6), ("Charon", 606.0), ("Makemake", 715.0), ("Eris", 1163.0),
        ] {
            let mut app = world(name, radius, radius * 0.9);
            press(&mut app, KeyCode::KeyL);
            let down = fly(&mut app, 150.0, |s| s.phase == Phase::Landed);
            assert!(down > 20.0, "{name}: landing in {down:.0} s is too abrupt");
            let s = app.world().resource::<Surface>();
            assert!(s.clearance.abs() < 0.001 && s.landed_at.is_some());
            assert!(s.sun_height() > 0.1, "{name}: landed in the dark");
            press(&mut app, KeyCode::Space);
            fly(&mut app, 120.0, |s| s.altitude() > radius * 0.85);
        }
    }

    /// The Moon as it is in the game: the Earth over longitude 0, the sun 98 degrees further east.
    fn moon(map: Option<crate::surface::height::HeightMap>, start: DVec3) -> App {
        let mut app = world("Moon", 1737.4, 1500.0);
        let mut s = app.world_mut().resource_mut::<Surface>();
        s.field = Some(Arc::new(HeightField::new(s.body, 1737.4, map)));
        s.neighbour = Some(s.planet_to_world(direction(0.0, 0.0)));
        s.to_sun = s.planet_to_world(direction(0.0, 98.0)).as_vec3();
        s.pos = start * 3200.0;
        app
    }

    #[test]
    fn the_earth_is_in_view_after_landing_on_the_moon() {
        let map = || crate::surface::load::load_maps(find("Moon").unwrap()).height;
        for start in [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z] {
            let mut app = moon(map(), start);
            let camera = app.world_mut().spawn((PilotCamera, Transform::default())).id();
            press(&mut app, KeyCode::KeyL);
            fly(&mut app, 200.0, |s| s.phase == Phase::Landed);
            for _ in 0..600 {
                step(&mut app);
            }
            let ship = *app.world_mut().query_filtered::<&Transform, With<Ship>>().single(app.world()).unwrap();
            let cam = *app.world().get::<Transform>(camera).unwrap();
            let s = app.world().resource::<Surface>();
            let earth = s.neighbour.unwrap();
            assert!(s.sun_height() > 0.2, "from {start}: landed in the dark");
            // Within the 45 degree high picture, above the ship.
            let d = (ship.rotation * cam.rotation).inverse() * earth.as_vec3();
            let (x, y) = ((d.x / -d.z).atan().to_degrees(), (d.y / -d.z).atan().to_degrees());
            assert!(d.z < 0.0 && x.abs() < 30.0 && (2.0..20.0).contains(&y), "from {start}: Earth at {x:.0}, {y:.0} degrees");
            // No mountain in the way.
            let field = s.field.as_ref().unwrap();
            for i in 1..3000 {
                let p = s.to_planet(s.pos + earth * (i as f64 * 0.1));
                let ground = s.radius + field.sample(p.normalize(), 0.05).height;
                assert!(p.length() > ground, "from {start}: hidden by ground {} km away", i as f64 * 0.1);
            }
        }
    }

    #[test]
    fn arrow_up_lowers_the_nose() {
        for (key, sign) in [(KeyCode::ArrowUp, -1.0), (KeyCode::ArrowDown, 1.0)] {
            let mut app = world("Moon", 1737.4, 900.0);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            for _ in 0..20 {
                step(&mut app);
            }
            let ship = *app.world_mut().query_filtered::<&Transform, With<Ship>>().single(app.world()).unwrap();
            assert!(ship.forward().y * sign > 0.01, "{key:?}: {}", ship.forward().y);
        }
    }

    #[test]
    fn full_throttle_into_the_ground_is_survivable() {
        let mut app = world("Moon", 1737.4, 40.0);
        let up = app.world().resource::<Surface>().up();
        let mut q = app.world_mut().query_filtered::<&mut Transform, With<Ship>>();
        q.single_mut(app.world_mut()).unwrap().rotation = attitude(-up, DVec3::X);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        for _ in 0..4000 {
            step(&mut app);
            assert!(app.world().resource::<Surface>().clearance > -0.001);
        }
    }

    #[test]
    fn gas_giants_have_nowhere_to_land() {
        let mut app = world("Jupiter", 69911.0, 40000.0);
        press(&mut app, KeyCode::KeyL);
        fly(&mut app, 150.0, |s| s.landed_at.is_some());
        let s = app.world().resource::<Surface>();
        assert_eq!(s.phase, Phase::Free);
        assert!(s.clearance > 1.0);
    }

    #[test]
    fn position_keeps_centimetre_steps_at_neptunes_distance() {
        let mut app = world("Pluto", 1188.3, 50.0);
        let before = app.world().resource::<Surface>().pos;
        app.world_mut().resource_mut::<Surface>().pos += DVec3::X * 1e-5;
        assert!((app.world().resource::<Surface>().pos - before).length() > 0.9e-5);
    }
}
