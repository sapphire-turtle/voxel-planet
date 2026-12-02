//! Floating origin: world positions are f64, render transforms are f32
//! relative to an origin that follows the camera.
use crate::streaming::ChunkOrigin;
use bevy::math::DVec3;
use bevy::prelude::*;

/// Distance (blocks) the focus may drift from the origin before it recentres.
pub const RECENTRE_DIST: f64 = 512.0;

/// The world point that renders at `Vec3::ZERO`.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct FloatingOrigin {
    pub origin: DVec3,
}

impl FloatingOrigin {
    /// The render-space (f32) position of a world point.
    pub fn to_render(&self, world: DVec3) -> Vec3 {
        (world - self.origin).as_vec3()
    }

    /// Snaps the origin to `focus`, rounded to whole blocks, when the focus is
    /// more than `RECENTRE_DIST` from it. Returns whether it moved.
    pub fn recentre(&mut self, focus: DVec3) -> bool {
        if focus.distance(self.origin) <= RECENTRE_DIST {
            return false;
        }
        self.origin = focus.round();
        true
    }
}

/// The camera's world position (f64). The player systems write it; the
/// origin and chunk streaming read it.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct CameraWorldPos(pub DVec3);

/// Recentres the origin on the camera and, if it moved, rewrites every
/// chunk's render transform from its `ChunkOrigin`.
pub fn recentre_origin(
    camera: Res<CameraWorldPos>,
    mut origin: ResMut<FloatingOrigin>,
    mut chunks: Query<(&ChunkOrigin, &mut Transform)>,
) {
    if !origin.recentre(camera.0) {
        return;
    }
    for (chunk, mut t) in &mut chunks {
        t.translation = origin.to_render(chunk.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recentre_threshold() {
        let mut o = FloatingOrigin::default();
        assert!(!o.recentre(DVec3::new(RECENTRE_DIST, 0.0, 0.0)));
        assert_eq!(o.origin, DVec3::ZERO);
        assert!(!o.recentre(DVec3::new(300.0, 300.0, 0.0)));
        assert!(o.recentre(DVec3::new(300.0, 420.0, 0.6)));
        assert_eq!(o.origin, DVec3::new(300.0, 420.0, 1.0));
        // Measured from the new origin.
        assert!(!o.recentre(DVec3::new(300.0, 420.0 + RECENTRE_DIST, 1.0)));
        assert!(o.recentre(DVec3::new(300.0, 420.5 + RECENTRE_DIST, 1.0)));
    }

    #[test]
    fn recentre_preserves_relative_positions() {
        let mut o = FloatingOrigin::default();
        let a = DVec3::new(1000.25, 2000.5, -300.0);
        let b = DVec3::new(1010.75, 1995.0, -290.5);
        let before = o.to_render(b) - o.to_render(a);
        assert!(o.recentre(a));
        let after = o.to_render(b) - o.to_render(a);
        assert!((after - before).length() < 1e-4, "{before} vs {after}");
        assert!(o.to_render(a).length() < 1.0);
    }

    #[test]
    fn to_render_small_near_focus() {
        let mut o = FloatingOrigin::default();
        let focus = DVec3::new(2048.0, 4100.0, 2048.0);
        o.recentre(focus);
        let p = focus + DVec3::new(3.0, 0.0, 0.0);
        let r = o.to_render(p);
        assert!(r.abs().max_element() < 1000.0, "{r}");
        assert!((r - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-4, "{r}");
    }
}
