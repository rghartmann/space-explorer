//! Simple read-outs, hints and fact cards shown near a world.

use bevy::prelude::*;

use super::Surface;
use super::flight::Phase;
use crate::components::SpaceControls;
use crate::resources::{AppState, AutopilotMenuState};

pub struct SurfaceHudPlugin;

impl Plugin for SurfaceHudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(AppState::InGame), setup)
            .add_systems(Update, update.run_if(in_state(AppState::InGame)));
    }
}

#[derive(Component)]
struct Card;
#[derive(Component)]
struct Hint;

#[derive(Component, Clone, Copy, PartialEq)]
enum Line {
    Title,
    Fact,
    Data,
    Hint,
    Readout,
}

fn text(line: Line, size: f32, color: Color) -> impl Bundle {
    (
        line,
        Text::new(""),
        TextFont { font_size: size.into(), ..default() },
        TextColor(color),
        // Keeps the words readable in front of bright clouds and snow.
        TextShadow { offset: Vec2::splat(1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.75) },
    )
}

fn setup(mut commands: Commands) {
    commands
        .spawn((
            Card,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(28.0),
                bottom: Val::Px(84.0),
                width: Val::Px(400.0),
                padding: UiRect::all(Val::Px(20.0)),
                border: UiRect::left(Val::Px(3.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.04, 0.09, 0.78)),
            BorderColor::all(Color::srgb(1.0, 0.8, 0.35)),
            GlobalZIndex(10),
            Visibility::Hidden,
        ))
        .with_children(|c| {
            c.spawn(text(Line::Title, 24.0, Color::srgb(1.0, 0.86, 0.5)));
            c.spawn(text(Line::Fact, 17.0, Color::WHITE));
            c.spawn(text(Line::Data, 14.0, Color::srgb(0.7, 0.82, 0.95)));
        });
    commands
        .spawn((
            Hint,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(26.0),
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(6.0),
                ..default()
            },
            GlobalZIndex(10),
            Visibility::Hidden,
        ))
        .with_children(|c| {
            c.spawn(text(Line::Readout, 15.0, Color::srgb(0.75, 0.88, 1.0)));
            c.spawn(text(Line::Hint, 18.0, Color::WHITE));
        });
}

pub fn friendly_distance(km: f64) -> String {
    if km < 1.0 {
        format!("{:.0} m", (km * 1000.0).max(0.0))
    } else if km < 100.0 {
        format!("{km:.1} km")
    } else {
        let n = km.round() as i64;
        if n >= 1000 { format!("{},{:03} km", n / 1000, n % 1000) } else { format!("{n} km") }
    }
}

fn friendly_speed(km_s: f64) -> String {
    let kmh = (km_s * 3600.0).round() as i64;
    match kmh {
        0..1000 => format!("{kmh} km/h"),
        1000..1_000_000 => format!("{},{:03} km/h", kmh / 1000, kmh % 1000),
        _ => format!("{:.0} km every second", km_s),
    }
}

#[allow(clippy::type_complexity)]
fn update(
    surface: Option<Res<Surface>>,
    menu: Res<AutopilotMenuState>,
    mut card: Query<&mut Visibility, (With<Card>, Without<Hint>, Without<SpaceControls>)>,
    mut hint: Query<&mut Visibility, (With<Hint>, Without<Card>, Without<SpaceControls>)>,
    mut controls: Query<&mut Visibility, With<SpaceControls>>,
    mut lines: Query<(&Line, &mut Text)>,
) {
    let (Ok(mut card), Ok(mut hint)) = (card.single_mut(), hint.single_mut()) else { return };
    for mut v in &mut controls {
        v.set_if_neq(if surface.is_some() { Visibility::Hidden } else { Visibility::Inherited });
    }
    let Some(s) = surface else {
        card.set_if_neq(Visibility::Hidden);
        hint.set_if_neq(Visibility::Hidden);
        return;
    };
    hint.set_if_neq(if menu.visible { Visibility::Hidden } else { Visibility::Inherited });
    let high = s.altitude() > s.radius * 0.3 && matches!(s.phase, Phase::Free | Phase::Arriving);
    let show = !menu.visible && (high || s.landed_at.is_some());
    card.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });

    let site = s.landed_at.and_then(|p| p.site);
    for (line, mut text) in &mut lines {
        let new = match line {
            Line::Title => match site {
                Some(site) => format!("{}, {}", site.name, s.body.name),
                None if s.phase == Phase::Landed => format!("You landed on {}!", s.body.name),
                None => s.body.name.to_string(),
            },
            Line::Fact => site.map_or(s.body.fact, |x| x.fact).to_string(),
            Line::Data => format!(
                "30 kg on Earth weighs {:.0} kg here\nTemperature: {}\nOne day: {}",
                30.0 * s.body.gravity / 9.81,
                s.body.temperature,
                s.body.day
            ),
            Line::Readout => match s.phase {
                Phase::Landed => String::new(),
                _ => format!("Height {}     Speed {}", friendly_distance(s.clearance), friendly_speed(s.vel.length())),
            },
            Line::Hint => match s.phase {
                Phase::Arriving => format!("Arriving at {}...", s.body.name),
                Phase::Free if s.body.gas => "[L] Dive to the clouds     [W] Faster  [S] Slower     [O] Back to space     [M] Map".into(),
                Phase::Free => "[L] Land     [W] Faster  [S] Slower     [O] Back to space     [M] Map".into(),
                Phase::Landing { .. } => "Landing...     [W] Fly by yourself".into(),
                Phase::Landed => "Move the mouse to look around     [SPACE] Take off".into(),
                Phase::TakingOff => "Up we go!     [L] Land again".into(),
            },
        };
        if text.0 != new {
            text.0 = new;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(friendly_distance(0.0123), "12 m");
        assert_eq!(friendly_distance(8.84), "8.8 km");
        assert_eq!(friendly_distance(12742.0), "12,742 km");
        assert_eq!(friendly_speed(0.05), "180 km/h");
        assert_eq!(friendly_speed(1.0), "3,600 km/h");
    }
}
