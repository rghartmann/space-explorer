//! Rocks and trees around the ship when it is near the ground.

use std::collections::HashMap;

use bevy::camera::visibility::VisibilityRange;
use bevy::gltf::GltfAssetLabel;
use bevy::light::NotShadowCaster;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;

use super::bodies::Ground;
use super::flight::Phase;
use super::height::{hash, tangents};
use super::terrain::Key;
use super::{Surface, SurfaceEntity, UNITS_PER_KM};
use crate::resources::AppState;

const ROCKS: [&str; 4] = ["rock_a", "rock_b", "rock_c", "rock_d"];
const CONIFERS: [&str; 2] = ["tree_conifer_a", "tree_conifer_b"];
const LEAFY: [&str; 2] = ["tree_broadleaf_a", "tree_broadleaf_b"];
/// Approximate side of a scatter cell, km.
const CELL_KM: f64 = 0.1;
const ROCK_REACH: i64 = 4;
const TREE_REACH: i64 = 9;
/// Kept clear around the landing spot, km.
const CLEARING: f64 = 0.017;

pub struct ScatterPlugin;

impl Plugin for ScatterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, load_models).add_systems(
            PostUpdate,
            scatter
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(in_state(AppState::InGame))
                .run_if(resource_exists::<Models>),
        );
    }
}

struct Part {
    mesh: Handle<Mesh>,
    source: Handle<StandardMaterial>,
    /// The source material adjusted to the current world.
    tinted: Handle<StandardMaterial>,
}

#[derive(Resource)]
struct Models {
    rocks: Vec<Vec<Part>>,
    conifers: Vec<Vec<Part>>,
    leafy: Vec<Vec<Part>>,
    world: &'static str,
    cells: HashMap<Key, Vec<Entity>>,
}

/// Position in the planet's frame, km from its centre.
#[derive(Component)]
struct Fixed {
    pos: DVec3,
    turn: Quat,
}

fn load_models(mut commands: Commands, assets: Res<AssetServer>) {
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
                        tinted: default(),
                    })
                    .collect()
            })
            .collect()
    };
    let models = Models {
        rocks: load(&ROCKS, 1),
        conifers: load(&CONIFERS, 2),
        leafy: load(&LEAFY, 2),
        world: "",
        cells: HashMap::new(),
    };
    commands.insert_resource(models);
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
    mut items: Query<(&Fixed, &mut Transform, &mut Visibility)>,
) {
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
    let spot = match s.phase {
        Phase::Landing { target, .. } => rot * target * s.pos.length(),
        _ => s.pos,
    };
    for (f, mut t, mut v) in &mut items {
        let at = rot * f.pos;
        t.translation = ((at - s.pos) * UNITS_PER_KM).as_vec3();
        t.rotation = turned * f.turn;
        let blocked = settled && (at - spot).length() < CLEARING;
        v.set_if_neq(if blocked { Visibility::Hidden } else { Visibility::Inherited });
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
                m.base_color = tint;
                if icy {
                    // Blocks of ice, not brown stone.
                    m.base_color_texture = None;
                    m.base_color = Color::linear_rgb(s.body.tone.x, s.body.tone.y, s.body.tone.z);
                    m.perceptual_roughness = 0.45;
                }
                if matches!(m.alpha_mode, AlphaMode::Mask(_)) {
                    // The models already contain both sides of each leaf.
                    m.diffuse_transmission = 0.25;
                }
                part.tinted = materials.add(m);
            }
        }
        *world = s.body.name;
    }

    let here = s.to_planet(s.up());
    let depth = (s.radius * std::f64::consts::FRAC_PI_2 / CELL_KM).log2().round() as u8;
    let centre = Key::containing(here, depth);
    let near = s.clearance < 2.5;
    let reach = if field.body.has_ocean { TREE_REACH } else { ROCK_REACH };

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
        let mut place = |rng: &mut Rng, set: &[Vec<Part>], size: f64, sink: f64, max_slope: f64, range: f32, shadow: bool, needs: &dyn Fn(DVec3, f64, f64) -> bool| {
            let dir = key.dir(rng.next(), rng.next());
            let sample = field.surface(dir);
            if field.body.has_ocean && sample.ground < 0.003 {
                return;
            }
            let normal = field.normal(dir, 0.006);
            if normal.dot(dir) < max_slope || !needs(dir, sample.ground, rng.next()) {
                return;
            }
            let model = &set[(rng.next() * set.len() as f64) as usize % set.len()];
            let (east, north) = tangents(dir);
            let upright = if sink > 0.0 { dir.lerp(normal, 0.7).normalize() } else { dir };
            let side = (east * (upright.dot(dir)) + north * 1e-6).reject_from(upright).normalize();
            let basis = bevy::math::DMat3::from_cols(side, upright, side.cross(upright));
            let turn = DQuat::from_mat3(&basis) * DQuat::from_rotation_y(rng.next() * std::f64::consts::TAU);
            let pos = dir * (field.radius + sample.height - size * sink / 1000.0);
            for part in model {
                let mut e = commands.spawn((
                    Mesh3d(part.mesh.clone()),
                    MeshMaterial3d(part.tinted.clone()),
                    // Sizes are in metres; 1 render unit is 10 m.
                    Transform::from_translation(((rot * pos - s.pos) * UNITS_PER_KM).as_vec3())
                        .with_rotation(turned * turn.as_quat())
                        .with_scale(Vec3::splat((size * UNITS_PER_KM / 1000.0) as f32)),
                    Visibility::Inherited,
                    VisibilityRange::abrupt(0.0, range),
                    Fixed { pos, turn: turn.as_quat() },
                    SurfaceEntity,
                ));
                if !shadow {
                    e.insert(NotShadowCaster);
                }
                spawned.push(e.id());
            }
        };

        if d2 <= ROCK_REACH * ROCK_REACH {
            let count = if field.body.has_ocean { 4 } else { 13 };
            for _ in 0..count {
                // Many pebbles, few boulders.
                let size = 0.35 + 0.9 * rng.next() + 7.0 * rng.next().powi(14);
                place(&mut rng, &models.rocks, size, 0.12, 0.75, (size * 24.0) as f32, size > 1.6, &|_, _, _| true);
            }
        }
        if field.body.has_ocean {
            for _ in 0..9 {
                let size = 0.75 + 0.6 * rng.next();
                let conifer = |d: DVec3, h: f64| d.y.abs() > 0.66 || h > 0.9;
                place(&mut rng, &models.conifers, size, 0.0, 0.8, 110.0, true, &|d, h, r| {
                    conifer(d, h) && field.greenery(d, h) > r
                });
                place(&mut rng, &models.leafy, size, 0.0, 0.85, 110.0, true, &|d, h, r| {
                    !conifer(d, h) && field.greenery(d, h) > r
                });
            }
        }
        models.cells.insert(key, spawned);
    }
}
