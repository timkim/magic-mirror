# Magic Prism render farm

Spread an animation's frames across the PCs on your network, from the browser, the native app or the `prism` command.

## Magic Prism render farm (network rendering)

On your phone: with the Cloudflare Worker from [`cloud/`](../cloud/README.md), start the coordinator with `--cloud <worker address>` and open `<worker address>/farm` for progress, the latest frame and a notification when a render finishes.

Spread an animation's frames across every PC on your home network.

1. **On one PC (the coordinator):**
   ```bash
   npm run build      # so the coordinator can serve the app to other PCs
   npm run farm       # prints the address other PCs should use, e.g. http://192.168.1.20:8080
   ```
2. **On each PC that should help render**, either:
   - open that address in Chrome or Edge, expand **Magic Prism farm** in the right-hand column and tick **Join as worker** (keep the tab visible), or
   - run a worker with no browser: `npm run worker -- http://192.168.1.20:8080 --name office-pc`
   - or run the native worker: `prism http://192.168.1.20:8080` (see below)
3. **Send a job** from any copy of the app: open the scene, set it up (camera slot, HDR sky, settings), expand **Magic Prism farm**, choose frames, samples and scale, and press **Send to farm**.

Workers take one frame at a time, so faster PCs simply do more. A frame that isn't returned within 10 minutes (`--lease 600`) goes to another worker, and a headless worker renders each frame in a fresh process so a GPU crash only costs that frame. Finished frames land in `farm-output/<job>/<name>_0000.png`; when every frame is in, the coordinator makes an `.mp4` if `ffmpeg` is installed, and the panel shows a **video** link. The coordinator has no login, so only run it on a network you trust.

## Native Magic Prism worker (Rust)

`rust/` is `prism`, the native renderer and farm worker, built on [wgpu](https://wgpu.rs) (Vulkan, DirectX 12 or Metal). It runs the **same WGSL shaders** as the app (the shaders live in `rust/shaders/*.wgsl`; the web app imports the same files), so its frames match the browser and Node renderers pixel for pixel. Compared with the Node worker it keeps the GPU and the scene loaded between frames instead of reloading for every frame, needs no Node install, and is one file you can copy to each PC.

```bash
cd rust
cargo build --release          # → rust/target/release/prism (prism.exe on Windows)

# run a render farm (no Node needed; the native app can do this too)
./target/release/prism coordinator --port 8080 --out farm-output

# join a render farm
./target/release/prism http://192.168.1.20:8080 --name office-pc

# render locally with the app's settings (Magic Prism farm panel → Save settings)
./target/release/prism render city.vox out/city_####.png --settings city-settings.json --frames 0-29 --samples 256
```

`render` takes the same options as `npm run render`: `--frame N` or `--frames A-B`, `--samples N`, `--hdr sky.hdr` and `--set key=value`. Build it on each platform you want to run it on (or cross-compile); the shaders are embedded, so the binary needs nothing else.

**Every PC in a `prism` farm needs the same build.** A `prism` coordinator (or the app's **Start the farm**) only gives frames to workers whose renderer matches its own: each build has a version and a render fingerprint, shown at `GET /api/version`. The fingerprint is a hash of everything that can change a farm frame's pixels: the path tracer's shaders and the renderer's Rust code (light packing, settings maths, scene baking, .vox reading, materials, the worker itself; `rust/build.rs` lists which files count and why). So two builds that could render a frame differently differ even with the same version number, and any change to the renderer means rebuilding every PC. Changes that can't alter a frame (the coordinator, the command line, `prism inspect`, saving .vox files, the Model view's shader) leave it as it is, and a Windows and a Linux checkout of the same commit get the same fingerprint. A `prism` worker checks it before rendering: it logs `in sync with the controller (prism X)`, or names both builds and waits, checking every 30 seconds, until the same build runs on both sides (`--once` stops with an error instead). Workers on another build, and workers that don't say their version (older `prism` builds, the Node worker and the web app's **Join as worker**), stay idle and are listed as such in the app's farm panel and in `/api/status`; the coordinator logs each one once. To mix them in deliberately, start the coordinator with `prism coordinator --allow-unversioned`. A new worker joining an older coordinator (one without the check) says so and works as before.

[Back to the README](../README.md)
