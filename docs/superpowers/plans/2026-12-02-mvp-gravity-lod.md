# voxel-planet MVP (Gravity Switching + Prebuilt LOD) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A third-person Bevy prototype, native and WASM, on a cube planet. Walking over an edge switches gravity. Flying up shows the whole planet through prebuilt, recursively downsampled voxel LODs.

**Architecture:** Three crates in a Cargo workspace.
- `planet` is pure Rust and Bevy-free, so it compiles for native and wasm32. It holds the shared model: config, coordinates, faces/gravity, cells, chunk/region format, LOD selection and meshing.
- `prebuild` is a native CLI. It generates the level-0 terrain and downsamples it level by level into per-region files plus a RON manifest under `assets/planet/<size>/`.
- `client` is the Bevy app. It loads those files through Bevy's asset server (HTTP on the web), selects chunks by camera distance, meshes them under a per-frame budget, and runs a pure, unit-tested player physics module.

**Tech Stack:** Rust 1.98 (installed), Bevy 0.20.1 (current stable on crates.io as of 2026-12-02), `serde`, `ron`, `lz4_flex`, `noise`, `rayon` (prebuild only), `clap` (prebuild only), `glam` (used directly in `planet`, at the same version Bevy 0.20 uses), `trunk` for the WASM build.

**Spec:** `docs/superpowers/specs/2026-12-02-mvp-gravity-lod-design.md`

## Global Constraints

- Rust + Bevy, latest stable at start: **Bevy 0.20.1**. Where this plan names a Bevy API, use the 0.20 equivalent if it differs.
- `planet` must not depend on Bevy and must build for `wasm32-unknown-unknown`.
- WASM targets **Chrome and Firefox on Windows, WebGPU only**. No WebGL2 build. No compute shaders, so LOD selection and meshing stay on the CPU.
- Performance bar: **~60 fps in the browser on the author's PC at size 512**. A brief hitch on an LOD switch is acceptable. At size 4096 there is no fps bar; record the numbers.
- Default planet size **512**. Size is a setting, and it must be a power of two ≥ 32. **4096 must work** for prebuild, loading and the overview.
- Precomputed data: **per-region files plus a manifest, served statically**. Never one huge file. Generated data is not committed.
- Downsampling: decide solid vs air by majority, **ties → solid**. Solid material = majority over **exposed** children; if none are exposed, majority over all solid children. Material ties → lowest material id (deterministic).
- Surface: land (green, `Grass`) and sea (blue, `Water`) painted in noise blobs. Interior `Stone`. Flat, perfect cube occupying blocks `[0, size)³`.
- Face rule: the axis with the largest |component| of `pos - centre`, plus its sign. Gravity = −face normal. Gravity switches instantly; the up/camera orientation blends over **0.3 s**.
- Flight: **double-tap jump (window 0.3 s)** toggles it. No gravity while flying; "up" follows the current face.
- Max player distance from the planet centre: **3 × size**. The camera far plane must cover the whole planet from there.
- **Blocks not adjacent to air (or another transparent block) are neither rendered nor loaded.** Interior-only chunks are not selected (Task 7), all-uniform regions are not written or fetched (Task 6), and faces between solid cells are culled (Task 7). Interior cells inside a surface chunk travel only as part of that chunk's compressed data. (Author's instruction.)
- LOD popping accepted. **Holes are not**: an old chunk stays until its replacements are ready.
- 1 block = 1 world unit. World positions are `f64` (`DVec3`). Render transforms are `f32`, relative to a floating origin.
- `BOOTSTRAP.md` is never committed.

## Review Focus

1. **Fast flight / LOD changes leave holes.** Expect terrain always covered; an old chunk is retired only when its replacements are meshed. Tested in Task 9 (`retire_ready_*`).
2. **Tunnelling at high fall or flight speed.** Expect the player never to pass through the surface, even at max fly speed. Tested in Task 10 (`no_tunnelling_at_high_speed`).
3. **The corner where three faces meet, and exact face ties.** Expect a stable face choice and no falling into the void when walking diagonally over a vertex. Tested in Task 2 (`face_of_ties_are_stable`) and Task 10 (`walk_over_vertex_lands_on_a_face`).
4. **A missing or corrupt region file (404 on the web, truncated download).** Expect an error log and the chunk treated as not ready, never a panic. Tested in Task 3 (`decode_rejects_*`); the loader returns `Err` (Task 8).
5. **Large coordinates (size 4096, altitude 3 × size) and f32 jitter.** Expect rendering to stay stable; positions live in f64, and the render origin recentres. Tested in Task 11 (`recentre_*`).

---

## File Structure

```
Cargo.toml                         workspace (members: crates/*), shared [workspace.dependencies]
.gitignore                         /target, /dist, /assets/planet/
crates/planet/src/
  lib.rs                           re-exports
  config.rs                        PlanetConfig: size, chunk/region constants, level math
  cell.rs                          Material, Cell (material + exposed bit)
  face.rs                          Face, face_of, normals
  chunk.rs                         ChunkKey, ChunkData, RegionKey
  codec.rs                         Region encode/decode (lz4), Manifest (RON)
  lod.rs                           select_chunks
  mesh.rs                          mesh_chunk -> MeshData (plain Vecs)
crates/prebuild/src/
  main.rs                          CLI
  generate.rs                      surface noise, level-0 chunk generation
  downsample.rs                    downsample 8 children -> parent chunk
  pipeline.rs                      level-by-level region build + manifest
crates/client/src/
  main.rs                          App setup, plugins
  selection.rs                     PlanetSelection (size from --size / ?size=)
  assets.rs                        ManifestAsset, RegionAsset + loaders
  streaming.rs                     chunk set diff, region requests, mesh budget, retire_ready
  origin.rs                        FloatingOrigin
  player/physics.rs                PlayerState, step, SolidQuery, CubeSolid
  player/orient.rs                 rebase_heading, smooth_up, DoubleTap
  player/mod.rs                    Bevy systems: input, camera, visual
  debug.rs                         FPS / per-level counts / LOD tint
crates/client/index.html           trunk entry
crates/client/Trunk.toml
```

---

### Task 1: Workspace scaffold and `planet` config/cell types

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `crates/planet/Cargo.toml`, `crates/planet/src/{lib,config,cell}.rs`
- Test: inline `#[cfg(test)]` modules (this applies to every task)

**Interfaces:**
- Produces:
  - `pub const CHUNK: u32 = 32;` (cells per chunk axis) and `pub const REGION: u32 = 8;` (chunks per region axis).
  - `PlanetConfig { size: u32 }` with:
    - `new(size) -> Result<Self, ConfigError>`: power of two, ≥ 32.
    - `levels() -> u8`: `log2(size) + 1`, so 512 → 10. Level 0 = blocks; the top level = 1 cell.
    - `cells_per_axis(level) -> u32`: `size >> level`.
    - `chunk_cells(level) -> u32`: `min(CHUNK, cells_per_axis)`.
    - `chunks_per_axis(level) -> u32`.
    - `cell_size(level) -> u32`: `1 << level`.
    - `centre() -> DVec3`.
  - `#[repr(u8)] enum Material { Air = 0, Stone = 1, Grass = 2, Water = 3 }` with `is_solid()` and `color() -> [f32; 4]`. Grass is green, Water is blue, Stone is grey.
  - `#[derive(Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize)] struct Cell(u8)`. The low 7 bits hold the material and bit 7 is `exposed`. It has `Cell::new(Material, exposed: bool)`, `material()` and `exposed()`.

- [ ] **Step 1: Write failing tests**: `config_rejects_non_power_of_two` (`new(500)` and `new(16)` are `Err`); `config_level_math` (for 512: `levels()==10`, `chunks_per_axis(0)==16`, `chunk_cells(9)==1`, `chunks_per_axis(9)==1`; for 4096: `levels()==13`); `cell_roundtrip` (each material × exposed survives `new`/getters).
- [ ] **Step 2: Run `cargo test -p planet`.** Expected: compile failure / FAIL.
- [ ] **Step 3: Implement** the workspace (resolver 3, `[workspace.dependencies]` pinning `bevy = "0.20.1"`, `serde`, `ron`, `lz4_flex`, `glam` matching Bevy 0.20's version with the `serde` feature) and the types above. In `.gitignore`, ignore `/target`, `/dist` and `/assets/planet/`. Do not add `BOOTSTRAP.md`.
- [ ] **Step 4: Run `cargo test -p planet`.** Expected: PASS. Run `rustup target add wasm32-unknown-unknown && cargo build -p planet --target wasm32-unknown-unknown`. Expected: success.
- [ ] **Step 5: Commit** `feat(planet): workspace, config and cell types`.

### Task 2: Faces and gravity

**Files:** Create `crates/planet/src/face.rs`

**Interfaces:**
- Produces:
  - `#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] enum Face { PosX, NegX, PosY, NegY, PosZ, NegZ }`.
  - `Face::normal() -> DVec3` and `Face::gravity() -> DVec3` (equal to `-normal`).
  - `face_of(cfg: &PlanetConfig, pos: DVec3) -> Face`. Ties between equal |components| resolve by priority X > Y > Z.

- [ ] **Step 1: Write failing tests**:
  - `face_of_basic`: for size 512, `(256, 600, 256)` → PosY, `(-10, 256, 256)` → NegX, `(256, 256, 3000)` → PosZ.
  - `face_of_ties_are_stable`: on the exact edge `(512+5, 512+5, 256)` (relative x = y), the result is PosX. On the exact vertex, PosX.
  - `gravity_is_minus_normal`: holds for all six faces.
- [ ] **Step 2: Run `cargo test -p planet face`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(planet): face selection and gravity`.

### Task 3: Chunk storage, region codec and manifest

**Files:** Create `crates/planet/src/chunk.rs` and `crates/planet/src/codec.rs`. Add `lz4_flex` and `ron`.

**Interfaces:**
- Produces:
  - `ChunkKey { level: u8, x: u32, y: u32, z: u32 }` gives chunk coordinates at that level. It has:
    - `region() -> RegionKey`: chunk coordinates divided by `REGION`.
    - `parent() -> Option<ChunkKey>`.
    - `children(cfg) -> [ChunkKey; 8]`. At the top levels, where `chunk_cells < CHUNK`, a parent has fewer distinct children. Return the 8 octants clamped to existing chunks, and have `downsample` handle a 1-chunk parent: the parent covers the same chunk at half resolution. Document this in a doc comment.
    - `block_aabb(cfg) -> (DVec3, DVec3)`.
  - `RegionKey { level: u8, x: u32, y: u32, z: u32 }`.
  - `enum ChunkData { Uniform(Cell), Dense(Box<[Cell]>) }`. Dense length is `chunk_cells(level)³`, with index `x + n*(y + n*z)`. It has `get(n, x, y, z) -> Cell` and `is_uniform()`. A constructor `ChunkData::from_cells(Box<[Cell]>) -> ChunkData` collapses all-equal input to `Uniform`.
  - `Region { key: RegionKey, chunks: Vec<(ChunkKey, ChunkData)> }`.
  - `encode_region(&Region) -> Vec<u8>`: magic `b"VPRG"`, `u16` format version 1, then an lz4 (`compress_prepend_size`) payload of a simple little-endian layout. Postcard/bincode are also fine; pick one and keep it.
  - `decode_region(&[u8]) -> Result<Region, CodecError>`.
  - `Manifest { size: u32, seed: u64, levels: u8, regions: Vec<(RegionKey, RegionEntry)> }` with `enum RegionEntry { File, Uniform(Cell) }`. It is RON via serde.
  - `region_path(size, &RegionKey) -> String` = `"planet/{size}/L{level}/{x}_{y}_{z}.vpr"`. The manifest lives at `"planet/{size}/manifest.ron"`.

- [ ] **Step 1: Write failing tests**:
  - `region_roundtrip`: mixed uniform and dense chunks encode → decode equal.
  - `uniform_chunk_is_tiny`: encoding a region of 512 uniform chunks is < 4 KiB.
  - `decode_rejects_bad_magic`.
  - `decode_rejects_truncated`: cut an encoded region in half → `Err`, no panic.
  - `manifest_ron_roundtrip`.
  - `from_cells_collapses_uniform`.
  - `chunk_parent_child`: for size 512, `ChunkKey{level:0,x:3,y:5,z:7}.parent()` = `{1,1,2,3}`, and the key is among that parent's children.
- [ ] **Step 2: Run `cargo test -p planet chunk codec`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS. Run the wasm32 build. Expected: success.
- [ ] **Step 5: Commit** `feat(planet): chunk data and region/manifest codec`.

### Task 4: Level-0 terrain generation (prebuild)

**Files:** Create `crates/prebuild/Cargo.toml` and `crates/prebuild/src/{main,generate}.rs`. `main.rs` is a stub for now. Add the `noise` crate.

**Interfaces:**
- Consumes: `PlanetConfig`, `Cell`, `Material`, `ChunkKey`, `ChunkData`.
- Produces:
  - `struct Generator { cfg: PlanetConfig, seed: u64, .. }` with `new(cfg, seed)`.
  - `fn block_at(&self, p: IVec3) -> Material`. Outside `[0,size)³` it is Air. A cell on the outer layer is Grass or Water by surface noise. Otherwise it is Stone.
  - Surface noise: 3D noise (e.g. `noise::Fbm<Perlin>`) sampled at the block position scaled by `1/96`. Use 3D noise so the pattern is continuous across edges. Water if the value is < 0, else Grass.
  - `fn chunk(&self, key: ChunkKey) -> ChunkData` (level 0 only). It marks `exposed` when any of the 6 neighbours is Air. Fast path: a chunk whose block AABB is entirely inside `[1, size-1)³` returns `Uniform(Cell::new(Stone, false))` without per-voxel work.

- [ ] **Step 1: Write failing tests** (size 64, seed 1):
  - `interior_chunk_is_uniform_stone`: if size 64 has no interior chunk, use size 128 and key (0,1,1,1).
  - `outer_layer_is_exposed_surface`: every block with a coordinate of 0 or size−1 is exposed and Grass or Water; the block just inside is Stone and not exposed.
  - `deterministic_for_seed`: same seed → equal chunks; different seed → differs somewhere.
  - `surface_is_blobby`: over the +Y face of size 128, > 90 % of adjacent surface pairs share a material, and both materials occupy between 20 % and 80 %.
- [ ] **Step 2: Run `cargo test -p prebuild generate`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS. If the 20–80 % test fails, adjust the noise threshold or frequency, not the test.
- [ ] **Step 5: Commit** `feat(prebuild): level-0 cube terrain generator`.

### Task 5: Downsampling

**Files:** Create `crates/prebuild/src/downsample.rs`

**Interfaces:**
- Produces: `fn downsample(cfg: &PlanetConfig, parent: ChunkKey, children: &dyn Fn(ChunkKey) -> ChunkData) -> ChunkData`. Each parent cell combines its 2×2×2 child cells (fewer at clamped top levels) like this:
  1. Solid if `solid_count * 2 >= total`. A tie counts as solid.
  2. If solid, the material is the majority over solid children with `exposed`. If there are none, it is the majority over all solid children. A tie goes to the lowest material id.
  3. `exposed` = any child cell is exposed. If the result is air, use `Cell::new(Air, false)`.
  4. Fast path: if all 8 children are `Uniform` with the same cell, return that `Uniform`.

- [ ] **Step 1: Write failing tests** (cells built directly, no generator):
  - `exposed_surface_beats_interior_stone`: 2 exposed Grass + 6 unexposed Stone → Grass, exposed. This is the review concern from the spec.
  - `air_solid_tie_is_solid`.
  - `air_majority_is_air`.
  - `material_tie_lowest_id`: 1 exposed Grass + 1 exposed Water → Grass.
  - `uniform_children_fast_path`.
  - `full_pyramid_keeps_surface`: with the Task 4 generator, size 64, downsample every level to the top. The single top cell is exposed and Grass or Water, never Stone.
- [ ] **Step 2: Run `cargo test -p prebuild downsample`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(prebuild): majority downsampling with exposed-surface vote`.

### Task 6: Prebuild pipeline and CLI

**Files:** Create `crates/prebuild/src/pipeline.rs` and modify `crates/prebuild/src/main.rs`. Add `rayon` and `clap`.

**Interfaces:**
- Consumes: `Generator`, `downsample`, `encode_region`, `Manifest`, `region_path`.
- Produces:
  - `fn build(cfg: PlanetConfig, seed: u64, out_root: &Path) -> Result<BuildStats>`. `BuildStats` holds per-level region counts, bytes written and elapsed time.
  - CLI: `cargo run -p prebuild --release -- --size <N> --seed <u64> --out assets`. It writes `assets/planet/<N>/…` and prints `BuildStats`.
  - Algorithm: process one level at a time, regions in parallel (rayon). For level 0, generate each region's chunks. For level L+1, read back (from disk, or from the manifest's `Uniform` entry) the ≤ 8 level-L regions it covers, then downsample. An all-uniform region is not written; it becomes `RegionEntry::Uniform`. Memory must stay bounded per region; never hold a whole level.

- [ ] **Step 1: Write failing test** `build_size_64_end_to_end` in a temp dir (`tempfile` as a dev-dependency):
  - The manifest exists with `levels == 7`.
  - Every `File` entry's file exists and decodes.
  - The top-level chunk is one exposed Grass or Water cell.
  - A level-2 chunk read from disk equals `downsample` applied to level-1 chunks read from disk.
- [ ] **Step 2: Run `cargo test -p prebuild pipeline`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the test.** Expected: PASS. Then run `cargo run -p prebuild --release -- --size 512 --seed 1 --out assets` and `--size 4096`. Expected: both finish. Note the elapsed time and total MB from `BuildStats` in the commit message. If 4096 takes over ~15 min or uses over ~4 GB of RAM, stop and report back rather than redesign.
- [ ] **Step 5: Commit** `feat(prebuild): region pipeline and CLI` with the stats in the body.

### Task 7: LOD selection and meshing (`planet`)

**Files:** Create `crates/planet/src/lod.rs` and `crates/planet/src/mesh.rs`

**Interfaces:**
- Produces:
  - `fn select_chunks(cfg: &PlanetConfig, camera: DVec3, lod_factor: f64) -> Vec<ChunkKey>`. Start from the top chunk and recurse. Refine a chunk when it is above level 0 **and** `distance(camera, chunk AABB) < lod_factor * chunk_world_extent`. Only emit chunks whose AABB touches the cube surface (any face of `[0,size)³`). Interior chunks never produce faces in the MVP, so they are skipped. Default `lod_factor = 1.5` as `pub const DEFAULT_LOD_FACTOR`.
  - `struct MeshData { positions: Vec<[f32;3]>, normals: Vec<[f32;3]>, colors: Vec<[f32;4]>, indices: Vec<u32> }`. Positions are in blocks, relative to the chunk's block-space origin.
  - `fn mesh_chunk(cfg: &PlanetConfig, key: ChunkKey, data: &ChunkData) -> MeshData`. It does per-face culling within the chunk, with each quad scaled by `cell_size(level)`. A face on the chunk border is emitted only if the neighbouring cell lies **outside the planet cube**. This is an MVP simplification, exact for a flat cube; record it in a doc comment. Vertex colour = `material.color()`.

- [ ] **Step 1: Write failing tests**:
  - `selection_covers_surface_without_overlap`: size 512, camera at `(256, 600, 256)`. Sample 2 000 random surface blocks; each lies in exactly one selected chunk.
  - `selection_near_is_level0`: the chunk under the camera at altitude 2 is level 0.
  - `selection_far_is_coarse`: camera at distance 3 × size → every selected chunk has level ≥ levels − 4, and count ≤ 64.
  - `selection_bounded`: size 4096, camera 2 blocks above the +Y face centre → count < 4 000.
  - `mesh_top_surface_chunk`: size 64, a level-0 chunk at the +Y face (key `0,0,1,0`), Uniform Grass → exactly `32*32` quads facing +Y (4 096 vertices / 6 144 indices).
  - `mesh_interior_is_empty`.
  - `mesh_coarse_scales_quads`: a level-1 top-face chunk's quad edge length is 2.
- [ ] **Step 2: Run `cargo test -p planet lod mesh`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS. Run the wasm32 build. Expected: success.
- [ ] **Step 5: Commit** `feat(planet): LOD chunk selection and chunk meshing`.

### Task 8: Client app, asset loading and a static overview

**Files:** Create `crates/client/Cargo.toml` and `crates/client/src/{main,selection,assets,streaming}.rs`.

**Interfaces:**
- Consumes: `Manifest`, `decode_region`, `region_path`, `select_chunks`, `mesh_chunk`.
- Produces:
  - `#[derive(Resource)] PlanetSelection { cfg: PlanetConfig }`. Native: `--size <N>`. Web: the `?size=N` query (via `web-sys`). Default 512. An invalid value logs an error and uses 512.
  - `ManifestAsset(Manifest)` and `RegionAsset(Region)`, with `AssetLoader`s for the extensions `ron` (manifest, registered under a distinct extension such as `manifest.ron`) and `vpr`. Loader errors propagate as `Err`.
  - `#[derive(Resource)] ChunkSet`: a map `ChunkKey -> ChunkSlot { state: Requested | Ready(Entity) }`, plus held region handles.
  - Systems: `request_regions` (for wanted chunks, load the region handle, or synthesize from a `Uniform` manifest entry); `mesh_ready_chunks` (at most `MESH_BUDGET_PER_FRAME = 8` meshes per frame; spawn `Mesh3d` + `MeshMaterial3d` + `ChunkTag(ChunkKey)`).
  - For this task, a fixed `Camera3d` at `centre + (0, 2.5*size, 0)` looking at the centre, with a far plane of `size * 8.0`, plus a directional light. `wanted = select_chunks(cfg, camera_pos, DEFAULT_LOD_FACTOR)`, computed once.

- [ ] **Step 1: Write failing test** `region_loader_rejects_corrupt_bytes`: call the loader's decode helper on garbage → `Err`.
- [ ] **Step 2: Run `cargo test -p client`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run tests.** Expected: PASS. Then `cargo run -p client --release` (size 512 prebuilt). Expected: a green/blue cube seen from above, no errors in the log. Take a screenshot for the PR.
- [ ] **Step 5: Commit** `feat(client): load prebuilt regions and render static overview`.

### Task 9: Streaming LOD with hole-free retirement

**Files:** Modify `crates/client/src/streaming.rs`

**Interfaces:**
- Consumes: `ChunkSet`, `select_chunks`.
- Produces:
  - `fn retire_ready(shown: &[ChunkKey], wanted: &HashSet<ChunkKey>, ready: &HashSet<ChunkKey>) -> Vec<ChunkKey>`. It returns the shown-but-unwanted chunks whose overlapping wanted chunks (ancestor or descendants) are all ready. A chunk with no overlapping wanted chunk (it went out of the surface set) is retired immediately.
  - System `update_wanted`: re-run `select_chunks` when the camera has moved > 1 block since the last run, or every 0.25 s. Drop region handles no longer referenced by a wanted or shown chunk.

- [ ] **Step 1: Write failing tests**:
  - `retire_ready_waits_for_all_children`: a parent is shown; its 8 children are wanted, 7 ready → the parent is not retired; with 8 ready → retired.
  - `retire_ready_coarsening`: 8 children are shown and the parent is wanted but not ready → none retired; once the parent is ready → all 8 retired.
  - `retire_ready_unrelated_immediately`.
- [ ] **Step 2: Run `cargo test -p client streaming`.** Expected: FAIL.
- [ ] **Step 3: Implement** and wire the camera position into `update_wanted`. The camera is still the Task 8 one; make it temporarily movable with keys for manual checking.
- [ ] **Step 4: Run tests.** Expected: PASS. Manually move the camera from altitude `2.5*size` down to the surface. Expected: the LOD refines without visible holes.
- [ ] **Step 5: Commit** `feat(client): distance-based chunk streaming without holes`.

### Task 10: Player physics, orientation and double tap (pure)

**Files:** Create `crates/client/src/player/{physics,orient}.rs`

**Interfaces:**
- Produces:
  - `trait SolidQuery { fn solid(&self, block: IVec3) -> bool; }` and `struct CubeSolid { size: u32 }`. Solid iff inside `[0,size)³`. The MVP collides against the cube's geometry, not loaded chunk data; note this in a doc comment.
  - `struct PlayerState { pos: DVec3, vel: DVec3, face: Face, flying: bool, on_ground: bool }`. `pos` is the centre of the collider.
  - `struct MoveInput { wish: DVec3, jump: bool, ascend: bool, descend: bool }`. `wish` is a world-space direction tangent to the face; its length ≤ 1.
  - `fn step(s: &mut PlayerState, input: &MoveInput, dt: f64, world: &impl SolidQuery, cfg: &PlanetConfig)`. Constants:
    - `GRAVITY = 32.0`, `WALK_SPEED = 4.3`, `JUMP_SPEED = 9.0`.
    - `FLY_SPEED = 11.0 × max(1, altitude / 32)`, where altitude is the distance above the current face plane.
    - `HALF_EXTENT = 0.4`. This is a cube collider, so the face switch needs no box rotation.
    - Substeps so that no substep moves more than 0.25 block.
    - `face` = `face_of(pos)` each substep. Gravity = `face.gravity()` when not flying.
    - Clamp `|pos - centre| <= 3 × size`.
  - `fn rebase_heading(heading: DVec3, old_up: DVec3, new_up: DVec3) -> DVec3`: shortest-arc rotation.
  - `fn smooth_up(current: DVec3, target: DVec3, dt: f64) -> DVec3`: reaches the target within `UP_BLEND_SECS = 0.3`.
  - `struct DoubleTap { last: Option<f64> }` with `fn press(&mut self, now: f64) -> bool`, using `DOUBLE_TAP_SECS = 0.3`.

- [ ] **Step 1: Write failing tests** (size 64, `CubeSolid`):
  - `stands_on_top_face`: start 0.4 above `(32, 64, 32)`, step 2 s with no input → `on_ground`, y ≈ 64.4, face PosY.
  - `walk_off_edge_lands_on_side`: start on top near x = 60, `wish = +X`, step 5 s, rebasing `wish` with `rebase_heading` whenever the face changes → face PosX, `on_ground`, `pos.x ≈ 64.4`, `pos.y < 64`.
  - `walk_over_vertex_lands_on_a_face`: as above but with `wish = (+X+Z)/√2` near the `(64, 64, 64)` corner → `on_ground` on some face; the distance from the centre never exceeds `size`.
  - `no_tunnelling_at_high_speed`: flying at 3 × size altitude, toggle flight off, fall for 10 s → `on_ground`, and pos is outside the cube.
  - `fly_altitude_clamped`.
  - `rebase_heading_over_edge`: `(+X, up +Y → +X)` gives −Y.
  - `smooth_up_reaches_target_in_0_3s`.
  - `double_tap_window`: presses 0.2 s apart → true; 0.4 s apart → false.
- [ ] **Step 2: Run `cargo test -p client player`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(client): player physics with face-relative gravity`.

### Task 11: Player in the app, third-person camera, floating origin

**Files:** Create `crates/client/src/origin.rs` and `crates/client/src/player/mod.rs`. Modify `main.rs` and `streaming.rs`.

**Interfaces:**
- Consumes: Task 10 (`step`, `rebase_heading`, `smooth_up`, `DoubleTap`, `CubeSolid`) and Task 9 streaming (now fed by the player camera's world position instead of the temporary camera).
- Produces:
  - `#[derive(Resource)] FloatingOrigin { origin: DVec3 }` with `fn to_render(&self, world: DVec3) -> Vec3` and `fn recentre(&mut self, focus: DVec3) -> bool`. It snaps the origin to `focus` (rounded to whole blocks) when `|focus - origin| > RECENTRE_DIST = 512.0`, and returns whether it moved.
  - Chunk entities store their block-space origin as `ChunkOrigin(DVec3)`. A system rewrites every `Transform.translation` from it after a recentre.
  - Player entity:
    - A placeholder capsule (radius 0.3, height 1.8), visual bottom at collider bottom.
    - Rotated so its local +Y = the smoothed up.
    - Input: WASD relative to the camera heading projected on the face; Space jump; double-tap Space toggles flight; Space/Shift ascend/descend while flying.
    - Mouse orbits the camera (cursor grab on click).
  - Third-person camera: 6 blocks behind and 2 above along the smoothed up; the far plane is `size * 8.0`. When the face changes, the camera yaw heading is rebased with `rebase_heading`.
  - Spawn: 2 blocks above the +Y face centre.

- [ ] **Step 1: Write failing tests**:
  - `recentre_threshold`: moves only past 512.
  - `recentre_preserves_relative_positions`: two world points' render-space difference is unchanged across a recentre.
  - `to_render_small_near_focus`: at size 4096 with focus `(2048, 4100, 2048)`, a point 3 blocks away renders with |coords| < 1 000.
- [ ] **Step 2: Run `cargo test -p client origin`.** Expected: FAIL.
- [ ] **Step 3: Implement**, and remove the temporary Task 9 camera.
- [ ] **Step 4: Run tests.** Expected: PASS. Then `cargo run -p client --release`: walk to an edge and over it, then double-tap and fly to max altitude. Expected: gravity switches, orientation blends, terrain coarsens up to the whole planet, and no holes.
- [ ] **Step 5: Commit** `feat(client): third-person player, flight and floating origin`.

### Task 12: Debug overlay

**Files:** Create `crates/client/src/debug.rs`

**Interfaces:**
- Produces:
  - A text overlay showing FPS (Bevy `FrameTimeDiagnosticsPlugin`), current face, altitude, flying state, and chunk count per level.
  - Key `L` toggles LOD tint. Each level gets its own `StandardMaterial` handle (`LevelMaterials(Vec<Handle<StandardMaterial>>)`, which Task 8's spawn now uses). The tint multiplies `base_color` by a per-level hue; turning it off restores white.

- [ ] **Step 1: Write failing test** `level_tints_distinct`: `level_tint(l)` gives pairwise-distinct colours for levels 0..13.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run test.** Expected: PASS. Run manually, press `L` while climbing. Expected: bands of colour move outward.
- [ ] **Step 5: Commit** `feat(client): debug overlay and LOD tint`.

### Task 13: WASM build

**Files:** Create `crates/client/index.html` and `crates/client/Trunk.toml`, and modify `crates/client/Cargo.toml`. Add a `README.md` section "Build & run".

**Interfaces:**
- Produces:
  - Bevy features for wasm32 include `webgpu` (check the exact 0.20 feature name in Bevy's `Cargo.toml`). `getrandom`'s wasm backend is configured if a dependency needs it.
  - Trunk copies `assets/` (including the prebuilt `planet/`) into `dist/`.
  - `selection.rs` reads `?size=`.
  - README commands:
    - `cargo install trunk`
    - `rustup target add wasm32-unknown-unknown`
    - `cargo run -p prebuild --release -- --size 512 --seed 1 --out assets`
    - `cd crates/client && trunk serve --release`

- [ ] **Step 1: Build** with `cd crates/client && trunk build --release`. Expected: success.
- [ ] **Step 2: Serve and open** `http://127.0.0.1:8080/` in Chrome, then Firefox. Expected: the same behaviour as Task 11 with no console errors. Open `?size=4096` too.
- [ ] **Step 3: Check a missing region.** Temporarily delete one region file and reload. Expected: an error is logged, other terrain renders, and nothing panics. Restore the file afterwards.
- [ ] **Step 4: Commit** `feat(client): WASM build via trunk (WebGPU)`.

### Task 14: Acceptance run (with the author)

**Files:** Create `docs/superpowers/results/2026-12-mvp-acceptance.md`

- [ ] **Step 1: Run spec §8 criteria 1–4** natively and in Chrome and Firefox. Record fps at the surface, mid-altitude and max altitude for sizes 512 and 4096, the prebuild time and disk size for both, and any hitches.
- [ ] **Step 2: Have the author walk over an edge and fly to the overview.** Record their verdict on "natural" verbatim.
- [ ] **Step 3: Commit** `docs: MVP acceptance results`.
