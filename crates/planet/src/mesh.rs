//! Chunk meshing.
use crate::{ChunkData, ChunkKey, PlanetConfig};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// Blocks, relative to the chunk's block-space origin.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Meshes one chunk with per-face culling.
///
/// Only solid cells with the exposed bit are visited: a cell without it has no
/// air neighbour, so it cannot contribute a face. The bit is sound at every
/// level (no interior air; a coarse cell is exposed iff any child is).
///
/// A face inside the chunk is emitted when the neighbouring cell is air. A face
/// on the chunk border is emitted only if the neighbouring cell lies outside
/// the planet cube. This is an MVP simplification, exact for a flat cube (the
/// only thing outside a surface chunk's border is either more solid or the
/// void), but it ignores air/solid boundaries between neighbouring chunks.
/// Quads are scaled by `cell_size(level)` and wound counter-clockwise seen
/// from outside.
pub fn mesh_chunk(cfg: &PlanetConfig, key: ChunkKey, data: &ChunkData) -> MeshData {
    let n = cfg.chunk_cells(key.level);
    let cs = cfg.cell_size(key.level) as i64;
    let (min, _) = key.block_aabb(cfg);
    let origin = [min.x as i64, min.y as i64, min.z as i64];
    let size = cfg.size as i64;
    let mut m = MeshData::default();
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let cell = data.get(n, x, y, z);
                let mat = cell.material();
                if !mat.is_solid() || !cell.exposed() {
                    continue;
                }
                let c = [x as i64, y as i64, z as i64];
                for axis in 0..3 {
                    for positive in [false, true] {
                        let s = if positive { 1 } else { -1 };
                        let nb = c[axis] + s;
                        let visible = if (0..n as i64).contains(&nb) {
                            let mut q = c;
                            q[axis] = nb;
                            !data
                                .get(n, q[0] as u32, q[1] as u32, q[2] as u32)
                                .material()
                                .is_solid()
                        } else {
                            let w = origin[axis] + nb * cs;
                            w < 0 || w >= size
                        };
                        if !visible {
                            continue;
                        }
                        // (u, v, axis) is cyclic, so u x v points along +axis:
                        // (0,0),(1,0),(1,1),(0,1) is CCW seen from +axis.
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut corners = [(0, 0), (1, 0), (1, 1), (0, 1)];
                        if !positive {
                            corners.reverse();
                        }
                        let base = m.positions.len() as u32;
                        let mut normal = [0.0f32; 3];
                        normal[axis] = s as f32;
                        for (cu, cv) in corners {
                            let mut p = [0i64; 3];
                            p[axis] = (c[axis] + positive as i64) * cs;
                            p[u] = (c[u] + cu) * cs;
                            p[v] = (c[v] + cv) * cs;
                            m.positions.push([p[0] as f32, p[1] as f32, p[2] as f32]);
                            m.normals.push(normal);
                            m.colors.push(mat.color());
                        }
                        m.indices
                            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
                    }
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cell, Material};

    fn uniform(m: Material) -> ChunkData {
        ChunkData::Uniform(Cell::new(m, false))
    }

    /// A uniform chunk of surface cells: every cell carries the exposed bit.
    fn uniform_exposed(m: Material) -> ChunkData {
        ChunkData::Uniform(Cell::new(m, true))
    }

    #[test]
    fn mesh_top_surface_chunk() {
        let cfg = PlanetConfig::new(128).unwrap();
        let key = ChunkKey {
            level: 0,
            x: 1,
            y: 3,
            z: 1,
        };
        let m = mesh_chunk(&cfg, key, &uniform_exposed(Material::Grass));
        assert_eq!(m.positions.len(), 32 * 32 * 4);
        assert_eq!(m.indices.len(), 32 * 32 * 6);
        assert!(m.normals.iter().all(|n| *n == [0.0, 1.0, 0.0]));
        // Winding: geometric normal of each triangle points +Y.
        for t in m.indices.chunks(3) {
            let p = |i: u32| glam::Vec3::from(m.positions[i as usize]);
            let nrm = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(nrm.y > 0.0);
        }
    }

    #[test]
    fn mesh_interior_is_empty() {
        let cfg = PlanetConfig::new(128).unwrap();
        let key = ChunkKey {
            level: 0,
            x: 1,
            y: 1,
            z: 1,
        };
        assert!(
            mesh_chunk(&cfg, key, &uniform(Material::Stone))
                .indices
                .is_empty()
        );
    }

    #[test]
    fn mesh_coarse_scales_quads() {
        let cfg = PlanetConfig::new(256).unwrap();
        // Level 1 chunks span 64 blocks; (1,3,1) touches only +Y.
        let key = ChunkKey {
            level: 1,
            x: 1,
            y: 3,
            z: 1,
        };
        let m = mesh_chunk(&cfg, key, &uniform_exposed(Material::Grass));
        assert_eq!(m.positions.len(), 32 * 32 * 4);
        let (a, b) = (m.positions[0], m.positions[1]);
        let edge = (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max);
        assert_eq!(edge, 2.0);
    }

    #[test]
    fn mesh_skips_unexposed_cells() {
        let cfg = PlanetConfig::new(128).unwrap();
        // A surface chunk (touches +Y) whose solid cells all lack the exposed bit.
        let key = ChunkKey {
            level: 0,
            x: 1,
            y: 3,
            z: 1,
        };
        assert!(
            mesh_chunk(&cfg, key, &uniform(Material::Grass))
                .indices
                .is_empty()
        );
    }
}
