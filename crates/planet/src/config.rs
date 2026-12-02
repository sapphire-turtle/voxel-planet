use glam::DVec3;

/// Cells per chunk axis.
pub const CHUNK: u32 = 32;
/// Chunks per region axis.
pub const REGION: u32 = 8;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ConfigError {
    /// Size must be a power of two and at least `CHUNK`.
    BadSize(u32),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::BadSize(s) => {
                write!(f, "planet size {s} must be a power of two >= {CHUNK}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct PlanetConfig {
    pub size: u32,
}

impl PlanetConfig {
    pub fn new(size: u32) -> Result<Self, ConfigError> {
        if size >= CHUNK && size.is_power_of_two() {
            Ok(Self { size })
        } else {
            Err(ConfigError::BadSize(size))
        }
    }

    /// Level 0 = blocks; the top level is a single cell.
    pub fn levels(&self) -> u8 {
        self.size.trailing_zeros() as u8 + 1
    }

    pub fn cells_per_axis(&self, level: u8) -> u32 {
        self.size >> level
    }

    pub fn chunk_cells(&self, level: u8) -> u32 {
        CHUNK.min(self.cells_per_axis(level))
    }

    pub fn chunks_per_axis(&self, level: u8) -> u32 {
        self.cells_per_axis(level) / self.chunk_cells(level)
    }

    pub fn cell_size(&self, level: u8) -> u32 {
        1 << level
    }

    pub fn centre(&self) -> DVec3 {
        DVec3::splat(self.size as f64 / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_rejects_non_power_of_two() {
        assert!(PlanetConfig::new(500).is_err());
        assert!(PlanetConfig::new(16).is_err());
        assert!(PlanetConfig::new(32).is_ok());
    }

    #[test]
    fn config_level_math() {
        let c = PlanetConfig::new(512).unwrap();
        assert_eq!(c.levels(), 10);
        assert_eq!(c.chunks_per_axis(0), 16);
        assert_eq!(c.chunk_cells(9), 1);
        assert_eq!(c.chunks_per_axis(9), 1);
        assert_eq!(c.cell_size(3), 8);
        assert_eq!(c.centre(), glam::DVec3::splat(256.0));
        assert_eq!(PlanetConfig::new(4096).unwrap().levels(), 13);
    }
}
