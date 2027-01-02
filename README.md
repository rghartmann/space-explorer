# Space Explorer

A game for curious kids (and their parents): fly a spaceship around the solar system, pick any world, and land on it without a single loading screen. Built in Rust with the Bevy engine.

## What you can do

- **Fly from space to the ground in one go.** The same terrain covers the view from orbit and the pebbles under the ship, drawn at true scale.
- **Stand on real landscapes.** Earth, the Moon, Mars, Mercury, Venus, Ceres, Pluto and Charon use real elevation maps and photo mosaics from NASA, USGS and partners. Fine detail below the maps' resolution is generated.
- **Visit famous places.** Landing picks a sunlit spot such as Apollo 11's landing site, Olympus Mons or the Himalayas, and tells you something about it.
- **Dive into the giants.** Jupiter, Saturn, Uranus and Neptune have no ground, so you fly among their clouds. Aphora is a make-believe world you can land on: trees of every colour, lakes and rivers, glowing crystals and giant mushrooms, a rainbow that never fades, and dragons that fly along with you.

Some things are best guesses: Io and Europa have no global elevation maps, so their hills and cracks are derived from photographs. Haumea, Makemake and Eris have never been seen up close and are imagined. Planets look larger from far away than they really would, so that you can find them.

## Running it

```sh
cargo run --release
```

The first build takes several minutes. Bevy 0.20 needs Rust 1.97 or newer.

## Controls

| Key | Near a world | In open space |
| :--- | :--- | :--- |
| **L** | Land by itself (dive to the clouds on a giant) | Pull towards the nearest world |
| **Space** | Take off after landing | Stop the autopilot |
| **W / S** | Faster / slower | Start or stop speeding up / slowing down |
| **O** | Climb back to space | Move away |
| **M** | Choose another world (click, or type its number) | Same |
| **Mouse, arrows, A / D** | Steer (arrow up lowers the nose, arrow down raises it); look around after landing | Steer |
| **Q / E** | Roll | Roll |
| **X** | Stop | Stop |
| **Left Shift** | Extra speed | |
| **Esc** twice | Quit | Quit |

On the Moon, **L** lands where the Earth stands above the horizon.

You cannot crash: the ship slows down by itself near the ground.

## For developers

| Path | What it does |
| :--- | :--- |
| `src/surface/` | Everything near a world: `bodies.rs` (data, facts, landing sites), `height.rs` (elevation), `terrain.rs` (quadtree mesh), `flight.rs`, `lighting.rs`, `scatter.rs` (rocks and trees), `simplify.rs` (simpler meshes for distant ones), `clouds.rs` (draws the solid clouds at half size) |
| `assets/shaders/` | Ground shader, and the atmosphere with its volumetric clouds (WESL) |
| `src/display.rs` | Lowers the 3D resolution when the computer cannot keep up; text stays sharp |
| `src/flight.rs` | Open-space flight and autopilot |
| `scripts/generate_world_maps.py` | Generates the maps that do not exist in reality |
| `cargo run -- --bake-aphora` | Redraws Aphora's maps from the game's own terrain |
| `cargo run --release -- --bake-globes` | Redraws the globes seen from open space from the detailed maps |
| `scripts/export_dragon.py` | Rebuilds the dragon model with baked textures (Blender) |
| `scripts/generate_dragon_sounds.py` | Synthesises the dragon sounds |
| `scripts/make_ground_light_maps.py` | Packs roughness and occlusion maps for the ground textures |
| `src/autoplay.rs` | Plays scripted flights and saves screenshots |

```sh
cargo test
AUTOPLAY="start; goto Mars 0.9; ready; shot orbit; key L; landed; ready; shot ground" \
    cargo run --features autoplay     # screenshots in target/autoplay
```

---

## Credits & Attributions

This project incorporates public domain science datasets, NASA planetary maps, and ambient audio assets.

### ☀️ Central Sun (4K Surface & Animation)
- **Sun Surface Map & Solar Animation Loop**:
  - High-resolution 4K Carrington surface map and 16-frame Extreme Ultraviolet (304 Å EUV) chromosphere animation loop sourced from **NASA Scientific Visualization Studio (SVS)** [SVS 30362: Full Map of the Sun's Surface](https://svs.gsfc.nasa.gov/30362).
  - Datasets captured by **NASA Solar Dynamics Observatory (SDO / AIA)** and **NASA STEREO (EUVI)** spacecraft.

### 🪐 Planetary & Moons Textures
- **Mercury, Venus, Earth, Moon, Mars, Jupiter, Saturn, Uranus, Neptune, Pluto**:
  - Maps sourced and adapted from **NASA / JPL-Caltech**, **USGS Astrogeology Science Center**, and [Solar System Scope](https://www.solarsystemscope.com/textures/).
- **Dwarf Planets (Ceres, Haumea, Makemake, Eris, Charon)**:
  - Surface imagery adapted from NASA Spacecraft Data (**Dawn**, **New Horizons**) and ESA/Hubble Space Telescope observations.
- **Saturn Ring System**:
  - Radial alpha transparency ring map provided by **NASA / JPL / Space Science Institute**.

### 🏔️ Surface maps, ground textures, rocks and trees
- Sources, licences and credit lines for everything in `assets/planets`, `assets/ground` and `assets/audio/wind_loop.wav`: see [`assets/planets/CREDITS.md`](assets/planets/CREDITS.md).
- Cloud colours of Saturn, Uranus and Neptune are based on the [Solar System Scope](https://www.solarsystemscope.com/textures/) maps (CC BY 4.0), with generated detail.
- Lettering: [Nunito](https://github.com/googlefonts/nunito), SIL Open Font License (`assets/fonts/Nunito-OFL.txt`).

### 🌌 Deep Space Spheremap & Skybox
- **Deep Space Skybox Spheremap**:
  - High-resolution 10K panoramic starfield spheremap courtesy of **European Southern Observatory (ESO)** and **NASA Deep Space Imagery**.

### 🚀 3D Spaceship Model
- **Spaceship Avatar**:
  - Rendered from custom Blender 3D model (`assets/models/spaceship.blend`).

### 🔊 Audio & Soundscapes
- **Ambient Space Music (`ambient_piano.wav`)**:
  - Deep space ambient piano soundscape.
- **Engine Sound (`engine_hum.wav`)**:
  - Procedurally generated low-frequency sub-bass thruster hum.

---

## Release History

- **`v0.2.0` (Performance & Feature Release)**: Frame-rate & thermal performance optimizations (60 FPS cap, starfield transform culling, asteroid rotation culling, LOD early-exit, gas giant mesh optimization), Aphora dragon planet simulation, and interactive Autopilot navigation menu.
- **`v0.1.0` (Stable Baseline)**: Initial stable release featuring simplified 3rd-person spaceflight navigation controls, AutoNav target locking, celestial HUD projection, dynamic Sun animation, and multi-body planetary rendering. Revert target point for future developments.

---

## License

This project is open-source under the MIT License. Planetary imagery and astronomical datasets remain subject to their respective NASA/JPL/ESO public domain attributions.

## Disclaimer

This game is for educational purposes only. It is not a commercial product, and no distribution is allowed.
