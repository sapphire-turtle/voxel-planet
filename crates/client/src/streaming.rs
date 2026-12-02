//! Chunk streaming: request regions for wanted chunks, mesh them under a budget.
use crate::assets::{ManifestAsset, RegionAsset};
use crate::origin::{CameraWorldPos, FloatingOrigin};
use crate::selection::PlanetSelection;
use bevy::asset::RenderAssetUsages;
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use planet::{
    Cell, ChunkData, ChunkKey, DEFAULT_LOD_FACTOR, MeshData, PlanetConfig, RegionEntry, RegionKey,
    manifest_path, mesh_chunk, region_path, select_chunks,
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Wall-clock time per frame spent meshing chunks (at least one chunk is
/// always meshed so progress never stalls).
pub const MESH_BUDGET: Duration = Duration::from_millis(4);

/// True once `meshed` chunks have used up this frame's `MESH_BUDGET`.
pub fn mesh_budget_spent(meshed: usize, elapsed: Duration) -> bool {
    meshed > 0 && elapsed >= MESH_BUDGET
}

/// Camera movement (blocks) that triggers a re-selection.
pub const RESELECT_MOVE: f64 = 1.0;

/// Re-selection period (seconds) even when the camera is still.
pub const RESELECT_INTERVAL: f32 = 0.25;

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

/// One vertex-coloured material per LOD level (indexed by level), so the
/// debug overlay can tint each level separately.
#[derive(Resource)]
pub struct LevelMaterials(pub Vec<Handle<StandardMaterial>>);

pub struct StreamingPlugin;

impl Plugin for StreamingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChunkSet>()
            .init_resource::<WantedChunks>()
            .add_systems(Startup, setup_streaming)
            .add_systems(
                Update,
                (
                    update_wanted,
                    index_manifest,
                    request_regions,
                    mesh_ready_chunks,
                    retire_chunks,
                )
                    .chain(),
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
    commands.insert_resource(LevelMaterials(
        (0..selection.cfg.levels())
            .map(|_| {
                materials.add(StandardMaterial {
                    base_color: Color::WHITE,
                    perceptual_roughness: 1.0,
                    ..default()
                })
            })
            .collect(),
    ));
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

/// Why a chunk can never load.
#[derive(Debug)]
enum ChunkError {
    /// Its whole region is unavailable; that was logged once when it happened.
    RegionUnavailable,
    /// This chunk's data is bad; the caller logs the message.
    Bad(String),
}

/// The chunk's data, `Ok(None)` if not loaded yet, `Err` if it can never load.
fn chunk_data(
    cfg: &PlanetConfig,
    key: ChunkKey,
    source: &mut RegionSource,
    regions: &Assets<RegionAsset>,
    server: &AssetServer,
) -> Result<Option<ChunkData>, ChunkError> {
    let data = match source {
        RegionSource::Failed => return Err(ChunkError::RegionUnavailable),
        RegionSource::Uniform(c) => ChunkData::Uniform(*c),
        RegionSource::File(handle) => match regions.get(&*handle) {
            Some(region) => region.chunk(&key).cloned().ok_or_else(|| {
                ChunkError::Bad(format!("chunk {key:?} is missing from its region file"))
            })?,
            None => {
                if let bevy::asset::LoadState::Failed(e) = server.load_state(&*handle) {
                    error!("failed to load region {:?}: {e}", key.region());
                    *source = RegionSource::Failed;
                    return Err(ChunkError::RegionUnavailable);
                }
                return Ok(None);
            }
        },
    };
    validate_chunk(cfg, key, &data).map_err(ChunkError::Bad)?;
    Ok(Some(data))
}

/// Re-selects the wanted chunks (from the camera's f64 world position, not its
/// origin-relative render transform) when the camera has moved more than
/// `RESELECT_MOVE` blocks since the last selection, or every `RESELECT_INTERVAL`
/// seconds. The wanted list is ordered nearest-first so near chunks mesh first.
pub fn update_wanted(
    time: Res<Time>,
    selection: Res<PlanetSelection>,
    camera: Res<CameraWorldPos>,
    mut wanted: ResMut<WantedChunks>,
    mut last: Local<Option<(DVec3, f32)>>,
) {
    let cfg = selection.cfg;
    let pos = camera.0;
    let now = time.elapsed_secs();
    if let Some((last_pos, last_time)) = *last
        && pos.distance(last_pos) <= RESELECT_MOVE
        && now - last_time < RESELECT_INTERVAL
    {
        return;
    }
    *last = Some((pos, now));
    let eye = point_outside_cube(cfg.size as f64, pos);
    let mut keys = select_chunks(&cfg, eye, DEFAULT_LOD_FACTOR);
    let dist = |k: &ChunkKey| {
        let (min, max) = k.block_aabb(&cfg);
        (min + max)
            .mul_add(DVec3::splat(0.5), -eye)
            .length_squared()
    };
    keys.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    if keys != wanted.0 {
        wanted.0 = keys;
    }
}

/// Despawns shown chunks that are no longer needed (see `retire_ready`),
/// forgets requested/failed chunks that are no longer wanted, and drops
/// region handles nothing references any more.
pub fn retire_chunks(mut commands: Commands, mut set: ResMut<ChunkSet>, wanted: Res<WantedChunks>) {
    let set = &mut *set;
    let wanted_set: HashSet<ChunkKey> = wanted.0.iter().copied().collect();
    let before = set.chunks.len();
    // Not shown yet: nothing to keep once unwanted.
    set.chunks
        .retain(|k, s| wanted_set.contains(k) || matches!(s.state, ChunkState::Ready(_)));
    let mut changed = set.chunks.len() != before;

    let shown: Vec<ChunkKey> = set
        .chunks
        .iter()
        .filter(|(k, s)| matches!(s.state, ChunkState::Ready(_)) && !wanted_set.contains(*k))
        .map(|(k, _)| *k)
        .collect();
    if !shown.is_empty() {
        let ready: HashSet<ChunkKey> = set
            .chunks
            .iter()
            .filter(|(_, s)| matches!(s.state, ChunkState::Ready(_)))
            .map(|(k, _)| *k)
            .collect();
        for key in retire_ready(&shown, &wanted_set, &ready) {
            if let Some(ChunkSlot {
                state: ChunkState::Ready(entity),
            }) = set.chunks.remove(&key)
            {
                commands.entity(entity).despawn();
                changed = true;
            }
        }
    }
    if changed {
        let used: HashSet<RegionKey> = set.chunks.keys().map(|k| k.region()).collect();
        set.regions.retain(|rk, _| used.contains(rk));
    }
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

/// Meshes requested chunks, within `MESH_BUDGET` per frame, whose data is
/// available and spawns them. Bad data logs an error and the chunk is never ready.
#[allow(clippy::too_many_arguments)]
pub fn mesh_ready_chunks(
    mut commands: Commands,
    mut set: ResMut<ChunkSet>,
    wanted: Res<WantedChunks>,
    selection: Res<PlanetSelection>,
    regions: Res<Assets<RegionAsset>>,
    server: Res<AssetServer>,
    materials: Res<LevelMaterials>,
    origin: Res<FloatingOrigin>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let cfg = selection.cfg;
    let set = &mut *set;
    let started = Instant::now();
    let mut meshed = 0usize;
    for &key in &wanted.0 {
        if mesh_budget_spent(meshed, started.elapsed()) {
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
                if let ChunkError::Bad(msg) = e {
                    error!("{msg}");
                }
                slot.state = ChunkState::Failed;
                continue;
            }
        };
        meshed += 1;
        let (min, _) = key.block_aabb(&cfg);
        let mesh = mesh_chunk(&cfg, key, &data);
        let mut entity = commands.spawn((
            ChunkTag(key),
            ChunkOrigin(min),
            Transform::from_translation(origin.to_render(min)),
            Visibility::default(),
        ));
        if !mesh.indices.is_empty() {
            entity.insert((
                Mesh3d(meshes.add(chunk_mesh(mesh))),
                MeshMaterial3d(materials.0[usize::from(key.level)].clone()),
            ));
        }
        slot.state = ChunkState::Ready(entity.id());
    }
    let meshed_now = meshed > 0;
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

/// True if the two chunks cover overlapping blocks: equal, or one is an
/// ancestor of the other.
fn overlaps(a: ChunkKey, b: ChunkKey) -> bool {
    let (fine, coarse) = if a.level <= b.level { (a, b) } else { (b, a) };
    let d = u32::from(coarse.level - fine.level);
    fine.x >> d == coarse.x && fine.y >> d == coarse.y && fine.z >> d == coarse.z
}

/// The shown chunks that can be retired now without leaving a hole: those not
/// wanted whose overlapping wanted chunks (ancestor or descendants) are all
/// ready. A shown chunk with no overlapping wanted chunk (it left the surface
/// set) is retired immediately.
pub fn retire_ready(
    shown: &[ChunkKey],
    wanted: &HashSet<ChunkKey>,
    ready: &HashSet<ChunkKey>,
) -> Vec<ChunkKey> {
    shown
        .iter()
        .copied()
        .filter(|s| !wanted.contains(s))
        .filter(|&s| {
            wanted
                .iter()
                .filter(|&&w| overlaps(w, s))
                .all(|w| ready.contains(w))
        })
        .collect()
}

/// Moves a camera point out of the planet cube `[0, size)^3`, which
/// `select_chunks` cannot handle: inside, it goes 0.5 block beyond the nearest face.
pub fn point_outside_cube(size: f64, p: DVec3) -> DVec3 {
    let inside = p.cmpge(DVec3::ZERO).all() && p.cmplt(DVec3::splat(size)).all();
    if !inside {
        return p;
    }
    let mut best = (f64::INFINITY, 0usize, 0.0);
    for axis in 0..3 {
        for (dist, target) in [(p[axis], -0.5), (size - p[axis], size + 0.5)] {
            if dist < best.0 {
                best = (dist, axis, target);
            }
        }
    }
    let mut out = p;
    out[best.1] = best.2;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(level: u8, x: u32, y: u32, z: u32) -> ChunkKey {
        ChunkKey { level, x, y, z }
    }

    fn set(keys: &[ChunkKey]) -> HashSet<ChunkKey> {
        keys.iter().copied().collect()
    }

    #[test]
    fn mesh_budget_meshes_at_least_one_then_stops_on_time() {
        use std::time::Duration;
        // The first chunk is always meshed, however long the frame already took.
        assert!(!mesh_budget_spent(0, Duration::from_millis(100)));
        assert!(!mesh_budget_spent(
            5,
            MESH_BUDGET - Duration::from_micros(1)
        ));
        assert!(mesh_budget_spent(1, MESH_BUDGET));
    }

    #[test]
    fn retire_ready_waits_for_all_children() {
        let cfg = PlanetConfig::new(512).unwrap();
        let parent = key(3, 1, 0, 0);
        let kids = parent.children(&cfg);
        let wanted = set(&kids);
        let seven = set(&kids[..7]);
        assert!(retire_ready(&[parent], &wanted, &seven).is_empty());
        assert_eq!(retire_ready(&[parent], &wanted, &wanted), vec![parent]);
    }

    #[test]
    fn retire_ready_coarsening() {
        let cfg = PlanetConfig::new(512).unwrap();
        let parent = key(3, 1, 0, 0);
        let kids = parent.children(&cfg);
        let wanted = set(&[parent]);
        assert!(retire_ready(&kids, &wanted, &set(&[])).is_empty());
        let mut out = retire_ready(&kids, &wanted, &wanted);
        let mut expect = kids.to_vec();
        out.sort_by_key(|k| (k.x, k.y, k.z));
        expect.sort_by_key(|k| (k.x, k.y, k.z));
        assert_eq!(out, expect);
    }

    #[test]
    fn retire_ready_unrelated_immediately() {
        let far = key(0, 9, 0, 0);
        let wanted = set(&[key(3, 0, 0, 0)]);
        assert_eq!(retire_ready(&[far], &wanted, &set(&[])), vec![far]);
    }

    #[test]
    fn retire_ready_keeps_wanted_chunks() {
        let k = key(2, 0, 0, 0);
        let wanted = set(&[k]);
        assert!(retire_ready(&[k], &wanted, &wanted).is_empty());
    }

    #[test]
    fn point_outside_cube_pushes_out_nearest_face() {
        let size = 512.0;
        let out = DVec3::new(256.0, 700.0, 256.0);
        assert_eq!(point_outside_cube(size, out), out);
        let neg = DVec3::new(-1.0, 5.0, 5.0);
        assert_eq!(point_outside_cube(size, neg), neg);
        assert_eq!(
            point_outside_cube(size, DVec3::new(256.0, 500.0, 256.0)),
            DVec3::new(256.0, 512.5, 256.0)
        );
        assert_eq!(
            point_outside_cube(size, DVec3::new(3.0, 256.0, 200.0)),
            DVec3::new(-0.5, 256.0, 200.0)
        );
        assert_eq!(
            point_outside_cube(size, DVec3::new(256.0, 256.0, 0.0)),
            DVec3::new(256.0, 256.0, -0.5)
        );
    }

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
