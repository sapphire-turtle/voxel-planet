//! Face-relative orientation helpers and the double-tap detector (pure).
use bevy::math::{DQuat, DVec3};

/// Time the camera "up" takes to follow a 90° gravity switch.
pub const UP_BLEND_SECS: f64 = 0.3;
/// Maximum gap between two presses that counts as a double tap.
pub const DOUBLE_TAP_SECS: f64 = 0.3;

/// Rotates `heading` by the shortest-arc rotation that takes `old_up` to
/// `new_up`, so a direction keeps pointing "the same way" over an edge.
pub fn rebase_heading(heading: DVec3, old_up: DVec3, new_up: DVec3) -> DVec3 {
    DQuat::from_rotation_arc(old_up.normalize(), new_up.normalize()) * heading
}

/// Turns `current` toward `target` at a constant angular rate of
/// (π/2) / `UP_BLEND_SECS`, snapping once within one step.
pub fn smooth_up(current: DVec3, target: DVec3, dt: f64) -> DVec3 {
    let (current, target) = (current.normalize(), target.normalize());
    let max_step = std::f64::consts::FRAC_PI_2 / UP_BLEND_SECS * dt;
    let angle = current.angle_between(target);
    // The tolerance absorbs rounding so a 90° turn ends on its last frame.
    if angle <= max_step + 1e-9 {
        return target;
    }
    let axis = current.cross(target);
    let axis = if axis.length_squared() > 1e-18 {
        axis.normalize()
    } else {
        // Opposite vectors: any perpendicular axis works.
        current.any_orthonormal_vector()
    };
    (DQuat::from_axis_angle(axis, max_step) * current).normalize()
}

/// Detects two presses within `DOUBLE_TAP_SECS`.
#[derive(Debug, Default, Clone, Copy)]
pub struct DoubleTap {
    pub last: Option<f64>,
}

impl DoubleTap {
    /// Records a press at `now` (seconds); true when it completes a double tap.
    pub fn press(&mut self, now: f64) -> bool {
        match self.last {
            Some(last) if now - last <= DOUBLE_TAP_SECS => {
                // Consumed, so a third quick press starts a new pair.
                self.last = None;
                true
            }
            _ => {
                self.last = Some(now);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: DVec3, b: DVec3) -> bool {
        (a - b).length() < 1e-9
    }

    #[test]
    fn rebase_heading_over_edge() {
        let h = rebase_heading(DVec3::X, DVec3::Y, DVec3::X);
        assert!(close(h, DVec3::NEG_Y), "{h}");
        // A heading along the edge is unchanged.
        let h = rebase_heading(DVec3::Z, DVec3::Y, DVec3::X);
        assert!(close(h, DVec3::Z), "{h}");
        // Same up: identity.
        let h = rebase_heading(DVec3::new(0.6, 0.0, 0.8), DVec3::Y, DVec3::Y);
        assert!(close(h, DVec3::new(0.6, 0.0, 0.8)), "{h}");
    }

    #[test]
    fn smooth_up_reaches_target_in_0_3s() {
        let dt = 1.0 / 60.0;
        let mut up = DVec3::Y;
        let mut t = 0.0;
        let mut halfway = None;
        while !close(up, DVec3::X) {
            up = smooth_up(up, DVec3::X, dt);
            t += dt;
            assert!((up.length() - 1.0).abs() < 1e-9);
            if halfway.is_none() && t >= 0.15 - 1e-9 {
                halfway = Some(up);
            }
            assert!(t <= UP_BLEND_SECS + 1e-9, "not reached by {t}s: {up}");
        }
        assert!(t > UP_BLEND_SECS - 2.0 * dt, "blend too fast: {t}s");
        // Constant rate: 45° at the halfway mark.
        let mid = halfway.unwrap();
        assert!((mid.angle_between(DVec3::Y) - std::f64::consts::FRAC_PI_4).abs() < 1e-6);
        // Opposite target still converges (any perpendicular axis).
        let mut up = DVec3::Y;
        for _ in 0..40 {
            up = smooth_up(up, DVec3::NEG_Y, dt);
        }
        assert!(close(up, DVec3::NEG_Y), "{up}");
        // Large dt snaps straight to the target.
        assert!(close(smooth_up(DVec3::Y, DVec3::Z, 1.0), DVec3::Z));
    }

    #[test]
    fn double_tap_window() {
        let mut d = DoubleTap::default();
        assert!(!d.press(1.0));
        assert!(d.press(1.2));
        let mut d = DoubleTap::default();
        assert!(!d.press(1.0));
        assert!(!d.press(1.4));
        // The second press of a failed pair can start a new one.
        assert!(d.press(1.6));
        // A third quick press does not toggle again.
        assert!(!d.press(1.7));
    }
}
