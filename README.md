# voxel-planet

A voxel cube planet prototype in Rust and Bevy.

## Build & run

Install the tools once:

```sh
cargo install trunk
rustup target add wasm32-unknown-unknown
```

Generate the planet data (written to `assets/planet/512/`, not committed):

```sh
cargo run -p prebuild --release -- --size 512 --seed 1 --out assets
```

For the 4096 planet, generate it the same way with `--size 4096`
(written to `assets/planet/4096/`).

Run natively:

```sh
cargo run -p client --release -- --size 512
```

Run in the browser (WebGPU: current Chrome or Firefox):

```sh
cd crates/client && trunk serve --release
```

Then open <http://127.0.0.1:8080/>, or <http://127.0.0.1:8080/?size=4096> for
the 4096 planet. `trunk build --release` writes a static site to `dist/`,
including the planet data from `assets/`; it uses relative URLs, so it can be
hosted under any path. The web build uses the size-tuned `wasm-release` cargo
profile (LTO, one codegen unit, stripped), so a clean build takes a while
(about 20 minutes on a laptop).

A release build runs `wasm-opt`, which trunk downloads (binaryen, ~70 MB) on
first use. trunk gives that download 30 s; on a slow connection install
binaryen yourself and put its `wasm-opt` on `PATH`.

Controls: left click grabs the mouse (Escape releases it), WASD moves, Space
jumps, double-tap Space toggles flight (Space/Shift ascend/descend), L toggles
the LOD tint.
