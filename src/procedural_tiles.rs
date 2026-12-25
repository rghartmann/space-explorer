//! Fully procedural tile source for planetary terrain generation.
//!
//! Replaces Bevytiles' network-based tile source with noise-driven
//! heightmap and color imagery generation. Runs on worker threads
//! for non-blocking tile production with immediate synchronous
//! seed tiles on navigation mode entry.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::planet_noise::PlanetNoiseProfile;

/// Resolution of each generated terrain tile (vertices per side).
const TILE_RESOLUTION: u32 = 48;

/// World size of each terrain tile in game units (km).
pub const TILE_SIZE_KM: f32 = 80.0;

/// How many tiles to keep active in each direction from the camera.
pub const TILE_RADIUS: i32 = 5;

/// A request to generate a terrain tile at a grid position.
#[derive(Clone, Debug)]
struct TileRequest {
    grid_x: i32,
    grid_z: i32,
    planet_radius: f32,
    profile: PlanetNoiseProfile,
}

/// A completed terrain tile ready for spawning.
pub(crate) struct TileResult {
    pub(crate) grid_x: i32,
    pub(crate) grid_z: i32,
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uvs: Vec<[f32; 2]>,
    pub(crate) indices: Vec<u32>,
    pub(crate) colors: Vec<[f32; 4]>,
}

/// Marker component for procedural terrain tile entities.
#[derive(Component)]
#[allow(dead_code)]
pub struct ProceduralTerrainTile {
    pub grid_x: i32,
    pub grid_z: i32,
}

/// Resource managing the procedural terrain tile system.
#[derive(Resource)]
pub struct ProceduralTerrain {
    /// Channel for sending tile generation requests to worker threads.
    request_tx: Sender<TileRequest>,
    /// Channel for receiving completed tiles from workers.
    result_rx: Arc<Mutex<Receiver<TileResult>>>,
    /// Track which grid positions have tiles spawned.
    pub active_tiles: HashMap<(i32, i32), Entity>,
    /// The noise profile for the current planet.
    pub profile: PlanetNoiseProfile,
    /// Planet radius in km.
    pub planet_radius: f32,
    /// Shared material handle with procedural detail texture.
    pub material_handle: Handle<StandardMaterial>,
    /// Last camera grid position (to detect movement).
    last_cam_grid: (i32, i32),
    /// Set of tiles currently being generated.
    pending: Arc<Mutex<std::collections::HashSet<(i32, i32)>>>,
}

impl ProceduralTerrain {
    /// Create a new procedural terrain system with worker threads and pre-cached detail textures.
    pub fn new(
        profile: PlanetNoiseProfile,
        planet_radius: f32,
        num_workers: usize,
        images: &mut Assets<Image>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<TileRequest>();
        let (res_tx, res_rx) = mpsc::channel::<TileResult>();
        let pending = Arc::new(Mutex::new(std::collections::HashSet::new()));
        let req_rx = Arc::new(Mutex::new(req_rx));
        let res_rx = Arc::new(Mutex::new(res_rx));

        // Generate procedural high-resolution detail texture asset
        let detail_texture = generate_terrain_detail_texture(&profile);
        let detail_texture_handle = images.add(detail_texture);

        let material = StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(detail_texture_handle),
            perceptual_roughness: 0.85,
            metallic: 0.0,
            reflectance: 0.15,
            double_sided: true,
            cull_mode: None,
            ..default()
        };
        let material_handle = materials.add(material);

        // Pre-generate immediate 3x3 central tiles synchronously so frame 1 renders instantly
        for dz in -1..=1 {
            for dx in -1..=1 {
                let req = TileRequest {
                    grid_x: dx,
                    grid_z: dz,
                    planet_radius,
                    profile: profile.clone(),
                };
                let res = generate_tile(&req);
                let _ = res_tx.send(res);
            }
        }

        for _ in 0..num_workers {
            let rx = req_rx.clone();
            let tx = res_tx.clone();
            thread::spawn(move || {
                loop {
                    let request = {
                        let rx = rx.lock().unwrap();
                        rx.recv()
                    };
                    match request {
                        Ok(req) => {
                            let result = generate_tile(&req);
                            let _ = tx.send(result);
                        }
                        Err(_) => break, // channel closed
                    }
                }
            });
        }

        Self {
            request_tx: req_tx,
            result_rx: res_rx,
            active_tiles: HashMap::new(),
            profile,
            planet_radius,
            material_handle,
            last_cam_grid: (i32::MAX, i32::MAX),
            pending,
        }
    }

    /// Request tiles around the given world position.
    pub fn update_around(&mut self, world_pos: Vec3) {
        let cam_gx = (world_pos.x / TILE_SIZE_KM).floor() as i32;
        let cam_gz = (world_pos.z / TILE_SIZE_KM).floor() as i32;

        // Only rebuild if camera moved to a new grid cell
        if (cam_gx, cam_gz) == self.last_cam_grid {
            return;
        }
        self.last_cam_grid = (cam_gx, cam_gz);

        // Request tiles in radius
        let pending = self.pending.clone();
        for dz in -TILE_RADIUS..=TILE_RADIUS {
            for dx in -TILE_RADIUS..=TILE_RADIUS {
                let gx = cam_gx + dx;
                let gz = cam_gz + dz;
                let key = (gx, gz);

                if self.active_tiles.contains_key(&key) {
                    continue;
                }

                let mut pend = pending.lock().unwrap();
                if pend.contains(&key) {
                    continue;
                }
                pend.insert(key);
                drop(pend);

                let _ = self.request_tx.send(TileRequest {
                    grid_x: gx,
                    grid_z: gz,
                    planet_radius: self.planet_radius,
                    profile: self.profile.clone(),
                });
            }
        }
    }

    /// Drain completed tiles and return them.
    pub fn drain_results(&mut self) -> Vec<TileResult> {
        let mut results = Vec::new();
        let rx = self.result_rx.lock().unwrap();
        while let Ok(result) = rx.try_recv() {
            let mut pend = self.pending.lock().unwrap();
            pend.remove(&(result.grid_x, result.grid_z));
            results.push(result);
        }
        results
    }

    /// Remove tiles that are too far from the camera position.
    pub fn tiles_to_remove(&self, world_pos: Vec3) -> Vec<(i32, i32)> {
        let cam_gx = (world_pos.x / TILE_SIZE_KM).floor() as i32;
        let cam_gz = (world_pos.z / TILE_SIZE_KM).floor() as i32;
        let max_dist = TILE_RADIUS + 2;

        self.active_tiles
            .keys()
            .filter(|(gx, gz)| {
                (gx - cam_gx).abs() > max_dist || (gz - cam_gz).abs() > max_dist
            })
            .copied()
            .collect()
    }
}

/// Generates a procedural detail texture (rock, regolith, sand, dust, ice) matching the planet profile.
pub fn generate_terrain_detail_texture(profile: &PlanetNoiseProfile) -> Image {
    let width = 256;
    let height = 256;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let sampler = profile.create_sampler();

    for y in 0..height {
        for x in 0..width {
            let u = x as f64 / width as f64;
            let v = y as f64 / height as f64;

            // Multi-frequency micro noise (fine grain, pebbles, dunes, fissures)
            let n1 = sampler.sample(u * 24.0, v * 24.0);
            let n2 = sampler.sample(u * 48.0 + 50.0, v * 48.0 + 50.0);
            let n3 = sampler.sample(u * 96.0 + 120.0, v * 96.0 + 120.0);
            let detail = (n1 * 0.5 + n2 * 0.3 + n3 * 0.2).clamp(-1.0, 1.0);

            // Luminance variation around neutral baseline (0.70 to 1.0)
            let lum = (0.85 + detail * 0.20).clamp(0.5, 1.0);

            // Subtle surface tint matching planet profile
            let tint = profile.atmosphere_color;
            let r = ((lum * 255.0) * (0.85 + tint[0] as f64 * 0.15)).clamp(0.0, 255.0) as u8;
            let g = ((lum * 255.0) * (0.85 + tint[1] as f64 * 0.15)).clamp(0.0, 255.0) as u8;
            let b = ((lum * 255.0) * (0.85 + tint[2] as f64 * 0.15)).clamp(0.0, 255.0) as u8;
            let a = 255u8;

            pixels.extend_from_slice(&[r, g, b, a]);
        }
    }

    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Default;
    img
}

/// Generate a terrain tile on a worker thread with spherical curvature and PBR attributes.
fn generate_tile(request: &TileRequest) -> TileResult {
    let res = TILE_RESOLUTION as usize;
    let verts = (res + 1) * (res + 1);
    let mut positions = Vec::with_capacity(verts);
    let mut normals = Vec::with_capacity(verts);
    let mut uvs = Vec::with_capacity(verts);
    let mut colors = Vec::with_capacity(verts);
    let mut heights = Vec::with_capacity(verts);

    let world_x_offset = request.grid_x as f64 * TILE_SIZE_KM as f64;
    let world_z_offset = request.grid_z as f64 * TILE_SIZE_KM as f64;
    let sampler = request.profile.create_sampler();
    let planet_radius = request.planet_radius as f64;

    // Generate vertices with noise-based heights and spherical curvature
    for jj in 0..=res {
        for ii in 0..=res {
            let u = ii as f32 / res as f32;
            let v = jj as f32 / res as f32;

            let local_x = u * TILE_SIZE_KM;
            let local_z = v * TILE_SIZE_KM;

            // World coordinates for noise sampling
            let wx = world_x_offset + local_x as f64;
            let wz = world_z_offset + local_z as f64;

            // Scale to noise space (larger scale = broader features)
            let noise_x = wx / 10_000.0;
            let noise_z = wz / 10_000.0;

            let noise_val = sampler.sample(noise_x, noise_z);
            let height_disp = (noise_val * request.profile.amplitude) as f32 / 1000.0; // meters to km

            // Spherical drop: distance from tangent origin on sphere
            // y_sphere = -(sqrt(R^2 + d^2) - R) ~ -d^2 / (2R)
            let d_sq = wx * wx + wz * wz;
            let sphere_drop = if planet_radius > 10.0 {
                ((planet_radius * planet_radius + d_sq).sqrt() - planet_radius) as f32
            } else {
                0.0
            };
            let height = height_disp - sphere_drop;

            positions.push([local_x, height, local_z]);
            // Tiled UVs for detailed surface texture repeating across each tile
            uvs.push([u * 16.0, v * 16.0]);
            heights.push(height);

            // Color from noise via color ramp
            let normalized = (noise_val + 1.0) / 2.0;
            let color = request.profile.height_to_color(normalized);
            colors.push([
                color[0] as f32 / 255.0,
                color[1] as f32 / 255.0,
                color[2] as f32 / 255.0,
                color[3] as f32 / 255.0,
            ]);
        }
    }

    // Compute normals via finite differences
    let stride = res + 1;
    for jj in 0..=res {
        for ii in 0..=res {
            let idx = jj * stride + ii;
            let h_left = if ii > 0 { heights[idx - 1] } else { heights[idx] };
            let h_right = if ii < res { heights[idx + 1] } else { heights[idx] };
            let h_up = if jj > 0 { heights[idx - stride] } else { heights[idx] };
            let h_down = if jj < res { heights[idx + stride] } else { heights[idx] };

            let dx = (h_right - h_left) / (2.0 * TILE_SIZE_KM / res as f32);
            let dz = (h_down - h_up) / (2.0 * TILE_SIZE_KM / res as f32);

            let normal = Vec3::new(-dx, 1.0, -dz).normalize();
            normals.push([normal.x, normal.y, normal.z]);
        }
    }

    // Generate triangle indices
    let mut indices = Vec::with_capacity(res * res * 6);
    for jj in 0..res {
        for ii in 0..res {
            let tl = (jj * stride + ii) as u32;
            let tr = tl + 1;
            let bl = ((jj + 1) * stride + ii) as u32;
            let br = bl + 1;

            indices.push(tl);
            indices.push(bl);
            indices.push(tr);

            indices.push(tr);
            indices.push(bl);
            indices.push(br);
        }
    }

    TileResult {
        grid_x: request.grid_x,
        grid_z: request.grid_z,
        positions,
        normals,
        uvs,
        indices,
        colors,
    }
}

/// System that manages procedural terrain tile lifecycle:
/// requests new tiles, promotes completed tiles, and evicts distant tiles.
pub fn procedural_terrain_system(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    terrain: Option<ResMut<ProceduralTerrain>>,
    flight: Res<crate::resources::FlightState>,
    nav_state: Res<crate::planetary_nav::PlanetNavState>,
) {
    let Some(mut terrain) = terrain else {
        return;
    };

    // Position relative to planet center
    let relative_pos = flight.world_pos - nav_state.planet_world_pos;

    // Request tiles around current position
    terrain.update_around(relative_pos);

    let material_handle = terrain.material_handle.clone();

    // Promote completed tiles
    let results = terrain.drain_results();
    for result in results {
        let key = (result.grid_x, result.grid_z);
        if terrain.active_tiles.contains_key(&key) {
            continue; // duplicate, skip
        }

        let mut mesh = Mesh::new(
            bevy::render::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, result.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, result.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, result.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, result.colors);
        mesh.insert_indices(bevy::render::mesh::Indices::U32(result.indices));

        let rel_x = (result.grid_x as f32 * TILE_SIZE_KM) - relative_pos.x;
        let rel_y = -nav_state.altitude_km;
        let rel_z = (result.grid_z as f32 * TILE_SIZE_KM) - relative_pos.z;

        let entity = commands
            .spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material_handle.clone()),
                Transform::from_xyz(rel_x, rel_y, rel_z),
                crate::gas_clouds::PlanetNavEntity,
                ProceduralTerrainTile {
                    grid_x: result.grid_x,
                    grid_z: result.grid_z,
                },
            ))
            .id();

        terrain.active_tiles.insert(key, entity);
    }

    // Evict distant tiles
    let to_remove = terrain.tiles_to_remove(relative_pos);
    for key in to_remove {
        if let Some(entity) = terrain.active_tiles.remove(&key) {
            commands.entity(entity).try_despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_terrain_detail_texture_generation() {
        let earth_profile = PlanetNoiseProfile::for_planet("Earth");
        let texture = generate_terrain_detail_texture(&earth_profile);

        assert_eq!(texture.texture_descriptor.size.width, 256);
        assert_eq!(texture.texture_descriptor.size.height, 256);
        assert_eq!(texture.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        let Some(ref data) = texture.data else {
            panic!("Detail texture must contain pixel data");
        };
        assert_eq!(data.len(), 256 * 256 * 4);
    }

    #[test]
    fn test_tile_generation_with_spherical_curvature() {
        let earth_profile = PlanetNoiseProfile::for_planet("Earth");
        let request = TileRequest {
            grid_x: 0,
            grid_z: 0,
            planet_radius: 6371.0,
            profile: earth_profile,
        };

        let result = generate_tile(&request);
        let expected_verts = (TILE_RESOLUTION as usize + 1) * (TILE_RESOLUTION as usize + 1);

        assert_eq!(result.positions.len(), expected_verts);
        assert_eq!(result.normals.len(), expected_verts);
        assert_eq!(result.uvs.len(), expected_verts);
        assert_eq!(result.colors.len(), expected_verts);
        assert!(!result.indices.is_empty());

        // UVs should be scaled for tiled micro-detail
        let max_u = result.uvs.iter().map(|uv| uv[0]).fold(0.0f32, f32::max);
        assert!(max_u > 1.0, "UVs should be scaled up for detailed texture repetition (found max={max_u})");
    }
}


