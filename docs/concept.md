# voxel-planet: Concept

> Status: early, tentative concept. Concrete designs live in `docs/superpowers/specs/`, and this document will gradually be absorbed into them.

## Motivation

- Build a Minecraft-like voxel sandbox and go adventuring in it.
- Publish a game as an easter egg on my website.
- Give Safina (my AI agent) a chance to interact with people other than me.

## Requirements

- Only the voxel look is Minecraft-like. Much else will differ, as described below.
- World terrain editing and adventuring are completely separate modes. Partly because of the guest permissions described below, terrain editing and gameplay are kept apart.
- Client-server game. As with asteria and sapphire, the desktop and mobile builds bundle the server, so they can be played effectively offline against a local server.
- Guests can log in without authentication. This assumes a WASM client published as an easter egg on a web server. To avoid vandalism, guests get no world-editing rights, but some kind of gameplay is still available to them.
- As the name says, the world is a planet you can go all the way around. The base shape is a cube, and gravity points "down" relative to the face you are on. Crossing an edge of the cube changes the direction of gravity.
- Instead of fogging out terrain beyond a render limit as Minecraft does, lower voxel resolution as needed so the whole planet can be viewed from above.

## Planet

- The base shape is a cube.
- Each face has its own biome.
- Biome boundaries (roughly, the cube's edges) are ocean, so each face holds a continent of its biome.
- Biomes: temperate, tropical, polar, arid, ocean (no land), and one fantastical or cyber/unreal biome.
- Initial biome terrain is randomly generated. Since the cube's edges act as the horizon, should the formula be biased so face centres are higher?
- Biome and initial terrain generation have too many open questions; postpone them.
- WASM.

## MVP

- First, gravity direction and terrain resolution must be able to change dynamically. Validate this with a simple voxel space: a plain cube terrain plus some landmark features.

## Saving

In short: data like that handled by Skyrim's Creation Kit lives on the server and is edited with a dedicated editor. What is normally called save data (state after the game starts) is kept on the client and not handled by the server, so a server operations mistake can't wipe it.

### Kept on the server

- Terrain.
- Named entities (NPCs).
- Models of respawning entities, spawn conditions, etc.
- Source data is kept as plain text where possible (RON, TOML, etc.), so it can be backed up with git and deployed with rsync.
- As with terrain, data will be compiled ahead of time where needed so it is easy to distribute, including to WASM clients.

### Kept on the client

- Entity and terrain state.

## Game Mode (tentative name; the counterpart of editor mode)

Low implementation priority. The editor comes first.

- Terrain is fixed. Open world.
- Terrain cannot be destroyed. Instead, as in Skyrim, you can interact with ore veins, beehives, plants, etc. to get the matching materials. After interaction they change colour or shape to show they are inactive, and recover after a while.
- Resources are used for equipment, consumables, and vehicles.
- Vehicles cannot alter terrain, but they can be customised very freely. Ideally something like Zelda: Tears of the Kingdom, or a large Minecraft mod (whose name I forget).

## Editor Mode

- Like Minecraft's creative mode, you edit terrain while moving around inside it.
- Terrain should be authored as code, like OpenSCAD. Ideally this pipeline:
  1. Generate a random base terrain from noise etc.
  2. Scatter generic features such as caves, villages, flower fields, and canyons across the surface, also by formula.
  3. Place unique features such as large towns, and initial NPC positions, at fixed coordinates, overriding what is there.
- The reason: I am indecisive and lazy. Building terrain by hand as in Minecraft is tedious, and this way it is also easy to revise later.
- So that terrain changes do not cause bugs, entities in client save data are not restored to their exact saved coordinates on load. Instead they are placed into nearby enterable terrain.

## Named NPCs

- Each has a profile and a role, and converses in natural language through an LLM backend.
- Two broad kinds:
  - Residents of the game world. They share an LLM backend (assumed: OpenRouter's free router) and have per-character memory (stored on the client).
  - An agent that is not a resident, backed by ACP. As in the original motivation, this lets outside people interact with my AI agent, Safina. Conversation history is held by the ACP server side. In-world, it is something like an observer of the world.
- There should also be a way to persist unnamed entities, like Minecraft's name tags.
