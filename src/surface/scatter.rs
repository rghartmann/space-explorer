//! Rocks and trees around the ship when it is near the ground.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilityRange;
use bevy::gltf::GltfAssetLabel;
use bevy::light::NotShadowCaster;
use bevy::math::{DQuat, DVec3};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;

use super::bodies::Ground;
use super::flight::Phase;
use super::height::{hash, tangents};
use super::simplify;
use super::terrain::Key;
use super::{Surface, SurfaceEntity, UNITS_PER_KM, aphora};
use crate::resources::AppState;

const ROCKS: [&str; 4] = ["rock_a", "rock_b", "rock_c", "rock_d"];
const CONIFERS: [&str; 2] = ["tree_conifer_a", "tree_conifer_b"];
const LEAFY: [&str; 2] = ["tree_broadleaf_a", "tree_broadleaf_b"];
/// Approximate side of a scatter cell, km.
const CELL_KM: f64 = 0.1;
const ROCK_REACH: i64 = 4;
const TREE_REACH: i64 = 9;
/// Kept clear around the landing spot, km.
const CLEARING: f64 = 0.035;
/// Room the ship keeps from anything standing on the ground, km.
const MARGIN: f64 = 0.006;

/// Something tall enough to fly into, as a cylinder standing on the ground.
#[derive(Clone, Copy)]
struct Obstacle {
    /// Its foot, km from the planet's centre in the ship's frame.
    at: DVec3,
    radius: f64,
    height: f64,
}

impl Obstacle {
    /// How far out the ship starts to rise over it.
    fn slope(&self) -> f64 {
        self.height.clamp(0.008, 0.04)
    }

    fn reach(&self) -> f64 {
        self.radius + MARGIN + self.slope()
    }
}

/// Trees, crystals and boulders near the ship. It can never fly into them:
/// it is lifted over their tops as over a hill.
#[derive(Resource, Default)]
pub struct Obstacles(Vec<Obstacle>);

impl Obstacles {
    /// Height the ground is raised by at `pos`, km.
    pub fn lift(&self, pos: DVec3) -> f64 {
        let up = pos.normalize();
        let mut lift: f64 = 0.0;
        for o in &self.0 {
            let d = (o.at - pos).reject_from(up).length();
            if d < o.reach() {
                let t = ((o.reach() - d) / o.slope()).clamp(0.0, 1.0);
                lift = lift.max((o.height + MARGIN) * t * t * (3.0 - 2.0 * t));
            }
        }
        lift
    }
}

pub struct ScatterPlugin;

impl Plugin for ScatterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Obstacles>().add_systems(Startup, load_models).add_systems(
            PostUpdate,
            scatter
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(in_state(AppState::InGame))
                .run_if(resource_exists::<Models>),
        );
    }
}

type Levels = Arc<[Handle<Mesh>; 3]>;

struct Part {
    mesh: Handle<Mesh>,
    source: Handle<StandardMaterial>,
    /// The mesh and two simpler ones for further away.
    levels: Option<Levels>,
    /// The source material adjusted to the current world, in one or more colours.
    tinted: Vec<Handle<StandardMaterial>>,
}

#[derive(Resource)]
struct Models {
    rocks: Vec<Vec<Part>>,
    conifers: Vec<Vec<Part>>,
    leafy: Vec<Vec<Part>>,
    /// Giant glowing mushrooms and crystals of the make-believe world.
    mushrooms: Vec<Vec<Part>>,
    crystals: Vec<Vec<Part>>,
    world: &'static str,
    cells: HashMap<Key, Vec<Entity>>,
    /// Where the ship last came down (planet frame); nothing stands in its way there.
    cleared: Option<DVec3>,
}

/// Position in the planet's frame, km from its centre.
#[derive(Component)]
struct Fixed {
    pos: DVec3,
    turn: Quat,
    /// Radius and height in km, if the ship could bump into it.
    solid: Option<(f64, f64)>,
}

/// Swaps a mesh for a simpler one when it is small on the screen.
#[derive(Component)]
struct Detail {
    levels: Levels,
    /// Distances (render units) at which the second and third mesh take over.
    steps: [f32; 2],
    now: usize,
}

/// The level of detail for a distance. Coming closer, the simpler mesh is kept a little
/// longer, so that nothing flickers between two of them.
fn level(distance: f32, steps: [f32; 2], now: usize) -> usize {
    let past = |i: usize| distance > steps[i] * if now > i { 0.9 } else { 1.0 };
    if past(1) { 2 } else { past(0) as usize }
}

/// Distances at which a model of size 1 gets simpler, in render units: about 90 and 40 pixels
/// tall on a large screen for trees, 40 and 16 for rocks.
const TREE_STEPS: [f32; 2] = [22.0, 50.0];
const ROCK_STEPS: [f32; 2] = [4.0, 10.0];

fn load_models(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let load = |names: &[&str], parts: usize| -> Vec<Vec<Part>> {
        names
            .iter()
            .map(|n| {
                let file = format!("ground/{n}.glb");
                (0..parts)
                    .map(|p| Part {
                        mesh: assets.load(GltfAssetLabel::Primitive { mesh: 0, primitive: p }.from_asset(file.clone())),
                        source: assets.load(
                            GltfAssetLabel::Material { index: p, is_scale_inverted: false }.from_asset(file.clone())
                                .with_label(format!("Material{p}/std")),
                        ),
                        levels: None,
                        tinted: Vec::new(),
                    })
                    .collect()
            })
            .collect()
    };
    let models = Models {
        rocks: load(&ROCKS, 1),
        conifers: load(&CONIFERS, 2),
        leafy: load(&LEAFY, 2),
        mushrooms: mushrooms(&mut meshes, &mut materials),
        crystals: crystals(&mut meshes, &mut materials),
        world: "",
        cells: HashMap::new(),
        cleared: None,
    };
    commands.insert_resource(models);
}

/// A surface of revolution around the Y axis through the given (radius, height) points.
fn lathe(profile: &[(f32, f32)], segments: usize) -> Mesh {
    let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    for (i, &(r, y)) in profile.iter().enumerate() {
        let (a, b) = (profile[i.saturating_sub(1)], profile[(i + 1).min(profile.len() - 1)]);
        let out = Vec2::new(b.1 - a.1, a.0 - b.0).normalize_or(Vec2::Y);
        for s in 0..=segments {
            let (sin, cos) = (s as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
            pos.push([r * cos, y, r * sin]);
            nrm.push([out.x * cos, out.y, out.x * sin]);
        }
    }
    let ring = (segments + 1) as u32;
    for i in 0..profile.len() as u32 - 1 {
        for s in 0..segments as u32 {
            let a = i * ring + s;
            idx.extend([a, a + ring, a + 1, a + 1, a + ring, a + ring + 1]);
        }
    }
    solid(pos, nrm, idx)
}

fn solid(pos: Vec<[f32; 3]>, nrm: Vec<[f32; 3]>, idx: Vec<u32>) -> Mesh {
    let uv = vec![[0.0f32, 0.0]; pos.len()];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

/// Mushrooms as tall as houses, about 1.3 m at size 1, whose caps glow in the dark.
fn mushrooms(meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Vec<Vec<Part>> {
    let stem = materials.add(StandardMaterial {
        base_color: Color::srgb(0.93, 0.9, 0.82),
        emissive: LinearRgba::rgb(0.03, 0.028, 0.022),
        perceptual_roughness: 0.8,
        ..default()
    });
    let caps: Vec<Handle<StandardMaterial>> = [[1.0, 0.16, 0.3], [0.1, 0.8, 0.75], [0.6, 0.25, 1.0], [1.0, 0.5, 0.1], [0.2, 0.4, 1.0]]
        .iter()
        .map(|c: &[f32; 3]| {
            materials.add(StandardMaterial {
                base_color: Color::linear_rgb(c[0] * 0.8, c[1] * 0.8, c[2] * 0.8),
                emissive: LinearRgba::rgb(c[0] * 0.22, c[1] * 0.22, c[2] * 0.22),
                perceptual_roughness: 0.45,
                cull_mode: None,
                double_sided: true,
                ..default()
            })
        })
        .collect();
    let shapes: [(&[(f32, f32)], &[(f32, f32)]); 2] = [
        (
            &[(0.17, -0.2), (0.12, 0.3), (0.09, 0.75), (0.1, 0.85)],
            &[(0.08, 0.84), (0.6, 0.74), (0.66, 0.78), (0.6, 0.96), (0.43, 1.12), (0.22, 1.22), (0.0, 1.25)],
        ),
        (
            &[(0.13, -0.2), (0.09, 0.5), (0.07, 1.15), (0.08, 1.22)],
            &[(0.06, 1.2), (0.3, 0.92), (0.36, 0.95), (0.34, 1.15), (0.24, 1.36), (0.1, 1.5), (0.0, 1.53)],
        ),
    ];
    shapes
        .iter()
        .map(|(a, b)| {
            vec![
                Part { mesh: meshes.add(lathe(a, 10)), source: default(), levels: None, tinted: vec![stem.clone()] },
                Part { mesh: meshes.add(lathe(b, 14)), source: default(), levels: None, tinted: caps.clone() },
            ]
        })
        .collect()
}

/// Clusters of six-sided crystals, about 1 m tall at size 1, lit from within.
fn crystals(meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Vec<Vec<Part>> {
    let glow: Vec<Handle<StandardMaterial>> = [[0.1, 0.9, 1.0], [1.0, 0.2, 0.8], [1.0, 0.7, 0.15], [0.55, 0.3, 1.0], [0.3, 1.0, 0.5]]
        .iter()
        .map(|c: &[f32; 3]| {
            materials.add(StandardMaterial {
                base_color: Color::linear_rgb(c[0] * 0.45, c[1] * 0.45, c[2] * 0.45),
                // Not scaled by the camera's exposure: a soft glow by day, bright at night.
                emissive: LinearRgba::rgb(c[0] * 0.4, c[1] * 0.4, c[2] * 0.4),
                perceptual_roughness: 0.12,
                reflectance: 0.9,
                ..default()
            })
        })
        .collect();
    (0..3u64)
        .map(|kind| {
            let mut rng = Rng(kind * 7919 + 13);
            let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
            let shards = 5 + kind as usize * 2;
            for i in 0..shards {
                // One tall shard in the middle, shorter ones leaning outwards around it.
                let lean = if i == 0 { 0.08 } else { 0.25 + 0.5 * rng.next() as f32 };
                let turn = rng.next() as f32 * std::f32::consts::TAU;
                let axis = Vec3::new(lean * turn.cos(), 1.0, lean * turn.sin()).normalize();
                let length = if i == 0 { 1.0 } else { 0.35 + 0.45 * rng.next() as f32 };
                let radius = length * (0.1 + 0.06 * rng.next() as f32);
                let base = Vec3::new(turn.cos(), 0.0, turn.sin()) * if i == 0 { 0.0 } else { 0.16 } - axis * 0.15;
                let side = axis.any_orthonormal_vector();
                let corner = |k: usize, along: f32| {
                    let a = k as f32 / 6.0 * std::f32::consts::TAU;
                    base + axis * along + (side * a.cos() + axis.cross(side) * a.sin()) * radius
                };
                let tip = base + axis * (length + 0.15);
                let mut face = |v: [Vec3; 3]| {
                    let n = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or(axis);
                    for p in v {
                        idx.push(pos.len() as u32);
                        pos.push(p.to_array());
                        nrm.push(n.to_array());
                    }
                };
                for k in 0..6 {
                    let (a, b) = (corner(k, 0.0), corner(k + 1, 0.0));
                    let (c, d) = (corner(k, length * 0.8), corner(k + 1, length * 0.8));
                    face([a, c, b]);
                    face([b, c, d]);
                    face([c, tip, d]);
                }
            }
            vec![Part { mesh: meshes.add(solid(pos, nrm, idx)), source: default(), levels: None, tinted: glow.clone() }]
        })
        .collect()
}

/// The same picture in another colour, keeping its light and shade.
fn recolour(image: &Image, tint: [f32; 3]) -> Option<Image> {
    let srgb = matches!(image.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm);
    let data = image.data.as_ref().filter(|_| srgb)?;
    let mut out = image.clone();
    let mut pixels = data.clone();
    let light = |px: &[u8]| (0.3 * px[0] as f32 + 0.6 * px[1] as f32 + 0.1 * px[2] as f32) / 255.0;
    let (mut sum, mut count) = (0.0, 0.0f32);
    for px in pixels.chunks_exact(4).filter(|px| px[3] > 128) {
        sum += light(px);
        count += 1.0;
    }
    let usual = (sum / count.max(1.0)).max(0.02);
    for px in pixels.chunks_exact_mut(4) {
        // Veins, edges and shadows of the photo stay; only the hue changes.
        let l = light(px);
        let shade = (l / usual).powf(1.5).clamp(0.14, 1.7) * 0.78;
        let warm = (px[0] as f32 - px[2] as f32) / 255.0 / l.max(0.05) - 0.3;
        for (i, (c, t)) in px.iter_mut().zip(tint).enumerate() {
            let vary = 1.0 + warm * [0.25, 0.0, -0.25][i];
            *c = ((t * shade * vary).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    out.data = Some(pixels);
    Some(out)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as f64) / (1u64 << 31) as f64
    }
}

fn scatter(
    mut commands: Commands,
    surface: Option<Res<Surface>>,
    mut models: ResMut<Models>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut items: Query<(&Fixed, &mut Transform, &mut Visibility)>,
    mut detailed: Query<(&Fixed, &mut Detail, &mut Mesh3d)>,
    mut obstacles: ResMut<Obstacles>,
    #[cfg(feature = "autoplay")] full: Option<Res<super::FullDetail>>,
) {
    obstacles.0.clear();
    let Some(s) = surface else {
        // `SurfaceEntity` removes the items themselves.
        models.cells.clear();
        models.world = "";
        return;
    };
    let Some(field) = s.field.as_ref().filter(|f| !f.body.gas) else { return };
    let rot = s.rotation;
    let turned = rot.as_quat();
    let settled = matches!(s.phase, Phase::Landed | Phase::Landing { refined: true, .. });
    if settled {
        models.cleared = Some(match s.phase {
            Phase::Landing { target, .. } => target,
            _ => s.to_planet(s.up()),
        });
    } else if models.cleared.is_some_and(|c| (rot * c).angle_between(s.pos) * s.radius > 0.3) {
        // Well away again: the clearing grows over.
        models.cleared = None;
    }
    let spot = models.cleared.map(|c| rot * c);
    for (f, mut t, mut v) in &mut items {
        let at = rot * f.pos;
        let translation = ((at - s.pos) * UNITS_PER_KM).as_vec3();
        t.set_if_neq(Transform { translation, rotation: turned * f.turn, ..*t });
        let obstacle = f.solid.map(|(radius, height)| Obstacle { at, radius, height });
        let room = CLEARING + obstacle.map_or(0.0, |o| o.reach());
        let blocked = spot.is_some_and(|c| (at - c * at.length()).length() < room);
        v.set_if_neq(if blocked { Visibility::Hidden } else { Visibility::Inherited });
        if let Some(o) = obstacle.filter(|o| !blocked && (at - s.pos).length() < 0.6 + o.height) {
            obstacles.0.push(o);
        }
    }

    #[cfg(feature = "autoplay")]
    let full = full.is_some();
    #[cfg(not(feature = "autoplay"))]
    let full = false;
    for (f, mut d, mut mesh) in &mut detailed {
        let distance = ((rot * f.pos - s.pos).length() * UNITS_PER_KM) as f32;
        let now = if full { 0 } else { level(distance, d.steps, d.now) };
        if now != d.now {
            d.now = now;
            mesh.0 = d.levels[now].clone();
        }
    }

    if models.world != s.body.name {
        let Models { rocks, conifers, leafy, world, .. } = &mut *models;
        let icy = matches!(s.body.ground, Ground::Ice | Ground::Snow);
        // The rock photo is mid-grey; bring it to the local ground colour.
        let rock = Color::linear_rgb(s.body.tone.x * 3.0, s.body.tone.y * 3.0, s.body.tone.z * 3.0);
        for (set, tint) in [(rocks, rock), (conifers, Color::WHITE), (leafy, Color::WHITE)] {
            for part in set.iter_mut().flatten() {
                let Some(m) = materials.get(&part.source) else { return };
                let mut m = m.clone();
                if part.levels.is_none() {
                    let Some(mesh) = meshes.get(&part.mesh) else { return };
                    let simpler = if matches!(m.alpha_mode, AlphaMode::Mask(_)) {
                        Some([simplify::thin_out(mesh, 0.42), simplify::thin_out(mesh, 0.16)])
                    } else if tint == rock {
                        Some([simplify::cluster(mesh, 11), simplify::cluster(mesh, 6)])
                    } else {
                        None // trunks are simple already
                    };
                    if let Some([Some(a), Some(b)]) = simpler {
                        part.levels = Some(Arc::new([part.mesh.clone(), meshes.add(a), meshes.add(b)]));
                    }
                }
                m.base_color = tint;
                if icy {
                    // Blocks of ice, not brown stone.
                    m.base_color_texture = None;
                    m.base_color = Color::linear_rgb(s.body.tone.x, s.body.tone.y, s.body.tone.z);
                    m.perceptual_roughness = 0.45;
                }
                let leaves = matches!(m.alpha_mode, AlphaMode::Mask(_));
                if leaves {
                    // The models already contain both sides of each leaf.
                    m.diffuse_transmission = 0.25;
                }
                part.tinted.clear();
                if s.body.fantasy && tint == Color::WHITE {
                    if leaves {
                        // Leaves of every colour, which glow a little at night.
                        let picture = m.base_color_texture.as_ref().and_then(|h| images.get(h)).cloned();
                        for c in aphora::LEAVES {
                            let mut m = m.clone();
                            match picture.as_ref().and_then(|p| recolour(p, c)) {
                                Some(p) => m.base_color_texture = Some(images.add(p)),
                                None => m.base_color = Color::linear_rgb(c[0] * 2.0, c[1] * 2.0, c[2] * 2.0),
                            }
                            m.emissive = LinearRgba::rgb(c[0] * 0.02, c[1] * 0.02, c[2] * 0.02);
                            m.emissive_texture = m.base_color_texture.clone();
                            part.tinted.push(materials.add(m));
                        }
                        continue;
                    }
                    // Pale, silvery bark.
                    m.base_color = Color::linear_rgb(1.9, 1.75, 2.1);
                }
                part.tinted.push(materials.add(m));
            }
        }
        *world = s.body.name;
    }

    let here = s.to_planet(s.up());
    let depth = (s.radius * std::f64::consts::FRAC_PI_2 / CELL_KM).log2().round() as u8;
    let centre = Key::containing(here, depth);
    let near = s.clearance < 2.5;
    let wet = field.body.has_ocean;
    let reach = if wet { TREE_REACH } else { ROCK_REACH };

    let gone: Vec<Key> =
        models.cells.keys().filter(|k| !near || k.distance(centre) > reach as u32 + 2).copied().collect();
    for k in gone {
        for e in models.cells.remove(&k).unwrap_or_default() {
            commands.entity(e).try_despawn();
        }
    }
    if !near {
        return;
    }

    // Fill a few cells per frame, nearest first.
    let mut todo: Vec<(i64, Key)> = Vec::new();
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            if let Some(k) = centre.offset(dx, dy)
                && !models.cells.contains_key(&k)
            {
                todo.push((dx * dx + dy * dy, k));
            }
        }
    }
    todo.sort_by_key(|t| t.0);
    for (d2, key) in todo.into_iter().take(8) {
        let mut spawned = Vec::new();
        let mut rng = Rng(hash(key.x as i64, key.y as i64, key.face as i64, 77));
        for _ in 0..4 {
            rng.next();
        }
        let mut place = |rng: &mut Rng, set: &[Vec<Part>], solid: (f64, f64), size: f64, sink: f64, max_slope: f64, range: f32, shadow: bool, needs: &dyn Fn(DVec3, f64, f64) -> Option<usize>| {
            let dir = key.dir(rng.next(), rng.next());
            let sample = field.surface(dir);
            if wet && sample.ground < 0.003 {
                return;
            }
            let normal = field.normal(dir, 0.006);
            if normal.dot(dir) < max_slope {
                return;
            }
            let Some(colour) = needs(dir, sample.ground, rng.next()) else { return };
            let solid_rock = std::ptr::eq(set, models.rocks.as_slice());
            let model = &set[(rng.next() * set.len() as f64) as usize % set.len()];
            let (east, north) = tangents(dir);
            let upright = if sink > 0.0 { dir.lerp(normal, 0.7).normalize() } else { dir };
            let side = (east * (upright.dot(dir)) + north * 1e-6).reject_from(upright).normalize();
            let basis = bevy::math::DMat3::from_cols(side, upright, side.cross(upright));
            let turn = DQuat::from_mat3(&basis) * DQuat::from_rotation_y(rng.next() * std::f64::consts::TAU);
            let pos = dir * (field.radius + sample.height - size * sink / 1000.0);
            // Metres at size 1; pebbles are not worth steering around.
            let mut solid = Some((solid.0 * size / 1000.0, solid.1 * size / 1000.0)).filter(|o| o.1 > 0.0012);
            for part in model {
                let mut e = commands.spawn((
                    Mesh3d(part.mesh.clone()),
                    MeshMaterial3d(part.tinted[colour % part.tinted.len()].clone()),
                    // Sizes are in metres; 1 render unit is 10 m.
                    Transform::from_translation(((rot * pos - s.pos) * UNITS_PER_KM).as_vec3())
                        .with_rotation(turned * turn.as_quat())
                        .with_scale(Vec3::splat((size * UNITS_PER_KM / 1000.0) as f32)),
                    Visibility::Inherited,
                    VisibilityRange::abrupt(0.0, range),
                    Fixed { pos, turn: turn.as_quat(), solid: solid.take() },
                    SurfaceEntity,
                ));
                if !shadow {
                    e.insert(NotShadowCaster);
                }
                if let Some(levels) = &part.levels {
                    let steps = if solid_rock { ROCK_STEPS } else { TREE_STEPS };
                    e.insert(Detail { levels: levels.clone(), steps: steps.map(|s| s * size as f32), now: 0 });
                }
                spawned.push(e.id());
            }
        };

        if d2 <= ROCK_REACH * ROCK_REACH {
            let count = if wet { 4 } else { 13 };
            for _ in 0..count {
                // Many pebbles, few boulders.
                let size = 0.35 + 0.9 * rng.next() + 7.0 * rng.next().powi(14);
                place(&mut rng, &models.rocks, (0.5, 0.5), size, 0.12, 0.75, (size * 24.0) as f32, size > 1.6, &|_, _, _| Some(0));
            }
        }
        if field.body.fantasy {
            let seed = field.seed();
            let at = |d: DVec3| d * field.radius;
            // A second number drawn from the first, so neighbours differ.
            let also = |r: f64, k: f64| (r * k).fract();
            for _ in 0..12 {
                // Mostly ordinary trees, and now and then an ancient giant.
                let size = 0.9 + 0.9 * rng.next() + 4.0 * rng.next().powi(10);
                let range = 110.0 * (size as f32 / 1.4).max(1.0);
                let leaf = |d: DVec3, r: f64| ((aphora::leaf_hue(at(d), seed) + also(r, 977.0) * 0.42) * aphora::LEAVES.len() as f64) as usize;
                let conifer = |h: f64, r: f64| h > 1.1 || also(r, 131.0) < 0.22;
                place(&mut rng, &models.conifers, (2.8, 12.3), size, 0.0, 0.8, range, true, &|d, h, r| {
                    (conifer(h, r) && aphora::forest(at(d), h, seed) > r).then(|| leaf(d, r))
                });
                place(&mut rng, &models.leafy, (4.6, 10.5), size, 0.0, 0.85, range, true, &|d, h, r| {
                    (!conifer(h, r) && aphora::forest(at(d), h, seed) > r).then(|| leaf(d, r))
                });
            }
            for _ in 0..3 {
                let size = 1.2 + 3.5 * rng.next() + 12.0 * rng.next().powi(8);
                let range = 90.0 * (size as f32 / 3.0).max(1.0);
                place(&mut rng, &models.mushrooms, (0.66, 1.55), size, 0.0, 0.8, range, size > 3.0, &|d, h, r| {
                    (h < 2.2 && aphora::forest(at(d), h, seed) * 0.5 + 0.04 > r).then(|| (also(r, 613.0) * 5.0) as usize)
                });
                let size = 0.8 + 3.0 * rng.next() + 14.0 * rng.next().powi(9);
                let range = 110.0 * (size as f32 / 3.0).max(1.0);
                place(&mut rng, &models.crystals, (0.75, 1.2), size, 0.08, 0.55, range, size > 3.0, &|d, _, r| {
                    let region = aphora::crystals(at(d), seed);
                    // Each field of crystals has its own colour, with a few strays.
                    let colour = (aphora::leaf_hue(at(d) * 0.37, seed) * 5.0 + also(r, 389.0) * 1.3) as usize;
                    (region * 0.55 > r).then_some(colour)
                });
            }
        } else if wet {
            for _ in 0..9 {
                let size = 0.75 + 0.6 * rng.next();
                let conifer = |d: DVec3, h: f64| d.y.abs() > 0.66 || h > 0.9;
                place(&mut rng, &models.conifers, (2.8, 12.3), size, 0.0, 0.8, 110.0, true, &|d, h, r| {
                    (conifer(d, h) && field.greenery(d, h) > r).then_some(0)
                });
                place(&mut rng, &models.leafy, (4.6, 10.5), size, 0.0, 0.85, 110.0, true, &|d, h, r| {
                    (!conifer(d, h) && field.greenery(d, h) > r).then_some(0)
                });
            }
        }
        models.cells.insert(key, spawned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_drops_with_distance_without_flickering() {
        let steps = [20.0, 50.0];
        assert_eq!([5.0, 30.0, 80.0].map(|d| level(d, steps, 0)), [0, 1, 2]);
        // Just inside a limit, whatever is shown stays.
        assert_eq!((level(19.0, steps, 0), level(19.0, steps, 1)), (0, 1));
        assert_eq!((level(48.0, steps, 1), level(48.0, steps, 2)), (1, 2));
        assert_eq!(level(10.0, steps, 2), 0);
    }
}
