//! LOD chunk selection.
use crate::{CHUNK, ChunkKey, PlanetConfig};
use glam::DVec3;

pub const DEFAULT_LOD_FACTOR: f64 = 1.5;

/// True if the chunk's AABB touches the boundary shell of the cube, i.e. it is
/// not strictly inside `(0, size)` on all axes.
fn touches_surface(cfg: &PlanetConfig, key: ChunkKey) -> bool {
    let (min, max) = key.block_aabb(cfg);
    let size = cfg.size as f64;
    min.min_element() <= 0.0 || max.max_element() >= size
}

fn distance_to_aabb(p: DVec3, min: DVec3, max: DVec3) -> f64 {
    (p - p.clamp(min, max)).length()
}

/// Block extent a full `CHUNK`-cell chunk would have at `level`. Unlike the
/// real AABB this is not clamped to the planet, so each level above the
/// 32-cell one keeps doubling instead of all being `size` wide.
fn nominal_extent(level: u8) -> f64 {
    CHUNK as f64 * 2f64.powi(level as i32)
}

/// Selects the surface chunks to render around `camera`: starting from the top
/// chunk, a chunk above level 0 is refined while the camera's distance to its
/// (real) AABB is below `lod_factor` times its nominal extent
/// (`CHUNK * 2^level`). Measuring by the nominal extent makes the coarse
/// levels near the top give way to the 32-cell level from a distance, rather
/// than collapsing to the single top cell. Chunks not touching the cube surface
/// are skipped (they never produce faces). The result has no duplicates or overlaps.
pub fn select_chunks(cfg: &PlanetConfig, camera: DVec3, lod_factor: f64) -> Vec<ChunkKey> {
    let mut out = Vec::new();
    let top = ChunkKey {
        level: cfg.levels() - 1,
        x: 0,
        y: 0,
        z: 0,
    };
    visit(cfg, camera, lod_factor, top, &mut out);
    out
}

fn visit(
    cfg: &PlanetConfig,
    camera: DVec3,
    lod_factor: f64,
    key: ChunkKey,
    out: &mut Vec<ChunkKey>,
) {
    if !touches_surface(cfg, key) {
        return;
    }
    let (min, max) = key.block_aabb(cfg);
    let extent = nominal_extent(key.level);
    if key.level > 0 && distance_to_aabb(camera, min, max) < lod_factor * extent {
        // At the top levels `children` repeats keys; keep each once.
        let mut kids = key.children(cfg).to_vec();
        kids.sort_by_key(|k| (k.x, k.y, k.z));
        kids.dedup();
        for k in kids {
            visit(cfg, camera, lod_factor, k, out);
        }
    } else {
        out.push(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains(cfg: &PlanetConfig, k: ChunkKey, p: DVec3) -> bool {
        let (min, max) = k.block_aabb(cfg);
        p.cmpge(min).all() && p.cmplt(max).all()
    }

    #[test]
    fn selection_covers_surface_without_overlap() {
        let cfg = PlanetConfig::new(512).unwrap();
        let sel = select_chunks(&cfg, DVec3::new(256.0, 600.0, 256.0), DEFAULT_LOD_FACTOR);
        let mut s: u64 = 12345;
        let mut rnd = |m: u32| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((s >> 33) as u32) % m
        };
        for _ in 0..2000 {
            let mut c = [rnd(512), rnd(512), rnd(512)];
            c[rnd(3) as usize] = if rnd(2) == 0 { 0 } else { 511 };
            let p = DVec3::new(c[0] as f64, c[1] as f64, c[2] as f64) + DVec3::splat(0.5);
            let n = sel.iter().filter(|k| contains(&cfg, **k, p)).count();
            assert_eq!(n, 1, "block {c:?} in {n} chunks");
        }
    }

    #[test]
    fn selection_near_is_level0() {
        let cfg = PlanetConfig::new(512).unwrap();
        let sel = select_chunks(&cfg, DVec3::new(256.0, 514.0, 256.0), DEFAULT_LOD_FACTOR);
        let p = DVec3::new(256.5, 511.5, 256.5);
        let k = sel.iter().find(|k| contains(&cfg, **k, p)).unwrap();
        assert_eq!(k.level, 0);
    }

    #[test]
    fn selection_far_is_coarse() {
        let cfg = PlanetConfig::new(512).unwrap();
        let sel = select_chunks(
            &cfg,
            DVec3::new(256.0, 256.0 + 3.0 * 512.0, 256.0),
            DEFAULT_LOD_FACTOR,
        );
        assert!(!sel.is_empty() && sel.len() <= 64, "{}", sel.len());
        assert!(sel.iter().all(|k| k.level >= cfg.levels() - 6));
    }

    #[test]
    fn overview_shows_32_cell_level() {
        let cfg = PlanetConfig::new(512).unwrap();
        let sel = select_chunks(
            &cfg,
            DVec3::new(256.0, 256.0 + 2.5 * 512.0, 256.0),
            DEFAULT_LOD_FACTOR,
        );
        assert_eq!(
            sel,
            vec![ChunkKey {
                level: 4,
                x: 0,
                y: 0,
                z: 0
            }]
        );
        assert_eq!(cfg.chunk_cells(4), 32);
    }

    #[test]
    fn selection_bounded() {
        let cfg = PlanetConfig::new(4096).unwrap();
        let sel = select_chunks(&cfg, DVec3::new(2048.0, 4098.0, 2048.0), DEFAULT_LOD_FACTOR);
        assert!(!sel.is_empty() && sel.len() < 4000, "{}", sel.len());
    }
}
