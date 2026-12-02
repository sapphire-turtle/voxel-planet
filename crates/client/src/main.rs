//! Voxel planet client.
mod assets;
#[allow(dead_code)] // wired into the app in Task 11
mod player;
mod selection;
mod streaming;

use bevy::asset::AssetMetaCheck;
use bevy::prelude::*;
use selection::PlanetSelection;

/// The asset root: the workspace `assets/` natively (independent of the
/// crate directory cargo runs from), the served `assets` folder on the web.
fn asset_root() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets").to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        "assets".to_string()
    }
}

fn main() {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(AssetPlugin {
        file_path: asset_root(),
        meta_check: AssetMetaCheck::Never,
        ..default()
    }));
    // After DefaultPlugins so an invalid size is logged.
    app.insert_resource(PlanetSelection::from_env())
        .add_plugins((assets::PlanetAssetsPlugin, streaming::StreamingPlugin))
        .add_systems(Startup, setup_overview)
        .add_systems(Update, temp_fly_camera)
        .run();
}

/// TEMPORARY (Task 9, replaced by the player camera in Task 11): free-fly
/// camera control. WASD move along the view, Q/E move down/up, arrow keys
/// turn. Speed scales with altitude above the planet so a descent from
/// `2.5 * size` to the surface takes a few seconds.
fn temp_fly_camera(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    selection: Res<PlanetSelection>,
    mut cameras: Query<&mut Transform, With<Camera3d>>,
) {
    let Ok(mut t) = cameras.single_mut() else {
        return;
    };
    let dt = time.delta_secs();
    let axis = |pos: KeyCode, neg: KeyCode| {
        f32::from(keys.pressed(pos) as u8) - f32::from(keys.pressed(neg) as u8)
    };
    let size = selection.cfg.size as f32;
    let p = t.translation;
    let altitude = (p - p.clamp(Vec3::ZERO, Vec3::splat(size))).length();
    let speed = 5.0 + altitude;
    let dir = t.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
        + t.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
        + Vec3::Y * axis(KeyCode::KeyE, KeyCode::KeyQ);
    t.translation += dir * speed * dt;
    t.rotate_y(-axis(KeyCode::ArrowRight, KeyCode::ArrowLeft) * dt);
    t.rotate_local_x(axis(KeyCode::ArrowUp, KeyCode::ArrowDown) * dt);}

/// An overview camera above the +Y face and a light. Chunks are streamed in
/// by `streaming::update_wanted` from the camera position.
fn setup_overview(mut commands: Commands, selection: Res<PlanetSelection>) {
    let cfg = selection.cfg;
    let size = cfg.size as f64;
    let centre = cfg.centre();
    let camera_pos = centre + bevy::math::DVec3::new(0.0, 2.5 * size, 0.0);

    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            far: (size * 8.0) as f32,
            ..default()
        }),
        // Looking straight down, so "up" on screen is -Z.
        Transform::from_translation(camera_pos.as_vec3()).looking_at(centre.as_vec3(), Vec3::NEG_Z),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: light_consts::lux::OVERCAST_DAY,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.4, -1.0, -0.3), Vec3::Y),
    ));
}
