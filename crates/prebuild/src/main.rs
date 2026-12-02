mod downsample;
mod generate;
mod pipeline;

use clap::Parser;
use planet::PlanetConfig;
use std::path::PathBuf;

/// Builds the prebuilt planet data (all LOD levels) for a cube planet.
#[derive(Parser)]
struct Args {
    /// Planet side length in blocks (power of two, at least 32).
    #[arg(long)]
    size: u32,
    /// Terrain seed.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Output root; data goes to `<out>/planet/<size>/`.
    #[arg(long, default_value = "assets")]
    out: PathBuf,
}

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args = Args::parse();
    let cfg = PlanetConfig::new(args.size)?;
    let stats = pipeline::build(cfg, args.seed, &args.out)?;
    println!("{stats}");
    Ok(())
}
