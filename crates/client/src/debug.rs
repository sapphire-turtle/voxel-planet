//! Debug overlay (FPS, face, altitude, flying, chunks per level) and the
//! `L` key LOD tint toggle.
use crate::player::Player;
use crate::player::physics::altitude;
use crate::selection::PlanetSelection;
use crate::streaming::{ChunkSet, ChunkState, LevelMaterials};
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;

/// Whether chunks are tinted by LOD level.
#[derive(Resource, Default)]
pub struct LodTint(pub bool);

#[derive(Component)]
struct DebugText;

/// Overlay refresh period, seconds: about 4 Hz, so the text is not rebuilt
/// and relaid out every frame.
pub const OVERLAY_REFRESH_SECS: f32 = 0.25;

/// Paces the overlay text updates.
#[derive(Resource)]
struct OverlayRefresh(Timer);

impl Default for OverlayRefresh {
    fn default() -> Self {
        Self(Timer::from_seconds(
            OVERLAY_REFRESH_SECS,
            TimerMode::Repeating,
        ))
    }
}

/// The tint of a level: golden-angle hues, so adjacent levels differ a lot,
/// at moderate lightness so land and sea stay recognisable.
pub fn level_tint(level: u8) -> Color {
    Color::hsl((f32::from(level) * 137.5) % 360.0, 0.7, 0.6)
}

pub struct DebugPlugin;

impl Plugin for DebugPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .init_resource::<LodTint>()
            .init_resource::<OverlayRefresh>()
            .add_systems(Startup, spawn_overlay)
            .add_systems(
                Update,
                (
                    toggle_tint,
                    (tick_overlay, update_overlay.run_if(overlay_due)).chain(),
                ),
            );
    }
}

/// Advances the overlay refresh timer.
fn tick_overlay(time: Res<Time>, mut refresh: ResMut<OverlayRefresh>) {
    refresh.0.tick(time.delta());
}

/// Run condition: the refresh period elapsed on this frame's tick.
fn overlay_due(refresh: Res<OverlayRefresh>) -> bool {
    refresh.0.just_finished()
}

fn spawn_overlay(mut commands: Commands) {
    commands.spawn((
        DebugText,
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(8.0),
            left: Val::Px(8.0),
            ..default()
        },
    ));
}

/// `L` flips the tint and rewrites each level material's `base_color` in
/// place (white when off), so no chunk is respawned.
fn toggle_tint(
    keys: Res<ButtonInput<KeyCode>>,
    mut tint: ResMut<LodTint>,
    levels: Option<Res<LevelMaterials>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !keys.just_pressed(KeyCode::KeyL) {
        return;
    }
    tint.0 = !tint.0;
    let Some(levels) = levels else {
        return;
    };
    for (level, handle) in levels.0.iter().enumerate() {
        if let Some(mut m) = materials.get_mut(handle) {
            m.base_color = if tint.0 {
                level_tint(level as u8)
            } else {
                Color::WHITE
            };
        }
    }
}

fn update_overlay(
    mut text: Single<&mut Text, With<DebugText>>,
    diagnostics: Res<DiagnosticsStore>,
    selection: Res<PlanetSelection>,
    set: Res<ChunkSet>,
    tint: Res<LodTint>,
    player: Single<&Player>,
) {
    let cfg = selection.cfg;
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.smoothed())
        .unwrap_or(0.0);
    let mut per_level = vec![0usize; usize::from(cfg.levels())];
    for (key, slot) in &set.chunks {
        if matches!(slot.state, ChunkState::Ready(_)) {
            per_level[usize::from(key.level)] += 1;
        }
    }
    let counts: Vec<String> = per_level.iter().map(|n| n.to_string()).collect();
    let s = format!(
        "FPS {fps:.0}\nface {:?}\naltitude {:.1}\nflying {}\nchunks/level [{}]\nLOD tint {} (L)",
        player.state.face,
        altitude(&player.state, &cfg),
        player.state.flying,
        counts.join(" "),
        if tint.0 { "on" } else { "off" },
    );
    // Only a real change triggers a relayout.
    if text.0 != s {
        text.0 = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_refreshes_about_four_times_a_second() {
        #[derive(Resource, Default)]
        struct Runs(u32);
        let mut app = App::new();
        app.add_plugins(bevy::time::TimePlugin)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(1.0 / 60.0),
            ))
            .init_resource::<OverlayRefresh>()
            .init_resource::<Runs>()
            .add_systems(
                Update,
                (
                    tick_overlay,
                    (|mut r: ResMut<Runs>| r.0 += 1).run_if(overlay_due),
                )
                    .chain(),
            );
        // The first update only starts the clock (zero delta).
        for _ in 0..121 {
            app.update();
        }
        assert_eq!(app.world().resource::<Runs>().0, 8);
    }

    #[test]
    fn level_tints_distinct() {
        let c: Vec<[f32; 4]> = (0..13)
            .map(|l| level_tint(l).to_srgba().to_f32_array())
            .collect();
        for i in 0..c.len() {
            for j in i + 1..c.len() {
                assert_ne!(c[i], c[j], "levels {i} and {j} share a tint");
            }
        }
    }

    #[test]
    fn adjacent_level_tints_differ_clearly() {
        for l in 0..12u8 {
            let a = level_tint(l).to_srgba();
            let b = level_tint(l + 1).to_srgba();
            let d = (a.red - b.red).abs() + (a.green - b.green).abs() + (a.blue - b.blue).abs();
            assert!(d > 0.4, "levels {l} and {} too similar ({d})", l + 1);
        }
    }
}
