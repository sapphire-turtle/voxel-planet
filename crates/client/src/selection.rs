//! Which planet to show: `--size <N>` natively, `?size=N` on the web.
use bevy::prelude::*;
use planet::PlanetConfig;

pub const DEFAULT_SIZE: u32 = 512;

#[derive(Resource, Debug, Clone, Copy)]
pub struct PlanetSelection {
    pub cfg: PlanetConfig,
}

impl PlanetSelection {
    /// Reads the size from the command line (native) or the page URL (web).
    /// Call after the log plugin is set up so an invalid value is reported.
    pub fn from_env() -> Self {
        Self {
            cfg: parse_size(size_arg().as_deref()),
        }
    }
}

/// Parses a requested size; a missing value gives the default, an invalid one
/// logs an error and gives the default.
pub fn parse_size(arg: Option<&str>) -> PlanetConfig {
    let default = || PlanetConfig::new(DEFAULT_SIZE).expect("default size is valid");
    let Some(arg) = arg else {
        return default();
    };
    match arg.trim().parse::<u32>().map(PlanetConfig::new) {
        Ok(Ok(cfg)) => cfg,
        Ok(Err(e)) => {
            error!("{e}; using size {DEFAULT_SIZE}");
            default()
        }
        Err(e) => {
            error!("invalid planet size {arg:?} ({e}); using size {DEFAULT_SIZE}");
            default()
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn size_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--size" {
            // `--size` without a value is reported as invalid, not ignored.
            return Some(args.next().unwrap_or_default());
        }
        if let Some(v) = a.strip_prefix("--size=") {
            return Some(v.to_string());
        }
    }
    None
}

#[cfg(target_arch = "wasm32")]
fn size_arg() -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    web_sys::UrlSearchParams::new_with_str(&search)
        .ok()?
        .get("size")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_defaults_and_rejects_invalid() {
        assert_eq!(parse_size(None).size, 512);
        assert_eq!(parse_size(Some("4096")).size, 4096);
        assert_eq!(parse_size(Some("500")).size, 512);
        assert_eq!(parse_size(Some("16")).size, 512);
        assert_eq!(parse_size(Some("abc")).size, 512);
        assert_eq!(parse_size(Some("")).size, 512);
    }
}
