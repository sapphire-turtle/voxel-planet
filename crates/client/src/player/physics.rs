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
    pub face: Face,
    pub flying: bool,
    pub on_ground: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveInput {
    /// World-space direction tangent to the face, length ≤ 1.
    pub wish: DVec3,
    pub jump: bool,
    pub ascend: bool,
    pub descend: bool,
}

/// Flying speed at `altitude` blocks above the current face plane.
pub fn fly_speed(altitude: f64) -> f64 {
    FLY_SPEED * (altitude / FLY_SPEED_ALTITUDE).max(1.0)
}

/// Advances the player by `dt` seconds.
///
/// Gravity is `face.gravity()` of the face under the player, re-evaluated
/// every substep. When it changes, the velocity and `wish` are rotated with
/// the frame (shortest arc), so walking over an edge carries on down the new
/// face. `wish` is taken relative to `s.face` at entry.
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
    if dt <= 0.0 {
        return applied;
    }
    let mut input = *input;
    update_face(s, &mut input.wish, &mut applied, cfg);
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
        if input.jump && s.on_ground {
            vn = JUMP_SPEED;
        }
        vn -= GRAVITY * h;
        s.vel = wish * WALK_SPEED + up * vn;
    }
    move_and_collide(s, h, world);
    clamp_distance(s, cfg);
    update_face(s, &mut input.wish, applied, cfg);
}

/// Height above the plane of the current face.
fn altitude(s: &PlayerState, cfg: &PlanetConfig) -> f64 {
    (s.pos - cfg.centre()).dot(s.face.normal()) - cfg.size as f64 / 2.0
}

/// Re-evaluates the face. On a change, rotates `vel` and `wish` by the
/// shortest arc from the old up to the new one and appends it to `applied`.
fn update_face(s: &mut PlayerState, wish: &mut DVec3, applied: &mut DQuat, cfg: &PlanetConfig) {
    let face = face_of(cfg, s.pos);
    if face != s.face {
        let q = DQuat::from_rotation_arc(s.face.normal(), face.normal());
        s.vel = q * s.vel;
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
fn move_and_collide(s: &mut PlayerState, h: f64, world: &impl SolidQuery) {
    let d = s.vel * h;
    let pieces = (d.length() / MAX_SUBSTEP_MOVE).ceil().max(1.0);
    let mut piece = d / pieces;
    let n = normal_axis(s.face);
    let order = [(n + 1) % 3, (n + 2) % 3, n];
    let gravity = s.face.gravity();
    s.on_ground = false;
    for _ in 0..pieces as usize {
        for a in order {
            if sweep_axis(&mut s.pos, a, piece[a], world) {
                if a == n && piece[a] * gravity[a] > 0.0 {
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
    ) -> (Vec<Face>, f64) {
        let mut faces = vec![s.face];
        let mut max_r: f64 = 0.0;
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
                assert_eq!(rot, DQuat::IDENTITY);
            }
        }
        (faces, max_r)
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
        let (faces, _) = walk(&mut s, input, 5.0, &cfg, &world);
        // Exactly one switch: no flicker between faces at the edge.
        assert_eq!(faces, vec![Face::PosY, Face::PosX]);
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
                let (visited, _) = walk(&mut s, input, 5.0, &cfg, &world);
                assert_eq!(visited, vec![a, b], "{a:?} -> {b:?}");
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
        let (faces, max_r) = walk(&mut s, input, 5.0, &cfg, &world);
        assert!(s.on_ground);
        assert!(max_r <= 64.0, "max distance {max_r}");
        // Once off the top it lands on one face and never bounces back.
        assert_eq!(faces.len(), 2, "face bounce: {faces:?}");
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
            let (_, _) = walk(&mut s, dive, 20.0, &cfg, &world);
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
        let (_, max_r) = walk(&mut s, up, 20.0, &cfg, &world);
        let limit = 3.0 * 64.0;
        assert!(max_r <= limit + 1e-9, "{max_r}");
        assert!((s.pos - cfg.centre()).length() > limit - 1e-6, "{}", s.pos);
        // Flight speed grows with altitude: 11 × (altitude / 32).
        assert!((fly_speed(160.0) - 55.0).abs() < 1e-9);
        assert!((fly_speed(5.0) - FLY_SPEED).abs() < 1e-9);
    }

    #[test]
    fn cube_solid_bounds() {
        let w = CubeSolid { size: 64 };
        assert!(w.solid(IVec3::new(0, 0, 0)));
        assert!(w.solid(IVec3::new(63, 63, 63)));
        assert!(!w.solid(IVec3::new(64, 10, 10)));
        assert!(!w.solid(IVec3::new(-1, 10, 10)));
    }
}
