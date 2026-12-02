//! Engine-independent planet data and math. Must not depend on Bevy.
pub mod cell;
pub mod chunk;
pub mod codec;
pub mod config;
pub mod face;
pub mod lod;
pub mod mesh;

pub use cell::{Cell, Material};
pub use chunk::{ChunkData, ChunkKey, Region, RegionKey};
pub use codec::{
    CodecError, Manifest, RegionEntry, decode_region, encode_region, manifest_path, region_path,
};
pub use config::{CHUNK, ConfigError, PlanetConfig, REGION};
pub use face::{Face, face_of};
pub use lod::{DEFAULT_LOD_FACTOR, select_chunks};
pub use mesh::{MeshData, mesh_chunk};
