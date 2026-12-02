use crate::{Cell, PlanetConfig, REGION};
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Chunk coordinates at a level (chunk units, not cells).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct ChunkKey {
    pub level: u8,
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

/// Region coordinates at a level (`REGION`^3 chunks per region).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct RegionKey {
    pub level: u8,
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl ChunkKey {
    pub fn region(&self) -> RegionKey {
        RegionKey {
            level: self.level,
            x: self.x / REGION,
            y: self.y / REGION,
            z: self.z / REGION,
        }
    }

    /// The chunk one level coarser containing this one. `None` only if the
    /// level counter would overflow; the planet's top level is not known
    /// without a config, so callers must stop at `cfg.levels() - 1`.
    pub fn parent(&self) -> Option<ChunkKey> {
        Some(ChunkKey {
            level: self.level.checked_add(1)?,
            x: self.x / 2,
            y: self.y / 2,
            z: self.z / 2,
        })
    }

    /// The 8 octant children one level finer (`level` must be > 0), ordered
    /// x fastest, then y, then z.
    ///
    /// At the top levels the child level has fewer chunks per axis than twice
    /// the parent's (a parent with `chunk_cells < CHUNK` covers the same single
    /// chunk at half resolution). Each octant coordinate is then clamped to the
    /// last existing chunk, so duplicates may appear (with one chunk per axis
    /// at both levels, all 8 entries are the same key). `downsample` must
    /// handle that case.
    pub fn children(&self, cfg: &PlanetConfig) -> [ChunkKey; 8] {
        let level = self.level - 1;
        let max = cfg.chunks_per_axis(level) - 1;
        std::array::from_fn(|i| {
            let (dx, dy, dz) = (i as u32 & 1, (i as u32 >> 1) & 1, (i as u32 >> 2) & 1);
            ChunkKey {
                level,
                x: (self.x * 2 + dx).min(max),
                y: (self.y * 2 + dy).min(max),
                z: (self.z * 2 + dz).min(max),
            }
        })
    }

    /// World-space (block unit) bounds `(min, max)` of this chunk.
    pub fn block_aabb(&self, cfg: &PlanetConfig) -> (DVec3, DVec3) {
        let extent = ((cfg.chunk_cells(self.level) as u64) << self.level) as f64;
        let min = DVec3::new(self.x as f64, self.y as f64, self.z as f64) * extent;
        (min, min + DVec3::splat(extent))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChunkData {
    Uniform(Cell),
    /// `n^3` cells, index `x + n*(y + n*z)`.
    Dense(Box<[Cell]>),
}

impl ChunkData {
    /// Collapses all-equal (or empty) input to `Uniform`.
    pub fn from_cells(cells: Box<[Cell]>) -> ChunkData {
        match cells.first() {
            Some(&first) if cells.iter().all(|&c| c == first) => ChunkData::Uniform(first),
            None => ChunkData::Uniform(Cell(0)),
            _ => ChunkData::Dense(cells),
        }
    }

    pub fn get(&self, n: u32, x: u32, y: u32, z: u32) -> Cell {
        match self {
            ChunkData::Uniform(c) => *c,
            ChunkData::Dense(cells) => cells[(x + n * (y + n * z)) as usize],
        }
    }

    pub fn is_uniform(&self) -> bool {
        matches!(self, ChunkData::Uniform(_))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Region {
    pub key: RegionKey,
    pub chunks: Vec<(ChunkKey, ChunkData)>,
}
