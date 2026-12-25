//! Dragons that come to fly alongside visitors in Aphora's clouds.

use bevy::gltf::GltfAssetLabel;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;

use super::height::tangents;
use super::{Surface, SurfaceEntity};
use crate::resources::AppState;

/// Heights (km) between which the dragons fade in.
const COMPANY: std::ops::Range<f64> = 25.0..45.0;

pub struct DragonsPlugin;

impl Plugin for DragonsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, load_skin).add_systems(Update, dress).add_systems(
            PostUpdate,
            accompany
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(in_state(AppState::InGame))
                .run_if(resource_exists::<Surface>),
        );
    }
}

/// The model file lost its textures, so the skin is put on when a dragon appears.
#[derive(Resource)]
struct Skin(Handle<StandardMaterial>);

fn load_skin(mut commands: Commands, assets: Res<AssetServer>, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(Skin(materials.add(StandardMaterial {
        // The skin was painted very dark.
        base_color: Color::linear_rgb(3.4, 3.0, 3.2),
        base_color_texture: Some(assets.load("models/dragons/textures/Dragon_ground_color.jpg")),
        perceptual_roughness: 0.55,
        double_sided: true,
        cull_mode: None,
        ..default()
    })));
}

/// Dragons are the only animated (skinned) meshes in the game.
fn dress(
    skin: Res<Skin>,
    mut fresh: Query<&mut MeshMaterial3d<StandardMaterial>, (With<SkinnedMesh>, Added<MeshMaterial3d<StandardMaterial>>)>,
) {
    for mut m in &mut fresh {
        m.0 = skin.0.clone();
    }
}

/// Circles around the ship; distances in render units of 10 m.
#[derive(Component, Clone, Copy)]
struct Companion {
    distance: f32,
    height: f32,
    pace: f32,
    phase: f32,
    size: f32,
}

const FLOCK: [Companion; 5] = [
    Companion { distance: 13.0, height: 1.5, pace: 0.24, phase: 3.6, size: 0.034 },
    Companion { distance: 19.0, height: 5.0, pace: -0.19, phase: 4.4, size: 0.05 },
    Companion { distance: 30.0, height: -3.0, pace: 0.15, phase: 5.2, size: 0.045 },
    Companion { distance: 46.0, height: 8.0, pace: -0.11, phase: 0.4, size: 0.08 },
    Companion { distance: 70.0, height: 3.0, pace: 0.08, phase: 2.0, size: 0.06 },
];

fn accompany(
    mut commands: Commands,
    time: Res<Time>,
    surface: Res<Surface>,
    assets: Res<AssetServer>,
    mut lead: Local<Vec3>,
    mut dragons: Query<(&Companion, &mut Transform)>,
) {
    if surface.body.name != "Aphora" {
        return;
    }
    let near = 1.0 - ((surface.clearance - COMPANY.start) / (COMPANY.end - COMPANY.start)).clamp(0.0, 1.0) as f32;
    if near > 0.0 && dragons.is_empty() {
        let scene = assets.load(GltfAssetLabel::Scene(0).from_asset("models/dragon.glb"));
        for c in FLOCK {
            commands.spawn((
                c,
                WorldAssetRoot(scene.clone()),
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
    // The flock circles a point ahead of the ship, where it is easy to see.
    let heading = surface.vel.as_vec3().reject_from(up).normalize_or(north);
    *lead = lead.lerp(heading, 1.0 - (-0.7 * time.delta_secs()).exp());
    let middle = *lead * 24.0;
    for (c, mut at) in &mut dragons {
        let place = |t: f32| {
            let a = c.phase + c.pace * t;
            let r = c.distance * (1.0 + 0.18 * (t * 0.31 + c.phase).sin());
            middle + east * a.cos() * r + north * a.sin() * r + up * (c.height + 1.6 * (t * 0.45 + c.phase * 2.0).sin())
        };
        let here = place(t);
        let ahead = (place(t + 0.05) - here).normalize_or(east);
        // Lean into the turn.
        let inward = (middle - here).reject_from(up).normalize_or_zero();
        let roof = (up + inward * 0.35).normalize();
        at.translation = here;
        // The model looks along +Z.
        at.rotation = Transform::IDENTITY.looking_to(-ahead, roof).rotation;
        at.scale = Vec3::splat(c.size * near);
    }
}
