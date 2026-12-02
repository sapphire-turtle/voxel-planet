# voxel-planet MVP Design: Gravity Switching and Dynamic Resolution

Date: 2026-12-02

## 1. Purpose and Background

voxel-planet is a voxel sandbox game set on a cube-shaped planet you can walk all the way around. Its first release target is an easter-egg WASM client hosted on the author's website.

This MVP is a technical prototype. It checks whether the core concept behind the title "voxel planet" works. If either of the following fails, the project needs rethinking:

1. **Gravity switching**: when you walk over an edge of the cube, gravity naturally switches to point "down" relative to the next face.
2. **Planet overview**: as you fly upward, voxel resolution drops with distance, until the whole planet fits in view. This must stay light enough to run in a browser (WASM build).

The essence is to test an alternative to Minecraft's approach of hiding distant terrain in fog: render far terrain at lower resolution instead of not rendering it.

## 2. Goals

- Walk around a cube planet whose faces are 512 blocks on a side, in third person.
- Walk over an edge of the cube; gravity switches and you stand on the adjacent face.
- Fly freely, creative-mode style, and rise until the entire planet fits on screen.
- See terrain resolution drop step by step with distance. At the coarsest level the whole planet is a single voxel.
- All lower-resolution terrain is precomputed. The client only chooses which level to draw.
- The WASM build runs in Chrome and Firefox on a recent PC.

## 3. Non-Goals (not in this MVP)

- Biomes or noise-based terrain relief (the surface is flat).
- A resident game server, network sync, guest login.
- Saving and loading.
- Editor mode (terrain editing).
- NPCs, LLM integration, ACP integration.
- Game-mode features (resource gathering, vehicles, etc.).
- Reducing LOD "popping" (terrain visibly snapping when the level changes). **Accepted for now; validation comes first.**
- Phones or older PCs.
- Building out or optimizing for production size (faces as large as Cyberpunk 2077 or GTA maps). However, **the architecture must be able to handle large sizes** (see §5 and §6).

## 4. Anti-Goals (failures even if it technically works)

- Crossing an edge does not feel natural: the camera snaps 90 degrees, the player clips into terrain, or gets stuck and cannot cross.
- In the overview, distant terrain is missing or hidden in fog, so the whole planet cannot be seen.
- Lowering resolution destroys the rough land/sea boundaries so they can no longer be made out.
- The browser stutters during play, especially if client-side computation is the cause.

## 5. Decisions Made by the Author

| Topic | Decision |
|---|---|
| Language and engine | Rust + Bevy |
| Release validation | The MVP includes running the WASM build in a browser |
| Target environment | Chrome and Firefox on a recent PC |
| Low-resolution terrain | Precomputed (prebuilt). Keep client-side work to a minimum |
| Downsampling scheme | 1×1×1 blocks are the source of truth. Downsample recursively to 2×2×2, 4×4×4, 8×8×8, and so on, until the whole planet can be viewed |
| Choosing the block at coarse levels | Majority vote. However, the solid block type (colour) is decided by a majority vote over **only the blocks exposed on the surface** within the cell. Otherwise, in a solid planet, interior stone outvotes the surface and the land/sea pattern disappears (found in review; option chosen by the author) |
| Scalability | Already in the MVP, the architecture must handle large sizes (faces of thousands to tens of thousands of blocks) (chosen by the author) |
| Planet shape | A perfect cube with a flat surface |
| Surface blocks | At least two kinds: green for land and blue for sea, placed randomly |
| Planet size | One face is about the size of Minecraft's default render distance. Testing at an unreasonably large size is fine, with future growth in mind |
| Distant resolution | May drop aggressively with distance; it is fine if it ends up as one voxel |
| Camera | Third person |
| Flight | Free flight, as in creative mode |
| LOD popping | Accepted |
| Hidden blocks | Blocks not adjacent to a transparent block (e.g. air) are neither rendered nor loaded |

## 6. Decisions Made by the Designer (Claude)

The author has not confirmed these individually. Push back if any is wrong.

- **Bevy version**: the latest stable release at the start of implementation.
- **Rendering backend**: assume WebGPU. Keep LOD selection and mesh generation on the CPU, though, so that switching to WebGL2 remains possible (do not depend on compute shaders).
- **Target OS**: Chrome and Firefox on Windows, using WebGPU. No WebGL2 build in the MVP. The native build is also checked on Windows.
- **Performance bar**: about 60 fps in the browser on the author's development PC in normal play. A brief hitch at the moment the resolution changes is acceptable.
- **Planet size**: each face is 512 blocks on a side. Minecraft Java's default render distance of 12 chunks is about 384 blocks in diameter; 512 is that rounded up to a power of two. Going from 512 to 1 takes 9 halvings. Size is a constant or setting and can be changed.
- **Planet interior**: a solid cube (crust material is up to the builder, e.g. stone). Storing 512³ naively is about 134 million voxels. A region filled entirely with one block type (all stone underground, all air in the sky) is stored compactly as a "uniform region".
- **Downsampling procedure**: each coarse cell is decided in two steps.
  1. First decide solid or air. Surface cells often split evenly between air and solid, and a naive vote would make the surface vanish or bulge. On a tie, prefer solid.
  2. If solid, choose its type by majority vote over the blocks in the cell that are exposed (touching air). For cells with no exposed blocks (underground), vote over the interior. Tie-breaking between block types is up to the builder, as long as it is deterministic.
  - Whether each level is computed recursively from the level below or from the source each time is up to the builder. Either way, exposure information must carry through correctly between levels.
- **Surface colouring**: use noise to paint land and sea in coherent "blobs" like continents and lakes. Per-block randomness would make it impossible to tell whether boundaries survive at a distance.
- **Distribution of precomputed data**: not a resident server. Files computed at build time are served statically from a web server, in the same spirit as the original concept ("compile ahead of time for easy distribution"). The native build reads local files.
- **Preparing for large sizes** (concrete form of the author's "handle large sizes" choice):
  - Split the precomputed data into per-region files (per-face regions × LOD levels). The client fetches only what it needs from the static server. Do not design around loading one huge file whole.
  - Store terrain in a hierarchical, sparse structure (including uniform-region compression). Do not store the whole world as a flat array.
  - Plan for precision loss at distant coordinates. For example, keep world positions as integers (block plus chunk coordinates) and render relative to an origin near the camera (floating origin). The exact scheme is up to the builder.
  - Planet size is a setting. The default is 512. **Verify that precomputation, loading, and the overview still work with faces of at least 4096** (as a stress test).
- **Determining the current face**: take the vector from the planet centre to the player. The face is given by the axis with the largest absolute component and its sign. Gravity points opposite to that face's normal. This gives a unique answer even high above the planet or directly above an edge.
- **Crossing an edge**: gravity switches instantly at the boundary. The character's orientation and the camera rotate smoothly over a short time (about 0.3 s). The intended feel is "climb over a 90-degree cliff and stand on the next face". Tune it if it feels wrong in practice.
- **Toggling flight**: double-tap the jump key to turn flight on or off (as in Minecraft). Gravity does not apply while flying, but "up" still rotates to match the face you are over.
- **Character**: a placeholder shape (capsule, box, etc.) is fine.
- **Altitude limit**: the player can rise high enough for the whole planet to fit on screen with some margin. Camera pull-back distance matches.

## 7. Left to the Builder

- Chunk size and data structures (including how uniform regions are compressed).
- File format and directory layout of the precomputed data (splitting by region is already decided in §6).
- How to choose LOD (distance thresholds, whether to use projected screen size, etc.).
- Meshing technique (face culling, whether to use greedy meshing, etc.).
- How meshes and chunks connect near the edges.
- Physics and collision (hand-written or a crate).
- Crust material, and the noise type and parameters.
- WASM build tooling (trunk, wasm-bindgen-cli, etc.) and how to check it locally.
- How to measure performance (FPS display, debug overlays, etc.). There must be some way to see which LOD level is being drawn, though.

## 8. Acceptance Criteria

The concept is considered proven when all of the following hold:

1. In both the native build and the WASM build (Chrome, Firefox), the player can walk over an edge and stand on the next face, and the author finds it natural.
2. The player can fly continuously from the surface up to a height where the whole planet is visible, and resolution drops step by step along the way. Rough land/sea boundaries remain visible at coarse levels.
3. None of the above stutters in the browser (per the performance bar in §6).
4. With a planet size of 4096, precomputation, loading, and the overview still work. No frame-rate bar applies at this size; record the numbers for reference.
