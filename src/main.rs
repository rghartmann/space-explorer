mod audio;
#[cfg(feature = "autoplay")]
mod autoplay;
mod components;
mod display;
mod flight;
mod game_state;
mod hud;
mod particles;
mod rendering;
mod resources;
mod scene;
mod surface;
mod textures;

use bevy::prelude::*;
use bevy::window::WindowMode;
use bevy::winit::WinitSettings;

use crate::audio::AudioPlugin;
use crate::flight::FlightPlugin;
use crate::game_state::GameStatePlugin;
use crate::hud::HudPlugin;
use crate::particles::ParticlePlugin;
use crate::rendering::RenderingPlugin;
use crate::resources::{AppState, AutoPilotState, FlightState, LoadingAssets};
use crate::scene::ScenePlugin;
use crate::surface::SurfacePlugin;

fn main() {
    if std::env::args().any(|a| a == "--bake-aphora") {
        surface::aphora::bake();
        return;
    }
    if std::env::args().any(|a| a == "--bake-globes") {
        surface::load::bake_globes();
        return;
    }
    // Scripted flights draw off-screen, unless they are to behave like the real game.
    let hidden = cfg!(feature = "autoplay") && std::env::var_os("AUTOPLAY_WINDOW").is_none();
    let mut app = App::new();
    app
        .insert_resource(ClearColor(Color::srgb(0.001, 0.001, 0.003)))
        .insert_resource(WinitSettings {
            focused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs_f64(1.0 / 60.0),
            ),
            unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs_f64(1.0 / 30.0),
            ),
        })
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Space Explorer - Solar System Exploration & Auto-Pilot".into(),
                mode: if hidden {
                    WindowMode::Windowed
                } else {
                    WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
                },
                focused: !hidden,
                ..default()
            }),
            ..default()
        }))
        .init_state::<AppState>()
        .init_resource::<FlightState>()
        .init_resource::<AutoPilotState>()
        .init_resource::<LoadingAssets>()
        .add_plugins((
            ScenePlugin,
            GameStatePlugin,
            FlightPlugin,
            RenderingPlugin,
            HudPlugin,
            AudioPlugin,
            ParticlePlugin,
            SurfacePlugin,
            display::DisplayPlugin,
            textures::TexturePlugin,
        ));
    #[cfg(feature = "autoplay")]
    app.add_plugins(autoplay::AutoplayPlugin);

    // Friendly rounded lettering for all text (SIL Open Font License).
    if let Ok(font) = std::fs::read(surface::load::asset_dir().join("fonts/Nunito.ttf")) {
        let mut fonts = app.world_mut().resource_mut::<Assets<Font>>();
        let _ = fonts.insert(AssetId::default(), Font::from_bytes(font));
    }

    app.run();
}
