//! Chunk streaming: request regions for wanted chunks, mesh them under a budget.
use crate::assets::{ManifestAsset, RegionAsset};
use crate::selection::PlanetSelection;
use bevy::asset::RenderAssetUsages;
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use planet::{
    Cell, ChunkData, ChunkKey, MeshData, PlanetConfig, RegionEntry, RegionKey, manifest_path,
    mesh_chunk, region_path,
};
use std::collections::HashMap;

/// Upper bound on chunks meshed per frame.
pub const MESH_BUDGET_PER_FRAME: usize = 8;

/// The chunk a rendered entity shows.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkTag(pub ChunkKey);

/// Block-space AABB min of the chunk (its mesh is relative to this point).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ChunkOrigin(pub DVec3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkState {
    /// Waiting for region data or a mesh budget slot.
    Requested,
    /// Meshed and spawned.
    Ready(Entity),
    /// Its data is missing or invalid; an error was logged. Never ready.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkSlot {
    pub state: ChunkState,
}

/// Where a region's chunk data comes from.
#[derive(Debug, Clone)]
pub enum RegionSource {
    /// A `.vpr` file, loading or loaded; the handle keeps it alive.
    File(Handle<RegionAsset>),
    /// The manifest says the whole region is this cell.
    Uniform(Cell),
    /// Not in the manifest, or the file failed to load; an error was logged.
    Failed,
}

#[derive(Resource, Default)]
pub struct ChunkSet {
    pub chunks: HashMap<ChunkKey, ChunkSlot>,
    pub regions: HashMap<RegionKey, RegionSource>,
}

/// The chunks to show, in the order they should be meshed.
#[derive(Resource, Default)]
pub struct WantedChunks(pub Vec<ChunkKey>);

/// The planet manifest handle and, once loaded, its region index.
#[derive(Resource)]
pub struct PlanetManifest {
    pub handle: Handle<ManifestAsset>,
    pub index: Option<HashMap<RegionKey, RegionEntry>>,
}

/// Shared vertex-coloured material for all chunks.
#[derive(Resource)]
pub struct ChunkMaterial(pub Handle<StandardMaterial>);

pub struct StreamingPlugin;

impl Plugin for StreamingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChunkSet>()
            .init_resource::<WantedChunks>()
            .add_systems(Startup, setup_streaming)
            .add_systems(
                Update,
                (index_manifest, request_regions, mesh_ready_chunks).chain(),
            );
    }
}

fn setup_streaming(
    mut commands: Commands,
    selection: Res<PlanetSelection>,
    server: Res<AssetServer>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let path = manifest_path(selection.cfg.size);
    info!("loading planet manifest {path}");
    commands.insert_resource(PlanetManifest {
        handle: server.load(path),
        index: None,
    });
    commands.insert_resource(ChunkMaterial(materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 1.0,
        ..default()
    })));
}

/// Builds the region index once the manifest is loaded, checking it matches the selection.
fn index_manifest(
    mut manifest: ResMut<PlanetManifest>,
    manifests: Res<Assets<ManifestAsset>>,
    selection: Res<PlanetSelection>,
    server: Res<AssetServer>,
    mut reported: Local<bool>,
) {
    if manifest.index.is_some() || *reported {
        return;
    }
    if let Some(ManifestAsset(m)) = manifests.get(&manifest.handle) {
        if m.size != selection.cfg.size || m.levels != selection.cfg.levels() {
            error!(
                "manifest is for size {} ({} levels), expected size {} ({} levels)",
                m.size,
                m.levels,
                selection.cfg.size,
                selection.cfg.levels()
            );
            *reported = true;
            return;
        }
        info!(
            "manifest loaded: size {}, {} regions",
            m.size,
            m.regions.len()
        );
        manifest.index = Some(m.regions.iter().copied().collect());
    } else if let bevy::asset::LoadState::Failed(e) = server.load_state(&manifest.handle) {
        error!("failed to load planet manifest: {e}");
        *reported = true;
    }
}

/// For each wanted chunk not yet tracked, marks it requested and starts
/// loading its region (or takes the region's uniform cell from the manifest).
pub fn request_regions(
    mut set: ResMut<ChunkSet>,
    wanted: Res<WantedChunks>,
    manifest: Res<PlanetManifest>,
    selection: Res<PlanetSelection>,
    server: Res<AssetServer>,
) {
    let Some(index) = &manifest.index else {
        return;
    };
    let size = selection.cfg.size;
    let set = &mut *set;
    for &key in &wanted.0 {
        if set.chunks.contains_key(&key) {
            continue;
        }
        set.chunks.insert(
            key,
            ChunkSlot {
                state: ChunkState::Requested,
            },
        );
        let rk = key.region();
        set.regions
            .entry(rk)
            .or_insert_with(|| match index.get(&rk) {
                Some(RegionEntry::File) => RegionSource::File(server.load(region_path(size, &rk))),
                Some(RegionEntry::Uniform(c)) => RegionSource::Uniform(*c),
                None => {
                    error!("region {rk:?} is not in the manifest");
                    RegionSource::Failed
                }
            });
    }
}

/// Checks that chunk data has the cell count the config expects at its level.
pub fn validate_chunk(cfg: &PlanetConfig, key: ChunkKey, data: &ChunkData) -> Result<(), String> {
    if let ChunkData::Dense(cells) = data {
        let n = cfg.chunk_cells(key.level) as usize;
        if cells.len() != n * n * n {
            return Err(format!(
                "chunk {key:?} has {} cells, expected {n}^3 = {}",
                cells.len(),
                n * n * n
            ));
        }
    }
    Ok(())
}

/// The chunk's data, `Ok(None)` if not loaded yet, `Err` if it can never load.
fn chunk_data(
    cfg: &PlanetConfig,
    key: ChunkKey,
    source: &mut RegionSource,
    regions: &Assets<RegionAsset>,
    server: &AssetServer,
) -> Result<Option<ChunkData>, String> {
    let data = match source {
        RegionSource::Failed => return Err(format!("region of chunk {key:?} is unavailable")),
        RegionSource::Uniform(c) => ChunkData::Uniform(*c),
        RegionSource::File(handle) => match regions.get(&*handle) {
            Some(RegionAsset(region)) => region
                .chunks
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, d)| d.clone())
                .ok_or_else(|| format!("chunk {key:?} is missing from its region file"))?,
            None => {
                if let bevy::asset::LoadState::Failed(e) = server.load_state(&*handle) {
                    error!("failed to load region {:?}: {e}", key.region());
                    *source = RegionSource::Failed;
                    return Err(format!("region of chunk {key:?} failed to load"));
                }
                return Ok(None);
            }
        },
    };
    validate_chunk(cfg, key, &data)?;
    Ok(Some(data))
}

pub fn chunk_mesh(data: MeshData) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
    .with_inserted_indices(Indices::U32(data.indices))
}

/// Meshes up to `MESH_BUDGET_PER_FRAME` requested chunks whose data is
/// available and spawns them. Bad data logs an error and the chunk is never ready.
#[allow(clippy::too_many_arguments)]
pub fn mesh_ready_chunks(
    mut commands: Commands,
    mut set: ResMut<ChunkSet>,
    wanted: Res<WantedChunks>,
    selection: Res<PlanetSelection>,
    regions: Res<Assets<RegionAsset>>,
    server: Res<AssetServer>,
    material: Res<ChunkMaterial>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let cfg = selection.cfg;
    let set = &mut *set;
    let mut budget = MESH_BUDGET_PER_FRAME;
    for &key in &wanted.0 {
        if budget == 0 {
            break;
        }
        let Some(slot) = set.chunks.get_mut(&key) else {
            continue;
        };
        if slot.state != ChunkState::Requested {
            continue;
        }
        let Some(source) = set.regions.get_mut(&key.region()) else {
            continue;
        };
        let data = match chunk_data(&cfg, key, source, &regions, &server) {
            Ok(Some(data)) => data,
            Ok(None) => continue,
            Err(e) => {
                error!("{e}");
                slot.state = ChunkState::Failed;
                continue;
            }
        };
        budget -= 1;
        let (min, _) = key.block_aabb(&cfg);
        let mesh = mesh_chunk(&cfg, key, &data);
        let mut entity = commands.spawn((
            ChunkTag(key),
            ChunkOrigin(min),
            Transform::from_translation(min.as_vec3()),
            Visibility::default(),
        ));
        if !mesh.indices.is_empty() {
            entity.insert((
                Mesh3d(meshes.add(chunk_mesh(mesh))),
                MeshMaterial3d(material.0.clone()),
            ));
        }
        slot.state = ChunkState::Ready(entity.id());
    }
    let meshed_now = budget < MESH_BUDGET_PER_FRAME;
    let waiting = |k: &ChunkKey| {
        set.chunks
            .get(k)
            .is_none_or(|s| s.state == ChunkState::Requested)
    };
    if meshed_now && !wanted.0.iter().any(waiting) {
        let ready = wanted
            .0
            .iter()
            .filter(|k| matches!(set.chunks[*k].state, ChunkState::Ready(_)));
        info!(
            "{} of {} wanted chunks meshed",
            ready.count(),
            wanted.0.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_chunk_checks_dense_side() {
        let cfg = PlanetConfig::new(512).unwrap();
        let k0 = ChunkKey {
            level: 0,
            x: 0,
            y: 0,
            z: 0,
        };
        let top = ChunkKey {
            level: 9,
            x: 0,
            y: 0,
            z: 0,
        };
        let dense = |n: usize| ChunkData::Dense(vec![Cell(1); n * n * n].into());
        assert!(validate_chunk(&cfg, k0, &dense(32)).is_ok());
        assert!(validate_chunk(&cfg, k0, &dense(16)).is_err());
        assert!(validate_chunk(&cfg, top, &dense(1)).is_ok());
        assert!(validate_chunk(&cfg, top, &dense(2)).is_err());
        assert!(validate_chunk(&cfg, k0, &ChunkData::Uniform(Cell(1))).is_ok());
    }
}
