# Magic Prism render farm

Spread an animation's frames across the PCs on your network, from the app or the `prism` command.

## In the app

1. **On one PC,** open the Render farm section and press **Start the farm**. It shows the address the other PCs should use, such as `http://192.168.1.20:8080`.
2. **On each PC that should help,** open Magic Mirror and turn on **Work for the farm**, or run `prism http://192.168.1.20:8080`.
3. **Send a job:** open the scene, set it up, choose frames and samples, and press **Send to farm**.

Workers take one frame at a time, so faster PCs simply do more. A frame that isn't returned within 10 minutes goes to another worker. Finished frames and the video (if `ffmpeg` is installed on the controller PC: `winget install ffmpeg`) go to Documents/Magic Mirror farm. The farm has no login, so only run it on a network you trust.

## The `prism` command


`rust/` is `prism`, the native renderer and farm worker, built on [wgpu](https://wgpu.rs) (Vulkan, DirectX 12 or Metal). It runs the **same WGSL shaders** as the app (`rust/shaders/*.wgsl`), so its frames match the app's pixel for pixel. It keeps the GPU and the scene loaded between frames and is one file you can copy to each PC.

```bash
cd rust
cargo build --release          # → rust/target/release/prism (prism.exe on Windows)

# run a render farm (the app can do this too)
./target/release/prism coordinator --port 8080 --out farm-output

# join a render farm
./target/release/prism http://192.168.1.20:8080 --name office-pc

# render locally with the app's settings (Magic Prism farm panel → Save settings)
./target/release/prism render city.vox out/city_####.png --settings city-settings.json --frames 0-29 --samples 256
```

`render` takes `--frame N` or `--frames A-B`, `--samples N`, `--hdr sky.hdr` and `--set key=value`. Build it on each platform you want to run it on (or cross-compile); the shaders are embedded, so the binary needs nothing else.

**Every PC in a `prism` farm needs the same build.** A `prism` coordinator (or the app's **Start the farm**) only gives frames to workers whose renderer matches its own: each build has a version and a render fingerprint, shown at `GET /api/version`. The fingerprint is a hash of everything that can change a farm frame's pixels: the path tracer's shaders and the renderer's Rust code (light packing, settings maths, scene baking, .vox reading, materials, the worker itself; `rust/build.rs` lists which files count and why). So two builds that could render a frame differently differ even with the same version number, and any change to the renderer means rebuilding every PC. Changes that can't alter a frame (the coordinator, the command line, `prism inspect`, saving .vox files, the Model view's shader) leave it as it is, and a Windows and a Linux checkout of the same commit get the same fingerprint. A `prism` worker checks it before rendering: it logs `in sync with the controller (prism X)`, or names both builds and waits, checking every 30 seconds, until the same build runs on both sides (`--once` stops with an error instead). Workers on another build, and workers that don't say their version (older `prism` builds, the Node worker and the web app's **Join as worker**), stay idle and are listed as such in the app's farm panel and in `/api/status`; the coordinator logs each one once. To mix them in deliberately, start the coordinator with `prism coordinator --allow-unversioned`. A new worker joining an older coordinator (one without the check) says so and works as before.

[Back to the README](../README.md)
