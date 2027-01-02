//! Plays the game from a script and saves screenshots. Real input is ignored, and the
//! picture is drawn off-screen because hidden windows are not rendered on macOS.
//!
//! ```text
//! AUTOPLAY="start; goto Moon 0.9 10 20; ready; shot orbit; key L; landed; shot ground" \
//!     cargo run --features autoplay
//! ```
//! `hover KM` and `settle` skip the flight down. `measure SECONDS` prints frame times. `goto NAME ALTITUDE_IN_RADII [LAT LON]` jumps next to a world. Screenshots go to
//! `$AUTOPLAY_OUT` (default `target/autoplay`), at `$AUTOPLAY_SIZE` (default `1920x1080`).

use std::collections::VecDeque;

use bevy::camera::visibility::VisibilityRange;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput, NativeKey};
use bevy::input::mouse::{MouseButtonInput, MouseMotion};
use bevy::light::EnvironmentMapLight;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::ui::UiGlobalTransform;
use bevy::window::{CursorMoved, PrimaryWindow, WindowEvent};

use crate::components::{AutopilotMenuItemButton, Moon, PilotCamera, Planet, get_destination_by_key};
use crate::display::{OffscreenOutput, Quality};
use crate::resources::{AppState, AutoPilotState, FlightState, LoadingAssets};
use crate::surface::{Surface, bodies, flight::Phase, terrain_status};

pub struct AutoplayPlugin;

impl Plugin for AutoplayPlugin {
    fn build(&self, app: &mut App) {
        let script = std::env::var("AUTOPLAY").unwrap_or_else(|_| "start; wait 3; shot flight".into());
        let steps = script.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if real_window() {
            // A scripted window is not given the focus, but should run as if it were.
            let mut pace = app.world_mut().resource_mut::<bevy::winit::WinitSettings>();
            pace.unfocused_mode = pace.focused_mode;
        } else {
            app.insert_resource(bevy::winit::WinitSettings::continuous());
        }
        app.insert_resource(Script { steps, since: 0.0, begun: false, frames: 0, times: Vec::new() })
            .add_systems(First, play)
            .add_systems(Startup, draw_offscreen)
            .add_systems(PostUpdate, menu_offscreen.before(bevy::camera::CameraUpdateSystems));
    }
}

/// With `AUTOPLAY_WINDOW` set, everything is as in the real game: full screen, paced by the
/// display, and with automatic resolution.
fn real_window() -> bool {
    std::env::var_os("AUTOPLAY_WINDOW").is_some()
}

fn draw_offscreen(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut quality: ResMut<Quality>) {
    // Clicking menu buttons needs the real window, so only `click` scripts keep it.
    if real_window() || std::env::var("AUTOPLAY").is_ok_and(|s| s.contains("click")) {
        return;
    }
    let size = std::env::var("AUTOPLAY_SIZE")
        .ok()
        .and_then(|s| s.split_once('x').and_then(|(w, h)| Some(UVec2::new(w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or(UVec2::new(1920, 1080));
    let image = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None));
    commands.insert_resource(OffscreenOutput { image, size });
    // Comparable pictures and timings.
    *quality = Quality::fixed_at(std::env::var("AUTOPLAY_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(0));
}

fn menu_offscreen(
    mut commands: Commands,
    output: Option<Res<OffscreenOutput>>,
    state: Res<State<AppState>>,
    cameras: Query<Entity, Added<Camera2d>>,
) {
    if let (Some(o), AppState::MainMenu) = (output, state.get()) {
        for c in &cameras {
            commands.entity(c).insert((bevy::camera::RenderTarget::Image(o.image.clone().into()), IsDefaultUiCamera));
        }
    }
}

#[derive(Resource)]
struct Script {
    steps: VecDeque<String>,
    since: f32,
    begun: bool,
    frames: u32,
    times: Vec<f32>,
}

fn key_code(name: &str) -> KeyCode {
    match name {
        "W" => KeyCode::KeyW,
        "S" => KeyCode::KeyS,
        "A" => KeyCode::KeyA,
        "D" => KeyCode::KeyD,
        "L" => KeyCode::KeyL,
        "O" => KeyCode::KeyO,
        "M" => KeyCode::KeyM,
        "0" => KeyCode::Digit0,
        "1" => KeyCode::Digit1,
        "2" => KeyCode::Digit2,
        "3" => KeyCode::Digit3,
        "4" => KeyCode::Digit4,
        "5" => KeyCode::Digit5,
        "6" => KeyCode::Digit6,
        "7" => KeyCode::Digit7,
        "8" => KeyCode::Digit8,
        "9" => KeyCode::Digit9,
        "Esc" => KeyCode::Escape,
        "X" => KeyCode::KeyX,
        "Up" => KeyCode::ArrowUp,
        "Down" => KeyCode::ArrowDown,
        "Space" => KeyCode::Space,
        _ => KeyCode::Enter,
    }
}

fn play(world: &mut World) {
    world.resource_mut::<Messages<KeyboardInput>>().clear();
    world.resource_mut::<Messages<MouseMotion>>().clear();
    world.resource_mut::<Messages<MouseButtonInput>>().clear();
    world.resource_mut::<Messages<WindowEvent>>().clear();

    let now = world.resource::<Time<Real>>().elapsed_secs();
    let Some(line) = world.resource::<Script>().steps.front().cloned() else {
        world.write_message(AppExit::Success);
        return;
    };
    let words: Vec<&str> = line.split_whitespace().collect();
    let first = !std::mem::replace(&mut world.resource_mut::<Script>().begun, true);
    if first {
        let mut s = world.resource_mut::<Script>();
        s.since = now;
        s.frames = 0;
    }
    world.resource_mut::<Script>().frames += 1;
    let (waited, frames) = {
        let s = world.resource::<Script>();
        (now - s.since, s.frames)
    };
    let number = |i: usize| words.get(i).and_then(|w| w.parse::<f64>().ok());
    let Ok(window) = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world) else { return };
    let press = |world: &mut World, name: &str, state: ButtonState| {
        world.write_message(KeyboardInput {
            key_code: key_code(name),
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state,
            text: None,
            repeat: false,
            window,
        });
    };
    let phase = world.get_resource::<Surface>().map(|s| s.phase);

    let done = match words[0] {
        "start" => {
            if *world.resource::<State<AppState>>().get() == AppState::InGame {
                waited > 2.0
            } else {
                if world.resource::<LoadingAssets>().all_loaded && waited > 1.0 {
                    let down = frames % 2 == 0;
                    press(world, "Enter", if down { ButtonState::Pressed } else { ButtonState::Released });
                }
                false
            }
        }
        "visiting" => world.get_resource::<Surface>().is_some_and(|s| s.body.name == words[1]) || waited > 90.0,
        "wait" => waited as f64 >= number(1).unwrap_or(1.0),
        "measure" => {
            // Median and near-worst frame times; averages are thrown off by single hitches.
            let dt = world.resource::<Time<Real>>().delta_secs() * 1000.0;
            let mut s = world.resource_mut::<Script>();
            if first {
                s.times.clear();
            } else {
                s.times.push(dt);
            }
            let done = waited as f64 >= number(1).unwrap_or(2.0) && s.times.len() > 10;
            if done {
                s.times.sort_by(f32::total_cmp);
                let at = |q: f32| s.times[((s.times.len() - 1) as f32 * q) as usize];
                let report = format!("median {:.1} ms, 95% {:.1} ms, worst {:.1} ms", at(0.5), at(0.95), at(1.0));
                eprintln!("AUTOPLAY frame times: {report}, scale {:.2}", world.resource::<Quality>().scale());
            }
            done
        }
        "shot" => {
            if first {
                let dir = std::env::var("AUTOPLAY_OUT").unwrap_or_else(|_| "target/autoplay".into());
                let _ = std::fs::create_dir_all(&dir);
                let path = format!("{dir}/{}.png", words[1]);
                let shot = match world.get_resource::<OffscreenOutput>() {
                    Some(o) => Screenshot::image(o.image.clone()),
                    None => Screenshot::primary_window(),
                };
                world.spawn(shot).observe(save_to_disk(path));
            }
            // Saving happens in the background; do not quit before it is done.
            let dir = std::env::var("AUTOPLAY_OUT").unwrap_or_else(|_| "target/autoplay".into());
            frames > 3 && world.query::<&Screenshot>().iter(world).next().is_none() && fresh(&format!("{dir}/{}.png", words[1]), waited)
        }
        "key" | "hold" => {
            if first {
                press(world, words[1], ButtonState::Pressed);
            }
            let done = waited as f64 >= number(2).unwrap_or(0.12);
            if done {
                press(world, words[1], ButtonState::Released);
            }
            done
        }
        "mouse" => {
            if first {
                let delta = Vec2::new(number(1).unwrap_or(0.0) as f32, number(2).unwrap_or(0.0) as f32);
                world.write_message(MouseMotion { delta });
            }
            true
        }
        "click" => {
            // Presses a navigation-menu button through the real pointer path.
            let key: usize = words[1].parse().unwrap_or(0);
            let mut buttons = world.query::<(&AutopilotMenuItemButton, &UiGlobalTransform, &ComputedNode)>();
            let position = buttons
                .iter(world)
                .find(|b| b.0.destination_key == key)
                .map(|(_, t, n)| t.translation * n.inverse_scale_factor())
                .unwrap_or_default();
            world.write_message(WindowEvent::CursorMoved(CursorMoved { window, position, delta: None }));
            for (at, state) in [(10, ButtonState::Pressed), (14, ButtonState::Released)] {
                if frames == at {
                    world.write_message(WindowEvent::MouseButtonInput(MouseButtonInput {
                        button: MouseButton::Left,
                        state,
                        window,
                    }));
                }
            }
            if frames > 20 {
                let a = world.resource::<AutoPilotState>();
                let ok = a.active && Some(a.destination_name) == get_destination_by_key(key).map(|d| d.name);
                eprintln!("AUTOPLAY click {key}: {}", if ok { "autopilot engaged" } else { "NO EFFECT" });
            }
            frames > 20
        }
        "goto" => {
            if first {
                jump(world, words[1], number(2).unwrap_or(0.9), number(3).zip(number(4)));
            }
            // Further out there is no visit to wait for.
            world.contains_resource::<Surface>() || number(2).is_some_and(|r| r > crate::surface::ENTER_RADII)
        }
        "hover" | "settle" => {
            // `hover KM` waits above the ground with a level view; `settle` stands on it.
            let landed = words[0] == "settle";
            let ready = world.get_resource::<Surface>().is_some_and(|s| s.field.is_some());
            if ready {
                let mut s = world.resource_mut::<Surface>();
                let field = s.field.clone().unwrap();
                let mut dir = s.to_planet(s.up());
                if landed {
                    dir = field.flattest_near(dir, 1.5);
                }
                let gap = if landed { crate::surface::flight::GEAR_HEIGHT } else { number(1).unwrap_or(1.0) };
                s.pos = s.planet_to_world(dir) * (s.radius + field.surface(dir).height + gap);
                s.vel = DVec3::ZERO;
                s.phase = if landed { Phase::Landed } else { Phase::Free };
                s.landed_at = landed.then_some(crate::surface::flight::Place { site: None });
                let up = s.up().as_vec3();
                let ahead = s.to_sun.cross(up).normalize_or(up.any_orthonormal_vector());
                let mut ships = world.query_filtered::<&mut Transform, With<crate::components::Ship>>();
                if let Ok(mut t) = ships.single_mut(world) {
                    t.look_to(ahead, up);
                }
            }
            ready || waited > 60.0
        }
        "arrived" => phase == Some(Phase::Free) || waited > 90.0,
        "ready" => (frames > 5 && terrain_status(world).is_some_and(|(settled, _)| settled)) || waited > 40.0,
        "landed" => phase == Some(Phase::Landed) || waited > 120.0,
        "below" => {
            let limit = number(1).unwrap_or(1.0);
            world.get_resource::<Surface>().is_some_and(|s| s.clearance < limit) || waited > 120.0
        }
        "above" => {
            let limit = number(1).unwrap_or(1.0);
            world.get_resource::<Surface>().is_none_or(|s| s.clearance > limit) || waited > 120.0
        }
        "hull" => {
            // Lowest point of the ship model, for GEAR_HEIGHT.
            let ship = world.query_filtered::<&GlobalTransform, With<crate::components::Ship>>().single(world).copied();
            let mut q = world.query_filtered::<(&GlobalTransform, &bevy::camera::primitives::Aabb, Option<&Name>), Without<crate::components::ThrusterParticle>>();
            if let Ok(ship) = ship {
                let inv = ship.affine().inverse();
                let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
                for (g, a, name) in q.iter(world) {
                    if name.is_none() || g.translation().distance(ship.translation()) > 3.0 {
                        continue;
                    }
                    for i in 0..8 {
                        let c = Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32) * 2.0 - 1.0;
                        let p = inv.transform_point3(g.transform_point(Vec3::from(a.center) + Vec3::from(a.half_extents) * c));
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                }
                eprintln!("AUTOPLAY hull: {lo:.3} .. {hi:.3}");
            }
            true
        }
        "off" => {
            // For finding out what a feature costs: follow with `wait 2` and compare fps.
            let cam = world.query_filtered::<Entity, With<PilotCamera>>().single(world).ok();
            match (words[1], cam) {
                ("shadows", _) => {
                    for mut l in world.query::<&mut DirectionalLight>().iter_mut(world) {
                        l.illuminance *= 1.001;
                        l.shadow_maps_enabled = false;
                    }
                    world.insert_resource(crate::surface::KeepShadowsOff);
                }
                ("occlusion", _) => world.insert_resource(crate::surface::KeepOcclusionOff),
                ("volume", _) => world.insert_resource(crate::surface::FlatClouds),
                ("lod", _) => world.insert_resource(crate::surface::FullDetail),
                ("planetlights", _) => {
                    for e in world.query_filtered::<Entity, With<crate::components::PlanetAreaLight>>().iter(world).collect::<Vec<_>>() {
                        world.despawn(e);
                    }
                }
                ("lamps", _) => {
                    for e in world.query_filtered::<Entity, Or<(With<PointLight>, With<SpotLight>)>>().iter(world).collect::<Vec<_>>() {
                        world.entity_mut(e).remove::<(PointLight, SpotLight)>();
                    }
                }
                ("smaa", Some(c)) => {
                    world.entity_mut(c).remove::<bevy::anti_alias::smaa::Smaa>();
                }
                ("bloom", Some(c)) => {
                    world.entity_mut(c).remove::<bevy::post_process::bloom::Bloom>();
                }
                ("reflections", Some(c)) => {
                    world.entity_mut(c).remove::<EnvironmentMapLight>();
                }
                (what, _) => {
                    let list: Vec<Entity> = match what {
                        "air" => world.query_filtered::<Entity, With<MeshMaterial3d<crate::surface::materials::AtmosphereMaterial>>>().iter(world).collect(),
                        "ground" => world.query_filtered::<Entity, With<MeshMaterial3d<crate::surface::materials::TerrainMaterial>>>().iter(world).collect(),
                        "stars" => world.query_filtered::<Entity, With<crate::components::Starfield>>().iter(world).collect(),
                        _ => world.query_filtered::<Entity, With<VisibilityRange>>().iter(world).collect(),
                    };
                    for e in list {
                        world.entity_mut(e).remove::<Mesh3d>();
                    }
                }
            }
            true
        }
        "away" => phase.is_none() || waited > 120.0,
        other => {
            eprintln!("AUTOPLAY unknown step: {other}");
            true
        }
    };
    if done {
        let fps = frames as f32 / waited.max(0.001);
        let place = world.get_resource::<Surface>().map(|s| {
            let up = s.to_planet(s.up());
            let (u, v) = bodies::map_uv(up);
            format!(
                "{} {:?} {:.4} km up, {:.4} km/s, sun {:.2}, lat {:.2} lon {:.2}",
                s.body.name, s.phase, s.clearance, s.vel.length(), s.sun_height(), 90.0 - v * 180.0, u * 360.0 - 180.0
            )
        });
        let patches = terrain_status(world).map_or(0, |t| t.1);
        eprintln!("AUTOPLAY {line}: {waited:.1}s {fps:.0} fps, {patches} patches, {}", place.unwrap_or("open space".into()));
        let mut s = world.resource_mut::<Script>();
        s.steps.pop_front();
        s.begun = false;
    }
}

/// True once `path` has been written during the last `seconds`.
fn fresh(path: &str, seconds: f32) -> bool {
    seconds > 8.0
        || std::fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs_f32() < seconds))
}

fn jump(world: &mut World, name: &str, radii: f64, at: Option<(f64, f64)>) {
    let mut worlds: Vec<_> = world
        .query::<(&Planet, &Transform)>()
        .iter(world)
        .map(|(p, t)| (p.name, p.radius, p.world_pos, t.rotation))
        .collect();
    worlds.extend(
        world.query::<(&Moon, &Transform)>().iter(world).map(|(m, t)| (m.name, m.radius, m.world_pos, t.rotation)),
    );
    let found = worlds.into_iter().find(|w| w.0 == name);
    let Some((_, radius, centre, turned)) = found else { return };
    let mut found_entities: Vec<(Entity, &str)> =
        world.query::<(Entity, &Planet)>().iter(world).map(|(e, p)| (e, p.name)).collect();
    found_entities.extend(world.query::<(Entity, &Moon)>().iter(world).map(|(e, m)| (e, m.name)));
    found_entities.retain(|(_, n)| *n == name);
    // Default: over the sunlit side, a little off to one side.
    let sun = -centre.normalize();
    let up = match at {
        Some((lat, lon)) => {
            let site = bodies::direction(lat, lon);
            if name == "Moon" {
                // It always faces the Earth, so the light there is what it is.
                turned.as_dquat() * site
            } else {
            // Turn the world until the place is in mid-morning light.
            let height = |a: f32| ((Quat::from_rotation_y(a).as_dquat() * site).dot(sun) - 0.45).abs();
            let best = (0..720).map(|i| i as f32 * 0.008_727).min_by(|a, b| height(*a).total_cmp(&height(*b)));
            let rotation = Quat::from_rotation_y(best.unwrap_or(0.0));
            for (e, _) in found_entities {
                if let Some(mut t) = world.get_mut::<Transform>(e) {
                    t.rotation = rotation;
                }
            }
            rotation.as_dquat() * site
            }
        }
        None => (sun + DVec3::Y * 0.35 + sun.cross(DVec3::Y) * 0.4).normalize(),
    };
    let pos = up * radius as f64 * (1.0 + radii);
    crate::surface::abandon(world);
    let mut f = world.resource_mut::<FlightState>();
    f.world_pos = centre + pos;
    f.velocity = Vec3::ZERO;
    let mut ships = world.query_filtered::<&mut Transform, With<crate::components::Ship>>();
    if let Ok(mut t) = ships.single_mut(world) {
        t.rotation = crate::flight::rotation_looking_to(-up.as_vec3() + Vec3::Y * 0.35);
    }
}
