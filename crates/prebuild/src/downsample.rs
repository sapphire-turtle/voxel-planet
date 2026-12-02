//! Majority downsampling of chunks to the next coarser level.

use planet::{Cell, ChunkData, ChunkKey, Material, PlanetConfig};

/// Combines one parent cell from its 2x2x2 child cells. `level` and `g` are the
/// parent cell's level and global cell coordinates.
fn combine(children: &[Cell; 8], level: u8, g: [u32; 3]) -> Cell {
    let solid: Vec<Cell> = children
        .iter()
        .copied()
        .filter(|c| c.material().is_solid())
        .collect();
    if solid.len() * 2 < children.len() {
        return Cell::new(Material::Air, false);
    }
    let exposed_any = children.iter().any(|c| c.exposed());
    let exposed_solid: Vec<Cell> = solid.iter().copied().filter(|c| c.exposed()).collect();
    let voters = if exposed_solid.is_empty() {
        &solid
    } else {
        &exposed_solid
    };
    let mut counts = [0u32; 4];
    for c in voters {
        counts[c.material() as usize] += 1;
    }
    let best_n = counts.iter().copied().max().unwrap_or(0);
    let tied: Vec<Material> = [Material::Stone, Material::Grass, Material::Water]
        .into_iter()
        .filter(|&m| counts[m as usize] == best_n)
        .collect();
    // A tie is broken by a hash of the parent cell's position, not by id order:
    // a fixed preference compounds level over level and erases the loser
    // (e.g. sea) from the coarse levels. The hash keeps the result deterministic.
    let best = tied[(cell_hash(level, g) % tied.len() as u64) as usize];
    Cell::new(best, exposed_any)
}

/// Deterministic, well-mixed hash of a cell position (splitmix64 finaliser).
fn cell_hash(level: u8, g: [u32; 3]) -> u64 {
    let mut h = u64::from(level);
    for v in g {
        h = (h ^ u64::from(v)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 32;
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

/// Index of `key` in `fetched`, calling `children` once per distinct chunk.
fn fetch(
    fetched: &mut Vec<(ChunkKey, ChunkData)>,
    children: &dyn Fn(ChunkKey) -> ChunkData,
    key: ChunkKey,
) -> usize {
    if let Some(i) = fetched.iter().position(|(k, _)| *k == key) {
        return i;
    }
    fetched.push((key, children(key)));
    fetched.len() - 1
}

/// Builds the chunk `parent` from the finer level's chunks, fetched via `children`.
/// Parent cell `p` combines child cells `2p + {0,1}^3` (global coordinates).
pub fn downsample(
    cfg: &PlanetConfig,
    parent: ChunkKey,
    children: &dyn Fn(ChunkKey) -> ChunkData,
) -> ChunkData {
    let child_level = parent.level - 1;
    let pn = cfg.chunk_cells(parent.level);
    let cn = cfg.chunk_cells(child_level);
    let mut fetched: Vec<(ChunkKey, ChunkData)> = Vec::new();

    // Fast path: every child chunk uniform with one shared cell.
    let span = (2 * pn / cn).max(1);
    let base = [
        2 * parent.x * pn / cn,
        2 * parent.y * pn / cn,
        2 * parent.z * pn / cn,
    ];
    let mut shared: Option<Cell> = None;
    let mut all_same = true;
    'scan: for dz in 0..span {
        for dy in 0..span {
            for dx in 0..span {
                let key = ChunkKey {
                    level: child_level,
                    x: base[0] + dx,
                    y: base[1] + dy,
                    z: base[2] + dz,
                };
                let i = fetch(&mut fetched, children, key);
                match (&fetched[i].1, shared) {
                    (ChunkData::Uniform(c), None) => shared = Some(*c),
                    (ChunkData::Uniform(c), Some(s)) if *c == s => {}
                    _ => {
                        all_same = false;
                        break 'scan;
                    }
                }
            }
        }
    }
    if let (true, Some(c)) = (all_same, shared) {
        // Eight identical children cannot tie, so the coordinates are irrelevant.
        return ChunkData::Uniform(combine(&[c; 8], parent.level, [0; 3]));
    }

    let mut cells = Vec::with_capacity((pn * pn * pn) as usize);
    for z in 0..pn {
        for y in 0..pn {
            for x in 0..pn {
                let g = [parent.x * pn + x, parent.y * pn + y, parent.z * pn + z];
                let mut kids = [Cell(0); 8];
                for (i, kid) in kids.iter_mut().enumerate() {
                    let i = i as u32;
                    let c = [
                        2 * g[0] + (i & 1),
                        2 * g[1] + (i >> 1 & 1),
                        2 * g[2] + (i >> 2 & 1),
                    ];
                    let key = ChunkKey {
                        level: child_level,
                        x: c[0] / cn,
                        y: c[1] / cn,
                        z: c[2] / cn,
                    };
                    let idx = fetch(&mut fetched, children, key);
                    *kid = fetched[idx].1.get(cn, c[0] % cn, c[1] % cn, c[2] % cn);
                }
                cells.push(combine(&kids, parent.level, g));
            }
        }
    }
    ChunkData::from_cells(cells.into_boxed_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::Generator;
    use std::collections::HashMap;

    const AIR: Cell = Cell(0);
    fn c(m: Material, e: bool) -> Cell {
        Cell::new(m, e)
    }

    /// Parent (level 1, chunk 0) cell (0,0,0) built from `kids`; returns that cell.
    fn one(kids: [Cell; 8]) -> Cell {
        let cfg = PlanetConfig::new(64).unwrap();
        let mut cells = vec![Cell::new(Material::Stone, false); 32 * 32 * 32];
        for (i, k) in kids.iter().enumerate() {
            let (x, y, z) = (i & 1, i >> 1 & 1, i >> 2 & 1);
            cells[x + 32 * (y + 32 * z)] = *k;
        }
        let child = ChunkData::from_cells(cells.into_boxed_slice());
        let parent = ChunkKey {
            level: 1,
            x: 0,
            y: 0,
            z: 0,
        };
        downsample(&cfg, parent, &|_| child.clone()).get(32, 0, 0, 0)
    }

    #[test]
    fn exposed_surface_beats_interior_stone() {
        let g = c(Material::Grass, true);
        let s = c(Material::Stone, false);
        assert_eq!(one([g, g, s, s, s, s, s, s]), g);
    }

    #[test]
    fn air_solid_tie_is_solid() {
        let s = c(Material::Stone, false);
        assert_eq!(one([s, s, s, s, AIR, AIR, AIR, AIR]), s);
    }

    #[test]
    fn air_majority_is_air() {
        let s = c(Material::Stone, true);
        assert_eq!(
            one([s, s, s, AIR, AIR, AIR, AIR, AIR]),
            Cell::new(Material::Air, false)
        );
    }

    #[test]
    fn material_tie_is_deterministic() {
        let g = c(Material::Grass, true);
        let w = c(Material::Water, true);
        let s = c(Material::Stone, false);
        let kids = [g, w, s, s, s, s, s, s];
        let first = one(kids);
        assert!(first == g || first == w, "{first:?}");
        assert_eq!(one(kids), first);
        assert_eq!(combine(&kids, 3, [5, 6, 7]), combine(&kids, 3, [5, 6, 7]));
    }

    #[test]
    fn material_ties_are_unbiased() {
        let g = c(Material::Grass, true);
        let w = c(Material::Water, true);
        let kids = [g, g, w, w, AIR, AIR, AIR, AIR];
        let (mut grass, mut total) = (0u32, 0u32);
        for level in 1..4u8 {
            for z in 0..16 {
                for x in 0..64 {
                    total += 1;
                    grass += (combine(&kids, level, [x, 31, z]) == g) as u32;
                }
            }
        }
        let share = grass as f64 / total as f64;
        assert!((0.4..=0.6).contains(&share), "grass share {share}");
    }

    #[test]
    fn uniform_children_fast_path() {
        let cfg = PlanetConfig::new(64).unwrap();
        let u = ChunkData::Uniform(c(Material::Stone, false));
        let parent = ChunkKey {
            level: 1,
            x: 0,
            y: 0,
            z: 0,
        };
        assert_eq!(downsample(&cfg, parent, &|_| u.clone()), u);
    }

    #[test]
    fn full_pyramid_keeps_surface() {
        let cfg = PlanetConfig::new(64).unwrap();
        let g = Generator::new(cfg, 3);
        let mut level: HashMap<ChunkKey, ChunkData> = HashMap::new();
        let n0 = cfg.chunks_per_axis(0);
        for z in 0..n0 {
            for y in 0..n0 {
                for x in 0..n0 {
                    let k = ChunkKey { level: 0, x, y, z };
                    level.insert(k, g.chunk(k));
                }
            }
        }
        for l in 1..cfg.levels() {
            let n = cfg.chunks_per_axis(l);
            let mut next = HashMap::new();
            for z in 0..n {
                for y in 0..n {
                    for x in 0..n {
                        let k = ChunkKey { level: l, x, y, z };
                        next.insert(k, downsample(&cfg, k, &|ck| level[&ck].clone()));
                    }
                }
            }
            level = next;
        }
        let top = level[&ChunkKey {
            level: cfg.levels() - 1,
            x: 0,
            y: 0,
            z: 0,
        }]
            .get(1, 0, 0, 0);
        assert!(top.exposed());
        assert!(
            matches!(top.material(), Material::Grass | Material::Water),
            "{top:?}"
        );
    }
}
