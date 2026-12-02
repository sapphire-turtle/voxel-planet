//! Voxel planet client.
mod assets;
mod debug;
mod origin;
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
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: asset_root(),
                meta_check: AssetMetaCheck::Never,
                ..default()
            })
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Voxel Planet".into(),
                    // On the web: fill the page and keep keys (Space, Tab)
                    // from scrolling or moving focus.
                    fit_canvas_to_parent: true,
                    prevent_default_event_handling: true,
                    ..default()
                }),
                ..default()
            }),
    );
    // After DefaultPlugins so an invalid size is logged.
    app.insert_resource(PlanetSelection::from_env())
        .add_plugins((
            assets::PlanetAssetsPlugin,
            debug::DebugPlugin,
            player::PlayerPlugin,
            streaming::StreamingPlugin,
        ))
        .add_systems(Startup, setup_light)
        .run();
}

/// A fixed sun; only its direction matters, so the floating origin ignores it.
fn setup_light(mut commands: Commands) {
    commands.spawn((
        DirectionalLight {
            illuminance: light_consts::lux::OVERCAST_DAY,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.4, -1.0, -0.3), Vec3::Y),
    ));
}
