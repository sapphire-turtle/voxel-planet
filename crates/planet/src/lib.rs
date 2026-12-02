//! Engine-independent planet data and math. Must not depend on Bevy.
pub mod cell;
pub mod chunk;
pub mod codec;
pub mod config;
pub mod face;

pub use cell::{Cell, Material};
pub use chunk::{ChunkData, ChunkKey, Region, RegionKey};
pub use codec::{CodecError, Manifest, RegionEntry, decode_region, encode_region, region_path};
pub use config::{CHUNK, ConfigError, PlanetConfig, REGION};
pub use face::{Face, face_of};
