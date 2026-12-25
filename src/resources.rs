use bevy::prelude::*;

#[derive(States, Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum AppState {
    #[default]
    MainMenu,
    InGame,
}

#[derive(Resource, Default)]
pub struct LoadingAssets {
    pub handles: Vec<UntypedHandle>,
    pub all_loaded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FlightControlMode {
    #[default]
    Manual,
    AutopilotTransit,
    PlanetaryNav,
}

#[derive(Resource, Default)]
pub struct FlightState {
    pub world_pos: Vec3,        // Real physical position in solar system space
    pub previous_pos: Vec3,     // Previous frame world position for swept collision
    pub velocity: Vec3,
    pub angular_velocity: Vec3, // x: yaw, y: pitch, z: roll
    pub boost_mode: bool,       // Boost mode active state (toggled via Space)
    pub rapid_decel: bool,      // Rapid deceleration state after exiting boost
    pub accel_active: bool,     // Forward acceleration toggle (W)
    pub decel_active: bool,     // Deceleration toggle (S)
    pub land_active: bool,      // Land / Navigation inward acceleration toggle (L)
    pub orbit_active: bool,     // Orbit / Navigation outward acceleration toggle (O)
}

impl FlightState {
    pub fn reset_toggles(&mut self) {
        self.accel_active = false;
        self.decel_active = false;
        self.land_active = false;
        self.orbit_active = false;
    }
}

#[derive(Resource, Default)]
pub struct AutoPilotState {
    pub active: bool,
    pub destination_index: Option<usize>,
    pub destination_name: &'static str,
    pub prev_destination_pos: Option<Vec3>,
    pub current_waypoint: Option<Vec3>, // Waypoint for path-finding avoidance
    pub aligned: bool, // True when ship completed alignment rotation to target vector
}

impl AutoPilotState {
    pub fn mode(&self) -> FlightControlMode {
        if self.active {
            FlightControlMode::AutopilotTransit
        } else {
            FlightControlMode::Manual
        }
    }

    pub fn is_engaged(&self) -> bool {
        self.active
    }

    pub fn reset_all(&mut self) {
        self.active = false;
        self.aligned = false;
        self.destination_index = None;
        self.destination_name = "";
        self.current_waypoint = None;
        self.prev_destination_pos = None;
    }
}

#[derive(Resource, Default)]
pub struct AutopilotMenuState {
    pub visible: bool,
    pub input_buffer: String,
    pub buffer_timer: f32,
}
