use crate::{CHUNK, Cell, ChunkData, ChunkKey, Material, REGION, Region, RegionKey};
use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 4] = b"VPRG";
const VERSION: u16 = 1;
/// Upper bound on the decompressed payload, to reject corrupt size prefixes.
const MAX_PAYLOAD: usize = 64 << 20;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum CodecError {
    BadMagic,
    UnsupportedVersion(u16),
    Truncated,
    Decompress(String),
    /// Structurally invalid content (bad size, key outside region, ...).
    Invalid(&'static str),
    /// A cell with a material id that is not a known `Material`.
    UnknownMaterial(u8),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::BadMagic => write!(f, "bad region magic"),
            CodecError::UnsupportedVersion(v) => write!(f, "unsupported region version {v}"),
            CodecError::Truncated => write!(f, "truncated region data"),
            CodecError::Decompress(e) => write!(f, "decompression failed: {e}"),
            CodecError::Invalid(e) => write!(f, "invalid region data: {e}"),
            CodecError::UnknownMaterial(m) => write!(f, "unknown material id {m}"),
        }
    }
}

impl std::error::Error for CodecError {}

const TAG_UNIFORM: u8 = 0;
const TAG_DENSE: u8 = 1;

/// Layout (little-endian), after `VPRG` + u16 version, lz4 with size prefix:
/// region level u8, region x/y/z u32, chunk count u32, then per chunk:
/// local x/y/z u8, tag u8, then Uniform: cell u8 | Dense: side n u8, n^3 bytes.
/// The region's chunks all share its level, so level is stored once. A dense
/// chunk stores its own side so its length is validated without a config.
pub fn encode_region(region: &Region) -> Vec<u8> {
    let k = region.key;
    let mut p = vec![k.level];
    for v in [k.x, k.y, k.z, region.chunks.len() as u32] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    for (ck, data) in &region.chunks {
        debug_assert_eq!(ck.region(), k, "chunk outside its region");
        p.extend_from_slice(&[
            (ck.x % REGION) as u8,
            (ck.y % REGION) as u8,
            (ck.z % REGION) as u8,
        ]);
        match data {
            ChunkData::Uniform(c) => p.extend_from_slice(&[TAG_UNIFORM, c.0]),
            ChunkData::Dense(cells) => {
                let n = (cells.len() as f64).cbrt().round() as usize;
                debug_assert_eq!(n * n * n, cells.len(), "dense chunk length is not a cube");
                p.extend_from_slice(&[TAG_DENSE, n as u8]);
                p.extend(cells.iter().map(|c| c.0));
            }
        }
    }
    let mut out = Vec::with_capacity(6 + p.len() / 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&lz4_flex::compress_prepend_size(&p));
    out
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CodecError> {
        if self.0.len() < n {
            return Err(CodecError::Truncated);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

fn check_cell(b: u8) -> Result<Cell, CodecError> {
    match Material::from_u8(b & 0x7f) {
        Some(_) => Ok(Cell(b)),
        None => Err(CodecError::UnknownMaterial(b & 0x7f)),
    }
}

fn world_coord(region: u32, local: u32) -> Result<u32, CodecError> {
    region
        .checked_mul(REGION)
        .and_then(|v| v.checked_add(local))
        .ok_or(CodecError::Invalid("coordinate overflow"))
}

/// Never panics; corrupt or truncated input yields `Err`.
pub fn decode_region(bytes: &[u8]) -> Result<Region, CodecError> {
    if bytes.len() < 4 || &bytes[..4] != MAGIC {
        return Err(CodecError::BadMagic);
    }
    let version = u16::from_le_bytes(
        bytes
            .get(4..6)
            .ok_or(CodecError::Truncated)?
            .try_into()
            .unwrap(),
    );
    if version != VERSION {
        return Err(CodecError::UnsupportedVersion(version));
    }
    let body = &bytes[6..];
    let size_prefix = body.get(..4).ok_or(CodecError::Truncated)?;
    if u32::from_le_bytes(size_prefix.try_into().unwrap()) as usize > MAX_PAYLOAD {
        return Err(CodecError::Invalid("payload too large"));
    }
    let payload = lz4_flex::decompress_size_prepended(body)
        .map_err(|e| CodecError::Decompress(e.to_string()))?;
    let mut r = Reader(&payload);

    let key = RegionKey {
        level: r.u8()?,
        x: r.u32()?,
        y: r.u32()?,
        z: r.u32()?,
    };
    let count = r.u32()? as usize;
    if count > (REGION * REGION * REGION) as usize {
        return Err(CodecError::Invalid("too many chunks"));
    }
    let mut chunks = Vec::with_capacity(count);
    for _ in 0..count {
        let (lx, ly, lz) = (r.u8()? as u32, r.u8()? as u32, r.u8()? as u32);
        if lx >= REGION || ly >= REGION || lz >= REGION {
            return Err(CodecError::Invalid("chunk outside region"));
        }
        let ck = ChunkKey {
            level: key.level,
            x: world_coord(key.x, lx)?,
            y: world_coord(key.y, ly)?,
            z: world_coord(key.z, lz)?,
        };
        let data = match r.u8()? {
            TAG_UNIFORM => ChunkData::Uniform(check_cell(r.u8()?)?),
            TAG_DENSE => {
                let n = r.u8()? as usize;
                if n == 0 || n > CHUNK as usize || !n.is_power_of_two() {
                    return Err(CodecError::Invalid("bad chunk side"));
                }
                let raw = r.take(n * n * n)?;
                let cells = raw
                    .iter()
                    .map(|&b| check_cell(b))
                    .collect::<Result<Box<[Cell]>, _>>()?;
                ChunkData::Dense(cells)
            }
            _ => return Err(CodecError::Invalid("unknown chunk tag")),
        };
        chunks.push((ck, data));
    }
    if !r.0.is_empty() {
        return Err(CodecError::Invalid("trailing bytes"));
    }
    Ok(Region { key, chunks })
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RegionEntry {
    /// A `.vpr` file exists for this region.
    File,
    /// The whole region is one cell value; no file is written.
    Uniform(Cell),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub size: u32,
    pub seed: u64,
    pub levels: u8,
    pub regions: Vec<(RegionKey, RegionEntry)>,
}

impl Manifest {
    pub fn to_ron(&self) -> Result<String, ron::Error> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
    }

    pub fn from_ron(s: &str) -> Result<Manifest, ron::error::SpannedError> {
        ron::from_str(s)
    }
}

/// Relative path of a planet's manifest.
pub fn manifest_path(size: u32) -> String {
    format!("planet/{size}/manifest.ron")
}

/// Relative path of a region file.
pub fn region_path(size: u32, key: &RegionKey) -> String {
    format!(
        "planet/{size}/L{}/{}_{}_{}.vpr",
        key.level, key.x, key.y, key.z
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlanetConfig;

    fn ck(x: u32, y: u32, z: u32) -> ChunkKey {
        ChunkKey { level: 0, x, y, z }
    }
    fn rk() -> RegionKey {
        RegionKey {
            level: 0,
            x: 0,
            y: 0,
            z: 0,
        }
    }
    fn sample() -> Region {
        let mut dense: Vec<Cell> = (0..32 * 32 * 32).map(|i| Cell((i % 4) as u8)).collect();
        dense[5] = Cell::new(Material::Stone, true);
        Region {
            key: rk(),
            chunks: vec![
                (ck(0, 0, 0), ChunkData::Uniform(Cell(0))),
                (ck(1, 2, 3), ChunkData::Dense(dense.into())),
                (
                    ck(7, 7, 7),
                    ChunkData::Uniform(Cell::new(Material::Stone, false)),
                ),
            ],
        }
    }

    #[test]
    fn region_roundtrip() {
        let r = sample();
        assert_eq!(decode_region(&encode_region(&r)).unwrap(), r);
    }

    #[test]
    fn uniform_chunk_is_tiny() {
        let mut chunks = vec![];
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    chunks.push((ck(x, y, z), ChunkData::Uniform(Cell(1))));
                }
            }
        }
        let bytes = encode_region(&Region { key: rk(), chunks });
        assert!(bytes.len() < 4096, "{} bytes", bytes.len());
    }

    #[test]
    fn decode_rejects_bad_magic() {
        let mut b = encode_region(&sample());
        b[0] = b'X';
        assert_eq!(decode_region(&b), Err(CodecError::BadMagic));
        assert!(decode_region(&[]).is_err());
    }

    #[test]
    fn decode_rejects_truncated() {
        let b = encode_region(&sample());
        assert!(decode_region(&b[..b.len() / 2]).is_err());
        for n in 0..16 {
            assert!(decode_region(&b[..n]).is_err());
        }
    }

    /// Re-wrap a hand-built payload in a valid header.
    fn wrap(payload: &[u8]) -> Vec<u8> {
        let mut out = b"VPRG".to_vec();
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&lz4_flex::compress_prepend_size(payload));
        out
    }

    fn header(count: u32) -> Vec<u8> {
        let mut p = vec![0u8];
        for v in [0u32, 0, 0, count] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p
    }

    #[test]
    fn decode_rejects_unknown_material() {
        let mut p = header(1);
        p.extend_from_slice(&[0, 0, 0, TAG_UNIFORM, 0x45]);
        assert_eq!(
            decode_region(&wrap(&p)),
            Err(CodecError::UnknownMaterial(0x45))
        );

        let mut p = header(1);
        p.extend_from_slice(&[0, 0, 0, TAG_DENSE, 2]);
        p.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 9]);
        assert_eq!(
            decode_region(&wrap(&p)),
            Err(CodecError::UnknownMaterial(9))
        );
    }

    #[test]
    fn decode_rejects_bad_dense_size() {
        let mut p = header(1);
        p.extend_from_slice(&[0, 0, 0, TAG_DENSE, 3, 0, 0, 0]);
        assert!(decode_region(&wrap(&p)).is_err());
        let mut p = header(1);
        p.extend_from_slice(&[0, 0, 0, TAG_DENSE, 4, 0, 0, 0]); // too short for 4^3
        assert_eq!(decode_region(&wrap(&p)), Err(CodecError::Truncated));
    }

    #[test]
    fn decode_rejects_oversized_prefix() {
        let mut b = b"VPRG".to_vec();
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        b.extend_from_slice(&[1, 2, 3]);
        assert!(decode_region(&b).is_err());
    }

    #[test]
    fn manifest_ron_roundtrip() {
        let m = Manifest {
            size: 512,
            seed: 42,
            levels: 10,
            regions: vec![
                (rk(), RegionEntry::File),
                (
                    RegionKey {
                        level: 1,
                        x: 1,
                        y: 0,
                        z: 2,
                    },
                    RegionEntry::Uniform(Cell(1)),
                ),
            ],
        };
        assert_eq!(Manifest::from_ron(&m.to_ron().unwrap()).unwrap(), m);
    }

    #[test]
    fn from_cells_collapses_uniform() {
        let cells = vec![Cell(2); 64].into_boxed_slice();
        assert_eq!(ChunkData::from_cells(cells), ChunkData::Uniform(Cell(2)));
        let mut cells = vec![Cell(2); 64];
        cells[3] = Cell(1);
        assert!(!ChunkData::from_cells(cells.into()).is_uniform());
    }

    #[test]
    fn chunk_parent_child() {
        let cfg = PlanetConfig::new(512).unwrap();
        let k = ChunkKey {
            level: 0,
            x: 3,
            y: 5,
            z: 7,
        };
        let p = k.parent().unwrap();
        assert_eq!(
            p,
            ChunkKey {
                level: 1,
                x: 1,
                y: 2,
                z: 3
            }
        );
        assert!(p.children(&cfg).contains(&k));
    }

    #[test]
    fn children_clamp_at_top_levels() {
        let cfg = PlanetConfig::new(512).unwrap();
        // level 5 (16 cells, 1 chunk) -> level 4 (32 cells, 1 chunk)
        let k = ChunkKey {
            level: 5,
            x: 0,
            y: 0,
            z: 0,
        };
        assert!(k.children(&cfg).iter().all(|c| *c
            == ChunkKey {
                level: 4,
                x: 0,
                y: 0,
                z: 0
            }));
    }

    #[test]
    fn region_and_path() {
        assert_eq!(
            ck(9, 0, 17).region(),
            RegionKey {
                level: 0,
                x: 1,
                y: 0,
                z: 2
            }
        );
        assert_eq!(
            region_path(
                512,
                &RegionKey {
                    level: 2,
                    x: 1,
                    y: 2,
                    z: 3
                }
            ),
            "planet/512/L2/1_2_3.vpr"
        );
        assert_eq!(manifest_path(512), "planet/512/manifest.ron");
        let cfg = PlanetConfig::new(512).unwrap();
        let (a, b) = ck(1, 0, 0).block_aabb(&cfg);
        assert_eq!((a.x, b.x, b.y), (32.0, 64.0, 32.0));
    }
}
