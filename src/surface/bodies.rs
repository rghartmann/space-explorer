//! Per-world data for the surface system: elevation ranges, atmosphere, ground
//! materials, curated landing sites and kid-friendly facts.

use bevy::math::{DVec3, Vec3};

/// Layers of the ground texture array, in load order (see `GROUND_LAYERS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Ground {
    Grass = 0,
    /// Chosen by the ground shader from Earth's colour map.
    #[allow(dead_code)]
    Forest = 1,
    Rock = 2,
    Sand = 3,
    Snow = 4,
    Regolith = 5,
    RedSoil = 6,
    Ice = 7,
    Lava = 8,
}

pub const GROUND_LAYERS: [&str; 9] = [
    "grass",
    "forest_floor",
    "rock",
    "sand",
    "snow",
    "regolith",
    "red_soil",
    "ice",
    "basalt",
];

/// Scattering coefficients are per km at sea level; scale heights are in km.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    pub rayleigh: Vec3,
    pub rayleigh_height: f32,
    pub mie: Vec3,
    pub mie_absorb: Vec3,
    pub mie_height: f32,
    pub mie_g: f32,
    /// Altitude at which the air is treated as vacuum.
    pub top: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Clouds {
    pub altitude: f32,
    pub thickness: f32,
    pub color: Vec3,
    /// Opacity of a fully covered area.
    pub opacity: f32,
    /// Coverage used when the world has no cloud map.
    pub coverage: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Site {
    pub name: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub fact: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub name: &'static str,
    /// Typical ground colour, reflected on the ship's hull.
    pub tone: Vec3,
    /// Lengths of the axes relative to the radius: Haumea is stretched by its fast spin.
    pub shape: DVec3,
    /// How much of the map's colour strength to keep.
    pub vivid: f32,
    /// File stem used under `assets/planets/`.
    pub key: &'static str,
    /// Metres represented by 0 and 65535 in the height map.
    pub height_range: (f64, f64),
    /// Relief in km used when there is no height map.
    pub fallback_relief: f64,
    /// Smallest amount of small-scale roughness, as km of relief per map cell.
    pub base_roughness: f64,
    pub craters: f64,
    pub has_ocean: bool,
    pub gas: bool,
    /// A make-believe world whose landscape is invented (see `aphora.rs`).
    pub fantasy: bool,
    pub ground: Ground,
    pub cliff: Ground,
    pub air: Option<Air>,
    pub clouds: Option<Clouds>,
    pub gravity: f32,
    pub temperature: &'static str,
    pub day: &'static str,
    pub fact: &'static str,
    pub sites: &'static [Site],
}

const EARTH_AIR: Air = Air {
    rayleigh: Vec3::new(5.8e-3, 13.5e-3, 33.1e-3),
    rayleigh_height: 8.0,
    mie: Vec3::splat(4.0e-3),
    mie_absorb: Vec3::splat(0.5e-3),
    mie_height: 1.2,
    mie_g: 0.78,
    top: 90.0,
};

const DEFAULT: Body = Body {
    name: "",
    tone: Vec3::ZERO,
    shape: DVec3::ONE,
    vivid: 1.0,
    key: "",
    height_range: (0.0, 0.0),
    fallback_relief: 4.0,
    base_roughness: 0.28,
    craters: 0.0,
    has_ocean: false,
    gas: false,
    fantasy: false,
    ground: Ground::Regolith,
    cliff: Ground::Rock,
    air: None,
    clouds: None,
    gravity: 1.0,
    temperature: "",
    day: "",
    fact: "",
    sites: &[],
};

/// Thick coloured haze. Its colour comes from absorbing the other colours, so both
/// the sky and the light that gets through take on the same tint.
const fn haze(r: f32, g: f32, b: f32, strength: f32, height: f32, top: f32) -> Air {
    Air {
        rayleigh: Vec3::new(r * r * strength, g * g * strength, b * b * strength),
        rayleigh_height: height,
        mie: Vec3::new(r * strength * 0.6, g * strength * 0.6, b * strength * 0.6),
        mie_absorb: Vec3::new((1.0 - r) * strength * 2.4, (1.0 - g) * strength * 2.4, (1.0 - b) * strength * 2.4),
        mie_height: height * 0.95,
        mie_g: 0.6,
        top,
    }
}

pub static BODIES: &[Body] = &[
    Body {
        name: "Mercury",
        tone: Vec3::new(0.14, 0.13, 0.12),
        key: "mercury",
        height_range: (-5373.0, 4466.0),
        craters: 1.0,
        gravity: 3.7,
        temperature: "430 °C by day, -180 °C at night",
        day: "176 Earth days from sunrise to sunrise",
        fact: "Mercury is the smallest planet and the closest to the Sun. A year here is only 88 days long!",
        sites: &[
            Site { name: "Caloris Basin", lat: 31.0, lon: 162.0, fact: "A giant space rock hit here long ago and left a crater wider than Texas." },
            Site { name: "Rachmaninoff Crater", lat: 27.6, lon: 57.6, fact: "This crater has two rings, one inside the other, like a target." },
            Site { name: "Kuiper Crater", lat: -11.3, lon: -31.2, fact: "One of the brightest spots on Mercury. Young craters look brighter than old ones." },
            Site { name: "Beethoven Basin", lat: -20.8, lon: -123.9, fact: "Craters on Mercury are named after artists and musicians. This one is as wide as Germany." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Venus",
        tone: Vec3::new(0.5, 0.38, 0.2),
        vivid: 0.5,
        key: "venus",
        height_range: (-2886.0, 11536.0),
        ground: Ground::RedSoil,
        cliff: Ground::Lava,
        air: Some(Air {
            rayleigh: Vec3::splat(4.0e-3),
            rayleigh_height: 15.0,
            mie: Vec3::splat(13.0e-3),
            mie_absorb: Vec3::new(0.3e-3, 4.5e-3, 13.0e-3),
            mie_height: 13.0,
            mie_g: 0.6,
            top: 110.0,
        }),
        clouds: Some(Clouds { altitude: 48.0, thickness: 8.0, color: Vec3::new(1.0, 0.88, 0.62), opacity: 0.97, coverage: 1.0 }),
        gravity: 8.87,
        temperature: "465 °C, hot enough to melt lead",
        day: "117 Earth days from sunrise to sunrise",
        fact: "Venus is the hottest planet. Its thick clouds trap heat like a blanket.",
        sites: &[
            Site { name: "Maxwell Montes", lat: 65.2, lon: 3.3, fact: "The tallest mountains on Venus, higher than Mount Everest." },
            Site { name: "Maat Mons", lat: 0.5, lon: -165.4, fact: "A huge volcano, 8 km high. Venus has more volcanoes than any other planet." },
            Site { name: "Venera 13 landing site", lat: -7.5, lon: -57.0, fact: "A robot landed here in 1982. It survived the heat for 127 minutes and sent back colour photos." },
            Site { name: "Ovda Highlands", lat: -2.8, lon: 85.6, fact: "The ground here is wrinkled like a crumpled blanket. Nobody knows exactly why." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Earth",
        tone: Vec3::new(0.12, 0.15, 0.12),
        key: "earth",
        height_range: (-10362.0, 6407.0),
        base_roughness: 0.1,
        has_ocean: true,
        ground: Ground::Grass,
        air: Some(EARTH_AIR),
        clouds: Some(Clouds { altitude: 5.0, thickness: 2.6, color: Vec3::ONE, opacity: 0.92, coverage: 0.45 }),
        gravity: 9.81,
        temperature: "15 °C on average",
        day: "24 hours",
        fact: "Earth is our home, and the only place we know of with living things.",
        sites: &[
            Site { name: "The Himalayas", lat: 27.95, lon: 86.75, fact: "Mount Everest is here. It is 8,849 metres tall and still growing a tiny bit each year." },
            Site { name: "The Sahara Desert", lat: 25.0, lon: 9.0, fact: "The biggest hot desert in the world. Long ago it was green, with lakes and hippos." },
            Site { name: "The Grand Canyon", lat: 36.1, lon: -112.1, fact: "A river carved this canyon over millions of years." },
            Site { name: "The Amazon Rainforest", lat: -4.5, lon: -62.0, fact: "Home to about one in ten of all known kinds of animals and plants." },
            Site { name: "The Alps", lat: 46.2, lon: 8.2, fact: "These mountains formed when Africa slowly bumped into Europe." },
            Site { name: "The Andes", lat: -32.4, lon: -69.9, fact: "The longest mountain range on land: about 7,000 km." },
            Site { name: "The Serengeti", lat: -2.4, lon: 34.8, fact: "More than a million wildebeest walk across these plains every year." },
            Site { name: "The Australian Outback", lat: -25.0, lon: 131.0, fact: "The red colour comes from rusty iron in the soil, just like on Mars!" },
            Site { name: "Antarctica", lat: -78.0, lon: 20.0, fact: "The coldest place on Earth. The ice here is up to 4 km thick." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Moon",
        tone: Vec3::new(0.15, 0.145, 0.135),
        key: "moon",
        height_range: (-8982.0, 10623.0),
        craters: 1.0,
        gravity: 1.62,
        temperature: "120 °C in sunlight, -130 °C in the dark",
        day: "29.5 Earth days from sunrise to sunrise",
        fact: "The Moon has no air and no wind, so astronauts' footprints can last for millions of years.",
        sites: &[
            Site { name: "Sea of Tranquility (Apollo 11)", lat: 0.67, lon: 23.47, fact: "On July 20, 1969, Neil Armstrong and Buzz Aldrin became the first people to walk on the Moon, right here." },
            Site { name: "Tycho Crater", lat: -43.3, lon: -11.4, fact: "You can see this crater from Earth. Look for bright lines spreading out from it!" },
            Site { name: "Humboldt Crater", lat: -28.25, lon: 79.75, fact: "Look for the Earth! From here it always hangs low over the horizon, because the Moon keeps the same side turned towards us." },
            Site { name: "Hadley Rille (Apollo 15)", lat: 26.13, lon: 3.63, fact: "Astronauts drove the first Moon car here in 1971." },
            Site { name: "Copernicus Crater", lat: 9.6, lon: -20.1, fact: "This crater is 93 km wide and nearly 4 km deep." },
            Site { name: "Far Side Highlands", lat: 10.0, lon: 165.0, fact: "We never see this side from Earth, because the Moon always shows us the same face." },
            Site { name: "Eastern Highlands", lat: -10.0, lon: 95.0, fact: "The bright parts of the Moon are old mountains. The dark parts are ancient lava." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Mars",
        tone: Vec3::new(0.32, 0.17, 0.09),
        key: "mars",
        height_range: (-8163.0, 21171.0),
        craters: 0.35,
        ground: Ground::RedSoil,
        air: Some(Air {
            rayleigh: Vec3::new(0.3e-3, 0.5e-3, 0.9e-3),
            rayleigh_height: 11.0,
            mie: Vec3::new(9.5e-3, 9.0e-3, 8.0e-3),
            mie_absorb: Vec3::new(0.2e-3, 2.6e-3, 6.0e-3),
            mie_height: 9.0,
            mie_g: 0.68,
            top: 85.0,
        }),
        gravity: 3.71,
        temperature: "-60 °C on average",
        day: "24 hours and 37 minutes",
        fact: "Mars is red because its soil is full of rust. Robots are exploring it right now!",
        sites: &[
            Site { name: "Olympus Mons", lat: 18.4, lon: -133.2, fact: "The tallest volcano in the solar system: about two and a half times as high as Mount Everest." },
            Site { name: "Valles Marineris", lat: -13.0, lon: -61.0, fact: "A canyon so long it would stretch all the way across the United States." },
            Site { name: "Gale Crater (Curiosity rover)", lat: -4.6, lon: 137.4, fact: "The Curiosity rover landed here in 2012. It found that there was once a lake." },
            Site { name: "Jezero Crater (Perseverance rover)", lat: 18.4, lon: 77.5, fact: "The Perseverance rover brought a little helicopter here, the first to fly on another planet." },
            Site { name: "Hellas Basin", lat: -42.0, lon: 66.0, fact: "One of the biggest and deepest craters in the solar system: over 7 km deep." },
            Site { name: "Meridiani Plains (Opportunity rover)", lat: -1.9, lon: -5.5, fact: "The Opportunity rover was built to last 90 days. It explored here for almost 15 years!" },
        ],
        ..DEFAULT
    },
    Body {
        name: "Ceres",
        tone: Vec3::new(0.09, 0.09, 0.09),
        key: "ceres",
        height_range: (-6891.0, 9867.0),
        craters: 1.0,
        gravity: 0.28,
        temperature: "-105 °C",
        day: "9 hours",
        fact: "Ceres is a dwarf planet, and the biggest object in the asteroid belt.",
        sites: &[
            Site { name: "Occator Crater", lat: 19.8, lon: -120.7, fact: "Bright salty spots shine here. They came from salty water under the ground." },
            Site { name: "Ahuna Mons", lat: -10.5, lon: -43.8, fact: "A lonely mountain that may be an ice volcano." },
            Site { name: "Kerwan Crater", lat: -10.8, lon: 123.9, fact: "The biggest crater on Ceres, 280 km wide." },
            Site { name: "Haulani Crater", lat: 5.8, lon: 10.8, fact: "One of the youngest craters on Ceres. Its fresh material has a bluish colour." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Io",
        tone: Vec3::new(0.5, 0.44, 0.2),
        key: "io",
        height_range: (-3970.0, 10586.0),
        fallback_relief: 5.0,
        base_roughness: 0.24,
        ground: Ground::Sand,
        cliff: Ground::Lava,
        gravity: 1.8,
        temperature: "-130 °C, but lava is over 1,000 °C",
        day: "42 hours",
        fact: "Io is covered in erupting volcanoes. The yellow colour is sulphur, which smells like rotten eggs.",
        sites: &[
            Site { name: "Loki Patera", lat: 12.3, lon: 48.7, fact: "A lake of lava bigger than many countries." },
            Site { name: "Pele Volcano", lat: -18.7, lon: 104.7, fact: "This volcano can shoot material 300 km up into space." },
            Site { name: "Tvashtar", lat: 62.8, lon: -123.5, fact: "A spacecraft on its way to Pluto photographed a giant eruption here." },
            Site { name: "Colchis Regio", lat: 5.0, lon: 160.0, fact: "This side of Io always faces away from Jupiter." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Europa",
        tone: Vec3::new(0.62, 0.6, 0.56),
        vivid: 0.55,
        key: "europa",
        height_range: (-461.0, 559.0),
        fallback_relief: 0.6,
        base_roughness: 0.4,
        ground: Ground::Ice,
        cliff: Ground::Ice,
        gravity: 1.31,
        temperature: "-160 °C",
        day: "3.5 Earth days",
        fact: "Under Europa's ice there may be an ocean with more water than all of Earth's seas. Could something live there?",
        sites: &[
            Site { name: "Conamara Chaos", lat: 9.7, lon: 87.3, fact: "Giant blocks of ice broke, floated and froze again here." },
            Site { name: "Pwyll Crater", lat: -25.2, lon: 88.6, fact: "One of Europa's youngest craters. Bright ice splashed out over a thousand kilometres." },
            Site { name: "Thera Macula", lat: -46.7, lon: 178.8, fact: "There might be a hidden lake inside the ice below this spot." },
            Site { name: "Tyre Region", lat: 33.6, lon: -146.6, fact: "Rings in the ice show where something huge once crashed." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Pluto",
        tone: Vec3::new(0.52, 0.49, 0.45),
        vivid: 0.4,
        key: "pluto",
        height_range: (-4090.0, 6335.0),
        craters: 0.3,
        ground: Ground::Snow,
        cliff: Ground::Ice,
        air: Some(Air {
            // Pluto's thin haze layers really are blue.
            rayleigh: Vec3::new(0.5e-3, 0.75e-3, 1.2e-3),
            rayleigh_height: 40.0,
            mie: Vec3::splat(0.25e-3),
            mie_absorb: Vec3::ZERO,
            mie_height: 25.0,
            mie_g: 0.6,
            top: 160.0,
        }),
        gravity: 0.62,
        temperature: "-230 °C",
        day: "6.4 Earth days",
        fact: "Pluto has a giant heart made of frozen nitrogen. A spacecraft visited it for the first time in 2015.",
        sites: &[
            Site { name: "Sputnik Planitia", lat: 20.0, lon: 178.0, fact: "This is the left half of Pluto's heart: a smooth, slowly moving sea of ice." },
            Site { name: "Tenzing Montes", lat: -16.0, lon: 176.0, fact: "Mountains made of water ice, frozen as hard as rock. Some are 6 km high." },
            Site { name: "Cthulhu Macula", lat: -5.0, lon: 110.0, fact: "A dark region the colour of tar, longer than the distance from Paris to Moscow." },
            Site { name: "Pluto's other side", lat: 5.0, lon: -10.0, fact: "The spacecraft flew past so fast that we only have blurry photos of this side. Some of this ground is a guess." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Charon",
        tone: Vec3::new(0.22, 0.21, 0.2),
        vivid: 0.7,
        key: "charon",
        height_range: (-14126.0, 6899.0),
        craters: 0.7,
        ground: Ground::Regolith,
        cliff: Ground::Ice,
        gravity: 0.29,
        temperature: "-220 °C",
        day: "6.4 Earth days",
        fact: "Charon is half as wide as Pluto. The two spin around each other like dancers holding hands.",
        sites: &[
            Site { name: "Mordor Macula", lat: 75.0, lon: 0.0, fact: "The red cap on Charon's north pole is coloured by gas that escaped from Pluto." },
            Site { name: "Serenity Chasma", lat: 0.0, lon: 30.0, fact: "A canyon deeper than the Grand Canyon." },
            Site { name: "Charon's other side", lat: 0.0, lon: 180.0, fact: "We have only seen this side from far away, so some of this ground is a guess." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Haumea",
        tone: Vec3::new(0.55, 0.55, 0.57),
        shape: DVec3::new(1.35, 0.85, 1.0),
        key: "haumea",
        height_range: (-9301.0, 3088.0),
        craters: 0.6,
        ground: Ground::Ice,
        cliff: Ground::Ice,
        gravity: 0.4,
        temperature: "-240 °C",
        day: "Just 4 hours",
        fact: "Haumea spins so fast that it is stretched into the shape of an egg. Nobody has seen it up close: this ground is imagined.",
        sites: &[
            Site { name: "The Dark Red Spot", lat: 8.0, lon: 40.0, fact: "Telescopes can tell that one part of Haumea is redder than the rest, but not why." },
            Site { name: "The Ice Plains", lat: -12.0, lon: -140.0, fact: "Haumea shines because it is covered in fresh, clean water ice." },
        ],
        ..DEFAULT
    },
    Body {
        name: "Makemake",
        tone: Vec3::new(0.5, 0.38, 0.28),
        key: "makemake",
        height_range: (-6024.0, 2472.0),
        craters: 0.6,
        ground: Ground::Snow,
        cliff: Ground::Ice,
        gravity: 0.5,
        temperature: "-240 °C",
        day: "23 hours",
        fact: "Makemake is named after a god from Easter Island. Nobody has seen it up close: this ground is imagined.",
        ..DEFAULT
    },
    Body {
        name: "Eris",
        tone: Vec3::new(0.6, 0.6, 0.6),
        key: "eris",
        height_range: (-4563.0, 2599.0),
        craters: 0.6,
        ground: Ground::Snow,
        cliff: Ground::Ice,
        gravity: 0.82,
        temperature: "-240 °C",
        day: "16 Earth days",
        fact: "Eris is so far away that sunlight takes about 13 hours to reach it. Nobody has seen it up close: this ground is imagined.",
        ..DEFAULT
    },
    Body {
        name: "Jupiter",
        tone: Vec3::new(0.45, 0.36, 0.26),
        key: "jupiter",
        gas: true,
        fallback_relief: 23.8,
        air: Some(haze(0.95, 0.8, 0.62, 1.6e-3, 45.0, 420.0)),
        clouds: Some(Clouds { altitude: 60.0, thickness: 14.0, color: Vec3::new(1.0, 0.93, 0.84), opacity: 0.75, coverage: 0.42 }),
        gravity: 24.8,
        temperature: "-110 °C at the cloud tops",
        day: "10 hours",
        fact: "Jupiter is a giant ball of gas, so there is no ground to land on. All the other planets would fit inside it!",
        ..DEFAULT
    },
    Body {
        name: "Saturn",
        tone: Vec3::new(0.5, 0.42, 0.28),
        key: "saturn",
        gas: true,
        fallback_relief: 20.4,
        air: Some(haze(1.0, 0.86, 0.6, 1.6e-3, 55.0, 420.0)),
        clouds: Some(Clouds { altitude: 70.0, thickness: 14.0, color: Vec3::new(1.0, 0.92, 0.74), opacity: 0.75, coverage: 0.42 }),
        gravity: 10.4,
        temperature: "-140 °C at the cloud tops",
        day: "10.7 hours",
        fact: "Saturn's rings are made of billions of pieces of ice, from tiny grains to chunks as big as houses.",
        ..DEFAULT
    },
    Body {
        name: "Uranus",
        tone: Vec3::new(0.3, 0.5, 0.55),
        key: "uranus",
        gas: true,
        fallback_relief: 13.6,
        air: Some(haze(0.45, 0.85, 1.0, 1.8e-3, 45.0, 380.0)),
        clouds: Some(Clouds { altitude: 60.0, thickness: 14.0, color: Vec3::new(0.86, 0.98, 1.0), opacity: 0.75, coverage: 0.42 }),
        gravity: 8.7,
        temperature: "-195 °C at the cloud tops",
        day: "17 hours",
        fact: "Uranus rolls around the Sun lying on its side, like a ball.",
        ..DEFAULT
    },
    Body {
        name: "Neptune",
        tone: Vec3::new(0.12, 0.25, 0.55),
        key: "neptune",
        gas: true,
        fallback_relief: 17.0,
        air: Some(haze(0.3, 0.55, 1.0, 1.9e-3, 45.0, 380.0)),
        clouds: Some(Clouds { altitude: 60.0, thickness: 14.0, color: Vec3::new(0.88, 0.94, 1.0), opacity: 0.75, coverage: 0.42 }),
        gravity: 11.2,
        temperature: "-200 °C at the cloud tops",
        day: "16 hours",
        fact: "Neptune has the fastest winds in the solar system: over 2,000 km per hour.",
        ..DEFAULT
    },
    Body {
        name: "Aphora",
        tone: Vec3::new(0.2, 0.2, 0.25),
        vivid: 1.15,
        key: "aphora",
        fallback_relief: 9.0,
        base_roughness: 0.05,
        has_ocean: true,
        fantasy: true,
        ground: Ground::Grass,
        // Thin, violet-tinted air: the stars never quite disappear.
        air: Some(Air {
            rayleigh: Vec3::new(0.95e-3, 0.8e-3, 2.4e-3),
            rayleigh_height: 9.0,
            mie: Vec3::new(1.1e-3, 0.8e-3, 1.2e-3),
            mie_absorb: Vec3::ZERO,
            mie_height: 1.6,
            mie_g: 0.8,
            top: 100.0,
        }),
        clouds: Some(Clouds { altitude: 7.5, thickness: 1.4, color: Vec3::new(1.0, 0.86, 0.95), opacity: 0.6, coverage: 0.3 }),
        gravity: 11.0,
        temperature: "A mild 22 °C, just right for dragons",
        day: "Nobody knows",
        fact: "Aphora is a secret, make-believe world. Dragons fly over its lakes and rivers, the trees come in every colour, and a rainbow always shines in the sky.",
        sites: &[
            Site { name: "Crystal Shore", lat: 18.475, lon: -27.823, fact: "Crystals grow very slowly, one tiny layer at a time. Real ones on Earth can take thousands of years. These ones glow!" },
            Site { name: "The Stone Towers", lat: 12.273, lon: -117.186, fact: "Flat-topped mountains like these really exist on Earth. In South America they are called tepuis, and some have their own kinds of plants on top." },
            Site { name: "Rainbow Lake", lat: -28.752, lon: 89.38, fact: "A rainbow appears when sunlight shines through drops of water, which split it into all its colours. Look for it opposite the Sun!" },
            Site { name: "Dragon's Rest", lat: 20.591, lon: 146.468, fact: "Listen for the wing beats. The biggest flying animal that ever lived on Earth was a pterosaur as wide as a small plane." },
            Site { name: "Whispering Woods", lat: -22.909, lon: -164.811, fact: "Leaves on Earth are green because of chlorophyll, which catches sunlight. In autumn it fades, and the reds and golds show through." },
            Site { name: "Glimmer Bay", lat: -21.637, lon: 4.204, fact: "Rivers never run straight for long. They swing from side to side in loops called meanders." },
            Site { name: "Sunrise Meadows", lat: -7.032, lon: 51.134, fact: "The air here is thin, so the sky stays dark enough to see the stars by day, just like on a very high mountain on Earth." },
        ],
        ..DEFAULT
    },
];

impl Body {
    /// Lowest and highest ground to expect relative to the smooth shape, km.
    pub fn relief(&self) -> (f64, f64) {
        let (low, high) = self.height_range;
        let spare = 2.0 + self.fallback_relief;
        (low / 1000.0 - spare, high / 1000.0 + spare)
    }

    /// How far the smooth shape rises above the reference radius at `dir`, km.
    pub fn bulge(&self, dir: DVec3, radius: f64) -> f64 {
        if self.shape == DVec3::ONE {
            return 0.0;
        }
        radius * (1.0 / (dir / self.shape).length() - 1.0)
    }
}

pub fn find(name: &str) -> Option<&'static Body> {
    BODIES.iter().find(|b| b.name == name)
}

/// Unit vector for a latitude/longitude in degrees, in the planet's own frame.
/// +Y is north; longitude -180 is at +X and east is counter-clockwise from above.
pub fn direction(lat: f64, lon: f64) -> DVec3 {
    let (lat, theta) = (lat.to_radians(), (lon + 180.0).to_radians());
    DVec3::new(lat.cos() * theta.cos(), lat.sin(), -lat.cos() * theta.sin())
}

/// Inverse of [`direction`] as map coordinates in `0..1`.
pub fn map_uv(dir: DVec3) -> (f64, f64) {
    let u = (-dir.z).atan2(dir.x) / std::f64::consts::TAU;
    let v = 0.5 - dir.y.clamp(-1.0, 1.0).asin() / std::f64::consts::PI;
    (u.rem_euclid(1.0), v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_destination_except_the_sun_has_surface_data() {
        for d in crate::components::AUTOPILOT_DESTINATIONS {
            assert_eq!(find(d.name).is_some(), d.name != "Sun", "{}", d.name);
        }
    }

    #[test]
    fn map_coordinates_match_site_directions() {
        for body in BODIES {
            for s in body.sites {
                let (u, v) = map_uv(direction(s.lat, s.lon));
                assert!((u - (s.lon + 180.0) / 360.0).abs() < 1e-9, "{}", s.name);
                assert!((v - (90.0 - s.lat) / 180.0).abs() < 1e-9, "{}", s.name);
            }
        }
    }

    #[test]
    fn east_is_to_the_right_when_north_is_up() {
        // Seen from outside, moving east must go right, or the globe is mirrored.
        let here = direction(0.0, 0.0);
        let east = direction(0.0, 1.0) - here;
        let right = DVec3::Y.cross(here);
        assert!(east.dot(right) > 0.0);
    }
}
