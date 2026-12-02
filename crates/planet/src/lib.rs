//! Engine-independent planet data and math. Must not depend on Bevy.
pub mod cell;
pub mod config;
pub mod face;

pub use cell::{Cell, Material};
pub use config::{CHUNK, ConfigError, PlanetConfig, REGION};
pub use face::{Face, face_of};
