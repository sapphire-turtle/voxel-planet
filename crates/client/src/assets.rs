//! Asset types and loaders for the prebuilt planet data.
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use planet::{ChunkData, ChunkKey, CodecError, Manifest, Region, decode_region};
use std::collections::HashMap;

#[derive(Asset, TypePath, Debug)]
pub struct ManifestAsset(pub Manifest);

#[derive(Asset, TypePath, Debug)]
pub struct RegionAsset {
    pub region: Region,
    by_key: HashMap<ChunkKey, usize>,
}

impl RegionAsset {
    /// Indexes the region's chunks so lookups are O(1).
    pub fn new(region: Region) -> Self {
        let by_key = region
            .chunks
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (*k, i))
            .collect();
        Self { region, by_key }
    }

    pub fn chunk(&self, key: &ChunkKey) -> Option<&ChunkData> {
        self.by_key.get(key).map(|&i| &self.region.chunks[i].1)
    }
}

#[derive(Debug)]
pub enum PlanetAssetError {
    Io(std::io::Error),
    Ron(ron::error::SpannedError),
    Codec(CodecError),
}

impl std::fmt::Display for PlanetAssetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanetAssetError::Io(e) => write!(f, "read failed: {e}"),
            PlanetAssetError::Ron(e) => write!(f, "invalid manifest: {e}"),
            PlanetAssetError::Codec(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PlanetAssetError {}

impl From<std::io::Error> for PlanetAssetError {
    fn from(e: std::io::Error) -> Self {
        PlanetAssetError::Io(e)
    }
}

/// Decodes a `.vpr` region file.
pub fn decode_region_asset(bytes: &[u8]) -> Result<RegionAsset, PlanetAssetError> {
    decode_region(bytes)
        .map(RegionAsset::new)
        .map_err(PlanetAssetError::Codec)
}

/// Decodes a `manifest.ron` file.
pub fn decode_manifest_asset(bytes: &[u8]) -> Result<ManifestAsset, PlanetAssetError> {
    ron::de::from_bytes(bytes)
        .map(ManifestAsset)
        .map_err(PlanetAssetError::Ron)
}

async fn read_all(reader: &mut dyn Reader) -> Result<Vec<u8>, PlanetAssetError> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await?;
    Ok(bytes)
}

#[derive(Default, TypePath)]
pub struct ManifestLoader;

impl AssetLoader for ManifestLoader {
    type Asset = ManifestAsset;
    type Settings = ();
    type Error = PlanetAssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<ManifestAsset, PlanetAssetError> {
        decode_manifest_asset(&read_all(reader).await?)
    }

    fn extensions(&self) -> &[&str] {
        &["manifest.ron"]
    }
}

#[derive(Default, TypePath)]
pub struct RegionLoader;

impl AssetLoader for RegionLoader {
    type Asset = RegionAsset;
    type Settings = ();
    type Error = PlanetAssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<RegionAsset, PlanetAssetError> {
        decode_region_asset(&read_all(reader).await?)
    }

    fn extensions(&self) -> &[&str] {
        &["vpr"]
    }
}

pub struct PlanetAssetsPlugin;

impl Plugin for PlanetAssetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<ManifestAsset>()
            .init_asset::<RegionAsset>()
            .init_asset_loader::<ManifestLoader>()
            .init_asset_loader::<RegionLoader>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use planet::{Cell, ChunkData, ChunkKey, RegionEntry, RegionKey, encode_region};

    #[test]
    fn region_loader_rejects_corrupt_bytes() {
        assert!(decode_region_asset(b"not a region file").is_err());
        assert!(decode_region_asset(&[]).is_err());
    }

    #[test]
    fn loaders_decode_valid_data() {
        let key = RegionKey {
            level: 0,
            x: 0,
            y: 0,
            z: 0,
        };
        let region = Region {
            key,
            chunks: vec![(
                ChunkKey {
                    level: 0,
                    x: 1,
                    y: 0,
                    z: 0,
                },
                ChunkData::Uniform(Cell(1)),
            )],
        };
        let decoded = decode_region_asset(&encode_region(&region)).unwrap();
        assert_eq!(decoded.region, region);
        assert_eq!(
            decoded.chunk(&region.chunks[0].0),
            Some(&region.chunks[0].1)
        );

        let manifest = Manifest {
            size: 64,
            seed: 1,
            levels: 7,
            regions: vec![(key, RegionEntry::File)],
        };
        let text = manifest.to_ron().unwrap();
        assert_eq!(decode_manifest_asset(text.as_bytes()).unwrap().0, manifest);
        assert!(decode_manifest_asset(b"(size: ").is_err());
    }
}
