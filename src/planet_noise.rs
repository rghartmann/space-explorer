use noise::{Billow, Fbm, MultiFractal, NoiseFn, Perlin, RidgedMulti, Turbulence};
use std::f64::consts::PI;

/// Defines the noise strategy to be used for a planet's terrain generation.
#[derive(Clone, Debug, PartialEq)]
pub enum NoiseStrategy {
    Fbm,
    RidgedMulti,
    Billow,
    Turbulence { power: f64 },
    Smooth,
}

/// Contains all the necessary parameters to generate a planet's terrain and atmosphere.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PlanetNoiseProfile {
    pub name: &'static str,
    pub frequency: f64,
    pub octaves: usize,
    pub lacunarity: f64,
    pub persistence: f64,
    pub amplitude: f64,
    pub seed: u32,
    pub color_ramp: Vec<(f64, [u8; 4])>,
    pub strategy: NoiseStrategy,
    pub is_gaseous: bool,
    pub gravity: f32,
    pub atmosphere_density: f32,
    pub atmosphere_color: [f32; 4],
    pub entry_altitude_factor: f32,
    pub exit_altitude_factor: f32,
}

/// Sampler pre-initialized with noise tables for fast repeated evaluations.
#[allow(dead_code)]
pub enum PlanetNoiseSampler {
    Fbm(Fbm<Perlin>),
    RidgedMulti(RidgedMulti<Perlin>),
    Billow(Billow<Perlin>),
    Turbulence(Box<Turbulence<Fbm<Perlin>, Perlin>>),
    Smooth(Fbm<Perlin>),
}

impl PlanetNoiseSampler {
    pub fn sample(&self, x: f64, y: f64) -> f64 {
        match self {
            Self::Fbm(fbm) => fbm.get([x, y]),
            Self::RidgedMulti(ridged) => ridged.get([x, y]),
            Self::Billow(billow) => {
                let val = billow.get([x, y]);
                let band = (y * 8.0 * PI).sin().powi(3);
                let band_factor = 0.6 + band * 0.4;
                val * band_factor
            }
            Self::Turbulence(turb) => turb.get([x, y]),
            Self::Smooth(fbm) => {
                let val = fbm.get([x, y]);
                val * val * (3.0 - 2.0 * val.abs())
            }
        }
    }
}

impl PlanetNoiseProfile {
    /// Creates a persistent sampler that reuses noise permutation tables across samples.
    pub fn create_sampler(&self) -> PlanetNoiseSampler {
        match &self.strategy {
            NoiseStrategy::Fbm => {
                PlanetNoiseSampler::Fbm(
                    Fbm::<Perlin>::new(self.seed)
                        .set_frequency(self.frequency)
                        .set_octaves(self.octaves)
                        .set_lacunarity(self.lacunarity)
                        .set_persistence(self.persistence),
                )
            }
            NoiseStrategy::RidgedMulti => {
                PlanetNoiseSampler::RidgedMulti(
                    RidgedMulti::<Perlin>::new(self.seed)
                        .set_frequency(self.frequency)
                        .set_octaves(self.octaves)
                        .set_lacunarity(self.lacunarity),
                )
            }
            NoiseStrategy::Billow => {
                PlanetNoiseSampler::Billow(
                    Billow::<Perlin>::new(self.seed)
                        .set_frequency(self.frequency)
                        .set_octaves(self.octaves)
                        .set_lacunarity(self.lacunarity)
                        .set_persistence(self.persistence),
                )
            }
            NoiseStrategy::Turbulence { power } => {
                let fbm = Fbm::<Perlin>::new(self.seed)
                    .set_frequency(self.frequency)
                    .set_octaves(self.octaves)
                    .set_lacunarity(self.lacunarity)
                    .set_persistence(self.persistence);
                PlanetNoiseSampler::Turbulence(Box::new(Turbulence::<_, Perlin>::new(fbm).set_power(*power)))
            }
            NoiseStrategy::Smooth => {
                PlanetNoiseSampler::Smooth(
                    Fbm::<Perlin>::new(self.seed)
                        .set_frequency(self.frequency)
                        .set_octaves(self.octaves)
                        .set_lacunarity(self.lacunarity * 0.8)
                        .set_persistence(self.persistence * 0.6),
                )
            }
        }
    }

    /// Samples the terrain noise at a given coordinate using the configured strategy.
    #[allow(dead_code)]
    pub fn sample_noise(&self, x: f64, y: f64) -> f64 {
        self.create_sampler().sample(x, y)
    }

    /// Converts a normalized height value [0.0, 1.0] to an RGBA color using the planet's color ramp.
    pub fn height_to_color(&self, normalized_height: f64) -> [u8; 4] {
        let n = normalized_height.clamp(0.0, 1.0);

        if self.color_ramp.is_empty() {
            return [0, 0, 0, 255];
        }
        if n <= self.color_ramp[0].0 {
            return self.color_ramp[0].1;
        }
        if n >= self.color_ramp.last().unwrap().0 {
            return self.color_ramp.last().unwrap().1;
        }

        for i in 0..self.color_ramp.len() - 1 {
            let (t1, c1) = self.color_ramp[i];
            let (t2, c2) = self.color_ramp[i + 1];

            if n >= t1 && n <= t2 {
                let t = (n - t1) / (t2 - t1);
                return [
                    (c1[0] as f64 * (1.0 - t) + c2[0] as f64 * t) as u8,
                    (c1[1] as f64 * (1.0 - t) + c2[1] as f64 * t) as u8,
                    (c1[2] as f64 * (1.0 - t) + c2[2] as f64 * t) as u8,
                    (c1[3] as f64 * (1.0 - t) + c2[3] as f64 * t) as u8,
                ];
            }
        }

        self.color_ramp.last().unwrap().1
    }

    /// Returns a pre-configured noise profile for the given planet name.
    /// Uses Earth as the fallback for unknown bodies.
    pub fn for_planet(name: &str) -> Self {
        match name.to_lowercase().as_str() {
            "earth" => Self::earth(),
            "mercury" => Self::mercury(),
            "venus" => Self::venus(),
            "mars" => Self::mars(),
            "jupiter" => Self::jupiter(),
            "saturn" => Self::saturn(),
            "uranus" => Self::uranus(),
            "neptune" => Self::neptune(),
            "moon" | "luna" => Self::moon_luna(),
            "pluto" => Self::pluto(),
            "io" => Self::io(),
            "europa" => Self::europa(),
            "ceres" => Self::ceres(),
            "charon" => Self::charon(),
            "haumea" => Self::haumea(),
            "makemake" => Self::makemake(),
            "eris" => Self::eris(),
            "aphora" => Self::aphora(),
            _ => Self::earth(),
        }
    }

    pub fn earth() -> Self {
        Self {
            name: "Earth",
            frequency: 1.0,
            octaves: 8,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 8848.0,
            seed: 42,
            color_ramp: vec![
                (0.0, [0, 0, 128, 255]),      // Deep Ocean
                (0.4, [0, 105, 148, 255]),    // Shallow Ocean
                (0.45, [237, 201, 175, 255]), // Sand
                (0.55, [34, 139, 34, 255]),   // Grass
                (0.75, [139, 69, 19, 255]),   // Mountain
                (0.9, [255, 255, 255, 255]),  // Snow
            ],
            strategy: NoiseStrategy::Fbm,
            is_gaseous: false,
            gravity: 9.81,
            atmosphere_density: 0.3,
            atmosphere_color: [0.4, 0.6, 1.0, 1.0],
            entry_altitude_factor: 0.02,
            exit_altitude_factor: 0.035,
        }
    }

    pub fn mercury() -> Self {
        Self {
            name: "Mercury",
            frequency: 2.5,
            octaves: 6,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 4000.0,
            seed: 101,
            color_ramp: vec![
                (0.0, [70, 70, 70, 255]),     // Dark Gray
                (0.3, [100, 100, 100, 255]),  // Mid Gray
                (0.6, [140, 130, 120, 255]),  // Brownish Gray
                (1.0, [180, 180, 180, 255]),  // Light Gray
            ],
            strategy: NoiseStrategy::RidgedMulti,
            is_gaseous: false,
            gravity: 3.7,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.03,
            exit_altitude_factor: 0.05,
        }
    }

    pub fn venus() -> Self {
        Self {
            name: "Venus",
            frequency: 1.2,
            octaves: 6,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 6000.0,
            seed: 102,
            color_ramp: vec![
                (0.0, [153, 51, 0, 255]),     // Dark Orange-Brown
                (0.4, [204, 102, 0, 255]),    // Orange
                (0.7, [255, 204, 51, 255]),   // Yellow
                (1.0, [255, 230, 153, 255]),  // Pale Yellow
            ],
            strategy: NoiseStrategy::Fbm,
            is_gaseous: false,
            gravity: 8.87,
            atmosphere_density: 0.9,
            atmosphere_color: [0.9, 0.7, 0.3, 1.0],
            entry_altitude_factor: 0.025,
            exit_altitude_factor: 0.04,
        }
    }

    pub fn mars() -> Self {
        Self {
            name: "Mars",
            frequency: 1.8,
            octaves: 8,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 12000.0,
            seed: 103,
            color_ramp: vec![
                (0.0, [102, 34, 0, 255]),     // Deep Rust
                (0.4, [179, 71, 0, 255]),     // Red-Brown
                (0.7, [204, 102, 0, 255]),    // Bright Rust
                (1.0, [230, 168, 122, 255]),  // Dusty Peach
            ],
            strategy: NoiseStrategy::RidgedMulti,
            is_gaseous: false,
            gravity: 3.72,
            atmosphere_density: 0.02,
            atmosphere_color: [0.8, 0.4, 0.2, 1.0],
            entry_altitude_factor: 0.03,
            exit_altitude_factor: 0.05,
        }
    }

    pub fn jupiter() -> Self {
        Self {
            name: "Jupiter",
            frequency: 0.4,
            octaves: 10,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 25000.0,
            seed: 104,
            color_ramp: vec![
                (0.0, [166, 124, 82, 255]),   // Dark Amber
                (0.3, [204, 163, 114, 255]),  // Amber
                (0.6, [235, 212, 179, 255]),  // Cream
                (0.9, [255, 255, 240, 255]),  // Ivory
                (1.0, [139, 69, 19, 255]),    // Red Spot Hint
            ],
            strategy: NoiseStrategy::Billow,
            is_gaseous: true,
            gravity: 24.79,
            atmosphere_density: 1.0,
            atmosphere_color: [0.8, 0.7, 0.6, 1.0],
            entry_altitude_factor: 0.007,
            exit_altitude_factor: 0.012,
        }
    }

    pub fn saturn() -> Self {
        Self {
            name: "Saturn",
            frequency: 0.3,
            octaves: 8,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 20000.0,
            seed: 105,
            color_ramp: vec![
                (0.0, [184, 153, 105, 255]),  // Dark Tan
                (0.4, [219, 196, 154, 255]),  // Gold-Tan
                (0.7, [245, 227, 196, 255]),  // Pale Gold
                (1.0, [255, 248, 231, 255]),  // Cream
            ],
            strategy: NoiseStrategy::Billow,
            is_gaseous: true,
            gravity: 10.44,
            atmosphere_density: 0.9,
            atmosphere_color: [0.9, 0.8, 0.6, 1.0],
            entry_altitude_factor: 0.008,
            exit_altitude_factor: 0.014,
        }
    }

    pub fn uranus() -> Self {
        Self {
            name: "Uranus",
            frequency: 0.6,
            octaves: 7,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 15000.0,
            seed: 106,
            color_ramp: vec![
                (0.0, [77, 184, 255, 255]),   // Cyan
                (0.5, [138, 217, 255, 255]),  // Light Cyan
                (1.0, [194, 240, 255, 255]),  // Pale Teal
            ],
            strategy: NoiseStrategy::Turbulence { power: 1.5 },
            is_gaseous: true,
            gravity: 8.69,
            atmosphere_density: 0.7,
            atmosphere_color: [0.5, 0.8, 0.9, 1.0],
            entry_altitude_factor: 0.012,
            exit_altitude_factor: 0.02,
        }
    }

    pub fn neptune() -> Self {
        Self {
            name: "Neptune",
            frequency: 0.8,
            octaves: 8,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 18000.0,
            seed: 107,
            color_ramp: vec![
                (0.0, [25, 25, 112, 255]),    // Midnight Blue
                (0.4, [0, 0, 205, 255]),      // Medium Blue
                (0.8, [65, 105, 225, 255]),   // Royal Blue
                (1.0, [135, 206, 250, 255]),  // Light Sky Blue
            ],
            strategy: NoiseStrategy::Turbulence { power: 2.0 },
            is_gaseous: true,
            gravity: 11.15,
            atmosphere_density: 0.8,
            atmosphere_color: [0.2, 0.4, 0.8, 1.0],
            entry_altitude_factor: 0.012,
            exit_altitude_factor: 0.02,
        }
    }

    pub fn moon_luna() -> Self {
        Self {
            name: "Luna",
            frequency: 3.0,
            octaves: 5,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 3000.0,
            seed: 108,
            color_ramp: vec![
                (0.0, [50, 50, 50, 255]),     // Dark Gray
                (0.4, [120, 120, 120, 255]),  // Mid Gray
                (0.7, [180, 180, 180, 255]),  // Silver
                (1.0, [230, 230, 230, 255]),  // Light Silver
            ],
            strategy: NoiseStrategy::RidgedMulti,
            is_gaseous: false,
            gravity: 1.62,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.035,
            exit_altitude_factor: 0.06,
        }
    }

    pub fn pluto() -> Self {
        Self {
            name: "Pluto",
            frequency: 1.5,
            octaves: 3,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 2000.0,
            seed: 109,
            color_ramp: vec![
                (0.0, [140, 150, 160, 255]),  // Ice Gray
                (0.4, [210, 200, 190, 255]),  // Pale Pink-Brown
                (0.7, [230, 240, 255, 255]),  // Light Ice Blue
                (1.0, [255, 255, 255, 255]),  // Bright White Ice
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 0.62,
            atmosphere_density: 0.01,
            atmosphere_color: [0.7, 0.8, 0.9, 0.5],
            entry_altitude_factor: 0.04,
            exit_altitude_factor: 0.07,
        }
    }

    pub fn io() -> Self {
        Self {
            name: "Io",
            frequency: 2.0,
            octaves: 6,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 5000.0,
            seed: 110,
            color_ramp: vec![
                (0.0, [139, 69, 19, 255]),    // Saddle Brown
                (0.3, [205, 133, 63, 255]),   // Peru
                (0.6, [255, 215, 0, 255]),    // Gold
                (1.0, [255, 255, 102, 255]),  // Light Yellow
            ],
            strategy: NoiseStrategy::RidgedMulti,
            is_gaseous: false,
            gravity: 1.80,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.035,
            exit_altitude_factor: 0.06,
        }
    }

    pub fn europa() -> Self {
        Self {
            name: "Europa",
            frequency: 2.5,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 500.0,
            seed: 111,
            color_ramp: vec![
                (0.0, [200, 220, 240, 255]),  // Light Blue Ice
                (0.4, [220, 230, 240, 255]),  // Pale Ice
                (0.7, [240, 245, 250, 255]),  // Near White
                (1.0, [255, 255, 255, 255]),  // Pure White
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 1.31,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.035,
            exit_altitude_factor: 0.06,
        }
    }

    pub fn ceres() -> Self {
        Self {
            name: "Ceres",
            frequency: 2.0,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 1500.0,
            seed: 112,
            color_ramp: vec![
                (0.0, [30, 30, 30, 255]),     // Very Dark Gray
                (0.5, [70, 70, 70, 255]),     // Dark Gray
                (1.0, [110, 110, 110, 255]),  // Medium Gray
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 0.28,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.06,
            exit_altitude_factor: 0.10,
        }
    }

    pub fn charon() -> Self {
        Self {
            name: "Charon",
            frequency: 2.0,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 1000.0,
            seed: 113,
            color_ramp: vec![
                (0.0, [100, 110, 120, 255]),  // Gray-Blue Dark
                (0.5, [150, 160, 170, 255]),  // Gray-Blue
                (1.0, [200, 210, 220, 255]),  // Gray-Blue Light
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 0.29,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.05,
            exit_altitude_factor: 0.08,
        }
    }

    pub fn haumea() -> Self {
        Self {
            name: "Haumea",
            frequency: 2.0,
            octaves: 5,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 2000.0,
            seed: 114,
            color_ramp: vec![
                (0.0, [200, 200, 210, 255]),  // Silver White
                (0.5, [230, 230, 240, 255]),  // Bright Ice
                (1.0, [255, 255, 255, 255]),  // Pure White
            ],
            strategy: NoiseStrategy::RidgedMulti,
            is_gaseous: false,
            gravity: 0.40,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.045,
            exit_altitude_factor: 0.075,
        }
    }

    pub fn makemake() -> Self {
        Self {
            name: "Makemake",
            frequency: 1.8,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 1500.0,
            seed: 115,
            color_ramp: vec![
                (0.0, [102, 51, 0, 255]),     // Dark Reddish-Brown
                (0.5, [153, 76, 0, 255]),     // Medium Red-Brown
                (1.0, [204, 102, 0, 255]),    // Lighter Red-Brown
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 0.50,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.05,
            exit_altitude_factor: 0.08,
        }
    }

    pub fn eris() -> Self {
        Self {
            name: "Eris",
            frequency: 1.8,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 1500.0,
            seed: 116,
            color_ramp: vec![
                (0.0, [150, 150, 150, 255]),  // Medium Gray
                (0.5, [200, 200, 200, 255]),  // Light Gray
                (1.0, [240, 240, 240, 255]),  // White-Gray
            ],
            strategy: NoiseStrategy::Smooth,
            is_gaseous: false,
            gravity: 0.82,
            atmosphere_density: 0.0,
            atmosphere_color: [0.0, 0.0, 0.0, 0.0],
            entry_altitude_factor: 0.04,
            exit_altitude_factor: 0.07,
        }
    }

    pub fn aphora() -> Self {
        Self {
            name: "Aphora",
            frequency: 0.5,
            octaves: 9,
            lacunarity: 2.0,
            persistence: 0.5,
            amplitude: 22000.0,
            seed: 117,
            color_ramp: vec![
                (0.0, [75, 0, 130, 255]),     // Indigo
                (0.3, [128, 0, 128, 255]),    // Purple
                (0.6, [218, 112, 214, 255]),  // Orchid
                (1.0, [255, 0, 255, 255]),    // Magenta
            ],
            strategy: NoiseStrategy::Billow,
            is_gaseous: true,
            gravity: 18.0,
            atmosphere_density: 0.95,
            atmosphere_color: [0.6, 0.2, 0.8, 1.0],
            entry_altitude_factor: 0.008,
            exit_altitude_factor: 0.014,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn test_planet_noise_profile_lookup() {
        let earth = PlanetNoiseProfile::for_planet("Earth");
        assert_eq!(earth.name, "Earth");
        assert!(!earth.is_gaseous);
        assert!(earth.amplitude > 0.0);

        let jupiter = PlanetNoiseProfile::for_planet("Jupiter");
        assert_eq!(jupiter.name, "Jupiter");
        assert!(jupiter.is_gaseous);
        assert_eq!(jupiter.atmosphere_density, 1.0);

        let mars = PlanetNoiseProfile::for_planet("Mars");
        assert_eq!(mars.name, "Mars");
        assert!(!mars.is_gaseous);

        let moon = PlanetNoiseProfile::for_planet("Moon");
        assert_eq!(moon.name, "Luna");

        let unknown = PlanetNoiseProfile::for_planet("NonExistentBody");
        assert_eq!(unknown.name, "Earth");
    }

    #[test]
    fn test_deterministic_noise_sampling() {
        let mars = PlanetNoiseProfile::for_planet("Mars");
        let sample1 = mars.sample_noise(10.5, -20.3);
        let sample2 = mars.sample_noise(10.5, -20.3);
        assert_eq!(sample1, sample2);
        assert!(sample1.is_finite());

        let jupiter = PlanetNoiseProfile::for_planet("Jupiter");
        let jup1 = jupiter.sample_noise(5.0, 1.2);
        let jup2 = jupiter.sample_noise(5.0, 1.2);
        assert_eq!(jup1, jup2);
        assert!(jup1.is_finite());

        let uranus = PlanetNoiseProfile::for_planet("Uranus");
        let ur1 = uranus.sample_noise(PI, -1.5);
        let ur2 = uranus.sample_noise(PI, -1.5);
        assert_eq!(ur1, ur2);
        assert!(ur1.is_finite());

        let pluto = PlanetNoiseProfile::for_planet("Pluto");
        let pl1 = pluto.sample_noise(0.0, 0.0);
        let pl2 = pluto.sample_noise(0.0, 0.0);
        assert_eq!(pl1, pl2);
        assert!(pl1.is_finite());
    }

    #[test]
    fn test_color_ramp_interpolation() {
        let mars = PlanetNoiseProfile::for_planet("Mars");
        let color_low = mars.height_to_color(0.0);
        let color_mid = mars.height_to_color(0.5);
        let color_high = mars.height_to_color(1.0);

        assert_eq!(color_low[3], 255);
        assert_eq!(color_mid[3], 255);
        assert_eq!(color_high[3], 255);

        let color_below = mars.height_to_color(-0.5);
        let color_above = mars.height_to_color(1.5);
        assert_eq!(color_below, color_low);
        assert_eq!(color_above, color_high);
    }
}

