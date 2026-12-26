//! The dragons of Aphora: they wheel over the landscape around visitors, beat their
//! wings, and call to each other.

use bevy::audio::Volume;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::gltf::{Gltf, GltfAssetLabel, GltfMaterialName};
use bevy::prelude::*;

use super::height::tangents;
use super::{Surface, SurfaceEntity, UNITS_PER_KM};
use crate::components::PilotCamera;
use crate::resources::AppState;

/// Heights (km) between which the dragons fade in.
const COMPANY: std::ops::Range<f64> = 25.0..45.0;
/// The part of the model's flight animation with steady wing beats, in seconds.
/// (The whole clip is a take-off and landing, which does not repeat cleanly.)
const BEATING: std::ops::Range<f32> = 2.0..4.5;
/// When, within that part, the wings sweep down hardest.
const DOWNSTROKES: [f32; 3] = [0.77, 1.6, 2.48];
/// The model hovers upright; leaning it forward makes it fly.
const LEAN: f32 = 0.75;
const MODEL: &str = "models/dragon.glb";

pub struct DragonsPlugin;

impl Plugin for DragonsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, load)
            .add_systems(Update, (prepare, dress, harness, beat_wings).chain())
            .add_systems(Update, voices.run_if(in_state(AppState::InGame)).run_if(resource_exists::<Surface>))
            .add_systems(
                PostUpdate,
                accompany
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(in_state(AppState::InGame))
                    .run_if(resource_exists::<Surface>),
            );
    }
}

/// Scale colour, wing colour.
const COLOURS: [([f32; 3], [f32; 3]); 7] = [
    ([2.5, 0.42, 0.36], [2.8, 1.25, 0.4]),  // ruby with amber wings
    ([0.45, 2.0, 0.75], [1.3, 2.4, 0.55]),  // emerald
    ([0.42, 0.95, 2.7], [0.55, 2.0, 2.5]),  // sapphire
    ([2.5, 1.75, 0.4], [2.8, 2.3, 1.0]),    // gold
    ([1.55, 0.55, 2.5], [2.4, 0.85, 2.0]),  // amethyst
    ([2.7, 2.7, 2.9], [2.0, 2.5, 3.1]),     // pearl
    ([0.55, 0.55, 0.68], [0.3, 2.1, 1.9]),  // night-black with turquoise wings
];

/// Any dragon, near the ground or far out in space.
#[derive(Component, Clone, Copy)]
pub struct Dragon {
    pub colour: usize,
    /// Seconds into the wing-beat loop.
    pub wings: f32,
    /// Wing beats faster than the model's own pace when above 1.
    pub pace: f32,
}

impl Dragon {
    pub fn new(colour: usize, seed: f32) -> Self {
        Self { colour, wings: seed.rem_euclid(BEATING.end - BEATING.start), pace: 1.0 }
    }
}

#[derive(Resource)]
struct DragonAssets {
    model: Handle<Gltf>,
    scene: Handle<WorldAsset>,
    flying: Option<(Handle<AnimationGraph>, AnimationNodeIndex)>,
    /// Coloured copies of the model's materials, by colour and material name.
    skins: Vec<(usize, String, Handle<StandardMaterial>)>,
    flap: Handle<AudioSource>,
    roar: Handle<AudioSource>,
    call: Handle<AudioSource>,
    rumble: Handle<AudioSource>,
}

/// Put on the part of a dragon that plays its animation.
#[derive(Component)]
struct Wings {
    dragon: Entity,
    clip: AnimationNodeIndex,
}

fn load(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(DragonAssets {
        model: assets.load(MODEL),
        scene: assets.load(GltfAssetLabel::Scene(0).from_asset(MODEL)),
        flying: None,
        skins: Vec::new(),
        flap: assets.load("audio/dragon_flap.wav"),
        roar: assets.load("audio/dragon_roar.wav"),
        call: assets.load("audio/dragon_call.wav"),
        rumble: assets.load("audio/dragon_rumble.wav"),
    });
}

/// Once the model is read, picks out its flight animation.
fn prepare(mut dragons: ResMut<DragonAssets>, models: Res<Assets<Gltf>>, mut graphs: ResMut<Assets<AnimationGraph>>) {
    if dragons.flying.is_some() {
        return;
    }
    let Some(model) = models.get(&dragons.model) else { return };
    let clip = model.named_animations.get("Fly_New").or_else(|| model.animations.first());
    if let Some(clip) = clip {
        let (graph, node) = AnimationGraph::from_clip(clip.clone());
        dragons.flying = Some((graphs.add(graph), node));
    }
}

fn owner(start: Entity, parents: &Query<&ChildOf>, dragons: &Query<&Dragon>) -> Option<(Entity, Dragon)> {
    std::iter::once(start).chain(parents.iter_ancestors(start)).find_map(|e| dragons.get(e).ok().map(|d| (e, *d)))
}

/// Gives each new dragon scales and wings of its own colour.
#[allow(clippy::type_complexity)]
fn dress(
    mut commands: Commands,
    mut assets: ResMut<DragonAssets>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut fresh: Query<(Entity, &GltfMaterialName, &mut MeshMaterial3d<StandardMaterial>), Added<GltfMaterialName>>,
    parents: Query<&ChildOf>,
    dragons: Query<&Dragon>,
) {
    for (entity, name, mut material) in &mut fresh {
        let Some((_, dragon)) = owner(entity, &parents, &dragons) else { continue };
        let colour = dragon.colour % COLOURS.len();
        // Wings sweep far outside the resting shape that culling would test.
        commands.entity(entity).insert(NoFrustumCulling);
        if let Some(skin) = assets.skins.iter().find(|s| s.0 == colour && s.1 == name.0) {
            material.0 = skin.2.clone();
            continue;
        }
        let Some(mut m) = materials.get(&material.0).cloned() else { continue };
        let (scales, membrane) = COLOURS[colour];
        if name.0.starts_with("EYES") {
            m.emissive = LinearRgba::rgb(3.0, 1.7, 0.3);
        } else if name.0.ends_with("003") {
            m.base_color = Color::linear_rgb(membrane[0], membrane[1], membrane[2]);
            // Sunlight glows through the thin skin of the wings.
            m.diffuse_transmission = 0.45;
            m.perceptual_roughness = 0.6;
        } else {
            m.base_color = Color::linear_rgb(scales[0], scales[1], scales[2]);
            m.perceptual_roughness = 0.42;
            m.reflectance = 0.6;
        }
        m.double_sided = true;
        m.cull_mode = None;
        let skin = materials.add(m);
        material.0 = skin.clone();
        assets.skins.push((colour, name.0.clone(), skin));
    }
}

/// Connects each new dragon's skeleton to the flight animation.
fn harness(
    mut commands: Commands,
    assets: Res<DragonAssets>,
    mut fresh: Query<(Entity, &mut AnimationPlayer), Without<Wings>>,
    parents: Query<&ChildOf>,
    dragons: Query<&Dragon>,
) {
    let Some((graph, clip)) = &assets.flying else { return };
    for (entity, mut player) in &mut fresh {
        let Some((dragon, _)) = owner(entity, &parents, &dragons) else { continue };
        // Paused: `beat_wings` chooses the moment of the animation to show.
        player.play(*clip).pause();
        commands.entity(entity).insert((AnimationGraphHandle(graph.clone()), Wings { dragon, clip: *clip }));
    }
}

fn beat_wings(time: Res<Time>, mut dragons: Query<&mut Dragon>, mut players: Query<(&Wings, &mut AnimationPlayer)>) {
    let dt = time.delta_secs();
    for mut d in &mut dragons {
        d.wings = (d.wings + dt * d.pace).rem_euclid(BEATING.end - BEATING.start);
    }
    for (wings, mut player) in &mut players {
        if let (Ok(d), Some(a)) = (dragons.get(wings.dragon), player.animation_mut(wings.clip)) {
            a.seek_to(BEATING.start + d.wings);
        }
    }
}

/// How a dragon circles the ship; distances in render units of 10 m.
#[derive(Component, Clone, Copy)]
struct Companion {
    distance: f32,
    /// Above the ship, and at least this far above the ground.
    height: f32,
    pace: f32,
    phase: f32,
    size: f32,
    /// Extra height that keeps it clear of hills, eased.
    lift: f32,
    /// Wing-beat time at the last frame, for the sound.
    heard: f32,
}

const fn companion(distance: f32, height: f32, pace: f32, phase: f32, size: f32) -> Companion {
    Companion { distance, height, pace, phase, size, lift: 0.0, heard: 0.0 }
}

const FLOCK: [Companion; 7] = [
    companion(11.0, 3.5, 0.2, 3.6, 0.02),
    companion(17.0, 6.0, -0.16, 4.4, 0.03),
    companion(27.0, 9.0, 0.13, 5.2, 0.026),
    companion(40.0, 14.0, -0.1, 0.4, 0.045),
    companion(58.0, 20.0, 0.075, 2.0, 0.034),
    companion(82.0, 32.0, -0.055, 1.1, 0.07),
    companion(120.0, 45.0, 0.04, 2.9, 0.04),
];

struct Chance(u32);
impl Chance {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

fn nearness(surface: &Surface) -> f32 {
    1.0 - ((surface.clearance - COMPANY.start) / (COMPANY.end - COMPANY.start)).clamp(0.0, 1.0) as f32
}

fn accompany(
    mut commands: Commands,
    time: Res<Time>,
    surface: Res<Surface>,
    assets: Res<DragonAssets>,
    mut lead: Local<Vec3>,
    mut dragons: Query<(&mut Companion, &mut Dragon, &mut Transform)>,
) {
    if !surface.body.fantasy {
        return;
    }
    let near = nearness(&surface);
    if near > 0.0 && dragons.is_empty() {
        for (i, c) in FLOCK.into_iter().enumerate() {
            let mut dragon = Dragon::new(i, c.phase * 1.7);
            // Small dragons beat their wings faster than big ones.
            dragon.pace = (0.034 / c.size).powf(0.35).clamp(0.75, 1.4);
            commands.spawn((
                c,
                dragon,
                WorldAssetRoot(assets.scene.clone()),
                Transform::from_scale(Vec3::ZERO),
                Visibility::Inherited,
                SurfaceEntity,
            ));
        }
        return;
    }
    let up = surface.up();
    let (east, north) = tangents(up);
    let (up, east, north) = (up.as_vec3(), east.as_vec3(), north.as_vec3());
    let t = time.elapsed_secs();
    let dt = time.delta_secs();
    // The flock circles a point ahead of a moving ship, where it is easy to see,
    // and the ship itself after landing.
    let speed = surface.vel.length() as f32;
    let heading = surface.vel.as_vec3().reject_from(up).normalize_or(north) * (speed / 0.05).min(1.0);
    *lead = lead.lerp(heading, 1.0 - (-0.7 * dt).exp());
    let middle = *lead * 24.0;
    for (mut c, _, mut at) in &mut dragons {
        let k = *c;
        let place = |t: f32| {
            let c = k;
            let a = c.phase + c.pace * t;
            let r = c.distance * (1.0 + 0.3 * (t * 0.23 + c.phase).sin());
            let swoop = 0.5 + 0.5 * (t * 0.17 + c.phase * 2.0).sin();
            middle + east * a.cos() * r + north * a.sin() * r + up * (c.height * (0.35 + 0.65 * swoop))
        };
        let mut here = place(t);
        // Stay above the hills and treetops below.
        if let Some(field) = surface.field.as_ref().filter(|_| surface.clearance < 30.0) {
            let spot = surface.pos + here.as_dvec3() / UNITS_PER_KM;
            let ground = surface.radius + field.surface(surface.to_planet(spot.normalize())).height;
            let room = ((spot.length() - ground) * UNITS_PER_KM) as f32;
            let want = (c.height * 0.3 + 2.5 + 60.0 * c.size - room).max(0.0);
            c.lift += (want - c.lift) * (1.0 - (-1.5 * dt).exp());
        } else {
            c.lift *= (-dt).exp();
        }
        here += up * c.lift;
        let ahead = (place(t + 0.05) - place(t)).normalize_or(east);
        // Lean into the turn.
        let inward = (middle - here).reject_from(up).normalize_or_zero();
        let roof = (up + inward * 0.3).normalize();
        at.translation = here;
        // The model looks along +Z.
        at.rotation = Transform::IDENTITY.looking_to(-ahead, roof).rotation * Quat::from_rotation_x(LEAN);
        at.scale = Vec3::splat(c.size * near);
    }
}

/// Plays a sound that seems to come from `towards` (relative to the ship), at `volume`.
fn sound(commands: &mut Commands, ears: Vec3, towards: Vec3, source: &Handle<AudioSource>, volume: f32, pitch: f32) {
    commands.spawn((
        AudioPlayer::new(source.clone()),
        PlaybackSettings::DESPAWN.with_spatial(true).with_volume(Volume::Linear(volume)).with_speed(pitch),
        // Always one unit away: loudness is set above, the direction by this.
        Transform::from_translation(ears + towards.normalize_or(Vec3::Y)),
    ));
}

fn loudness(distance: f32, full: f32) -> f32 {
    1.0 / (1.0 + (distance / full).powi(2))
}

/// Wing beats of dragons flying close by, and now and then a roar or a call.
#[allow(clippy::too_many_arguments)]
fn voices(
    mut commands: Commands,
    time: Res<Time>,
    surface: Res<Surface>,
    assets: Res<DragonAssets>,
    camera: Query<(Entity, &GlobalTransform, Has<SpatialListener>), With<PilotCamera>>,
    mut dragons: Query<(&mut Companion, &Dragon, &Transform)>,
    mut next: Local<f32>,
    mut chance: Local<Option<Chance>>,
) {
    let Ok((camera, ears, listening)) = camera.single() else { return };
    if !listening {
        commands.entity(camera).insert(SpatialListener::new(0.5));
        return;
    }
    let near = nearness(&surface);
    if !surface.body.fantasy || near < 0.5 {
        return;
    }
    let chance = chance.get_or_insert(Chance(77));
    let ears = ears.translation();
    let period = BEATING.end - BEATING.start;
    let mut loudest: Option<(f32, f32, Vec3)> = None;
    for (mut c, dragon, at) in &mut dragons {
        let from = at.translation - ears;
        let distance = from.length();
        // The rush of air starts a moment before the wings are halfway down.
        let now = (dragon.wings + 0.12 * dragon.pace).rem_euclid(period);
        let before = std::mem::replace(&mut c.heard, now);
        let size = c.size / 0.034;
        if distance < 90.0 && DOWNSTROKES.iter().any(|&d| (before < d) != (now < d) && (now - before).abs() < 1.0) {
            let volume = 0.8 * loudness(distance, 9.0 * size.sqrt()) * size.sqrt().min(1.5);
            if volume > 0.01 {
                sound(&mut commands, ears, from, &assets.flap, volume.min(1.0), (dragon.pace * (0.92 + 0.16 * chance.next())).clamp(0.6, 1.5));
            }
        }
        let weight = loudness(distance, 30.0) + 0.3 * chance.next();
        if loudest.is_none_or(|l| weight > l.0) {
            loudest = Some((weight, size, from));
        }
    }

    *next -= time.delta_secs();
    if *next > 0.0 {
        return;
    }
    *next = 6.0 + 11.0 * chance.next();
    let Some((_, size, from)) = loudest else { return };
    let distance = from.length();
    // Big dragons have deep voices.
    let pitch = (1.0 / size).powf(0.4).clamp(0.72, 1.3) * (0.94 + 0.12 * chance.next());
    let pick = chance.next();
    let (voice, full, level) = if distance > 45.0 || pick < 0.4 {
        (&assets.call, 60.0, 0.55)
    } else if pick < 0.7 {
        (&assets.rumble, 14.0, 0.7)
    } else {
        (&assets.roar, 40.0, 0.75)
    };
    sound(&mut commands, ears, from, voice, (level * loudness(distance, full)).max(0.04), pitch);
}
