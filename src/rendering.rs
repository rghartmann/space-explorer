use bevy::light::NotShadowCaster;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::transform::TransformSystems;

use crate::components::{
    Asteroid, Moon, PilotCamera, Planet, PlanetAreaLight, Ship, SkyboxSphere, SpaceDust, Starfield,
    Sun, SunAnimation, SunDirectionalLight,
};
use crate::resources::{AppState, FlightState};
use crate::surface::{Surface, UNITS_PER_KM};

type NonRenderObjectFilter = (
    Without<Ship>,
    Without<PilotCamera>,
    Without<PlanetAreaLight>,
);
type AreaLightFilter = (Without<Planet>, Without<PlanetAreaLight>);
type SunLightFilter = (
    With<SunDirectionalLight>,
    Without<Ship>,
    Without<PilotCamera>,
);

type SunRenderQueryFilter = (
    With<Sun>,
    Without<Planet>,
    Without<Moon>,
    Without<Asteroid>,
    Without<SpaceDust>,
    Without<Starfield>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type PlanetRenderQueryFilter = (
    With<Planet>,
    Without<Sun>,
    Without<Moon>,
    Without<Asteroid>,
    Without<SpaceDust>,
    Without<Starfield>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type MoonRenderQueryFilter = (
    With<Moon>,
    Without<Sun>,
    Without<Planet>,
    Without<Asteroid>,
    Without<SpaceDust>,
    Without<Starfield>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type AsteroidRenderQueryFilter = (
    With<Asteroid>,
    Without<Sun>,
    Without<Planet>,
    Without<Moon>,
    Without<SpaceDust>,
    Without<Starfield>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type DustRenderQueryFilter = (
    With<SpaceDust>,
    Without<Sun>,
    Without<Planet>,
    Without<Moon>,
    Without<Asteroid>,
    Without<Starfield>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type StarRenderQueryFilter = (
    With<Starfield>,
    Without<Sun>,
    Without<Planet>,
    Without<Moon>,
    Without<Asteroid>,
    Without<SpaceDust>,
    Without<SkyboxSphere>,
    NonRenderObjectFilter,
);
type SkyboxRenderQueryFilter = (
    With<SkyboxSphere>,
    Without<Sun>,
    Without<Planet>,
    Without<Moon>,
    Without<Asteroid>,
    Without<SpaceDust>,
    Without<Starfield>,
    NonRenderObjectFilter,
);

pub struct RenderingPlugin;

impl Plugin for RenderingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (animate_sun_surface_system, backdrop_casts_no_shadows).run_if(in_state(AppState::InGame)),
        )
        .add_systems(
            PostUpdate,
            (
                logarithmic_distance_render_system.before(TransformSystems::Propagate),
                update_directional_sunlight_system.before(TransformSystems::Propagate),
                update_planet_area_lights_system.before(TransformSystems::Propagate),
            )
                .run_if(in_state(AppState::InGame)),
        );
    }
}

type NewBackdrop = Or<(
    Added<Sun>,
    Added<Planet>,
    Added<Moon>,
    Added<Asteroid>,
    Added<SpaceDust>,
    Added<Starfield>,
    Added<SkyboxSphere>,
)>;

/// Distant bodies are drawn closer than they are, so their shadows would be wrong
/// (the sky sphere would shade everything).
fn backdrop_casts_no_shadows(
    mut commands: Commands,
    bodies: Query<(Entity, Option<&Children>), NewBackdrop>,
) {
    for (e, children) in &bodies {
        commands.entity(e).insert(NotShadowCaster);
        for c in children.into_iter().flatten() {
            commands.entity(*c).insert(NotShadowCaster);
        }
    }
}

fn compute_logarithmic_transform(
    world_pos: DVec3,
    cam_pos: DVec3,
    radius: f32,
    min_scale_factor: f32,
) -> (Vec3, Vec3, Visibility) {
    let vec_to = (world_pos - cam_pos).as_vec3();
    let d_real = vec_to.length();

    if d_real < 0.1 {
        return (Vec3::ZERO, Vec3::ONE, Visibility::Inherited);
    }

    let dir = vec_to / d_real;
    let k = 0.0000003;
    let scale_const = 30000.0;
    let transition_dist = 100000.0;

    let blend = (d_real / transition_dist).clamp(0.0, 1.0);
    let blend_smooth = blend * blend * (3.0 - 2.0 * blend);

    let d_log = scale_const * (1.0 + k * d_real).ln();
    let d_vis = d_real * (1.0 - blend_smooth) + d_log * blend_smooth;

    let scale_log = (d_vis / d_real).clamp(0.001, 1.0);
    let min_scale = (min_scale_factor * d_vis) / radius.max(0.1);
    let final_scale_log = scale_log.max(min_scale);

    let final_scale = (1.0 - blend_smooth) + final_scale_log * blend_smooth;

    (dir * d_vis, Vec3::splat(final_scale), Visibility::Inherited)
}

/// Near a world, everything else is redrawn further out at the same apparent size,
/// so that the true-scale planet correctly passes in front of it.
fn backdrop_factor(real_km: f32, drawn: f32) -> f32 {
    const NEAR_KM: f32 = 1_000_000.0;
    let km = if real_km < NEAR_KM { real_km } else { NEAR_KM + drawn * 10.0 };
    km * UNITS_PER_KM as f32 / drawn.max(1e-3)
}

#[allow(clippy::too_many_arguments)]
pub fn logarithmic_distance_render_system(
    flight_state: Res<FlightState>,
    ship_query: Query<&Transform, With<Ship>>,
    camera_query: Query<&Transform, (With<PilotCamera>, Without<Ship>)>,
    surface: Option<Res<Surface>>,
    mut sun_query: Query<(&Sun, &mut Transform, &mut Visibility), SunRenderQueryFilter>,
    mut planet_query: Query<(&Planet, &mut Transform, &mut Visibility), PlanetRenderQueryFilter>,
    mut moon_query: Query<(&Moon, &mut Transform, &mut Visibility), MoonRenderQueryFilter>,
    mut asteroid_query: Query<
        (&Asteroid, &mut Transform, &mut Visibility),
        AsteroidRenderQueryFilter,
    >,
    mut dust_query: Query<(&SpaceDust, &mut Transform, &mut Visibility), DustRenderQueryFilter>,
    mut star_query: Query<(&Starfield, &mut Transform, &mut Visibility), StarRenderQueryFilter>,
    mut skybox_query: Query<&mut Transform, SkyboxRenderQueryFilter>,
) {
    let Ok(ship_transform) = ship_query.single() else {
        return;
    };
    let Ok(cam_transform) = camera_query.single() else {
        return;
    };

    let cam_pos = flight_state.world_pos + (ship_transform.rotation * cam_transform.translation).as_dvec3();

    let near_world = surface.is_some();
    let place = |world_pos: DVec3, radius: f32, min_scale: f32| {
        let (pos, scale, vis) = compute_logarithmic_transform(world_pos, cam_pos, radius, min_scale);
        let f = if near_world { backdrop_factor(world_pos.distance(cam_pos) as f32, pos.length()) } else { 1.0 };
        (pos * f, scale * f, vis)
    };

    // Render Sun
    for (sun, mut transform, mut vis) in &mut sun_query {
        let (pos, scale, v) = place(DVec3::ZERO, sun.radius, 0.035);
        transform.set_if_neq(Transform { translation: pos, scale, ..*transform });
        vis.set_if_neq(v);
    }

    // Render Planets
    for (planet, mut transform, mut vis) in &mut planet_query {
        if surface.as_ref().is_some_and(|s| s.body.name == planet.name) {
            continue; // placed precisely by the surface system
        }
        let (pos, scale, v) = place(planet.world_pos, planet.radius, 0.015);
        let shape = crate::surface::bodies::find(planet.name).map_or(Vec3::ONE, |b| b.shape.as_vec3());
        let scale = scale * shape;
        transform.set_if_neq(Transform { translation: pos, scale, ..*transform });
        vis.set_if_neq(v);
    }

    // Render Moons
    for (moon, mut transform, mut vis) in &mut moon_query {
        if surface.as_ref().is_some_and(|s| s.body.name == moon.name) {
            continue;
        }
        let (pos, scale, v) = place(moon.world_pos, moon.radius, 0.012);
        transform.set_if_neq(Transform { translation: pos, scale, ..*transform });
        vis.set_if_neq(v);
    }

    // Render Asteroids
    for (asteroid, mut transform, mut vis) in &mut asteroid_query {
        let d_real = asteroid.world_pos.distance(cam_pos);
        if !(1.2..=150_000.0).contains(&d_real) {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        }
        let (pos, scale, v) = place(asteroid.world_pos, asteroid.radius.max(0.5), 0.008);
        transform.set_if_neq(Transform { translation: pos, scale, ..*transform });
        vis.set_if_neq(v);
    }

    // Render Space Dust Clouds
    for (dust, mut transform, mut vis) in &mut dust_query {
        let d_real = dust.world_pos.distance(cam_pos);
        if !(1.2..=300_000.0).contains(&d_real) {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        }
        let (pos, _, v) = place(dust.world_pos, 1.0, 0.001);
        let grow = if near_world { UNITS_PER_KM as f32 } else { 1.0 };
        let scale = Vec3::splat(dust.size_scale * grow);
        transform.set_if_neq(Transform { translation: pos, scale, ..*transform });
        vis.set_if_neq(v);
    }

    // Near a world the sky moves outwards so that it stays behind everything.
    let sky = if near_world { 2000.0 } else { 1.0 };

    // Render SkyboxSphere (Fixed 360-degree Space Spheremap around camera)
    for mut transform in &mut skybox_query {
        let scale = Vec3::new(-1.0, 1.0, 1.0) * sky;
        transform.set_if_neq(Transform { translation: Vec3::ZERO, scale, ..*transform });
    }

    // Render Starfield (Fixed 2D Billboard Point Skybox around camera)
    for (star, mut transform, mut vis) in &mut star_query {
        // There are thousands of these and they hardly ever change. Writing the same value
        // again would still make the engine process every one of them each frame.
        vis.set_if_neq(Visibility::Inherited);
        let translation = star.direction * (800_000.0 * sky);
        let scale = Vec3::splat(star.size_scale * sky);
        transform.set_if_neq(Transform { translation, scale, ..*transform });
    }
}

pub fn update_planet_area_lights_system(
    mut area_light_query: Query<(&PlanetAreaLight, &ChildOf, &mut PointLight, &mut Transform)>,
    planet_query: Query<(&Planet, &Transform), Without<PlanetAreaLight>>,
    moon_query: Query<(&Moon, &Transform), AreaLightFilter>,
) {
    for (area_light, child_of, mut light, mut transform) in &mut area_light_query {
        let parent_entity = child_of.parent();
        let (world_pos, planet_radius, parent_rot) =
            if let Ok((planet, p_trans)) = planet_query.get(parent_entity) {
                (planet.world_pos.as_vec3(), planet.radius, p_trans.rotation)
            } else if let Ok((moon, m_trans)) = moon_query.get(parent_entity) {
                (moon.world_pos.as_vec3(), moon.radius, m_trans.rotation)
            } else {
                (
                    area_light.destination_world_pos,
                    area_light.planet_radius,
                    Quat::IDENTITY,
                )
            };

        let sun_dir_world = -world_pos.normalize_or_zero();
        if sun_dir_world == Vec3::ZERO {
            continue;
        }

        let local_sun_dir = parent_rot.inverse() * sun_dir_world;

        // Position light on night-side opposite to sun to act as subtle starlight/space bounce fill
        transform.translation = -local_sun_dir * (planet_radius * 2.5);

        light.radius = planet_radius * 1.2;
        light.range = planet_radius * 4.0;
        light.intensity = planet_radius * 0.08;
        light.color = Color::srgb(0.06, 0.08, 0.12);
    }
}

pub fn update_directional_sunlight_system(
    flight_state: Res<FlightState>,
    ship_query: Query<&Transform, With<Ship>>,
    mut sun_light_query: Query<&mut Transform, SunLightFilter>,
) {
    let Ok(ship_transform) = ship_query.single() else {
        return;
    };
    let cam_pos = flight_state.world_pos + (ship_transform.rotation * Vec3::new(0.0, 1.2, 4.0)).as_dvec3();

    let dir_from_sun = cam_pos.normalize_or_zero().as_vec3();
    if dir_from_sun != Vec3::ZERO {
        for mut light_transform in &mut sun_light_query {
            *light_transform = Transform::IDENTITY.looking_at(dir_from_sun, Vec3::Y);
        }
    }
}

pub fn animate_sun_surface_system(
    time: Res<Time>,
    mut sun_query: Query<(
        &Sun,
        &mut SunAnimation,
        &mut Transform,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let delta = time.delta();
    let delta_secs = time.delta_secs();

    for (_sun, mut anim, mut transform, mat_handle) in &mut sun_query {
        // Slow natural spherical rotation of the Sun along Y-axis
        transform.rotate_y(0.00525 * delta_secs);

        anim.frame_timer.tick(delta);
        anim.pulse_timer += delta_secs;

        if let Some(mut mat) = materials.get_mut(mat_handle)
            && anim.frame_timer.just_finished()
            && !anim.frame_handles.is_empty()
        {
            anim.current_frame = (anim.current_frame + 1) % anim.frame_handles.len();
            let next_tex = anim.frame_handles[anim.current_frame].clone();
            mat.base_color_texture = Some(next_tex.clone());
            mat.emissive_texture = Some(next_tex);

            // Gentle solar flare emissive pulsation (updated at frame change rate to avoid per-frame GPU re-uploads)
            let pulse = (anim.pulse_timer * 0.5).sin() * 1.5;
            mat.emissive = LinearRgba::new(35.0 + pulse, 25.0 + pulse * 0.7, 6.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sunlight_direction_vector_points_outward_from_sun() {
        let ship_world_pos = Vec3::new(1_000_000.0, 0.0, 0.0);
        let dir_from_sun = ship_world_pos.normalize_or_zero();
        assert_eq!(dir_from_sun, Vec3::new(1.0, 0.0, 0.0));

        let light_transform = Transform::IDENTITY.looking_at(dir_from_sun, Vec3::Y);
        let forward_dir = *light_transform.forward();
        assert!((forward_dir - dir_from_sun).length() < 1e-4);
    }

    #[test]
    fn test_planet_night_side_fill_light_positioning() {
        let world_pos = Vec3::new(149_597_870.0, 0.0, 0.0);
        let radius = 6371.0;
        let sun_dir_world = -world_pos.normalize_or_zero(); // (-1.0, 0.0, 0.0)
        let local_sun_dir = sun_dir_world; // Assuming identity rotation

        let fill_light_pos = -local_sun_dir * (radius * 2.5); // Points to (+1.0, 0.0, 0.0) * radius * 2.5
        assert_eq!(fill_light_pos, Vec3::new(radius * 2.5, 0.0, 0.0));

        let intensity = radius * 0.08;
        assert!(
            intensity > 0.0,
            "Fill light intensity must be subtle and active for night side rendering"
        );
    }

    #[derive(Resource, Default)]
    struct Changes(usize, usize);

    fn count(
        mut n: ResMut<Changes>,
        moved: Query<(), Changed<Transform>>,
        shown: Query<(), Changed<Visibility>>,
    ) {
        *n = Changes(moved.iter().count(), shown.iter().count());
    }

    #[test]
    fn a_sky_that_stands_still_costs_nothing() {
        let mut app = App::new();
        app.init_resource::<FlightState>().init_resource::<Changes>();
        let place = || (Transform::default(), Visibility::default());
        app.world_mut().spawn((Ship, Transform::default()));
        app.world_mut().spawn((PilotCamera, Transform::default()));
        for i in 0..50 {
            let direction = Vec3::new(1.0, i as f32, 2.0).normalize();
            app.world_mut().spawn((Starfield { direction, size_scale: 1.0 }, place()));
            let world_pos = direction.as_dvec3() * 50_000.0;
            app.world_mut().spawn((SpaceDust { world_pos, size_scale: 1.0 }, place()));
            app.world_mut().spawn((SpaceDust { world_pos: world_pos * 1e5, size_scale: 1.0 }, place()));
        }
        app.world_mut().spawn((SkyboxSphere, Transform::default()));
        app.add_systems(Update, (logarithmic_distance_render_system, count).chain());
        app.update();
        assert!(app.world().resource::<Changes>().0 > 100, "everything is placed at first");
        app.update();
        let n = app.world().resource::<Changes>();
        assert_eq!((n.0, n.1), (0, 0), "objects rewritten although nothing moved");
        // It must still follow the ship.
        app.world_mut().resource_mut::<FlightState>().world_pos.x += 1000.0;
        app.update();
        assert_eq!(app.world().resource::<Changes>().0, 50, "only the nearby dust moves");
    }
}
