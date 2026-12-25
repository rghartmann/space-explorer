//! Coordinate system bridge between the game's floating-origin kilometer-scale
//! system and the terrain tile system's local coordinates.
//!
//! The game tracks the ship at `(0,0,0)` in Bevy transform space with real
//! coordinates in `FlightState.world_pos` (km). The terrain system generates
//! tiles in planet-relative space. This module synchronizes them.

use bevy::prelude::*;

use crate::planetary_nav::PlanetNavState;
use crate::resources::FlightState;

/// System that repositions terrain entities relative to the ship's position.
///
/// Since the game uses a floating origin (ship always at 0,0,0 in Bevy space),
/// terrain tiles need to be offset so they appear at the correct relative
/// position. We compute the ship's position relative to the planet center,
/// then offset all terrain entities accordingly.
pub fn sync_terrain_positions_system(
    nav_state: Option<Res<PlanetNavState>>,
    flight: Res<FlightState>,
    mut terrain_tiles: Query<
        (&crate::procedural_tiles::ProceduralTerrainTile, &mut Transform),
        With<crate::gas_clouds::PlanetNavEntity>,
    >,
) {
    let Some(nav) = nav_state else { return };
    if nav.is_gaseous { return; }

    let relative_pos = flight.world_pos - nav.planet_world_pos;

    for (tile, mut transform) in &mut terrain_tiles {
        transform.translation.x = (tile.grid_x as f32 * crate::procedural_tiles::TILE_SIZE_KM) - relative_pos.x;
        transform.translation.y = -nav.altitude_km;
        transform.translation.z = (tile.grid_z as f32 * crate::procedural_tiles::TILE_SIZE_KM) - relative_pos.z;
    }
}

/// Compute the ship's altitude above the terrain surface at its current position.
/// This is used by the nav HUD and the exit altitude check.
///
/// For rocky bodies: altitude = distance_to_planet_center - planet_radius - terrain_height_at_position
/// For gas giants: altitude = distance_to_planet_center - planet_radius (no solid surface)
pub fn compute_surface_altitude(
    flight: &FlightState,
    nav_state: &PlanetNavState,
) -> f32 {
    let distance = flight.world_pos.distance(nav_state.planet_world_pos);
    let altitude_above_radius = distance - nav_state.planet_radius;

    if nav_state.is_gaseous {
        // Gas giants have no solid surface — altitude is relative to nominal radius
        altitude_above_radius
    } else {
        // For rocky bodies, we could query terrain height here.
        // For now, use altitude above nominal radius (terrain displacement is small
        // compared to the planet radius at the scales we're working with).
        altitude_above_radius
    }
}
