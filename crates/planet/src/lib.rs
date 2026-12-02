//! Engine-independent planet data and math. Must not depend on Bevy.
pub mod cell;
pub mod config;

pub use cell::{Cell, Material};
pub use config::{CHUNK, ConfigError, PlanetConfig, REGION};
