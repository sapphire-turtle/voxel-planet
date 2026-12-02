use glam::DVec3;

use crate::config::PlanetConfig;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum Face {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Face {
    pub fn normal(self) -> DVec3 {
        match self {
            Face::PosX => DVec3::X,
            Face::NegX => DVec3::NEG_X,
            Face::PosY => DVec3::Y,
            Face::NegY => DVec3::NEG_Y,
            Face::PosZ => DVec3::Z,
            Face::NegZ => DVec3::NEG_Z,
        }
    }

    pub fn gravity(self) -> DVec3 {
        -self.normal()
    }
}

/// Face whose axis dominates `pos` relative to the planet centre.
/// Ties between equal |components| resolve X > Y > Z.
pub fn face_of(cfg: &PlanetConfig, pos: DVec3) -> Face {
    let r = pos - cfg.centre();
    let (ax, ay, az) = (r.x.abs(), r.y.abs(), r.z.abs());
    if ax >= ay && ax >= az {
        if r.x >= 0.0 { Face::PosX } else { Face::NegX }
    } else if ay >= az {
        if r.y >= 0.0 { Face::PosY } else { Face::NegY }
    } else if r.z >= 0.0 {
        Face::PosZ
    } else {
        Face::NegZ
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_of_basic() {
        let cfg = PlanetConfig::new(512).unwrap();
        assert_eq!(face_of(&cfg, DVec3::new(256.0, 600.0, 256.0)), Face::PosY);
        assert_eq!(face_of(&cfg, DVec3::new(-10.0, 256.0, 256.0)), Face::NegX);
        assert_eq!(face_of(&cfg, DVec3::new(256.0, 256.0, 3000.0)), Face::PosZ);
    }

    #[test]
    fn face_of_ties_are_stable() {
        let cfg = PlanetConfig::new(512).unwrap();
        assert_eq!(face_of(&cfg, DVec3::new(517.0, 517.0, 256.0)), Face::PosX);
        assert_eq!(face_of(&cfg, DVec3::new(517.0, 517.0, 517.0)), Face::PosX);
    }

    #[test]
    fn gravity_is_minus_normal() {
        for f in [
            Face::PosX,
            Face::NegX,
            Face::PosY,
            Face::NegY,
            Face::PosZ,
            Face::NegZ,
        ] {
            assert_eq!(f.gravity(), -f.normal());
        }
    }
}
