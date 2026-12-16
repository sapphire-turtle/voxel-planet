//! Player physics with face-relative gravity (pure, no Bevy systems).
use bevy::math::{DQuat, DVec3, IVec3};
use planet::{Face, PlanetConfig, face_of};

/// Downward acceleration toward the current face, blocks/s².
pub const GRAVITY: f64 = 32.0;
/// Walking speed tangent to the face, blocks/s.
pub const WALK_SPEED: f64 = 4.3;
/// Initial up-normal speed of a jump, blocks/s.
pub const JUMP_SPEED: f64 = 9.0;
/// Base flying speed, blocks/s; scaled up with altitude by [`fly_speed`].
pub const FLY_SPEED: f64 = 11.0;
/// Altitude (blocks) above which the flying speed grows linearly.
pub const FLY_SPEED_ALTITUDE: f64 = 32.0;
/// Half the edge of the player's cube collider.
pub const HALF_EXTENT: f64 = 0.4;
/// No single collision move is longer than this, so nothing tunnels.
pub const MAX_SUBSTEP_MOVE: f64 = 0.25;
/// Air steering: how fast `wish` can raise the speed along itself toward
/// `WALK_SPEED` while airborne, blocks/s².
pub const AIR_ACCEL: f64 = 25.0;
/// Air drag: while airborne, tangent speed above `WALK_SPEED` decays
/// exponentially with this time constant, seconds. Without it, a fall from
/// altitude above an edge converts gravity into a long fast skim.
pub const AIR_DRAG_SECS: f64 = 0.75;
/// Max distance from the planet centre, in planet sizes.
pub const MAX_DISTANCE_SIZES: f64 = 3.0;

/// Which blocks the player collides with.
pub trait SolidQuery {
    fn solid(&self, block: IVec3) -> bool;
}

/// The whole planet as a solid cube `[0, size)³`.
///
/// MVP: the player collides with the cube's geometry, not with loaded chunk
/// data, so collision works before (or without) any chunk being streamed.
#[derive(Debug, Clone, Copy)]
pub struct CubeSolid {
    pub size: u32,
}

impl SolidQuery for CubeSolid {
    fn solid(&self, block: IVec3) -> bool {
        let size = self.size as i32;
        block.cmpge(IVec3::ZERO).all() && block.cmplt(IVec3::splat(size)).all()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerState {
    /// Centre of the collider, world space.
    pub pos: DVec3,
    pub vel: DVec3,
    /// `face_of(pos)` as of the last substep: the player's "up" frame.
    /// Gravity follows it over a face, but not exactly near an edge
    /// (see [`gravity_dir`]).
    pub face: Face,
    pub flying: bool,
    pub on_ground: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveInput {
    /// World-space direction tangent to the face, length ≤ 1.
    pub wish: DVec3,
    /// Level-triggered: jumps on every substep it is set while on the ground,
    /// so holding it bunny-hops. Pass "just pressed" for a single jump.
    pub jump: bool,
    pub ascend: bool,
    pub descend: bool,
}

/// Turns flight on or off. A toggle zeroes `vel`, so flight starts in a
/// hover and a fall starts from rest instead of at fly speed.
pub fn set_flying(s: &mut PlayerState, on: bool) {
    if s.flying != on {
        s.flying = on;
        s.vel = DVec3::ZERO;
    }
}

/// Flying speed at `altitude` blocks above the current face plane.
pub fn fly_speed(altitude: f64) -> f64 {
    FLY_SPEED * (altitude / FLY_SPEED_ALTITUDE).max(1.0)
}

/// Advances the player by `dt` seconds.
///
/// `s.face` is `face_of(pos)`, re-evaluated every substep. It drives the
/// orientation (up, the returned rotation) and the tangent/normal split of
/// walking. `wish` is taken relative to `s.face` at entry.
///
/// Gravity (see [`gravity_dir`]) points at the nearest point of the cube.
/// Over a face's square that is exactly `face.gravity()`, as the spec says.
/// Over an edge or vertex quadrant it points at the edge line or vertex.
/// That field is central there, so a fall swings around the edge
/// monotonically. Plain face gravity has a saddle on the diagonal, which
/// made airborne crossings flip faces every frame.
///
/// On a face change, `wish` rotates with the frame (shortest arc). So does
/// `vel` if the player was on the ground at the start of that substep, so
/// walking over an edge rolls on down the new face without a hop. In the
/// air `vel` is left alone, since gravity is continuous.
///
/// Walking: on the ground the tangent velocity is `wish × WALK_SPEED`
/// (a jump sets the normal speed to `JUMP_SPEED`). In the air the tangent
/// momentum, including what gravity built up, is kept; `wish` only steers it
/// (see [`AIR_ACCEL`]), and speed above `WALK_SPEED` decays (see
/// [`AIR_DRAG_SECS`]). Gravity then adds `GRAVITY·h` along [`gravity_dir`].
/// Flying sets the whole velocity from `wish`, `ascend` and `descend` at
/// [`fly_speed`], with no gravity.
///
/// Returns the rotation applied to the frame during this call: the product
/// of the shortest-arc rotations of every face change, in order, or identity
/// if the face did not change. The caller rotates its camera heading (and
/// next `wish`) by it. Do not rebase old face → new face instead: at a vertex
/// one call can cross two faces (e.g. +Y→+X→+Z), and the chained rotation
/// differs from the direct one, which would steer the player back over the
/// edge it just crossed.
pub fn step(
    s: &mut PlayerState,
    input: &MoveInput,
    dt: f64,
    world: &impl SolidQuery,
    cfg: &PlanetConfig,
) -> DQuat {
    let mut applied = DQuat::IDENTITY;
    if !(dt.is_finite() && dt > 0.0) {
        return applied;
    }
    let mut input = *input;
    let grounded = s.on_ground;
    update_face(s, &mut input.wish, &mut applied, grounded, cfg);
    // Upper bound on the speed reached during this step.
    let fly = if s.flying {
        2.0 * fly_speed(altitude(s, cfg))
    } else {
        0.0
    };
    let bound = s.vel.length() + GRAVITY * dt + JUMP_SPEED + WALK_SPEED + fly;
    let n = (bound * dt / MAX_SUBSTEP_MOVE).ceil().max(1.0);
    let h = dt / n;
    for _ in 0..n as usize {
        substep(s, &mut input, &mut applied, h, world, cfg);
    }
    applied
}

/// Collisions closer than this are touching, not overlapping, so a player
/// flush against a face can slide along it despite rounding.
const SKIN: f64 = 1e-7;

fn substep(
    s: &mut PlayerState,
    input: &mut MoveInput,
    applied: &mut DQuat,
    h: f64,
    world: &impl SolidQuery,
    cfg: &PlanetConfig,
) {
    let up = s.face.normal();
    let wish = input.wish - up * input.wish.dot(up);
    if s.flying {
        let climb = f64::from(u8::from(input.ascend)) - f64::from(u8::from(input.descend));
        s.vel = (wish + up * climb) * fly_speed(altitude(s, cfg));
    } else {
        let mut vn = s.vel.dot(up);
        let tangent = if s.on_ground {
            wish * WALK_SPEED
        } else {
            air_steer(s.vel - up * vn, wish, h)
        };
        if input.jump && s.on_ground {
            vn = JUMP_SPEED;
        }
        let g = gravity_dir(s, cfg);
        s.vel = tangent + up * vn;
        if !s.on_ground {
            s.vel = air_drag(s.vel, g, h);
        }
        s.vel += g * (GRAVITY * h);
    }
    // Captured before the move: walking off an edge, the tangent sweep
    // carries the box past the edge, so the sweep itself reports airborne.
    let grounded = s.on_ground;
    move_and_collide(s, h, world, gravity_dir(s, cfg));
    clamp_distance(s, cfg);
    update_face(s, &mut input.wish, applied, grounded, cfg);
}

/// Air control: raises the component of `tangent` along `wish` toward
/// `|wish| × WALK_SPEED` at `AIR_ACCEL`, never past it, and leaves the rest
/// of the momentum alone.
fn air_steer(tangent: DVec3, wish: DVec3, h: f64) -> DVec3 {
    let len = wish.length();
    if len < 1e-9 {
        return tangent;
    }
    let dir = wish / len;
    let along = tangent.dot(dir);
    let want = len * WALK_SPEED;
    if along >= want {
        return tangent;
    }
    tangent + dir * ((along + AIR_ACCEL * h).min(want) - along)
}

/// Air drag on `vel`'s tangent part, i.e. perpendicular to the unit gravity
/// `g`: speed above `WALK_SPEED` decays by `exp(-h / AIR_DRAG_SECS)`, keeping
/// the direction. The fall along `g` and slower motion are untouched.
///
/// Over a face, `g` is the face normal, so this is the face tangent. Over an
/// edge quadrant `g` points at the edge line; measuring against the face
/// normal there would damp half of the fall itself, alternately on each side
/// of the diagonal, and hold the player on it.
fn air_drag(vel: DVec3, g: DVec3, h: f64) -> DVec3 {
    let fall = g * vel.dot(g);
    let tangent = vel - fall;
    let speed = tangent.length();
    if speed <= WALK_SPEED {
        return vel;
    }
    let excess = (speed - WALK_SPEED) * (-h / AIR_DRAG_SECS).exp();
    fall + tangent * ((WALK_SPEED + excess) / speed)
}

/// Height above the plane of the current face.
pub fn altitude(s: &PlayerState, cfg: &PlanetConfig) -> f64 {
    (s.pos - cfg.centre()).dot(s.face.normal()) - cfg.size as f64 / 2.0
}

/// Unit gravity direction: toward the nearest point of the cube `[0, size]³`.
/// Over a face's square this is `face.gravity()`. If `pos` is inside the
/// cube (it should never be), it falls back to `face.gravity()`.
pub fn gravity_dir(s: &PlayerState, cfg: &PlanetConfig) -> DVec3 {
    let out = s.pos - s.pos.clamp(DVec3::ZERO, DVec3::splat(cfg.size as f64));
    if out.length_squared() > 1e-18 {
        -out.normalize()
    } else {
        s.face.gravity()
    }
}

/// Re-evaluates the face. On a change, rotates `wish` (and `vel` when
/// `grounded`) by the shortest arc from the old up to the new one and
/// appends it to `applied`.
fn update_face(
    s: &mut PlayerState,
    wish: &mut DVec3,
    applied: &mut DQuat,
    grounded: bool,
    cfg: &PlanetConfig,
) {
    let face = face_of(cfg, s.pos);
    if face != s.face {
        let q = DQuat::from_rotation_arc(s.face.normal(), face.normal());
        if grounded {
            s.vel = q * s.vel;
        }
        *wish = q * *wish;
        *applied = q * *applied;
        s.face = face;
    }
}

fn normal_axis(face: Face) -> usize {
    match face {
        Face::PosX | Face::NegX => 0,
        Face::PosY | Face::NegY => 1,
        Face::PosZ | Face::NegZ => 2,
    }
}

/// Axis-separated sweep of `vel * h`, split into moves of at most
/// `MAX_SUBSTEP_MOVE`. The two tangent axes resolve before the face-normal
/// axis: at an edge the player first slides along the new face, then settles
/// onto it, instead of gravity tucking the box under the edge where the
/// tangent move would catch on the corner block.
///
/// `on_ground`: blocked on an axis that carries at least half of gravity
/// (`|g[a]| ≥ 0.5`, `g` a unit vector) while moving along gravity on it.
/// Over a face that is exactly the face-normal axis. At an edge, where `g`
/// tilts toward the edge line, it is whichever face the player rests on.
fn move_and_collide(s: &mut PlayerState, h: f64, world: &impl SolidQuery, g: DVec3) {
    let d = s.vel * h;
    let pieces = (d.length() / MAX_SUBSTEP_MOVE).ceil().max(1.0);
    let mut piece = d / pieces;
    let n = normal_axis(s.face);
    let order = [(n + 1) % 3, (n + 2) % 3, n];
    s.on_ground = false;
    for _ in 0..pieces as usize {
        for a in order {
            if sweep_axis(&mut s.pos, a, piece[a], world) {
                if g[a].abs() >= 0.5 && piece[a] * g[a] > 0.0 {
                    s.on_ground = true;
                }
                piece[a] = 0.0;
                s.vel[a] = 0.0;
            }
        }
    }
}

/// Moves `pos` by `d` along `axis`. On entering a solid block it stops flush
/// against it and returns true.
fn sweep_axis(pos: &mut DVec3, axis: usize, d: f64, world: &impl SolidQuery) -> bool {
    if d == 0.0 {
        return false;
    }
    pos[axis] += d;
    let lo = (*pos - DVec3::splat(HALF_EXTENT - SKIN)).floor().as_ivec3();
    let hi = (*pos + DVec3::splat(HALF_EXTENT - SKIN)).ceil().as_ivec3() - IVec3::ONE;
    let mut hit: Option<i32> = None;
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                let b = IVec3::new(x, y, z);
                if world.solid(b) {
                    let c = b[axis];
                    hit = Some(match hit {
                        Some(h) if d > 0.0 => h.min(c),
                        Some(h) => h.max(c),
                        None => c,
                    });
                }
            }
        }
    }
    let Some(c) = hit else { return false };
    pos[axis] = if d > 0.0 {
        c as f64 - HALF_EXTENT
    } else {
        c as f64 + 1.0 + HALF_EXTENT
    };
    true
}

/// Keeps the player within `MAX_DISTANCE_SIZES × size` of the centre.
fn clamp_distance(s: &mut PlayerState, cfg: &PlanetConfig) {
    let r = s.pos - cfg.centre();
    let max = MAX_DISTANCE_SIZES * cfg.size as f64;
    let len = r.length();
    if len > max {
        let out = r / len;
        s.pos = cfg.centre() + out * max;
        s.vel -= out * s.vel.dot(out).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    fn setup(size: u32) -> (PlanetConfig, CubeSolid) {
        (PlanetConfig::new(size).unwrap(), CubeSolid { size })
    }

    fn player(cfg: &PlanetConfig, pos: DVec3) -> PlayerState {
        PlayerState {
            pos,
            vel: DVec3::ZERO,
            face: face_of(cfg, pos),
            flying: false,
            on_ground: false,
        }
    }

    /// True when the collider overlaps the cube by more than a hair.
    fn inside_cube(size: u32, pos: DVec3) -> bool {
        let lo = pos - DVec3::splat(HALF_EXTENT - 1e-6);
        let hi = pos + DVec3::splat(HALF_EXTENT - 1e-6);
        let s = size as f64;
        lo.cmplt(DVec3::splat(s)).all() && hi.cmpgt(DVec3::ZERO).all()
    }

    /// Steps for `secs`, rotating `wish` by the rotation each step reports,
    /// as Task 11's caller does. Returns the sequence of faces visited and
    /// the max distance from the centre.
    fn walk(
        s: &mut PlayerState,
        mut input: MoveInput,
        secs: f64,
        cfg: &PlanetConfig,
        world: &CubeSolid,
    ) -> (Vec<Face>, f64, f64) {
        let mut faces = vec![s.face];
        let mut max_r: f64 = 0.0;
        // Highest the collider rises above the face it is on, counted from
        // the first face change on (an edge "hop").
        let mut max_hop: f64 = 0.0;
        for _ in 0..(secs / DT).round() as usize {
            let old = s.face;
            let rot = step(s, &input, DT, world, cfg);
            assert!(
                !inside_cube(world.size, s.pos),
                "clipped into cube at {}",
                s.pos
            );
            max_r = max_r.max((s.pos - cfg.centre()).length());
            // The reported rotation carries the old up onto the new one.
            assert!((rot * old.normal() - s.face.normal()).length() < 1e-9);
            input.wish = rot * input.wish;
            if s.face != old {
                faces.push(s.face);
            } else {
                // Also catches a there-and-back flip inside one step.
                assert!(rot.angle_between(DQuat::IDENTITY) < 1e-9, "{rot}");
            }
            if faces.len() > 1 {
                let r = s.pos - cfg.centre();
                let hop = r.dot(s.face.normal()) - cfg.size as f64 / 2.0 - HALF_EXTENT;
                max_hop = max_hop.max(hop);
            }
        }
        (faces, max_r, max_hop)
    }

    #[test]
    fn jump_over_edge_switches_once() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(63.0, 64.4, 32.0));
        walk(&mut s, MoveInput::default(), 0.1, &cfg, &world);
        assert!(s.on_ground);
        let jump = MoveInput {
            wish: DVec3::X,
            jump: true,
            ..MoveInput::default()
        };
        let rot = step(&mut s, &jump, DT, &world, &cfg);
        let input = MoveInput {
            wish: rot * DVec3::X,
            ..MoveInput::default()
        };
        let mut faces = vec![Face::PosY];
        let (rest, _, _) = walk(&mut s, input, 3.0, &cfg, &world);
        for f in rest {
            if faces.last() != Some(&f) {
                faces.push(f);
            }
        }
        assert_eq!(faces, vec![Face::PosY, Face::PosX]);
        assert!(s.on_ground);
        assert_eq!(s.face, Face::PosX);
        assert!((s.pos.x - 64.4).abs() < 1e-6, "{}", s.pos);
    }

    #[test]
    fn fall_above_edge_settles() {
        let (cfg, world) = setup(64);
        // Flight just toggled off above the PosX/PosY edge: on the diagonal
        // (the brief's case), just off it either way, and from high up.
        for start in [
            DVec3::new(70.0, 70.0, 32.0),
            DVec3::new(70.0, 69.0, 32.0),
            DVec3::new(69.0, 70.0, 32.0),
            DVec3::new(100.0, 99.0, 32.0),
            DVec3::new(150.0, 70.0, 32.0),
        ] {
            let mut s = player(&cfg, start);
            step(&mut s, &MoveInput::default(), DT, &world, &cfg);
            let (faces, _, _) = walk(&mut s, MoveInput::default(), 5.0, &cfg, &world);
            assert!(faces.len() <= 2, "{start}: face flips: {faces:?}");
            assert!(s.on_ground, "{start}: {}", s.pos);
        }
    }

    #[test]
    fn fall_above_vertex_settles() {
        let (cfg, world) = setup(64);
        for start in [
            DVec3::new(70.0, 70.0, 70.0),
            DVec3::new(70.0, 69.0, 68.0),
            DVec3::new(100.0, 98.0, 99.0),
        ] {
            let mut s = player(&cfg, start);
            let (faces, _, _) = walk(&mut s, MoveInput::default(), 5.0, &cfg, &world);
            assert!(faces.len() <= 2, "{start}: face flips: {faces:?}");
            assert!(s.on_ground, "{start}: {}", s.pos);
        }
    }

    /// Falls from `start` with `wish` held (rotated by each step's frame
    /// rotation) until first landing. Returns the faces visited on the way.
    fn fall_holding(start: DVec3, wish: DVec3) -> Vec<Face> {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, start);
        let mut input = MoveInput {
            wish,
            ..MoveInput::default()
        };
        let mut faces = vec![s.face];
        for _ in 0..(10.0 / DT) as usize {
            input.wish = step(&mut s, &input, DT, &world, &cfg) * input.wish;
            assert!(!inside_cube(64, s.pos), "clipped into cube at {}", s.pos);
            if faces.last() != Some(&s.face) {
                faces.push(s.face);
            }
            if s.on_ground {
                return faces;
            }
        }
        panic!(
            "{start} wish {wish}: still airborne after 10 s at {}",
            s.pos
        );
    }

    #[test]
    fn fall_above_edge_holding_a_direction_settles() {
        // All starts are on PosX (x ≥ y). ±Y is toward / away from the top.
        for start in [
            DVec3::new(70.0, 70.0, 32.0),
            DVec3::new(100.0, 99.0, 32.0),
            DVec3::new(150.0, 140.0, 32.0),
        ] {
            for wish in [DVec3::NEG_Y, DVec3::Y] {
                let faces = fall_holding(start, wish);
                assert!(faces.len() <= 2, "{start} wish {wish}: {faces:?}");
            }
        }
    }

    #[test]
    fn high_fall_above_edge_lands_near_it() {
        // Flight off at ~3 × size above the PosX/PosY edge quadrant (on PosX,
        // inside the distance clamp), W held toward the top face.
        let (cfg, world) = setup(512);
        let start = cfg.centre() + DVec3::new(1080.0, 1040.0, 0.0);
        assert!((start - cfg.centre()).length() < MAX_DISTANCE_SIZES * 512.0);
        let mut s = player(&cfg, start);
        assert_eq!(s.face, Face::PosX);
        let mut input = MoveInput {
            wish: DVec3::Y,
            ..MoveInput::default()
        };
        let mut faces = vec![s.face];
        let (mut touchdown, mut swing) = (0.0, 0.0);
        for _ in 0..(60.0 / DT) as usize {
            let before = s;
            input.wish = step(&mut s, &input, DT, &world, &cfg) * input.wish;
            assert!(!inside_cube(512, s.pos), "clipped into cube at {}", s.pos);
            if faces.last() != Some(&s.face) {
                faces.push(s.face);
            }
            if s.on_ground {
                let up = s.face.normal();
                touchdown = (before.vel - up * before.vel.dot(up)).length();
                let g = gravity_dir(&before, &cfg);
                swing = (before.vel - g * before.vel.dot(g)).length();
                break;
            }
        }
        assert!(s.on_ground, "still airborne at {}", s.pos);
        assert!(faces.len() <= 2, "face flips: {faces:?}");
        let edge = DVec3::new(512.0, 512.0, s.pos.z);
        let from_edge = (s.pos - edge).length();
        println!(
            "landed on {:?} {from_edge:.1} blocks from the edge; touchdown tangent \
             {touchdown:.1} b/s (face), {swing:.1} b/s (perpendicular to gravity)",
            s.face
        );
        assert!(
            from_edge <= 128.0,
            "landed {from_edge} blocks from the edge at {}",
            s.pos
        );
    }

    #[test]
    fn dt_spike_over_edge_settles() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(62.0, 64.4, 32.0));
        let mut wish = DVec3::X;
        for _ in 0..10 {
            let input = MoveInput {
                wish,
                ..MoveInput::default()
            };
            wish = step(&mut s, &input, 0.5, &world, &cfg) * wish;
            assert!(!inside_cube(64, s.pos), "clipped into cube at {}", s.pos);
        }
        assert_eq!(s.face, Face::PosX);
        assert!(s.on_ground);
        assert!((s.pos.x - 64.4).abs() < 1e-6, "{}", s.pos);
        assert!(s.pos.y < 50.0, "{}", s.pos);
    }

    #[test]
    fn step_ignores_bad_dt() {
        let (cfg, world) = setup(64);
        let start = player(&cfg, DVec3::new(32.0, 70.0, 32.0));
        for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut s = start;
            let rot = step(&mut s, &MoveInput::default(), dt, &world, &cfg);
            assert_eq!(rot, DQuat::IDENTITY, "dt {dt}");
            assert_eq!(s, start, "dt {dt}");
        }
    }

    #[test]
    fn stands_on_top_face() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(32.0, 64.0 + HALF_EXTENT + 0.4, 32.0));
        walk(&mut s, MoveInput::default(), 2.0, &cfg, &world);
        assert!(s.on_ground);
        assert_eq!(s.face, Face::PosY);
        assert!((s.pos.y - 64.4).abs() < 1e-6, "{}", s.pos);
        assert!(s.vel.length() < 1e-9, "{}", s.vel);
    }

    #[test]
    fn jump_leaves_and_returns_to_ground() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(32.0, 64.4, 32.0));
        walk(&mut s, MoveInput::default(), 0.1, &cfg, &world);
        assert!(s.on_ground);
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        step(&mut s, &jump, DT, &world, &cfg);
        assert!(!s.on_ground);
        let mut peak: f64 = 0.0;
        for _ in 0..60 {
            step(&mut s, &MoveInput::default(), DT, &world, &cfg);
            peak = peak.max(s.pos.y);
        }
        // v²/2g = 81/64 ≈ 1.27 blocks.
        assert!((peak - 64.4 - 81.0 / 64.0).abs() < 0.1, "peak {peak}");
        assert!(s.on_ground);
        assert!((s.pos.y - 64.4).abs() < 1e-6);
    }

    #[test]
    fn walk_off_edge_lands_on_side() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(60.0, 64.4, 32.0));
        let input = MoveInput {
            wish: DVec3::X,
            ..MoveInput::default()
        };
        let (faces, _, hop) = walk(&mut s, input, 5.0, &cfg, &world);
        // Exactly one switch: no flicker between faces at the edge.
        assert_eq!(faces, vec![Face::PosY, Face::PosX]);
        // Rolls over the edge instead of hopping off it.
        assert!(hop <= 0.05, "hop {hop}");
        assert_eq!(s.face, Face::PosX);
        assert!(s.on_ground);
        assert!((s.pos.x - 64.4).abs() < 1e-6, "{}", s.pos);
        assert!(s.pos.y < 64.0, "{}", s.pos);
        // Kept walking down the side: ~5 s × 4.3 minus the top stretch.
        assert!(s.pos.y < 50.0, "stuck near the edge: {}", s.pos);
    }

    #[test]
    fn walk_up_over_edges_onto_next_face() {
        // Every edge, both directions: from face `a` walk toward face `b`.
        let faces = [
            Face::PosX,
            Face::NegX,
            Face::PosY,
            Face::NegY,
            Face::PosZ,
            Face::NegZ,
        ];
        let (cfg, world) = setup(64);
        for a in faces {
            for b in faces {
                let (na, nb) = (a.normal(), b.normal());
                if na.dot(nb) != 0.0 {
                    continue;
                }
                // Resting on `a`, 10 blocks from the edge it shares with `b`.
                let pos = cfg.centre() + na * 32.4 + nb * 22.0;
                let mut s = player(&cfg, pos);
                let input = MoveInput {
                    wish: nb,
                    ..MoveInput::default()
                };
                let (visited, _, hop) = walk(&mut s, input, 5.0, &cfg, &world);
                assert_eq!(visited, vec![a, b], "{a:?} -> {b:?}");
                assert!(hop <= 0.05, "{a:?} -> {b:?}: hop {hop}");
                assert!(s.on_ground, "{a:?} -> {b:?}");
                let r = s.pos - cfg.centre();
                assert!((r.dot(nb) - 32.4).abs() < 1e-6, "{a:?} -> {b:?}: {}", s.pos);
                assert!(r.dot(na) < 32.0 - 5.0, "{a:?} -> {b:?} stuck: {}", s.pos);
            }
        }
    }

    #[test]
    fn walk_over_vertex_lands_on_a_face() {
        let (cfg, world) = setup(64);
        let mut s = player(&cfg, DVec3::new(58.0, 64.4, 58.0));
        let wish = DVec3::new(1.0, 0.0, 1.0) / 2f64.sqrt();
        let input = MoveInput {
            wish,
            ..MoveInput::default()
        };
        let (faces, max_r, _) = walk(&mut s, input, 5.0, &cfg, &world);
        assert!(s.on_ground);
        assert!(max_r <= 64.0, "max distance {max_r}");
        // Never bounces back to a face it left.
        for (i, f) in faces.iter().enumerate() {
            assert!(!faces[..i].contains(f), "face bounce: {faces:?}");
        }
        // Walked away from the vertex rather than sticking to it.
        let corner = DVec3::splat(64.0);
        assert!(
            (s.pos - corner).length() > 10.0,
            "stuck at vertex: {}",
            s.pos
        );
    }

    #[test]
    fn no_tunnelling_at_high_speed() {
        let (cfg, world) = setup(64);
        let top = cfg.centre() + DVec3::Y * 3.0 * 64.0;
        let mut s = PlayerState {
            flying: true,
            ..player(&cfg, top)
        };
        s.flying = false;
        walk(&mut s, MoveInput::default(), 10.0, &cfg, &world);
        assert!(s.on_ground);
        assert_eq!(s.face, Face::PosY);
        assert!((s.pos.y - 64.4).abs() < 1e-6, "{}", s.pos);
    }

    #[test]
    fn no_tunnelling_flying_dive() {
        for size in [64, 4096] {
            let (cfg, world) = setup(size);
            let top = cfg.centre() + DVec3::Y * 3.0 * size as f64;
            let mut s = PlayerState {
                flying: true,
                ..player(&cfg, top)
            };
            let dive = MoveInput {
                descend: true,
                ..MoveInput::default()
            };
            let (_, _, _) = walk(&mut s, dive, 20.0, &cfg, &world);
            assert!(s.on_ground, "size {size}");
            assert!(
                (s.pos.y - (size as f64 + HALF_EXTENT)).abs() < 1e-6,
                "{}",
                s.pos
            );
        }
    }

    #[test]
    fn fly_altitude_clamped() {
        let (cfg, world) = setup(64);
        let mut s = PlayerState {
            flying: true,
            ..player(&cfg, DVec3::new(32.0, 70.0, 32.0))
        };
        let up = MoveInput {
            ascend: true,
            wish: DVec3::X,
            ..MoveInput::default()
        };
        let (_, max_r, _) = walk(&mut s, up, 20.0, &cfg, &world);
        let limit = 3.0 * 64.0;
        assert!(max_r <= limit + 1e-9, "{max_r}");
        assert!((s.pos - cfg.centre()).length() > limit - 1e-6, "{}", s.pos);
        // Flight speed grows with altitude: 11 × (altitude / 32).
        assert!((fly_speed(160.0) - 55.0).abs() < 1e-9);
        assert!((fly_speed(5.0) - FLY_SPEED).abs() < 1e-9);
    }

    #[test]
    fn set_flying_zeroes_velocity_on_toggle() {
        let (cfg, _) = setup(64);
        let mut s = player(&cfg, DVec3::new(32.0, 70.0, 32.0));
        s.vel = DVec3::new(1.0, -5.0, 0.0);
        set_flying(&mut s, false); // no toggle: velocity kept
        assert_eq!(s.vel, DVec3::new(1.0, -5.0, 0.0));
        set_flying(&mut s, true);
        assert!(s.flying);
        assert_eq!(s.vel, DVec3::ZERO);
        s.vel = DVec3::splat(50.0);
        set_flying(&mut s, false);
        assert!(!s.flying);
        assert_eq!(s.vel, DVec3::ZERO);
    }

    #[test]
    fn cube_solid_bounds() {
        let w = CubeSolid { size: 64 };
        assert!(w.solid(IVec3::new(0, 0, 0)));
        assert!(w.solid(IVec3::new(63, 63, 63)));
        assert!(!w.solid(IVec3::new(64, 10, 10)));
        assert!(!w.solid(IVec3::new(-1, 10, 10)));
    }

    /// The distance clamp removes only the outward velocity component, so a
    /// player flying tangentially at the limit keeps that speed and slides
    /// along the sphere instead of stopping.
    #[test]
    fn distance_clamp_stops_outward_motion_only() {
        let (cfg, world) = setup(64);
        let limit = MAX_DISTANCE_SIZES * cfg.size as f64;
        let dir = DVec3::new(1.0, 0.0, 0.0);
        let mut s = PlayerState {
            pos: cfg.centre() + dir * (limit + 1.0),
            vel: dir * 10.0 + DVec3::Z * 5.0,
            face: Face::PosX,
            flying: false,
            on_ground: false,
        };
        // A short step, so the move itself cannot carry the player back under
        // the limit: only the clamp acts on the radius.
        step(&mut s, &MoveInput::default(), 0.01, &world, &cfg);
        let r = (s.pos - cfg.centre()).length();
        assert!((r - limit).abs() < 1e-6, "{r} vs {limit}");
        // The outward component is gone, and not over-subtracted. Gravity has
        // already added GRAVITY * dt inward, so the radial part is small and
        // negative, never the +10 it started with.
        let radial = s.vel.dot(dir);
        assert!(radial.abs() < 0.1, "radial {radial}");
        // The tangential part survives, minus one drag step.
        let tangent = s.vel.dot(DVec3::Z);
        assert!((tangent - 5.0).abs() < 0.1, "tangential {tangent}, ~5.0");
    }

    /// The clamp reels the position in to the limit but leaves a velocity that
    /// already points inward alone: the `.max(0.0)` guard on the outward
    /// component. Without it a moving-inward player would be pushed back out.
    #[test]
    fn distance_clamp_leaves_inward_motion() {
        let (cfg, world) = setup(64);
        let limit = MAX_DISTANCE_SIZES * cfg.size as f64;
        let dir = DVec3::new(1.0, 0.0, 0.0);
        let mut s = PlayerState {
            // Beyond the limit, so the clamp fires, but moving inward.
            pos: cfg.centre() + dir * (limit + 1.0),
            vel: dir * -3.0,
            face: Face::PosX,
            flying: false,
            on_ground: false,
        };
        step(&mut s, &MoveInput::default(), 0.01, &world, &cfg);
        let r = (s.pos - cfg.centre()).length();
        assert!((r - limit).abs() < 1e-6, "radius {r} vs {limit}");
        // The inward speed is untouched, not reversed or zeroed: gravity added
        // GRAVITY * dt along it, so it is a little faster inward, not slower.
        let radial = s.vel.dot(dir);
        assert!(radial < -3.0 && radial > -3.5, "radial {radial}");
    }

    /// `gravity_dir` over a face is the face normal, and over an edge quadrant
    /// it points at the edge line rather than at the face normal.
    #[test]
    fn gravity_dir_points_at_the_nearest_cube_point() {
        let (cfg, _) = setup(64);
        // Over the +Y face: straight down.
        let s = player(&cfg, DVec3::new(32.0, 70.0, 32.0));
        assert!((gravity_dir(&s, &cfg) - DVec3::NEG_Y).length() < 1e-12);
        // Over the PosX/PosY edge (x == y > size): the bisector of the two
        // face normals, not either normal alone.
        let s = player(&cfg, DVec3::new(70.0, 70.0, 32.0));
        let g = gravity_dir(&s, &cfg);
        let want = (DVec3::NEG_X + DVec3::NEG_Y).normalize();
        assert!((g - want).length() < 1e-12, "{g}");
        // Off the diagonal the nearest point is still on the edge line, so the
        // direction is not the symmetric bisector.
        let s = player(&cfg, DVec3::new(80.0, 70.0, 32.0));
        let g = gravity_dir(&s, &cfg);
        // Nearest point is on the x = 512..? edge line, so the pull leans to
        // the axis that is further from the surface, not the bisector.
        assert!(g.dot(DVec3::NEG_X) > g.dot(DVec3::NEG_Y), "{g}");
        assert!((g.length() - 1.0).abs() < 1e-12, "{g}");
        // Over the PosX/PosY/PosZ vertex: the corner diagonal.
        let s = player(&cfg, DVec3::new(70.0, 70.0, 70.0));
        let want = (DVec3::NEG_X + DVec3::NEG_Y + DVec3::NEG_Z).normalize();
        assert!((gravity_dir(&s, &cfg) - want).length() < 1e-12);
        // Inside the cube it falls back to the face gravity instead of a
        // zero-length direction.
        let s = player(&cfg, cfg.centre());
        assert!((gravity_dir(&s, &cfg) - s.face.gravity()).length() < 1e-12);
    }

    /// `altitude` is the height of the collider's centre above the plane of
    /// the current face, so a resting collider reads `HALF_EXTENT`, not zero.
    #[test]
    fn altitude_measures_from_the_face_plane() {
        let (cfg, _) = setup(64);
        let half = cfg.size as f64 / 2.0;
        let resting = player(&cfg, DVec3::new(32.0, 64.0 + HALF_EXTENT, 32.0));
        assert!((altitude(&resting, &cfg) - HALF_EXTENT).abs() < 1e-12);
        // The face plane is y = size, so the altitude is the collider centre's
        // height above it: half a planet size plus 100 blocks.
        let high = player(&cfg, DVec3::new(32.0, 64.0 + half + 100.0, 32.0));
        assert!((altitude(&high, &cfg) - (half + 100.0)).abs() < 1e-12);
        // On another face the same point is measured against that face.
        let side = player(&cfg, DVec3::new(64.0 + HALF_EXTENT, 32.0, 32.0));
        assert_eq!(side.face, Face::PosX);
        assert!((altitude(&side, &cfg) - HALF_EXTENT).abs() < 1e-12);
    }

    /// Air drag only takes off the tangent speed above `WALK_SPEED`; the fall
    /// along gravity and slower motion pass through unchanged.
    #[test]
    fn air_drag_leaves_slow_and_falling_motion() {
        let g = DVec3::NEG_Y;
        // Slower than walking: untouched.
        let slow = DVec3::new(1.0, -2.0, 0.0);
        assert_eq!(air_drag(slow, g, 0.1), slow);
        // A pure fall: the tangent part is zero, so nothing is damped.
        let fall = DVec3::NEG_Y * 40.0;
        assert_eq!(air_drag(fall, g, 0.1), fall);
        // Above walking speed the excess decays by exp(-h / AIR_DRAG_SECS).
        let vel = DVec3::X * 20.0 + DVec3::NEG_Y * 10.0;
        let out = air_drag(vel, g, AIR_DRAG_SECS);
        let want = DVec3::X * (WALK_SPEED + (20.0 - WALK_SPEED) / std::f64::consts::E)
            + DVec3::NEG_Y * 10.0;
        assert!((out - want).length() < 1e-9, "{out} vs {want}");
    }

    /// Air steering raises the tangent speed along `wish` toward
    /// `|wish| × WALK_SPEED` and never past it.
    #[test]
    fn air_steer_is_capped_at_walk_speed() {
        let wish = DVec3::X;
        // From rest: one step of AIR_ACCEL, capped at WALK_SPEED.
        let out = air_steer(DVec3::ZERO, wish, 1.0 / AIR_ACCEL);
        assert!((out - DVec3::X).length() < 1e-9, "{out}");
        // Already at the cap: unchanged.
        let at = DVec3::X * WALK_SPEED;
        assert_eq!(air_steer(at, wish, 1.0), at);
        // Past the cap: untouched, drag handles the excess.
        let over = DVec3::X * (WALK_SPEED * 3.0);
        assert_eq!(air_steer(over, wish, 1.0), over);
        // A zero wish leaves the momentum alone.
        let v = DVec3::new(1.0, 0.0, -2.0);
        assert_eq!(air_steer(v, DVec3::ZERO, 1.0), v);
        // A sub-unit wish caps at |wish| × WALK_SPEED, not at WALK_SPEED.
        let out = air_steer(DVec3::ZERO, DVec3::X * 0.5, 1.0);
        assert!(
            (out - DVec3::X * (0.5 * WALK_SPEED)).length() < 1e-9,
            "{out}"
        );
    }
}
