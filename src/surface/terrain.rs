//! Planet terrain as a cube-sphere quadtree. The same mesh covers the view from
//! orbit and the ground under the landing gear, so nothing swaps on the way down.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use super::height::HeightField;
use super::materials::TerrainMaterial;
use super::{SurfaceEntity, UNITS_PER_KM};

/// Grid cells along each side of a patch.
const CELLS: usize = 64;
/// A patch splits when the viewer is closer than this many patch lengths.
const SPLIT: f64 = 1.45;
const MAX_IN_FLIGHT: usize = 24;
const UPLOADS_PER_FRAME: usize = 10;
const CACHE_LIMIT: usize = 900;
/// Repeat distance (km) of the ground-texture coordinates: 4 m x 8^5.
const DETAIL_PERIOD: f64 = 131.072;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub face: u8,
    pub depth: u8,
    pub x: u32,
    pub y: u32,
}

/// Each face is (right, up, forward) with right x up = forward.
fn axes(face: u8) -> (DVec3, DVec3, DVec3) {
    match face {
        0 => (DVec3::NEG_Z, DVec3::Y, DVec3::X),
        1 => (DVec3::Z, DVec3::Y, DVec3::NEG_X),
        2 => (DVec3::X, DVec3::NEG_Z, DVec3::Y),
        3 => (DVec3::X, DVec3::Z, DVec3::NEG_Y),
        4 => (DVec3::X, DVec3::Y, DVec3::Z),
        _ => (DVec3::NEG_X, DVec3::Y, DVec3::NEG_Z),
    }
}

impl Key {
    /// The patch of the given depth that contains `dir`.
    pub fn containing(dir: DVec3, depth: u8) -> Key {
        let face = (0..6).max_by(|a, b| axes(*a).2.dot(dir).total_cmp(&axes(*b).2.dot(dir))).unwrap_or(0);
        let (r, t, f) = axes(face);
        let n = (1u64 << depth) as f64;
        let cell = |c: f64| {
            let u = (c / f.dot(dir)).atan() / std::f64::consts::FRAC_PI_2 + 0.5;
            (u * n).clamp(0.0, n - 1.0) as u32
        };
        Key { face, depth, x: cell(r.dot(dir)), y: cell(t.dot(dir)) }
    }

    /// Neighbour on the same cube face, if there is one.
    pub fn offset(self, dx: i64, dy: i64) -> Option<Key> {
        let n = 1i64 << self.depth;
        let (x, y) = (self.x as i64 + dx, self.y as i64 + dy);
        ((0..n).contains(&x) && (0..n).contains(&y)).then_some(Key { x: x as u32, y: y as u32, ..self })
    }

    /// Cells between two patches of the same depth; huge across faces.
    pub fn distance(self, o: Key) -> u32 {
        if self.face != o.face || self.depth != o.depth {
            return u32::MAX;
        }
        self.x.abs_diff(o.x).max(self.y.abs_diff(o.y))
    }

    fn child(self, i: u32) -> Key {
        Key {
            face: self.face,
            depth: self.depth + 1,
            x: self.x * 2 + (i & 1),
            y: self.y * 2 + (i >> 1),
        }
    }

    /// Direction for patch coordinates in `0..1`.
    pub fn dir(self, u: f64, v: f64) -> DVec3 {
        let n = (1u64 << self.depth) as f64;
        let warp = |t: f64| ((t * 2.0 - 1.0) * std::f64::consts::FRAC_PI_4).tan();
        let a = warp((self.x as f64 + u) / n);
        let b = warp((self.y as f64 + v) / n);
        let (r, t, f) = axes(self.face);
        (f + r * a + t * b).normalize()
    }

    fn size_km(self, radius: f64) -> f64 {
        radius * std::f64::consts::FRAC_PI_2 / (1u64 << self.depth) as f64
    }
}

struct PatchData {
    centre: DVec3,
    /// Distance of its highest point from the planet's centre, km.
    top: f64,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    cover: Vec<[f32; 2]>,
    detail: Vec<[f32; 4]>,
    /// Straight up from the planet centre, in the tangent slot.
    ups: Vec<[f32; 4]>,
}

fn build_patch(field: &HeightField, key: Key) -> PatchData {
    let n = CELLS + 1;
    let w = n + 2; // one extra ring for seamless normals
    let spacing = key.size_km(field.radius) / CELLS as f64;
    let mid = key.dir(0.5, 0.5);
    let centre = mid * (field.radius + field.sample(mid, spacing).height);

    let mut pts = Vec::with_capacity(w * w);
    let mut ground = Vec::with_capacity(w * w);
    let mut heights = Vec::with_capacity(w * w);
    for j in 0..w {
        for i in 0..w {
            let d = key.dir((i as f64 - 1.0) / CELLS as f64, (j as f64 - 1.0) / CELLS as f64);
            let s = field.sample(d, spacing);
            pts.push(d * (field.radius + s.height));
            ground.push(s.ground);
            heights.push(s.height);
        }
    }

    let top = pts.iter().map(|p| p.length()).fold(0.0, f64::max);
    let period = |v: DVec3| v - (v / DETAIL_PERIOD).floor() * DETAIL_PERIOD;
    let base = period(centre);
    let total = n * n + 4 * n;
    let mut out = PatchData {
        centre,
        top,
        positions: Vec::with_capacity(total),
        normals: Vec::with_capacity(total),
        uvs: Vec::with_capacity(total),
        cover: Vec::with_capacity(total),
        detail: Vec::with_capacity(total),
        ups: Vec::with_capacity(total),
    };
    let mut push = |i: usize, j: usize, drop: f64| {
        let k = (j + 1) * w + i + 1;
        let p = pts[k];
        let up = p.normalize();
        let nrm = (pts[k + 1] - pts[k - 1]).cross(pts[k + w] - pts[k - w]).normalize();
        let rel = p - up * drop - centre;
        out.positions.push((rel * UNITS_PER_KM).as_vec3().to_array());
        out.normals.push(nrm.as_vec3().to_array());
        out.uvs.push([ground[k] as f32, heights[k] as f32]);
        out.cover.push(field.canopy(up, ground[k], spacing));
        // Texture coordinates in metres.
        let t = ((base + (p - centre)) * 1000.0).as_vec3();
        out.detail.push([t.x, t.y, t.z, 1.0]);
        out.ups.push(up.as_vec3().extend(1.0).to_array());
    };
    for j in 0..n {
        for i in 0..n {
            push(i, j, 0.0);
        }
    }
    // Skirts hide hairline gaps between patches of different detail.
    let drop = spacing * 1.5;
    for i in 0..n {
        push(i, 0, drop);
    }
    for i in 0..n {
        push(i, CELLS, drop);
    }
    for j in 0..n {
        push(0, j, drop);
    }
    for j in 0..n {
        push(CELLS, j, drop);
    }
    out
}

fn patch_indices() -> Vec<u32> {
    let n = (CELLS + 1) as u32;
    let c = CELLS as u32;
    let mut idx = Vec::with_capacity(CELLS * CELLS * 6 + CELLS * 24);
    for j in 0..c {
        for i in 0..c {
            let a = j * n + i;
            idx.extend([a, a + 1, a + n, a + 1, a + n + 1, a + n]);
        }
    }
    let grid = n * n;
    let mut skirt = |edge: &dyn Fn(u32) -> u32, start: u32, flip: bool| {
        for i in 0..c {
            let (a, b) = (edge(i), edge(i + 1));
            let (s, t) = (start + i, start + i + 1);
            if flip {
                idx.extend([a, b, s, b, t, s]);
            } else {
                idx.extend([a, s, b, b, s, t]);
            }
        }
    };
    skirt(&|i| i, grid, false);
    skirt(&|i| c * n + i, grid + n, true);
    skirt(&|i| i * n, grid + 2 * n, true);
    skirt(&|i| i * n + c, grid + 3 * n, false);
    idx
}

struct Patch {
    entity: Entity,
    last_used: u32,
    top: f64,
}

#[derive(Component)]
pub struct TerrainPatch {
    pub centre: DVec3,
}

#[derive(Resource)]
pub struct Terrain {
    field: Arc<HeightField>,
    material: Handle<TerrainMaterial>,
    patches: HashMap<Key, Patch>,
    tasks: HashMap<Key, Task<PatchData>>,
    indices: Vec<u16>,
    max_depth: u8,
    frame: u32,
    shown: Vec<Key>,
    /// No ground anywhere lies deeper than this, km from the centre.
    floor: f64,
}

impl Terrain {
    pub fn new(field: Arc<HeightField>, material: Handle<TerrainMaterial>) -> Self {
        // Finest cells are about 2-4 m; cloud decks do not need that.
        let finest = if field.body.gas { 0.5 } else { 0.0025 };
        let cells = field.radius * std::f64::consts::FRAC_PI_2 / (CELLS as f64 * finest);
        let low = if field.body.has_ocean { -1.0 } else { field.body.relief().0 };
        Self {
            floor: field.radius * field.body.shape.min_element() + low,
            max_depth: cells.log2().ceil().clamp(2.0, 20.0) as u8,
            field,
            material,
            patches: HashMap::new(),
            tasks: HashMap::new(),
            indices: patch_indices().into_iter().map(|i| i as u16).collect(),
            frame: 0,
            shown: Vec::new(),
        }
    }

    /// True once the whole globe can be drawn.
    pub fn covers_globe(&self) -> bool {
        (0..6).all(|face| self.patches.contains_key(&Key { face, depth: 0, x: 0, y: 0 }))
    }

    #[cfg(feature = "autoplay")]
    pub fn is_settled(&self) -> bool {
        self.covers_globe() && self.tasks.is_empty()
    }

    #[cfg(feature = "autoplay")]
    pub fn patch_count(&self) -> usize {
        self.shown.len()
    }

    fn wants_split(&self, key: Key, eye: DVec3) -> bool {
        if key.depth >= self.max_depth {
            return false;
        }
        let size = key.size_km(self.field.radius);
        let r = self.field.radius;
        let dir = key.dir(0.5, 0.5);
        // Skip refining ground hidden below the horizon.
        let eye_r = eye.length();
        let horizon = (r * self.field.body.shape.min_element() / eye_r).clamp(-1.0, 1.0).acos() + 0.09;
        let angle = (eye / eye_r).dot(dir).clamp(-1.0, 1.0).acos();
        if angle - size * 0.71 / r > horizon {
            return false;
        }
        let bulge = self.field.body.bulge(dir, r);
        let (low, high) = self.field.body.relief();
        let ground = r + bulge + (eye_r - r - bulge).clamp(low, high);
        let dist = (eye - dir * ground).length() - size * 0.5;
        dist < size * SPLIT
    }

    /// True if the curve of the planet itself hides a patch whose highest point is `top`.
    fn beyond_horizon(&self, key: Key, top: f64, eye: DVec3) -> bool {
        let eye_r = eye.length();
        if eye_r <= self.floor || top <= self.floor {
            return false;
        }
        let angle = (eye / eye_r).dot(key.dir(0.5, 0.5)).clamp(-1.0, 1.0).acos();
        let reach = key.size_km(self.field.radius) * 0.71 / self.field.radius;
        // As far as the eye sees along a smooth ball, plus how far off a summit peeks over it.
        angle - reach > (self.floor / eye_r).acos() + (self.floor / top).acos()
    }

    fn visit(&mut self, key: Key, eye: DVec3, wanted: &mut Vec<(f64, Key)>) {
        if self.wants_split(key, eye) {
            let mut ready = true;
            for i in 0..4 {
                let c = key.child(i);
                if let Some(p) = self.patches.get_mut(&c) {
                    p.last_used = self.frame;
                } else {
                    ready = false;
                    let d = (eye - c.dir(0.5, 0.5) * eye.length()).length();
                    wanted.push((c.depth as f64 + d / self.field.radius, c));
                }
            }
            if ready {
                for i in 0..4 {
                    self.visit(key.child(i), eye, wanted);
                }
                return;
            }
        }
        if let Some(p) = self.patches.get_mut(&key) {
            p.last_used = self.frame;
            let top = p.top;
            if !self.beyond_horizon(key, top, eye) {
                self.shown.push(key);
            }
        }
    }
}

/// Streams patches in and out around the ship. `eye` is in the planet's frame.
pub fn update_terrain(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    terrain: &mut Terrain,
    visibility: &mut Query<&mut Visibility, With<TerrainPatch>>,
    eye: DVec3,
) {
    terrain.frame += 1;

    // Collect finished patches.
    let mut done = Vec::new();
    for (key, task) in terrain.tasks.iter_mut() {
        if done.len() >= UPLOADS_PER_FRAME {
            break;
        }
        if task.is_finished()
            && let Some(data) = block_on(poll_once(task))
        {
            done.push((*key, data));
        }
    }
    for (key, data) in done {
        terrain.tasks.remove(&key);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, data.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, data.cover);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, data.detail);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, data.ups);
        mesh.insert_indices(Indices::U16(terrain.indices.clone()));
        let mut e = commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(terrain.material.clone()),
            Transform::default(),
            Visibility::Hidden,
            TerrainPatch { centre: data.centre },
            SurfaceEntity,
        ));
        if key.depth < 3 {
            e.insert(NoFrustumCulling);
        }
        // Only nearby ground is inside the shadow range.
        if key.size_km(terrain.field.radius) > 12.0 {
            e.insert(NotShadowCaster);
        }
        let entity = e.id();
        let last_used = terrain.frame;
        terrain.patches.insert(key, Patch { entity, last_used, top: data.top });
    }

    // Choose what to draw.
    let before = std::mem::take(&mut terrain.shown);
    let mut wanted = Vec::new();
    for face in 0..6 {
        let root = Key { face, depth: 0, x: 0, y: 0 };
        if terrain.patches.contains_key(&root) {
            terrain.visit(root, eye, &mut wanted);
        } else {
            wanted.push((-1.0, root));
        }
    }
    let now: std::collections::HashSet<Key> = terrain.shown.iter().copied().collect();
    for key in &before {
        if !now.contains(key)
            && let Some(p) = terrain.patches.get(key)
            && let Ok(mut v) = visibility.get_mut(p.entity)
        {
            v.set_if_neq(Visibility::Hidden);
        }
    }
    for key in &now {
        let e = terrain.patches[key].entity;
        if let Ok(mut v) = visibility.get_mut(e) {
            v.set_if_neq(Visibility::Inherited);
        } else {
            commands.entity(e).insert(Visibility::Inherited);
        }
    }

    // Request what is missing, coarse and near first.
    wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pool = AsyncComputeTaskPool::get();
    for (_, key) in wanted {
        if terrain.tasks.len() >= MAX_IN_FLIGHT {
            break;
        }
        if terrain.tasks.contains_key(&key) {
            continue;
        }
        let field = terrain.field.clone();
        terrain.tasks.insert(key, pool.spawn(async move { build_patch(&field, key) }));
    }

    // Forget patches that have not been needed for a while.
    if terrain.patches.len() > CACHE_LIMIT {
        let frame = terrain.frame;
        terrain.patches.retain(|k, p| {
            let keep = k.depth == 0 || frame.wrapping_sub(p.last_used) < 240;
            if !keep {
                commands.entity(p.entity).try_despawn();
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::bodies::find;

    #[test]
    fn cube_faces_wind_outwards() {
        for face in 0..6 {
            let k = Key { face, depth: 0, x: 0, y: 0 };
            let (a, b, c) = (k.dir(0.4, 0.4), k.dir(0.6, 0.4), k.dir(0.4, 0.6));
            assert!((b - a).cross(c - a).dot(a) > 0.0, "face {face} is inside out");
        }
    }

    #[test]
    fn patches_can_be_found_from_a_direction() {
        for face in 0..6 {
            let k = Key { face, depth: 7, x: 90, y: 13 };
            assert_eq!(Key::containing(k.dir(0.5, 0.5), 7), k);
        }
    }

    #[test]
    fn neighbouring_patches_share_their_edge() {
        let field = HeightField::new(find("Moon").unwrap(), 1737.4, None);
        let a = build_patch(&field, Key { face: 4, depth: 9, x: 200, y: 100 });
        let b = build_patch(&field, Key { face: 4, depth: 9, x: 201, y: 100 });
        for j in 0..=CELLS {
            let pa = a.centre + Vec3::from(a.positions[j * (CELLS + 1) + CELLS]).as_dvec3() / UNITS_PER_KM;
            let pb = b.centre + Vec3::from(b.positions[j * (CELLS + 1)]).as_dvec3() / UNITS_PER_KM;
            assert!((pa - pb).length() < 1e-4, "gap of {} km", (pa - pb).length());
        }
    }

    #[test]
    fn the_ground_is_sharp_under_a_ship_at_any_elevation() {
        for (name, radius) in [("Mars", 3389.5), ("Venus", 6051.8), ("Moon", 1737.4), ("Haumea", 1050.0)] {
            let body = find(name).unwrap();
            let field = Arc::new(HeightField::new(body, radius, None));
            let terrain = Terrain::new(field, Handle::default());
            let dir = DVec3::new(0.2, 0.3, -0.7).normalize();
            let (low, high) = body.relief();
            for elevation in [low, 0.0, high] {
                let eye = dir * (radius + body.bulge(dir, radius) + elevation + 0.01);
                for depth in 0..terrain.max_depth {
                    let key = Key::containing(dir, depth);
                    assert!(terrain.wants_split(key, eye), "{name} at {elevation} km stops at depth {depth}");
                }
            }
        }
    }

    #[test]
    fn only_ground_behind_the_horizon_is_left_out() {
        for (name, radius) in [("Earth", 6371.0), ("Moon", 1737.4), ("Haumea", 1050.0)] {
            let body = find(name).unwrap();
            let terrain = Terrain::new(Arc::new(HeightField::new(body, radius, None)), Handle::default());
            let dir = DVec3::new(0.2, 0.3, -0.7).normalize();
            let eye = dir * (radius + body.bulge(dir, radius) + 0.01);
            let mut hidden = 0;
            for face in 0..6 {
                for i in 0..32 * 32 {
                    let key = Key { face, depth: 5, x: i % 32, y: i / 32 };
                    let d = key.dir(0.5, 0.5);
                    let top = radius + body.bulge(d, radius) + 8.0;
                    if !terrain.beyond_horizon(key, top, eye) {
                        continue;
                    }
                    hidden += 1;
                    // The straight line to every corner has to pass through the solid planet.
                    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)] {
                        let line = key.dir(u, v) * top - eye;
                        let t = (-eye.dot(line) / line.length_squared()).clamp(0.0, 1.0);
                        assert!((eye + line * t).length() < terrain.floor, "{name}: {key:?} is in view");
                    }
                }
            }
            assert!(hidden > 2000, "{name}: only {hidden} of 6144 patches left out");
        }
    }

    #[test]
    fn normals_point_away_from_the_planet() {
        let field = HeightField::new(find("Mars").unwrap(), 3389.5, None);
        let p = build_patch(&field, Key { face: 2, depth: 6, x: 10, y: 20 });
        let up = p.centre.normalize().as_vec3();
        assert!(p.normals.iter().all(|n| Vec3::from(*n).dot(up) > 0.0));
    }
}
