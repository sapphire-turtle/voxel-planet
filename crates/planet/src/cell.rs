use serde::{Deserialize, Serialize};

#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Material {
    Air = 0,
    Stone = 1,
    Grass = 2,
    Water = 3,
}

impl Material {
    pub fn is_solid(self) -> bool {
        self != Material::Air
    }

    pub fn color(self) -> [f32; 4] {
        match self {
            Material::Air => [0.0, 0.0, 0.0, 0.0],
            Material::Stone => [0.5, 0.5, 0.5, 1.0],
            Material::Grass => [0.2, 0.7, 0.2, 1.0],
            Material::Water => [0.15, 0.35, 0.85, 1.0],
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Material::Air),
            1 => Some(Material::Stone),
            2 => Some(Material::Grass),
            3 => Some(Material::Water),
            _ => None,
        }
    }
}

const EXPOSED: u8 = 0x80;

/// Low 7 bits: material id. Bit 7: exposed (adjacent to air).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct Cell(pub u8);

impl Cell {
    pub fn new(material: Material, exposed: bool) -> Self {
        Cell(material as u8 | if exposed { EXPOSED } else { 0 })
    }

    pub fn material(self) -> Material {
        Material::from_u8(self.0 & !EXPOSED).unwrap_or(Material::Air)
    }

    pub fn exposed(self) -> bool {
        self.0 & EXPOSED != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_roundtrip() {
        for m in [
            Material::Air,
            Material::Stone,
            Material::Grass,
            Material::Water,
        ] {
            for e in [false, true] {
                let c = Cell::new(m, e);
                assert_eq!(c.material(), m);
                assert_eq!(c.exposed(), e);
            }
        }
    }
}
