//! Draws the 3D scene at a resolution the computer can keep smooth, then scales it
//! to the window. Text and menus are always drawn at full sharpness.

use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureFormat};
use bevy::window::PrimaryWindow;

use crate::components::PilotCamera;
use crate::resources::AppState;

/// Fractions of the window's physical resolution, sharpest first.
const LEVELS: [f32; 8] = [1.0, 0.92, 0.85, 0.78, 0.7, 0.6, 0.5, 0.42];
/// Frame times (s) that make the picture coarser or finer. Anything from 30 to 60 pictures per
/// second is smooth enough here; sharpness matters more.
const TOO_SLOW: f32 = 1.0 / 32.0;
const FAST: f32 = 1.0 / 42.0;

pub struct DisplayPlugin;

impl Plugin for DisplayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Quality>().add_systems(
            PostUpdate,
            (choose_quality, fit_scene_to_window)
                .chain()
                .before(bevy::camera::CameraUpdateSystems)
                .run_if(in_state(AppState::InGame)),
        );
    }
}

/// The camera that shows the finished picture together with all UI.
#[derive(Component)]
pub struct DisplayCamera;

/// Replaces the window as the output; used by the autoplay tool.
#[derive(Resource, Clone)]
pub struct OffscreenOutput {
    pub image: Handle<Image>,
    pub size: UVec2,
}

#[derive(Resource)]
pub struct Quality {
    level: usize,
    average: f32,
    settled: f32,
    /// The finest level that turned out too slow, and for how long to believe it.
    limit: Option<(usize, f32)>,
    fixed: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self { level: 0, average: 1.0 / 60.0, settled: 0.0, limit: None, fixed: false }
    }
}

impl Quality {
    fn step(&mut self, dt: f32) {
        // Ignore one-off hitches such as loading.
        if self.fixed || dt > 0.25 {
            return;
        }
        self.average += (dt - self.average) * 0.05;
        self.settled += dt;
        if let Some((_, t)) = &mut self.limit {
            *t -= dt;
            if *t <= 0.0 {
                self.limit = None;
            }
        }
        if self.average > TOO_SLOW && self.settled > 1.2 && self.level + 1 < LEVELS.len() {
            self.limit = Some((self.level, 45.0));
            self.level += 1;
            self.settled = 0.0;
            self.average = 1.0 / 60.0;
        } else if self.average < FAST
            && self.settled > 5.0
            && self.level > 0
            && self.limit.is_none_or(|(l, _)| self.level - 1 > l)
        {
            self.level -= 1;
            self.settled = 0.0;
        }
    }

    /// Always the same resolution (0 is the sharpest).
    #[cfg(feature = "autoplay")]
    pub fn fixed_at(level: usize) -> Self {
        Self { level: level.min(LEVELS.len() - 1), fixed: true, ..default() }
    }

    pub fn scale(&self) -> f32 {
        LEVELS[self.level]
    }
}

fn choose_quality(time: Res<Time<Real>>, mut quality: ResMut<Quality>, windows: Query<&Window, With<PrimaryWindow>>) {
    // Background windows are throttled on purpose.
    if windows.single().is_ok_and(|w| w.focused) || cfg!(feature = "autoplay") {
        quality.step(time.delta_secs());
    }
}

fn fit_scene_to_window(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    quality: Res<Quality>,
    offscreen: Option<Res<OffscreenOutput>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    scene: Query<(Entity, Option<&RenderTarget>), With<PilotCamera>>,
    display: Query<(), With<DisplayCamera>>,
) {
    let (Ok(window), Ok((camera, target))) = (windows.single(), scene.single()) else { return };
    let (output, density) = match &offscreen {
        Some(o) => (o.size, 1.0),
        None => (window.physical_size(), window.scale_factor()),
    };
    if output.min_element() == 0 {
        return; // minimised
    }
    let scale = quality.scale();
    let size = (output.as_vec2() * scale).round().as_uvec2().max(UVec2::splat(16));
    let scale_factor = density * size.y as f32 / output.y as f32;

    if display.is_empty() {
        let image = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None));
        commands.entity(camera).insert(RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor }));
        let mut view = commands.spawn((DisplayCamera, Camera2d, Camera { order: 10, ..default() }, IsDefaultUiCamera));
        if let Some(o) = offscreen {
            view.insert(RenderTarget::Image(o.image.clone().into()));
        }
        commands.spawn((
            ImageNode::new(image),
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            GlobalZIndex(-1000),
            Pickable::IGNORE,
        ));
        return;
    }
    let Some(RenderTarget::Image(t)) = target else { return };
    if images.get(&t.handle).is_some_and(|i| i.size() != size) {
        if let Some(mut image) = images.get_mut(&t.handle) {
            image.resize(Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 });
        }
        commands.entity(camera).insert(RenderTarget::Image(ImageRenderTarget { handle: t.handle.clone(), scale_factor }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(q: &mut Quality, seconds: f32, cost: impl Fn(f32) -> f32) {
        let mut t = 0.0;
        while t < seconds {
            let dt = cost(q.scale()).max(1.0 / 60.0);
            q.step(dt);
            t += dt;
        }
    }

    #[test]
    fn slow_computers_get_a_coarser_picture_and_stay_there() {
        let mut q = Quality::default();
        // 40 ms at full resolution, proportional to the number of pixels.
        let cost = |s: f32| 0.040 * s * s;
        run(&mut q, 20.0, cost);
        let settled = q.scale();
        assert!(cost(settled) <= TOO_SLOW, "still slow at {settled}");
        run(&mut q, 20.0, cost);
        assert_eq!(q.scale(), settled, "must not flicker between sizes");
    }

    #[test]
    fn fast_computers_reach_full_resolution() {
        let mut q = Quality::default();
        run(&mut q, 30.0, |_| 0.004);
        assert_eq!(q.scale(), 1.0);
    }
}
