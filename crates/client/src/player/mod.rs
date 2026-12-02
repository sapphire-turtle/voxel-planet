//! Player movement on the cube planet: Bevy-free physics and orientation,
//! plus the Bevy plugin with input, a third-person camera and rendering.
pub mod orient;
pub mod physics;

use crate::origin::{CameraWorldPos, FloatingOrigin, recentre_origin};
use crate::selection::PlanetSelection;
use crate::streaming::update_wanted;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::math::{DMat3, DQuat, DVec3};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowFocused};
use orient::{DoubleTap, smooth_up};
use physics::{CubeSolid, MoveInput, PlayerState, set_flying, step};
use planet::face_of;

/// Camera distance behind the player, blocks.
pub const CAMERA_BACK: f64 = 6.0;
/// Camera height above the player along the smoothed up, blocks.
pub const CAMERA_UP: f64 = 2.0;
/// Vertical field of view. At max altitude (3 × size from the centre) the
/// planet's bounding sphere spans ±16.8°, which fits in ±22.5° when looking down.
pub const CAMERA_FOV: f32 = std::f32::consts::FRAC_PI_4;
/// Pitch limits, radians: nearly straight down (for the overview), a little up.
pub const MIN_PITCH: f64 = -1.55;
pub const MAX_PITCH: f64 = 0.3;
/// Mouse look, radians per pixel.
pub const MOUSE_SENSITIVITY: f64 = 0.003;
/// Longest frame the physics simulates in one go, seconds (hitch guard).
pub const MAX_FRAME_DT: f64 = 0.1;
/// Placeholder capsule: radius and total height, blocks.
pub const CAPSULE_RADIUS: f32 = 0.3;
pub const CAPSULE_HEIGHT: f32 = 1.8;

#[derive(Component, Debug)]
pub struct Player {
    pub state: PlayerState,
    /// Rendered up: blends toward the face normal over `UP_BLEND_SECS`.
    pub up: DVec3,
    /// Camera yaw: unit vector tangent to the current face.
    pub heading: DVec3,
    /// Camera pitch, radians (negative looks down).
    pub pitch: f64,
    pub tap: DoubleTap,
}

#[derive(Component)]
pub struct PlayerCamera;

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FloatingOrigin>()
            .init_resource::<CameraWorldPos>()
            .init_resource::<Grab>()
            .add_systems(Startup, spawn_player)
            .add_systems(
                Update,
                (
                    grab_cursor,
                    player_control,
                    recentre_origin,
                    place_player_and_camera,
                )
                    .chain()
                    .before(update_wanted),
            );
    }
}

/// The camera's world position and rotation (looking along its -Z) for a
/// player at `pos` with rendered `up`. `heading` is tangent to `face_normal`;
/// it is carried onto the plane of `up` so the view blends with `up`.
pub fn camera_pose(
    pos: DVec3,
    up: DVec3,
    face_normal: DVec3,
    heading: DVec3,
    pitch: f64,
) -> (DVec3, DQuat) {
    let heading = DQuat::from_rotation_arc(face_normal, up) * heading;
    let right = heading.cross(up).normalize();
    let forward = heading * pitch.cos() + up * pitch.sin();
    let cam_pos = pos - forward * CAMERA_BACK + up * CAMERA_UP;
    let back = -forward;
    let cam_up = back.cross(right);
    (
        cam_pos,
        DQuat::from_mat3(&DMat3::from_cols(right, cam_up, back)),
    )
}

/// Spawns the player 2 blocks above the +Y face centre, and its camera.
fn spawn_player(
    mut commands: Commands,
    selection: Res<PlanetSelection>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut camera_pos: ResMut<CameraWorldPos>,
) {
    let cfg = selection.cfg;
    let size = cfg.size as f64;
    let pos = cfg.centre() + DVec3::Y * (size / 2.0 + 2.0);
    let player = Player {
        state: PlayerState {
            pos,
            vel: DVec3::ZERO,
            face: face_of(&cfg, pos),
            flying: false,
            on_ground: false,
        },
        up: DVec3::Y,
        heading: DVec3::NEG_Z,
        pitch: -0.3,
        tap: DoubleTap::default(),
    };
    camera_pos.0 = camera_pose(pos, player.up, DVec3::Y, player.heading, player.pitch).0;
    commands.spawn((
        player,
        Mesh3d(meshes.add(Capsule3d::new(
            CAPSULE_RADIUS,
            CAPSULE_HEIGHT - 2.0 * CAPSULE_RADIUS,
        ))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.9, 0.45, 0.1),
            ..default()
        })),
        Transform::default(),
    ));
    commands.spawn((
        PlayerCamera,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: CAMERA_FOV,
            far: (size * 8.0) as f32,
            ..default()
        }),
        Transform::default(),
    ));
}

/// The cursor grab as the game sees it. Mouse look runs only when `Locked`.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub enum Grab {
    #[default]
    Free,
    /// Asked for `waited` seconds ago; the browser grants pointer lock
    /// asynchronously, or may refuse it.
    Requested {
        waited: f64,
    },
    Locked,
}

/// How long a requested lock may stay pending before the grab falls back to
/// `Free` (cursor shown again), seconds.
pub const GRAB_TIMEOUT_SECS: f64 = 1.0;

/// What `next_grab` reacts to in one frame.
#[derive(Debug, Clone, Copy)]
pub struct GrabInputs {
    pub click: bool,
    pub escape: bool,
    /// The window lost focus this frame (an edge, so a click that also
    /// focuses the canvas still counts).
    pub focus_lost: bool,
    /// Whether the platform reports the lock as held (always true natively).
    pub lock_active: bool,
    /// Frame time, seconds.
    pub dt: f64,
}

/// Left click requests the grab (again, if still pending); it holds once the
/// lock is active. A request not granted within `GRAB_TIMEOUT_SECS` gives
/// up. Escape, focus loss, or the lock going away (the browser exits pointer
/// lock on Escape by itself, often without the page seeing the key) release it.
pub fn next_grab(g: Grab, i: GrabInputs) -> Grab {
    if i.escape || i.focus_lost {
        return Grab::Free;
    }
    match (g, i.lock_active) {
        (Grab::Locked, true) | (Grab::Requested { .. }, true) => Grab::Locked,
        (Grab::Locked, false) => Grab::Free,
        (Grab::Free | Grab::Requested { .. }, _) if i.click => Grab::Requested { waited: 0.0 },
        (Grab::Free, _) => Grab::Free,
        (Grab::Requested { waited }, false) => {
            let waited = waited + i.dt;
            // Tolerance: frame times summed in f64 land a hair off the limit.
            if waited >= GRAB_TIMEOUT_SECS - 1e-9 {
                Grab::Free
            } else {
                Grab::Requested { waited }
            }
        }
    }
}

/// Whether the platform holds the pointer lock. Natively Bevy applies the
/// grab mode directly, so it is taken as held.
fn lock_active() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.pointer_lock_element())
            .is_some()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        true
    }
}

/// Steps the `Grab` state and mirrors it into the window's cursor options.
fn grab_cursor(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut focus: MessageReader<WindowFocused>,
    mut grab: ResMut<Grab>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    let click = mouse.just_pressed(MouseButton::Left);
    let next = next_grab(
        *grab,
        GrabInputs {
            click,
            escape: keys.just_pressed(KeyCode::Escape),
            focus_lost: focus.read().any(|f| !f.focused),
            lock_active: lock_active(),
            dt: time.delta_secs_f64(),
        },
    );
    if click && next == (Grab::Requested { waited: 0.0 }) {
        // Writing the options marks them changed, so Bevy asks for the
        // lock again even if the mode is already `Locked`.
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    } else if next == Grab::Free && *grab != Grab::Free {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
    *grab = next;
}

/// Reads input, steps the physics, keeps the heading on the face and blends
/// the up; writes the camera's world position.
fn player_control(
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    time: Res<Time>,
    selection: Res<PlanetSelection>,
    grab: Res<Grab>,
    mut player: Single<&mut Player>,
    mut camera_pos: ResMut<CameraWorldPos>,
) {
    let cfg = selection.cfg;
    let p = &mut **player;
    let dt = (time.delta_secs_f64()).min(MAX_FRAME_DT);
    let normal = p.state.face.normal();

    if *grab == Grab::Locked {
        let d = motion.delta.as_dvec2() * MOUSE_SENSITIVITY;
        p.heading = DQuat::from_axis_angle(normal, -d.x) * p.heading;
        p.pitch = (p.pitch - d.y).clamp(MIN_PITCH, MAX_PITCH);
    }

    if keys.just_pressed(KeyCode::Space) && p.tap.press(time.elapsed_secs_f64()) {
        let on = !p.state.flying;
        set_flying(&mut p.state, on);
        info!("flight {}", if on { "on" } else { "off" });
    }
    let axis = |pos: KeyCode, neg: KeyCode| {
        f64::from(u8::from(keys.pressed(pos))) - f64::from(u8::from(keys.pressed(neg)))
    };
    let right = p.heading.cross(normal);
    let wish = (p.heading * axis(KeyCode::KeyW, KeyCode::KeyS)
        + right * axis(KeyCode::KeyD, KeyCode::KeyA))
    .normalize_or_zero();
    let input = MoveInput {
        wish,
        jump: keys.just_pressed(KeyCode::Space),
        ascend: keys.pressed(KeyCode::Space),
        descend: keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight),
    };

    let old_face = p.state.face;
    let rot = step(
        &mut p.state,
        &input,
        dt,
        &CubeSolid { size: cfg.size },
        &cfg,
    );
    let normal = p.state.face.normal();
    if p.state.face != old_face {
        info!("face {old_face:?} -> {:?}", p.state.face);
    }
    p.heading = tangent_heading(rot * p.heading, normal);
    p.up = smooth_up(p.up, normal, dt);
    camera_pos.0 = camera_pose(p.state.pos, p.up, normal, p.heading, p.pitch).0;
}

/// `heading` projected onto the plane of `normal` and normalised (guards
/// rounding drift; any tangent if it is degenerate).
fn tangent_heading(heading: DVec3, normal: DVec3) -> DVec3 {
    (heading - normal * heading.dot(normal))
        .try_normalize()
        .unwrap_or_else(|| normal.any_orthonormal_vector())
}

/// Writes the player's and camera's render transforms relative to the
/// floating origin. The capsule's bottom sits at the collider's bottom.
fn place_player_and_camera(
    origin: Res<FloatingOrigin>,
    player: Single<(&Player, &mut Transform), Without<PlayerCamera>>,
    mut camera: Single<&mut Transform, With<PlayerCamera>>,
) {
    let (p, mut t) = player.into_inner();
    let bottom = p.state.pos - p.up * physics::HALF_EXTENT;
    t.translation = origin.to_render(bottom + p.up * f64::from(CAPSULE_HEIGHT / 2.0));
    t.rotation = DQuat::from_rotation_arc(DVec3::Y, p.up).as_quat();
    let normal = p.state.face.normal();
    let (cam_pos, cam_rot) = camera_pose(p.state.pos, p.up, normal, p.heading, p.pitch);
    camera.translation = origin.to_render(cam_pos);
    camera.rotation = cam_rot.as_quat();
}

#[cfg(test)]
mod tests {
    use super::*;
    use planet::PlanetConfig;

    #[test]
    fn camera_pose_behind_and_above() {
        let pos = DVec3::new(10.0, 20.0, 30.0);
        let (cam, rot) = camera_pose(pos, DVec3::Y, DVec3::Y, DVec3::NEG_Z, 0.0);
        assert!(
            (cam - (pos + DVec3::new(0.0, 2.0, 6.0))).length() < 1e-9,
            "{cam}"
        );
        // Looks along the heading, screen-up = up.
        assert!((rot * DVec3::NEG_Z - DVec3::NEG_Z).length() < 1e-9);
        assert!((rot * DVec3::Y - DVec3::Y).length() < 1e-9);
    }

    /// From max altitude, looking down at the minimum pitch, the planet's
    /// bounding sphere fits inside the vertical field of view and the far plane.
    #[test]
    fn overview_fits_in_view_at_max_altitude() {
        for size in [512u32, 4096] {
            let cfg = PlanetConfig::new(size).unwrap();
            let s = size as f64;
            let pos = cfg.centre() + DVec3::Y * (physics::MAX_DISTANCE_SIZES * s);
            let (cam, rot) = camera_pose(pos, DVec3::Y, DVec3::Y, DVec3::NEG_Z, MIN_PITCH);
            let to_centre = cfg.centre() - cam;
            let d = to_centre.length();
            let radius = s * 3f64.sqrt() / 2.0;
            let off_axis = (rot * DVec3::NEG_Z).angle_between(to_centre);
            let half = f64::from(CAMERA_FOV) / 2.0;
            assert!(off_axis + (radius / d).asin() < half, "size {size}");
            assert!(d + radius < s * 8.0);
        }
    }

    const NONE: GrabInputs = GrabInputs {
        click: false,
        escape: false,
        focus_lost: false,
        lock_active: false,
        dt: 0.1,
    };

    #[test]
    fn grab_waits_for_the_lock_then_holds_it() {
        let click = GrabInputs {
            click: true,
            ..NONE
        };
        let held = GrabInputs {
            lock_active: true,
            ..NONE
        };
        let g = next_grab(Grab::Free, click);
        assert_eq!(g, Grab::Requested { waited: 0.0 });
        // The browser grants the lock asynchronously: no release meanwhile.
        let g = next_grab(g, NONE);
        assert!(matches!(g, Grab::Requested { .. }), "{g:?}");
        let g = next_grab(g, held);
        assert_eq!(g, Grab::Locked);
        assert_eq!(next_grab(g, held), Grab::Locked);
        assert_eq!(next_grab(Grab::Free, held), Grab::Free);
    }

    /// A refused lock (e.g. Chrome's cooldown after an Escape exit) must not
    /// leave the cursor hidden: it falls back to `Free` after the timeout.
    #[test]
    fn refused_grab_times_out_to_free() {
        let mut g = next_grab(
            Grab::Free,
            GrabInputs {
                click: true,
                ..NONE
            },
        );
        let mut frames = 0;
        while g != Grab::Free {
            g = next_grab(g, NONE);
            frames += 1;
            assert!(frames < 100, "stuck in {g:?}");
        }
        // 0.1 s frames: free once GRAB_TIMEOUT_SECS has passed, not before.
        assert_eq!(frames, (GRAB_TIMEOUT_SECS / NONE.dt).round() as i32);
    }

    #[test]
    fn click_while_requested_restarts_the_request() {
        let g = next_grab(
            Grab::Requested { waited: 0.9 },
            GrabInputs {
                click: true,
                ..NONE
            },
        );
        assert_eq!(g, Grab::Requested { waited: 0.0 });
    }

    #[test]
    fn grab_released_on_escape_focus_loss_or_lost_lock() {
        let held = GrabInputs {
            lock_active: true,
            ..NONE
        };
        // The browser exits pointer lock on Escape without the page seeing the key.
        assert_eq!(next_grab(Grab::Locked, NONE), Grab::Free);
        let escape = GrabInputs {
            escape: true,
            ..held
        };
        assert_eq!(next_grab(Grab::Locked, escape), Grab::Free);
        let blur = GrabInputs {
            focus_lost: true,
            ..held
        };
        assert_eq!(next_grab(Grab::Locked, blur), Grab::Free);
        assert_eq!(next_grab(Grab::Requested { waited: 0.0 }, blur), Grab::Free);
        let click_blur = GrabInputs {
            click: true,
            ..blur
        };
        assert_eq!(next_grab(Grab::Free, click_blur), Grab::Free);
    }

    #[test]
    fn tangent_heading_stays_unit_and_tangent() {
        let h = tangent_heading(DVec3::new(0.1, 0.0, -1.0), DVec3::X);
        assert!((h - DVec3::NEG_Z).length() < 1e-9);
        let h = tangent_heading(DVec3::Y, DVec3::Y);
        assert!(h.dot(DVec3::Y).abs() < 1e-9 && (h.length() - 1.0).abs() < 1e-9);
    }
}
