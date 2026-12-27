use bevy::ecs::message::MessageWriter;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::transform::TransformSystems;

use crate::components::AU;
use crate::components::{
    AutoPilotHudText, AutopilotWarningBanner, CelestialDestinationType, CelestialLabel, Moon,
    PilotCamera, Planet, Sun,
};
use crate::flight::SPEED_OF_LIGHT;
use crate::resources::{AppState, AutoPilotState, AutopilotMenuState, FlightState};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (update_hud_system, exit_on_esc)
                .run_if(in_state(AppState::InGame).or_else(in_state(AppState::MainMenu))),
        )
        .add_systems(
            PostUpdate,
            update_celestial_labels_system
                .after(TransformSystems::Propagate)
                .run_if(in_state(AppState::InGame)),
        );
    }
}

pub fn format_dual_space_distance(dist_km: f32) -> String {
    let au = dist_km / AU;
    if dist_km >= AU * 0.1 {
        format!("{:.2} AU ({:.1}M km)", au, dist_km / 1_000_000.0)
    } else if dist_km >= 1_000_000.0 {
        format!("{:.3} AU ({:.2}M km)", au, dist_km / 1_000_000.0)
    } else if dist_km >= 10_000.0 {
        format!("{:.4} AU ({:.0} km)", au, dist_km)
    } else {
        format!("{:.5} AU ({:.0} km)", au, dist_km)
    }
}

pub fn format_dual_space_distance_compact(dist_km: f32) -> String {
    let au = dist_km / AU;
    if dist_km >= AU * 0.05 {
        format!("{:.2}AU ({:.0}M km)", au, dist_km / 1_000_000.0)
    } else if dist_km >= 100_000.0 {
        format!("{:.3}AU ({:.0}k km)", au, dist_km / 1_000.0)
    } else {
        format!("{:.4}AU ({:.0} km)", au, dist_km)
    }
}

/// Asks before quitting, so that a stray key press does not end the trip.
#[derive(Component)]
struct QuitQuestion;

#[allow(clippy::too_many_arguments)]
fn exit_on_esc(
    mut commands: Commands,
    time: Res<Time<Real>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    menu: Option<Res<AutopilotMenuState>>,
    mut menu_was_open: Local<bool>,
    mut asked: Local<Option<f32>>,
    mut app_exit: MessageWriter<AppExit>,
    question: Query<Entity, With<QuitQuestion>>,
) {
    // The same key closes the navigation menu.
    let in_menu = std::mem::replace(&mut *menu_was_open, menu.is_some_and(|m| m.visible));
    let now = time.elapsed_secs();
    if keyboard.just_pressed(KeyCode::Escape) && !in_menu {
        if asked.is_some() {
            app_exit.write(AppExit::Success);
            return;
        }
        *asked = Some(now + 4.0);
        commands.spawn((
            QuitQuestion,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(42.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            GlobalZIndex(90),
            children![(
                Text::new("Leave the game? Press Esc again."),
                TextFont { font_size: 28.0.into(), ..default() },
                Node { padding: UiRect::axes(Val::Px(30.0), Val::Px(16.0)), ..default() },
                BackgroundColor(Color::srgba(0.02, 0.04, 0.09, 0.9)),
            )],
        ));
    } else if asked.is_some_and(|until| now > until) {
        *asked = None;
        for e in &question {
            commands.entity(e).despawn();
        }
    }
}

/// Laying out text is slow, so only do it when the words change.
fn show(text: &mut Mut<Text>, new: String) {
    if text.0 != new {
        text.0 = new;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_hud_system(
    autopilot: Res<AutoPilotState>,
    flight_state: Res<FlightState>,
    sun_query: Query<&Sun>,
    planet_query: Query<&Planet>,
    moon_query: Query<&Moon>,
    surface: Option<Res<crate::surface::Surface>>,
    mut text_query: Query<&mut Text, With<AutoPilotHudText>>,
    mut banner_query: Query<
        (&mut Visibility, &Children),
        (With<AutopilotWarningBanner>, Without<AutoPilotHudText>),
    >,
    mut banner_text_query: Query<&mut Text, Without<AutoPilotHudText>>,
) {
    let speed = flight_state.velocity.length();
    let speed_of_light = SPEED_OF_LIGHT;

    for (mut vis, children) in &mut banner_query {
        if surface.is_some() {
            // The surface HUD has its own hints.
            vis.set_if_neq(Visibility::Hidden);
        } else if autopilot.active {
            vis.set_if_neq(Visibility::Inherited);

            let mut child_idx = 0;
            for child in children.iter() {
                if let Ok(mut text) = banner_text_query.get_mut(child) {
                    if child_idx == 0 {
                        show(&mut text, format!("Flying to {}", autopilot.destination_name));
                    } else if child_idx == 1 {
                        show(&mut text, "Press [SPACE] to stop".to_string());
                    }
                    child_idx += 1;
                }
            }
        } else {
            vis.set_if_neq(Visibility::Hidden);
        }
    }

    let speed_str = if speed > speed_of_light {
        format!("{:.0} times the speed of light", speed / speed_of_light)
    } else {
        format!("{speed:.0} km every second")
    };

    let thrust_str = if flight_state.land_active {
        "Pulling towards the nearest world"
    } else if flight_state.orbit_active {
        "Moving away"
    } else if flight_state.accel_active {
        "Speeding up"
    } else if flight_state.decel_active {
        "Slowing down"
    } else {
        "Engines off"
    };

    for mut text in &mut text_query {
        if let Some(ref s) = surface {
            let new = if autopilot.active {
                format!("Leaving {} for {}", s.body.name, autopilot.destination_name)
            } else {
                format!("{}     [M] Choose another world", s.body.name)
            };
            show(&mut text, new);
        } else if autopilot.active {
            if let Some(destination_idx) = autopilot.destination_index {
                let mut dist_str = String::from("CALCULATING...");
                let mut dest_world_pos = None;

                if let Some((pos, _)) = crate::flight::get_celestial_target_info(
                    destination_idx,
                    autopilot.destination_name,
                    &sun_query,
                    &planet_query,
                    &moon_query,
                ) {
                    dest_world_pos = Some(pos);
                }

                let dist_km =
                    dest_world_pos.map(|dest_pos| flight_state.world_pos.distance(dest_pos) as f32);
                if let Some(dist) = dist_km {
                    dist_str = format_dual_space_distance(dist);
                }

                let eta_str = if let Some(dist_km) = dist_km {
                    if speed < 0.1 {
                        "N/A".to_string()
                    } else {
                        let eta_secs = dist_km / speed;
                        if !eta_secs.is_finite() {
                            "N/A".to_string()
                        } else if eta_secs < 60.0 {
                            format!("{:.0}s", eta_secs)
                        } else if eta_secs < 3600.0 {
                            format!("{}m {:.0}s", (eta_secs / 60.0) as u32, eta_secs % 60.0)
                        } else if eta_secs < 86400.0 {
                            format!(
                                "{}h {}m",
                                (eta_secs / 3600.0) as u32,
                                ((eta_secs % 3600.0) / 60.0) as u32
                            )
                        } else if eta_secs < 86400.0 * 999.0 {
                            format!(
                                "{}d {}h",
                                (eta_secs / 86400.0) as u32,
                                ((eta_secs % 86400.0) / 3600.0) as u32
                            )
                        } else {
                            ">999d".to_string()
                        }
                    }
                } else {
                    "N/A".to_string()
                };

                let detour = if autopilot.current_waypoint.is_some() { "     Taking a detour around an obstacle" } else { "" };
                show(&mut text, format!("{dist_str} to go     Speed: {speed_str}     Arriving in {eta_str}{detour}"));
            }
        } else {
            show(&mut text, format!("Speed: {speed_str}     {thrust_str}"));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update_celestial_labels_system(
    flight_state: Res<FlightState>,
    camera_query: Query<(&Camera, &GlobalTransform), With<PilotCamera>>,
    sun_query: Query<(&Sun, &Transform)>,
    planet_query: Query<(&Planet, &Transform)>,
    moon_query: Query<(&Moon, &Transform)>,
    mut label_query: Query<(
        Entity,
        &CelestialLabel,
        &mut Node,
        &mut Visibility,
        &Children,
    )>,
    mut text_query: Query<&mut Text>,
    window_query: Query<&Window>,
    surface: Option<Res<crate::surface::Surface>>,
) {
    let Ok((camera, cam_global_transform)) = camera_query.single() else {
        return;
    };
    let Ok(window) = window_query.single() else {
        return;
    };

    let win_w = window.width();
    let win_h = window.height();

    struct VisibleLabelData {
        entity: Entity,
        viewport_pos: Vec2,
        real_dist: f32,
        label_width: f32,
        label_height: f32,
    }

    let mut visible_labels: Vec<VisibleLabelData> = Vec::with_capacity(20);

    // 1. Project celestial body 3D positions to 2D viewport coordinates and update text
    for (entity, label, _node, _vis, children) in &label_query {
        // Close to a world, name tags would clutter the view.
        if let Some(s) = &surface
            && (label.name == s.body.name || s.altitude() < s.radius * 0.15)
        {
            continue;
        }
        let (body_world_pos, rendered_transform_pos) = match label.destination_type {
            CelestialDestinationType::Sun => {
                let Ok((_sun, transform)) = sun_query.single() else {
                    continue;
                };
                (DVec3::ZERO, transform.translation)
            }
            CelestialDestinationType::Planet(idx) => {
                let mut found = None;
                for (planet, transform) in &planet_query {
                    if planet.index == idx {
                        found = Some((planet.world_pos, transform.translation));
                        break;
                    }
                }
                let Some(data) = found else {
                    continue;
                };
                data
            }
            CelestialDestinationType::Moon(mname) => {
                let mut found = None;
                for (moon, transform) in &moon_query {
                    if moon.name == mname {
                        found = Some((moon.world_pos, transform.translation));
                        break;
                    }
                }
                let Some(data) = found else {
                    continue;
                };
                data
            }
        };

        let real_dist = flight_state.world_pos.distance(body_world_pos) as f32;

        // Skip bodies hidden behind the world we are visiting.
        if let Some(s) = &surface {
            let to = (body_world_pos - flight_state.world_pos).normalize_or_zero();
            let closest = -s.pos.dot(to);
            if closest > 0.0 && (s.pos + to * closest).length() < s.radius * 1.02 {
                continue;
            }
        }

        if let Ok(viewport_pos) =
            camera.world_to_viewport(cam_global_transform, rendered_transform_pos)
        {
            let margin = 20.0;
            if viewport_pos.x >= margin
                && viewport_pos.y >= margin
                && viewport_pos.x <= win_w - margin
                && viewport_pos.y <= win_h - margin
            {
                let dist_str = format_dual_space_distance_compact(real_dist);

                let text_content = format!(
                    "{}{} {}",
                    label.key_prefix,
                    label.name.to_uppercase(),
                    dist_str
                );

                for child in children.iter() {
                    if let Ok(mut text) = text_query.get_mut(child) {
                        show(&mut text, text_content.clone());
                    }
                }

                let label_width = (text_content.len() as f32 * 6.8 + 14.0).clamp(110.0, 260.0);
                let label_height = 20.0;

                visible_labels.push(VisibleLabelData {
                    entity,
                    viewport_pos,
                    real_dist,
                    label_width,
                    label_height,
                });
            }
        }
    }

    // 2. Sort visible labels by distance (closer bodies get priority default placement)
    visible_labels.sort_by(|a, b| {
        a.real_dist
            .partial_cmp(&b.real_dist)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // 3. Prevent overlaps using AABB collision avoidance
    struct LabelRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    }

    impl LabelRect {
        fn intersects(&self, other: &LabelRect) -> bool {
            let pad = 4.0;
            self.x < other.x + other.w + pad
                && self.x + self.w + pad > other.x
                && self.y < other.y + other.h + pad
                && self.y + self.h + pad > other.y
        }
    }

    let mut placed_rects: Vec<LabelRect> = Vec::with_capacity(22);
    placed_rects.push(
        // Top HUD banner area obstacle (reduced height)
        LabelRect {
            x: 10.0,
            y: 10.0,
            w: 780.0,
            h: 55.0,
        },
    );

    let mut resolved_positions: std::collections::HashMap<Entity, Vec2> =
        std::collections::HashMap::with_capacity(20);

    for label_data in &visible_labels {
        let vx = label_data.viewport_pos.x;
        let vy = label_data.viewport_pos.y;
        let w = label_data.label_width;
        let h = label_data.label_height;

        let candidates = [
            (45.0, -35.0),
            (45.0, 15.0),
            (-(w + 15.0), -35.0),
            (-(w + 15.0), 15.0),
            (45.0, -60.0),
            (45.0, 40.0),
            (-(w + 15.0), -60.0),
            (-(w + 15.0), 40.0),
        ];

        let mut chosen_x = vx + 45.0;
        let mut chosen_y = vy - 35.0;
        let mut found_candidate = false;

        for (dx, dy) in candidates {
            let lx = (vx + dx).clamp(12.0, win_w - w - 12.0);
            let ly = (vy + dy).clamp(90.0, win_h - h - 12.0);
            let rect = LabelRect { x: lx, y: ly, w, h };

            if !placed_rects.iter().any(|r| r.intersects(&rect)) {
                chosen_x = lx;
                chosen_y = ly;
                found_candidate = true;
                break;
            }
        }

        if !found_candidate {
            let mut step = 1;
            while step <= 15 {
                let dy_up = -35.0 - (step as f32 * 24.0);
                let ly_up = (vy + dy_up).clamp(90.0, win_h - h - 12.0);
                let lx_right = (vx + 45.0).clamp(12.0, win_w - w - 12.0);
                let rect_up = LabelRect {
                    x: lx_right,
                    y: ly_up,
                    w,
                    h,
                };

                if !placed_rects.iter().any(|r| r.intersects(&rect_up)) {
                    chosen_x = lx_right;
                    chosen_y = ly_up;
                    break;
                }

                let dy_down = 15.0 + (step as f32 * 24.0);
                let ly_down = (vy + dy_down).clamp(90.0, win_h - h - 12.0);
                let rect_down = LabelRect {
                    x: lx_right,
                    y: ly_down,
                    w,
                    h,
                };

                if !placed_rects.iter().any(|r| r.intersects(&rect_down)) {
                    chosen_x = lx_right;
                    chosen_y = ly_down;
                    break;
                }

                let lx_left = (vx - (w + 15.0)).clamp(12.0, win_w - w - 12.0);
                let rect_left_up = LabelRect {
                    x: lx_left,
                    y: ly_up,
                    w,
                    h,
                };

                if !placed_rects.iter().any(|r| r.intersects(&rect_left_up)) {
                    chosen_x = lx_left;
                    chosen_y = ly_up;
                    break;
                }

                step += 1;
            }
        }

        placed_rects.push(LabelRect {
            x: chosen_x,
            y: chosen_y,
            w,
            h,
        });

        resolved_positions.insert(label_data.entity, Vec2::new(chosen_x, chosen_y));
    }

    // 4. Update Node position and Visibility for all labels
    for (entity, _label, mut node, mut vis, _children) in &mut label_query {
        if let Some(&label_pos) = resolved_positions.get(&entity) {
            let (left, top) = (Val::Px(label_pos.x), Val::Px(label_pos.y));
            if node.left != left || node.top != top {
                node.left = left;
                node.top = top;
            }
            vis.set_if_neq(Visibility::Inherited);
        } else {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_dual_space_distance() {
        let earth_sun_dist = 149_597_870.7; // 1.00 AU
        let formatted = format_dual_space_distance(earth_sun_dist);
        assert!(
            formatted.contains("1.00 AU"),
            "Formatted distance should contain '1.00 AU' (got '{formatted}')"
        );
        assert!(
            formatted.contains("149.6M km"),
            "Formatted distance should contain '(149.6M km)' (got '{formatted}')"
        );

        let near_dist = 384_400.0; // Moon orbit distance
        let formatted_near = format_dual_space_distance(near_dist);
        assert!(
            formatted_near.contains("AU"),
            "Formatted distance should contain AU (got '{formatted_near}')"
        );
        assert!(
            formatted_near.contains("384400 km"),
            "Formatted distance should contain '384400 km' (got '{formatted_near}')"
        );
    }

    #[test]
    fn test_format_dual_space_distance_compact() {
        let earth_sun_dist = 149_597_870.7;
        let compact = format_dual_space_distance_compact(earth_sun_dist);
        assert!(
            compact.contains("1.00AU"),
            "Compact distance should contain '1.00AU' (got '{compact}')"
        );
        assert!(
            compact.contains("150M km"),
            "Compact distance should contain '150M km' (got '{compact}')"
        );
    }

    #[test]
    fn test_hud_thrust_toggle_labels() {
        let mut app = App::new();
        app.init_resource::<AutoPilotState>();
        let hud_entity = app.world_mut().spawn((
            AutoPilotHudText,
            Text::new(""),
        )).id();

        // 1. Manual flight, Thrust OFF
        let flight_state = FlightState {
            velocity: Vec3::ZERO,
            ..Default::default()
        };
        app.insert_resource(flight_state);

        let mut schedule = Schedule::default();
        schedule.add_systems(update_hud_system);
        schedule.run(app.world_mut());

        let text1 = app.world().entity(hud_entity).get::<Text>().unwrap();
        assert!(text1.contains("Engines off"), "HUD should indicate Engines off when idle");

        // 2. Accel Active
        app.world_mut().resource_mut::<FlightState>().accel_active = true;
        schedule.run(app.world_mut());
        let text2 = app.world().entity(hud_entity).get::<Text>().unwrap();
        assert!(text2.contains("Speeding up"), "HUD should indicate Speeding up");

        // 3. Land Active
        let mut fs_land = app.world_mut().resource_mut::<FlightState>();
        fs_land.accel_active = false;
        fs_land.land_active = true;
        schedule.run(app.world_mut());
        let text3 = app.world().entity(hud_entity).get::<Text>().unwrap();
        assert!(text3.contains("Pulling towards the nearest world"), "HUD should indicate Pulling towards the nearest world");

        // 4. Orbit Active
        let mut fs_orbit = app.world_mut().resource_mut::<FlightState>();
        fs_orbit.land_active = false;
        fs_orbit.orbit_active = true;
        schedule.run(app.world_mut());
        let text4 = app.world().entity(hud_entity).get::<Text>().unwrap();
        assert!(text4.contains("Moving away"), "HUD should indicate Moving away");

        // 5. Decel Active
        let mut fs_decel = app.world_mut().resource_mut::<FlightState>();
        fs_decel.orbit_active = false;
        fs_decel.decel_active = true;
        schedule.run(app.world_mut());
        let text5 = app.world().entity(hud_entity).get::<Text>().unwrap();
        assert!(text5.contains("Slowing down"), "HUD should indicate Slowing down");
    }

}
