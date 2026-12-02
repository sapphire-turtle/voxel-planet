//! Voxel planet client.
mod assets;
mod selection;
mod streaming;

use bevy::asset::AssetMetaCheck;
use bevy::prelude::*;
use planet::{DEFAULT_LOD_FACTOR, select_chunks};
use selection::PlanetSelection;
use streaming::WantedChunks;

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
        .run();
}

/// A fixed overview camera above the +Y face, a light, and the chunks it wants.
fn setup_overview(
    mut commands: Commands,
    selection: Res<PlanetSelection>,
    mut wanted: ResMut<WantedChunks>,
) {
    let cfg = selection.cfg;
    let size = cfg.size as f64;
    let centre = cfg.centre();
    let camera_pos = centre + bevy::math::DVec3::new(0.0, 2.5 * size, 0.0);
    wanted.0 = select_chunks(&cfg, camera_pos, DEFAULT_LOD_FACTOR);
    info!("planet size {}: {} chunks wanted", cfg.size, wanted.0.len());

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
