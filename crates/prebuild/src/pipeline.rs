//! Level-by-level region build: generate level 0, then downsample each coarser level.

use crate::downsample::downsample;
use crate::generate::Generator;
use planet::{
    Cell, ChunkData, ChunkKey, Manifest, PlanetConfig, REGION, Region, RegionEntry, RegionKey,
    decode_region, encode_region, manifest_path, region_path,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone, Default)]
pub struct LevelStats {
    pub file_regions: u32,
    pub uniform_regions: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct BuildStats {
    pub levels: Vec<LevelStats>,
    pub bytes: u64,
    pub elapsed: Duration,
}

impl fmt::Display for BuildStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (l, s) in self.levels.iter().enumerate() {
            writeln!(
                f,
                "L{l}: {} files, {} uniform regions, {:.2} MB",
                s.file_regions,
                s.uniform_regions,
                s.bytes as f64 / 1e6
            )?;
        }
        write!(
            f,
            "total {:.2} MB in {:.1} s",
            self.bytes as f64 / 1e6,
            self.elapsed.as_secs_f64()
        )
    }
}

fn regions_per_axis(cfg: &PlanetConfig, level: u8) -> u32 {
    cfg.chunks_per_axis(level).div_ceil(REGION)
}

/// Chunks of `key` that exist (levels with few chunks only fill part of a region).
fn region_chunks(cfg: &PlanetConfig, key: RegionKey) -> Vec<ChunkKey> {
    let n = cfg.chunks_per_axis(key.level);
    let range = |r: u32| r * REGION..(r * REGION + REGION).min(n);
    let mut out = Vec::new();
    for z in range(key.z) {
        for y in range(key.y) {
            for x in range(key.x) {
                out.push(ChunkKey {
                    level: key.level,
                    x,
                    y,
                    z,
                });
            }
        }
    }
    out
}

/// Writes a region (or notes it as uniform) and returns its entry and bytes written.
fn store(
    cfg: &PlanetConfig,
    out_root: &Path,
    key: RegionKey,
    chunks: Vec<(ChunkKey, ChunkData)>,
) -> Result<(RegionEntry, u64)> {
    if let Some((_, ChunkData::Uniform(c))) = chunks.first() {
        let c = *c;
        if chunks.iter().all(|(_, d)| *d == ChunkData::Uniform(c)) {
            return Ok((RegionEntry::Uniform(c), 0));
        }
    }
    let bytes = encode_region(&Region { key, chunks });
    let path = out_root.join(region_path(cfg.size, &key));
    std::fs::create_dir_all(path.parent().expect("region path has a parent"))?;
    std::fs::write(&path, &bytes)?;
    Ok((RegionEntry::File, bytes.len() as u64))
}

/// Chunks of one already-built region, as read back for downsampling.
enum Loaded {
    Uniform(Cell),
    Chunks(HashMap<ChunkKey, ChunkData>),
}

fn load_region(
    cfg: &PlanetConfig,
    out_root: &Path,
    key: RegionKey,
    entry: RegionEntry,
) -> Result<Loaded> {
    Ok(match entry {
        RegionEntry::Uniform(c) => Loaded::Uniform(c),
        RegionEntry::File => {
            let bytes = std::fs::read(out_root.join(region_path(cfg.size, &key)))?;
            let region = decode_region(&bytes)?;
            Loaded::Chunks(region.chunks.into_iter().collect())
        }
    })
}

fn build_region(
    cfg: &PlanetConfig,
    generator: &Generator,
    out_root: &Path,
    key: RegionKey,
    prev: &HashMap<RegionKey, RegionEntry>,
) -> Result<(RegionEntry, u64)> {
    let keys = region_chunks(cfg, key);
    let chunks: Vec<(ChunkKey, ChunkData)> = if key.level == 0 {
        keys.into_iter().map(|k| (k, generator.chunk(k))).collect()
    } else {
        // Child chunks of this region live in at most 8 regions of the finer level.
        let mut loaded: HashMap<RegionKey, Loaded> = HashMap::new();
        for ck in &keys {
            for child in ck.children(cfg) {
                let rk = child.region();
                if let Entry::Vacant(e) = loaded.entry(rk) {
                    e.insert(load_region(cfg, out_root, rk, prev[&rk])?);
                }
            }
        }
        let fetch = |ck: ChunkKey| match &loaded[&ck.region()] {
            Loaded::Uniform(c) => ChunkData::Uniform(*c),
            Loaded::Chunks(m) => m[&ck].clone(),
        };
        keys.into_iter()
            .map(|k| (k, downsample(cfg, k, &fetch)))
            .collect()
    };
    store(cfg, out_root, key, chunks)
}

/// Builds every level of the planet under `out_root`, writing region files and the manifest.
pub fn build(cfg: PlanetConfig, seed: u64, out_root: &Path) -> Result<BuildStats> {
    let start = Instant::now();
    let generator = Generator::new(cfg, seed);
    let mut manifest = Manifest {
        size: cfg.size,
        seed,
        levels: cfg.levels(),
        regions: Vec::new(),
    };
    let mut stats = Vec::new();
    let mut prev: HashMap<RegionKey, RegionEntry> = HashMap::new();

    for level in 0..cfg.levels() {
        let n = regions_per_axis(&cfg, level);
        let keys: Vec<RegionKey> = (0..n)
            .flat_map(|z| {
                (0..n).flat_map(move |y| (0..n).map(move |x| RegionKey { level, x, y, z }))
            })
            .collect();
        let results: Vec<(RegionKey, RegionEntry, u64)> = keys
            .into_par_iter()
            .map(|key| {
                build_region(&cfg, &generator, out_root, key, &prev).map(|(e, b)| (key, e, b))
            })
            .collect::<Result<_>>()?;
        let mut ls = LevelStats::default();
        prev = HashMap::new();
        for (key, entry, bytes) in results {
            match entry {
                RegionEntry::File => ls.file_regions += 1,
                RegionEntry::Uniform(_) => ls.uniform_regions += 1,
            }
            ls.bytes += bytes;
            prev.insert(key, entry);
            manifest.regions.push((key, entry));
        }
        stats.push(ls);
    }

    let manifest_path = out_root.join(manifest_path(cfg.size));
    std::fs::create_dir_all(manifest_path.parent().expect("manifest has a parent"))?;
    std::fs::write(&manifest_path, manifest.to_ron()?)?;
    let bytes = stats.iter().map(|s| s.bytes).sum();
    Ok(BuildStats {
        levels: stats,
        bytes,
        elapsed: start.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_chunk(
        cfg: &PlanetConfig,
        root: &Path,
        manifest: &Manifest,
        key: ChunkKey,
    ) -> ChunkData {
        let rk = key.region();
        let (_, entry) = manifest
            .regions
            .iter()
            .find(|(k, _)| *k == rk)
            .expect("region in manifest");
        match load_region(cfg, root, rk, *entry).unwrap() {
            Loaded::Uniform(c) => ChunkData::Uniform(c),
            Loaded::Chunks(m) => m[&key].clone(),
        }
    }

    #[test]
    fn build_size_64_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = PlanetConfig::new(64).unwrap();
        build(cfg, 5, dir.path()).unwrap();

        let text = std::fs::read_to_string(dir.path().join(manifest_path(64))).unwrap();
        let manifest = Manifest::from_ron(&text).unwrap();
        assert_eq!(manifest.levels, 7);
        assert_eq!(manifest.size, 64);

        for (key, entry) in &manifest.regions {
            if *entry == RegionEntry::File {
                let bytes = std::fs::read(dir.path().join(region_path(64, key))).unwrap();
                assert_eq!(decode_region(&bytes).unwrap().key, *key);
            }
        }

        let top = read_chunk(
            &cfg,
            dir.path(),
            &manifest,
            ChunkKey {
                level: 6,
                x: 0,
                y: 0,
                z: 0,
            },
        );
        let ChunkData::Uniform(cell) = top else {
            panic!("top chunk not uniform")
        };
        assert!(cell.exposed());
        assert!(matches!(
            cell.material(),
            planet::Material::Grass | planet::Material::Water
        ));

        let parent = ChunkKey {
            level: 2,
            x: 0,
            y: 0,
            z: 0,
        };
        let on_disk = read_chunk(&cfg, dir.path(), &manifest, parent);
        let expected = downsample(&cfg, parent, &|k| {
            read_chunk(&cfg, dir.path(), &manifest, k)
        });
        assert_eq!(on_disk, expected);
    }
}
