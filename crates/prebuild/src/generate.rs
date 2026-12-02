//! Level-0 terrain generation for the cube planet.

use glam::IVec3;
use noise::{Fbm, NoiseFn, Perlin};
use planet::{CHUNK, Cell, ChunkData, ChunkKey, Material, PlanetConfig};

/// Noise wavelength as a fraction of the planet size (96 blocks at size 512).
const SURFACE_FEATURE_FRACTION: f64 = 0.1875;

/// Surface noise is sampled at `block position * surface_scale(size)`, so
/// continents keep the same shape relative to the planet at every size.
fn surface_scale(size: u32) -> f64 {
    1.0 / (f64::from(size) * SURFACE_FEATURE_FRACTION)
}

pub struct Generator {
    cfg: PlanetConfig,
    surface: Fbm<Perlin>,
    scale: f64,
}

/// The `noise` crate takes `u32` seeds: fold the high half into the low half (XOR).
fn fold_seed(seed: u64) -> u32 {
    (seed as u32) ^ ((seed >> 32) as u32)
}

impl Generator {
    pub fn new(cfg: PlanetConfig, seed: u64) -> Self {
        Self {
            cfg,
            surface: Fbm::<Perlin>::new(fold_seed(seed)),
            scale: surface_scale(cfg.size),
        }
    }

    fn size(&self) -> i32 {
        self.cfg.cells_per_axis(0) as i32
    }

    /// Material of the block at `p`; Air outside `[0,size)^3`.
    pub fn block_at(&self, p: IVec3) -> Material {
        let s = self.size();
        if p.min_element() < 0 || p.max_element() >= s {
            return Material::Air;
        }
        if p.min_element() != 0 && p.max_element() != s - 1 {
            return Material::Stone;
        }
        let q = p.as_dvec3() * self.scale;
        if self.surface.get([q.x, q.y, q.z]) < 0.0 {
            Material::Water
        } else {
            Material::Grass
        }
    }

    fn cell_at(&self, p: IVec3) -> Cell {
        let m = self.block_at(p);
        let exposed = m != Material::Air
            && [
                IVec3::X,
                IVec3::NEG_X,
                IVec3::Y,
                IVec3::NEG_Y,
                IVec3::Z,
                IVec3::NEG_Z,
            ]
            .iter()
            .any(|&d| self.block_at(p + d) == Material::Air);
        Cell::new(m, exposed)
    }

    /// Generates a level-0 chunk.
    pub fn chunk(&self, key: ChunkKey) -> ChunkData {
        assert_eq!(key.level, 0, "only level 0 is generated");
        let (min, max) = key.block_aabb(&self.cfg);
        let s = self.size() as f64;
        if min.min_element() >= 1.0 && max.max_element() <= s - 1.0 {
            return ChunkData::Uniform(Cell::new(Material::Stone, false));
        }
        let n = CHUNK as i32;
        let base = IVec3::new(key.x as i32, key.y as i32, key.z as i32) * n;
        let mut cells = Vec::with_capacity((n * n * n) as usize);
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    cells.push(self.cell_at(base + IVec3::new(x, y, z)));
                }
            }
        }
        ChunkData::from_cells(cells.into_boxed_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen_size(size: u32, seed: u64) -> Generator {
        Generator::new(PlanetConfig::new(size).unwrap(), seed)
    }

    #[test]
    fn interior_chunk_is_uniform_stone() {
        let g = gen_size(128, 1);
        let c = g.chunk(ChunkKey {
            level: 0,
            x: 1,
            y: 1,
            z: 1,
        });
        assert_eq!(c, ChunkData::Uniform(Cell::new(Material::Stone, false)));
    }

    #[test]
    fn outer_layer_is_exposed_surface() {
        let g = gen_size(64, 1);
        let s = 64;
        for a in 0..s {
            for b in 0..s {
                for axis in 0..3usize {
                    for v in [0, s - 1] {
                        let others: Vec<usize> = (0..3).filter(|&i| i != axis).collect();
                        let mut p = [0; 3];
                        p[others[0]] = a;
                        p[others[1]] = b;
                        p[axis] = v;
                        let p = IVec3::from_array(p);
                        let cell = g.cell_at(p);
                        assert!(cell.exposed(), "{p} not exposed");
                        assert!(matches!(cell.material(), Material::Grass | Material::Water));
                        let mut q = p;
                        q[axis] += if v == 0 { 1 } else { -1 };
                        // Only blocks away from other faces have all-interior neighbours.
                        if q.min_element() >= 1 && q.max_element() <= s - 2 {
                            assert_eq!(g.cell_at(q), Cell::new(Material::Stone, false), "{q}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn deterministic_for_seed() {
        let key = ChunkKey {
            level: 0,
            x: 0,
            y: 0,
            z: 0,
        };
        let a = gen_size(64, 7).chunk(key);
        assert_eq!(a, gen_size(64, 7).chunk(key));
        let differs = (0..4u64).any(|d| gen_size(64, 8 + d).chunk(key) != a);
        assert!(differs);
    }

    #[test]
    fn continents_scale_with_size() {
        // On the y = 0 face the noise input is (x, 0, z) * scale, so with a
        // size-relative scale block (8x, 0, 8z) at 1024 samples the same point
        // as block (x, 0, z) at 128: the map is the same, only finer.
        let (small, big) = (gen_size(128, 1), gen_size(1024, 1));
        for z in 0..128 {
            for x in 0..128 {
                let p = IVec3::new(x, 0, z);
                assert_eq!(
                    small.block_at(p),
                    big.block_at(p * IVec3::new(8, 1, 8)),
                    "{p}"
                );
            }
        }
        assert_eq!(surface_scale(512), 1.0 / 96.0);
    }

    #[test]
    fn surface_is_blobby() {
        let g = gen_size(128, 1);
        let s = 128;
        let m = |x: i32, z: i32| g.block_at(IVec3::new(x, s - 1, z));
        let (mut pairs, mut same, mut water) = (0u32, 0u32, 0u32);
        for x in 0..s {
            for z in 0..s {
                if m(x, z) == Material::Water {
                    water += 1;
                }
                if x + 1 < s {
                    pairs += 1;
                    same += (m(x, z) == m(x + 1, z)) as u32;
                }
                if z + 1 < s {
                    pairs += 1;
                    same += (m(x, z) == m(x, z + 1)) as u32;
                }
            }
        }
        assert!(same as f64 / pairs as f64 > 0.9);
        let frac = water as f64 / (s * s) as f64;
        assert!((0.2..=0.8).contains(&frac), "water fraction {frac}");
    }
}
