use bevy::prelude::*;

use crate::resources::{AppState, LoadingAssets};

pub struct GameStatePlugin;

impl Plugin for GameStatePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(AppState::MainMenu), setup_main_menu)
            .add_systems(
                Update,
                (main_menu_input, update_loading_status_text)
                    .run_if(in_state(AppState::MainMenu)),
            )
            .add_systems(OnExit(AppState::MainMenu), cleanup_main_menu)
            .add_systems(
                Update,
                update_fade_overlay.run_if(resource_exists::<FadeOverlay>),
            );
    }
}

// ---------------------------------------------------------------------------
// Components & Resources
// ---------------------------------------------------------------------------

/// Marker for all main-menu UI entities so we can bulk-despawn on exit.
#[derive(Component)]
struct MainMenuUI;

/// Marker for the "Start Game" label so we can animate it.
#[derive(Component)]
struct StartGameLabel;

/// Marker for the loading status text shown on the main menu.
#[derive(Component)]
struct LoadingStatusText;

/// Marker for the spinning loading wheel indicator.
#[derive(Component)]
struct SpinnerWheel;

/// Controls a full-screen fade overlay used for state transitions.
#[derive(Resource)]
struct FadeOverlay {
    /// The UI entity that holds the black overlay node.
    entity: Entity,
    /// Current alpha (0.0 = transparent, 1.0 = opaque).
    alpha: f32,
    /// Direction of the fade: +1 = fading to black, -1 = fading from black.
    direction: f32,
    /// Speed in alpha-units per second.
    speed: f32,
    /// If true, trigger the state transition once fully opaque.
    pending_transition: bool,
}

// ---------------------------------------------------------------------------
// Main Menu
// ---------------------------------------------------------------------------

fn setup_main_menu(mut commands: Commands) {
    // UI-only camera so Bevy renders the menu overlay.
    // Tagged with MainMenuUI so it is despawned when leaving MainMenu.
    commands.spawn((
        MainMenuUI,
        Camera2d,
        Camera {
            order: -1, // render behind the 3D camera that appears later
            ..default()
        },
    ));

    // Full-screen root container – centered column layout.
    commands
        .spawn((
            MainMenuUI,
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                position_type: PositionType::Absolute,
                ..default()
            },
            GlobalZIndex(50),
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.85)),
        ))
        .with_children(|parent| {
            // Title
            parent.spawn((
                Text::new("SPACE EXPLORER"),
                TextFont {
                    font_size: 64.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.75, 0.85, 1.0)),
                Node {
                    margin: UiRect::bottom(Val::Px(12.0)),
                    ..default()
                },
            ));

            // Subtitle
            parent.spawn((
                Text::new("Fly to real worlds, land, and look around"),
                TextFont {
                    font_size: 20.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.45, 0.55, 0.7)),
                Node {
                    margin: UiRect::bottom(Val::Px(60.0)),
                    ..default()
                },
            ));

            // "Start Game" prompt (dimmed initially while loading)
            parent.spawn((
                StartGameLabel,
                Text::new("Start exploring"),
                TextFont {
                    font_size: 28.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.3, 0.3, 0.3)),
                Node {
                    margin: UiRect::bottom(Val::Px(16.0)),
                    ..default()
                },
            ));

            // Hint line
            parent.spawn((
                Text::new("Press Enter or Space"),
                TextFont {
                    font_size: 14.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.4, 0.45, 0.5)),
            ));

            // Loading status indicator
            parent.spawn((
                LoadingStatusText,
                Text::new("Getting the ship ready..."),
                TextFont {
                    font_size: 13.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.35, 0.7, 0.45)),
                Node {
                    margin: UiRect::top(Val::Px(24.0)),
                    ..default()
                },
            ));

            // Spinning loading wheel
            parent.spawn((
                SpinnerWheel,
                Text::new(""),
                TextFont {
                    font_size: 32.0.into(),
                    ..default()
                },
                TextColor(Color::srgb(0.5, 0.65, 0.8)),
                Node {
                    margin: UiRect::top(Val::Px(16.0)),
                    ..default()
                },
            ));
        });

    commands.spawn((
        MainMenuUI,
        Text::new(
            "Maps and photos: NASA, JPL-Caltech, USGS, NOAA, DLR, Space Science Institute, ESO, Solar System Scope. \
             Ground and tree textures: ambientCG, Poly Haven.\nFull credits: README and assets/planets/CREDITS.md\n\
             For educational purposes only. Not a commercial product. No distribution is allowed.",
        ),
        TextFont { font_size: 12.0.into(), ..default() },
        TextLayout::justify(Justify::Center),
        TextColor(Color::srgb(0.45, 0.52, 0.62)),
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(18.0),
            width: Val::Percent(100.0),
            ..default()
        },
        GlobalZIndex(51),
    ));
}

/// Listen for Space / Enter while in MainMenu and kick off the fade-to-black.
fn main_menu_input(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    fade: Option<Res<FadeOverlay>>,
    loading_assets: Res<LoadingAssets>,
) {
    // Don't start a second fade if one is already running.
    if fade.is_some() {
        return;
    }

    // Don't allow starting until all assets are loaded.
    if !loading_assets.all_loaded {
        return;
    }

    if keyboard.just_pressed(KeyCode::Space) || keyboard.just_pressed(KeyCode::Enter) {
        // Spawn a full-screen black overlay at alpha 0 and begin fading in.
        let entity = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    position_type: PositionType::Absolute,
                    ..default()
                },
                GlobalZIndex(100),
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
            ))
            .id();

        commands.insert_resource(FadeOverlay {
            entity,
            alpha: 0.0,
            direction: 1.0,  // fade to black
            speed: 2.0,      // half a second to fully black
            pending_transition: true,
        });
    }
}

fn cleanup_main_menu(mut commands: Commands, query: Query<Entity, With<MainMenuUI>>) {
    for entity in &query {
        commands.entity(entity).despawn();
    }
}

// ---------------------------------------------------------------------------
// Fade Overlay (runs in any state while the resource exists)
// ---------------------------------------------------------------------------

fn update_fade_overlay(
    mut commands: Commands,
    time: Res<Time>,
    mut fade: ResMut<FadeOverlay>,
    mut next_state: ResMut<NextState<AppState>>,
    mut bg_query: Query<&mut BackgroundColor>,
) {
    fade.alpha += fade.direction * fade.speed * time.delta_secs();
    fade.alpha = fade.alpha.clamp(0.0, 1.0);

    // Update the overlay colour.
    if let Ok(mut bg) = bg_query.get_mut(fade.entity) {
        bg.0 = Color::srgba(0.0, 0.0, 0.0, fade.alpha);
    }

    // Once fully black: trigger the state change and reverse the fade.
    if fade.alpha >= 1.0 && fade.pending_transition {
        fade.pending_transition = false;
        next_state.set(AppState::InGame);
        fade.direction = -1.0; // now fade back out
    }

    // Once fully transparent after fade-out: clean up.
    if fade.alpha <= 0.0 && fade.direction < 0.0 {
        let entity = fade.entity;
        commands.entity(entity).despawn();
        commands.remove_resource::<FadeOverlay>();
    }
}

// ---------------------------------------------------------------------------
// Loading Status (updates the progress text and Start Game label on the menu)
// ---------------------------------------------------------------------------

#[allow(clippy::type_complexity)]
fn update_loading_status_text(
    loading_assets: Res<LoadingAssets>,
    asset_server: Res<AssetServer>,
    mut status_query: Query<(&mut Text, &mut TextColor), With<LoadingStatusText>>,
    mut start_label_query: Query<
        &mut TextColor,
        (With<StartGameLabel>, Without<LoadingStatusText>),
    >,
    time: Res<Time>,
    mut spinner_query: Query<
        (&mut Text, &mut Visibility),
        (With<SpinnerWheel>, Without<LoadingStatusText>, Without<StartGameLabel>),
    >,
) {
    let total = loading_assets.handles.len();
    let loaded_count = if total == 0 {
        0
    } else {
        loading_assets
            .handles
            .iter()
            .filter(|h| {
                matches!(
                    asset_server.load_state(h.id()),
                    bevy::asset::LoadState::Loaded | bevy::asset::LoadState::Failed(_)
                )
            })
            .count()
    };

    for (mut text, mut color) in &mut status_query {
        if loading_assets.all_loaded {
            **text = "Ready for launch!".to_string();
            color.0 = Color::srgb(0.3, 0.85, 0.4);
        } else {
            let pct = if total > 0 {
                (loaded_count as f32 / total as f32) * 100.0
            } else {
                0.0
            };
            **text = format!("Getting the ship ready... {pct:.0}%");
            color.0 = Color::srgb(0.35, 0.7, 0.45);
        }
    }

    // Dim the "START GAME" label while loading, pulse when ready
    for mut color in &mut start_label_query {
        if loading_assets.all_loaded {
            let pulse = (time.elapsed_secs() * 2.5).sin() * 0.15 + 0.85;
            color.0 = Color::srgb(0.9 * pulse, 0.9 * pulse, 0.9 * pulse);
        } else {
            color.0 = Color::srgb(0.3, 0.3, 0.3);
        }
    }

    // Animate the spinner wheel, hide it when loading is done
    for (mut text, mut visibility) in &mut spinner_query {
        if loading_assets.all_loaded {
            *visibility = Visibility::Hidden;
        } else {
            const SPINNER_FRAMES: &[&str] = &[".", ". .", ". . .", ". ."];
            let frame_idx = (time.elapsed_secs() * 3.0) as usize % SPINNER_FRAMES.len();
            **text = SPINNER_FRAMES[frame_idx].to_string();
        }
    }
}
