# Magic Mirror

**Magic Mirror** is the web interface: a browser viewer and editor for MagicaVoxel `.vox` scenes, with nothing to install.
**Magic Prism** is the render technology underneath it: the WebGPU path tracer, the render farm (coordinator and workers) and the native `prism` worker.

Goals, in order:
1. **Match MagicaVoxel's look.**
2. **Be easy to extend.** New tools plug in as features without touching the core.
3. Stability, render speed, big scenes, animation and **networked rendering**: any PC on your network can help render an animation.

## Front end

Magic Mirror is built with **Svelte 5 + Vite**, styled with **Tailwind CSS 4** and **[shadcn-svelte](https://www.shadcn-svelte.com)** components (the `nova` preset), and starts in **dark mode** (the sun/moon button in the toolbar switches; the choice is remembered).

- `src/ui/`: the app shell (`App.svelte`), the render viewport, collapsible panels and the auto-built setting controls.
- `src/features/ui/`: each feature's components (toolbar buttons, scene panels, timeline, Magic Prism farm panel).
- `src/lib/components/ui/`: shadcn-svelte components, owned by this repo. Add more with `npx shadcn-svelte@latest add <name>`.

## Run it

```bash
npm install
npm run dev          # http://localhost:5173 (also reachable from other PCs on your network)
```

Use Chrome or Edge (WebGPU). Open a `.vox` (button or drag-and-drop), or pick one of the test scenes.

- **Orbit:** left-drag. **Pan:** right-drag or Shift-drag. **Zoom:** mouse wheel.
- **File camera** picks any camera slot stored in the .vox (perspective, orthographic or isometric).
- **HDR sky…** (or drop an `.hdr`) lights the scene with an equirectangular HDR image. If the scene was set up with one in MagicaVoxel, the status bar names the file it expects.
- **Timeline** (shown for animated scenes): play, step with `,` and `.`, Space to play or pause. **Export frames…** renders every frame to PNG; in Chrome or Edge it writes straight into a folder you pick.
- **Save PNG** saves the current render at the output resolution (preview scale applied).
- Set **Preview scale** to `1` for final-quality frames. The default output is 1080 × 1920 portrait.

What it renders (fog and media included): sun with soft shadows, uniform / atmosphere / HDR skies, ground plane with horizon fade, diffuse, metal, emissive, glass (refraction, tint, frosted) and blend materials (see-through + glossy coat), depth of field, orthographic cameras, bloom, ACES tone mapping and vignette. Render settings stored in the .vox (sun, sky, atmosphere, HDR, lens, film, bloom, ground, background, bounces, cameras) are read on open.

Other commands:

```bash
npm test                     # parser and scene-graph tests
npm run scenes               # regenerate test-scenes/*.vox
npm run render -- test-scenes/01-diffuse.vox out.png --samples 256 --set out.previewScale=1
npm run render -- city.vox frames/city_####.png --frames 0-29 --hdr sky.hdr --set cam.slot=2
npm run inspect -- city.vox              # print models, materials, render settings, cameras
npm run build                # static build in dist/
```

The same jobs without Node, from the native renderer (`cargo build --release` in `rust/` builds `rust/target/release/prism`):

```bash
prism render scene.vox out.png --samples 256 --set out.previewScale=1 --dump-settings settings.json
prism inspect city.vox                   # models, layers, materials, render settings, cameras, bounds
prism scenes test-scenes                 # regenerate the test and calibration scenes
python3 tools/match-score.py --check test-scenes/reference/baseline-scores.json   # score against MagicaVoxel
cargo test                               # in rust/; add -p magic-mirror for the app's tests
```

The WGSL shaders live in `rust/shaders/`; the web app imports the same files.

`npm run render` renders with no browser through Dawn (the `webgpu` npm package). The Node tools are bundled with esbuild and run with plain `node`, because Dawn's GPU threads don't get along with `tsx`.

## Model and Render views

The switch at the top of the viewport (or the backquote key, `` ` ``) picks what it shows, like MagicaVoxel's Model and Render tabs. Both use the same camera, so switching keeps the framing.

- **Model** (the default): a fast, non-path-traced view for editing. It fills the whole viewport (the same vertical view as the render, wider). Selecting and editing happen here. Palette colours with fixed face shading, soft corner shading, thin voxel edges and a ground grid (a stronger line every 16 voxels, counted from 0, 0) with the world's X axis in red and Y axis in green crossing at 0, 0 (they show with Grid). It's drawn in one pass and only when something changes, so editing and orbiting stay instant even in big scenes.
- **Render**: the path tracer, accumulating samples as before. Here the mouse only moves the camera: nothing can be selected or edited (picking a tool switches back to Model).

The **⋯** menu next to the switch holds display options, remembered between visits: **Shade outside the render frame** (Model view, off by default) and a **Ruler** for the Render view, with pixel rulers along the top and left edges in output pixels and the cursor's pixel position read out in the corner.

The path tracer only runs in the Render view, so the model view leaves the GPU idle. Things that need a real render still get one from the model view: the assistant's previews, animation export and farm frames hold the path tracer on while they work (`app.holdTrace()`). Switching back to Render keeps the samples already accumulated if nothing changed. **Save PNG** saves whichever view is showing, and `npm run render -- in.vox out.png --model` draws the model view without a browser.

## Editing voxels

Editing works like MagicaVoxel: a **world view** where you pick and arrange objects, and you open things up one level at a time down to a single model, whose voxels you then edit.

- **Click** an object to select it; inside a group, a click picks the whole group. **Drag** the selection to move it (Shift+drag: up and down). Hovering outlines what a click would pick; clicking empty space deselects, and dragging there orbits.
- **Double-click** a group to open it: the rest of the scene dims in the Model view, and clicks now pick what's inside. Keep double-clicking through nested groups until you reach a model.
- **Double-click a model** (or Tab, or pick a tool) to edit its voxels. Its outline turns dashed, everything else dims, and the breadcrumb at the bottom-left of the view says **Editing voxels**.
- **Esc** steps back out one level: stop editing, then close the group, then deselect. The breadcrumb (Scene › group › model) shows where you are; click any part of it to jump back there.

The palette is the column at the far left, and the tool column next to it (three buttons wide) holds the modes, brushes, mirroring and the current colour, with Layers underneath. A tool picked while nothing is being edited is remembered (outlined) for when you start. The Sun and Sky settings sit under the palette. The timeline is above the viewport and the camera in a rail below it (click its title to fold it away), laid out like MagicaVoxel's camera panel: Perspective, Orthographic and Isometric buttons, frame the scene or the selection, the file's camera slots 0-9 (click to load; Shift+click, or the bookmark button then a slot, stores the current view there, undoably, and it's saved in the .vox for MagicaVoxel too), auto frame, then icon fields for yaw, pitch, zoom, field of view, target, aperture and focus. Drag a field's icon left or right to change it (Shift: finer); its arrows and the arrow keys change the view as you hold them. Every column folds away towards its own edge (the left-hand columns to the left, the right-hand ones to the right) with the button in its header, leaving a slim strip you click to open again; the timeline folds up and the camera rail folds down. The layout is remembered. Right of the viewport is the assistant's column, then the panel column: Selection, Outliner, Scene, File render settings, the library, the remaining render settings and the farm.

The tools follow MagicaVoxel's model editor, keys included:

| Do this | How |
|---|---|
| Select, move objects (world view) | Click an object; drag it, or one of its red, green or blue axes (through its middle) to move along that axis, or the arrow keys and PageUp/PageDown (Shift: 10); R / Shift+R turn it |
| Open a group, edit a model | Double-click, Enter or Tab (or **Open** / **Edit voxels** in the Selection panel); Esc to step back out |
| Attach, Erase, Paint | **T**, **R**, **G** (A and E work too). Hold Shift to swap Attach and Erase for one stroke |
| Voxel brush (**V**) | Draw freely. Size with + / -; shapes Cube, Sphere, Square, Disc (flat on the face) and Surface (only the outside layer) |
| Face brush (**F**) | The whole face you click, by colour or everything connected; drag to pull it out (or push it in) several layers |
| Box brush (**B**) | Drag a rectangle on the face you start on |
| Line brush (**L**, **C**) | Drag a line (Straight, or Project to follow the surface), or a Square or Circle from its centre (C) |
| Pattern brush (**P**) | Stamp copied voxels: Ctrl+C in a model makes the pattern from the selection; + / -, 9, 0 turn it; own colours or the current one |
| Mirror, Axis | 1 2 3 (or X Y Z) mirror across the model's centre; Ctrl+1 2 3 repeat along the whole model |
| Select voxels | **N** box (through the model) or screen Rect, **M** region (connected volume, face, or colour). Shift adds, Shift+Alt removes; Ctrl+A all, Ctrl+I invert, Ctrl+D none |
| Move voxels | Ctrl+drag moves the selection (or everything) across the face's plane; Ctrl+Shift+drag moves it out along the face |
| Edit commands | **U** Full, **I** Fill, **Delete**; Flip, Turn (90°) and Loop X / Y / Z in the tool column. They work on the selection, or the whole model |
| Edit another model | Double-click it while editing |
| Camera | Right-drag (or drag empty space) orbits, middle-drag pans, wheel zooms, the same in both views. 4 frames the selection, 5 lines up with the nearest face |
| Turn, resize, rename, hide, change layer | The **Selection** panel. Resizing keeps voxels where they are in the world |
| Layers | The **Layers** panel: show or hide each of the 16 layers, rename them, bring hidden objects back |
| Find objects | The **Outliner**: the scene by layer (each layer in use with its name, object count, eye and lock; empty layers left out), opening into its objects; a group's triangle opens it. Click to select (selecting anywhere opens the layer and groups around it and scrolls to it), double-click to open a group or edit a model. An empty model keeps its outline in the world view even with Frame off |
| Reorder objects and layers | Drag rows up or down in the Outliner or by their names on the timeline: between rows to reorder, between another layer's rows (or onto its row) to move them there, between an open group's rows to put them in it or out between top-level rows to take them out (they keep their place in the world; refused for a group that moves over time). Drag a layer row between layers to reorder the layers (MagicaVoxel lists layers by number, so they are renumbered, names, eyes and locks with them). **Move up / Move down** (▲ ▼ in the Outliner and timeline headers, the right-click menu, Ctrl+[ / Ctrl+]) move the selected objects one place within their group or layer, or the current layer when no object is selected. Where objects overlap, the lower one in the list is drawn. The order is saved in the .vox |
| Copy, paste, duplicate, delete objects | Ctrl+C / Ctrl+V (pastes at the camera target, even into another file, keeping colours), Ctrl+D, Delete (world view) |
| Pick a colour from the scene | Alt+click |
| Undo / redo | Ctrl+Z / Ctrl+Shift+Z |
| Save | **Save .vox** (Ctrl+S): the file still opens in MagicaVoxel |

The **Palette** panel edits colours and materials (diffuse, metal, glass, emit, blend, media). **New** starts an empty scene, and **Add** in the Edit panel puts a new empty model at the camera target. Saving keeps everything Magic Mirror doesn't edit: an untouched file comes back byte for byte, and edited files are sent to the render farm automatically.

Every change goes through one undo history, and the same calls the tools use are there for scripts (and the coming assistant): `app.editor.setVoxels(modelId, [[x, y, z, colour], …])`, `setColor`, `setMaterial`, `addModel`, `moveObject`, `rotateObject`, `resizeModel`, `setObject`, `setLayer`, `duplicate`, `deleteObject`, `copy` and `paste`.

## Camera keyframes

The timeline animates the camera. Pick a frame, frame the shot (drag, pan, zoom, or the Camera panel), and press **Key camera** (K). Keys show as diamonds above the timeline; click one to jump to it, move the camera and press **Update key**, choose **Smooth** or **Linear** for the move to the next key, or delete it. **End** sets the timeline length for static scenes. Yaw isn't wrapped between keys, so yaw 0 at frame 0 and 360 at the last frame (Linear) is one full orbit, and distance and zoom change evenly.

Keys travel with farm jobs, so the Node and Rust workers render the same moves, and **Save .vox** stores them in the file (as an extra render-settings entry MagicaVoxel ignores) so they come back when you reopen it. The assistant can set them too ("slow orbit over 120 frames, then push in").

## Asset library

The **Library** panel holds reusable pieces. Click one to place it at the camera target, or drag it onto the scene to drop it where you point (on the ground, or on top of what's there). **Add selection to library** saves the selected object or group under My assets (kept in this browser), and any piece downloads as a .vox MagicaVoxel can open.

The starter set (`public/library/`, built by `npx tsx tools/make-library.ts`) is SimCity-style, on the same 16-voxel tile grid as simcity_v2: grass, dirt, sand, water, rocks and meadow tiles; straight, corner, T and crossroad tiles and sidewalk; a house, corner shop, park, apartment block, office tower and factory; trees, pines, street lights, cars, benches and hydrants. Its palette is laid out in blocks (terrain 1-16, roads 17-32, buildings 33-80, props 81-112). Placing a piece keeps its colours: any that differ in your scene go into free palette slots side by side, so a piece's terrain colours stay together as a block in your palette too.

The assistant can list, place and save assets ("lay out two blocks of houses along a road with trees and street lights").

## Assistant (Claude)

The **Assistant** panel lets you ask Claude to change the scene ("add a lighthouse on the hill", "make the windows glow", "slow orbit at golden hour, 60 frames"). Claude looks at the scene, builds and edits models, sets colours, materials, keyframes and render settings, renders a preview to check its work, and can send the job to the farm. Every change lands in the undo history, and each reply has **Undo this reply**.

It runs on your own Claude plan with no API key. The chat uses [Claude Code](https://claude.com/claude-code) on your PC:

1. Install Claude Code and run `claude` once to sign in.
2. `npm run build && npm run farm`, then open http://localhost:8080. The panel shows **Claude Code on this PC** when it's connected.

The same tools are an MCP server, so Claude desktop or Claude Code can drive the open tab too (their changes show in the panel as well):

```
claude mcp add --transport http magic-mirror http://localhost:8080/mcp
```

**From your phone (claude.ai anywhere):** deploy the small Cloudflare Worker in [`cloud/`](cloud/README.md) (free plan; it also hosts Magic Mirror itself, and redeploys on every push to `main` once set up), pair the tab with the phone button in the Assistant panel, and add the Worker's `/mcp` address as a custom connector in claude.ai. Sign-in asks for your own key, and Magic Mirror only needs to be open on your PC.

The bridge only accepts connections from the PC it runs on. Use `npm run farm -- --assistant-lan` to allow your network, and `--claude <path>` if `claude` isn't on the PATH. Tools are defined in `src/assistant/toolDefs.ts` and run in `src/assistant/tools.ts`.

## Magic Prism render farm (network rendering)

On your phone: with the Cloudflare Worker from [`cloud/`](cloud/README.md), start the coordinator with `--cloud <worker address>` and open `<worker address>/farm` for progress, the latest frame and a notification when a render finishes.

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

## Sampling settings

The left column has MagicaVoxel's sampling settings (its Render tab's "Show Sampling Settings"), with the same names and defaults, and they travel with farm jobs:

- **Bounce**: Diffuse (2), Specular (5: reflections and passes through glass), Scatter (5: fog, clouds, subsurface) and Energy (3: a cap on indirect light per sample, which keeps bright speckles down). Files saved by MagicaVoxel bring their own values.
- **Sample**: Stochastic (random samples; off, each sample's first 32 random numbers come from an even sequence instead, which halves the noise at 64 samples in our tests), MIS-Reflect (glossy reflections also aim at the sun: about 4× less noise in highlights on rough metal and coats), MIS-Scatter (fog and media also find the sun by scattering, weighed against sampling it directly), Pixelated (lighting worked out once per voxel face, for a pixel-art look), Anti-Aliasing, Shadow, and TR-Shadow (sunlight passes through glass, tinted; off, glass casts a full shadow as in MagicaVoxel by default).

These switches aren't saved in .vox files (MagicaVoxel keeps them as app settings too).

## Matching MagicaVoxel's look

Reference renders from MagicaVoxel 0.99.7 are in `test-scenes/reference/`: the five original test scenes and the lamp and bloom sets, and in `match/` the calibration scenes (sky, fog, media, glass, cameras), each saved by MagicaVoxel with the camera and settings it rendered with (see the README there). `python3 tools/match-score.py` (native renderer; `npm run match` for the TypeScript one) renders every one and prints its average difference from MagicaVoxel in levels out of 255, with side-by-side sheets in `match-out/`; about 1.5 is the floor for two converged renders. Fitted so far: the sun's direction (MagicaVoxel's Sun yaw, minus 90°) and strength, exposure (ACES at 0.756), the uniform sky (0.794 per unit of intensity, shown and lighting alike), ground colour (0.078) and its fade into the horizon (1 - e^(-distance / 20000)), emission strength (×12), the atmosphere (a flat layer of even density with single scattering; constants in `src/render/params.ts`), fog (endless, 0.001 per voxel per unit, one scatter of the sun), bloom (nine Gaussians, additive), media densities (absorb, scatter, emissive) and glass shadows with and without TR-Shadow. The mean over all references is 1.15 levels and the worst is 2.3. Subsurface is a matt two-sided skin (0.3 reflected, 0.7 passed through) over the scatter medium, and Rayleigh and Mie depths grow as density^2.5 and density^2 (fitted at 0.4 and 1). Still off: Mie density away from its default (about 2 levels), glass with a scatter medium under TR-Shadow, and anything with no reference yet (ozone, HDR sky with sun, Glass with SSS).


1. Open a scene in MagicaVoxel and in Magic Mirror.
2. Render it in MagicaVoxel at the same resolution and save the image.
3. Compare the two images side by side (the in-app reference overlay was removed; it's in git history before this change if it's wanted back). For the references in `test-scenes/reference/`, `npm run match` renders each one's scene with the camera and settings in its `.settings.json` and prints how far off it is (see `tools/match-score.py`; the last full run is in `test-scenes/reference/BASELINE.md`).
4. Adjust the renderer until they match. Places that need checking are marked `TODO(match)` in the code:
   - camera yaw zero direction (`YAW_OFFSET`) and orthographic zoom
   - emission strength (`_emit`, `_flux`, `_ldr`)
   - exposure (`_film._expo`), tone curve, bloom blend (mix vs add)
   - atmosphere model (`_atm`), `_env` mode numbers, sun size (`_area`)
   - glass absorption and media density (`_d`), blend coat strength (`_sp`), fog density (`_fog_uni _d`)
   - ground horizon fade (`_hor`)
   - pivot rule for rotated even-sized models

The **File render settings** panel lists the raw `rOBJ`/`rCAM` dictionaries stored in the open file, so you can see which keys MagicaVoxel wrote.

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

## Native app

**Install on Windows:** download `MagicMirror-Setup-<version>.exe` from the [latest release](https://github.com/timkim/magic-mirror/releases/latest) and run it. It installs for you only (no admin rights), adds Magic Mirror to the Start menu, can open .vox files by double-click, and includes `prism.exe`. The app checks for a newer release when it starts and links to it from the status bar. To publish a release: set the version in `rust/app/Cargo.toml`, then `git tag v<version> && git push origin v<version>` (`.github/workflows/release.yml` builds and publishes it).

`rust/app` is Magic Mirror as a native desktop app: the browser is the bottleneck on big scenes, so the viewer is moving to Rust. It uses [egui](https://github.com/emilk/egui) for the interface and draws on the window's own wgpu device, with the **same WGSL shaders** as the web app and `prism` (the Model view and the path tracer), so renders match.

```bash
cd rust
cargo run --release -p magic-mirror -- city.vox      # or open / drop a file in the window
```

What it does so far:
- **Loading off the UI thread.** Parsing and baking run in the background, so the window never stalls; simcity_v2 (1.3 million voxels) loads in about 0.05 s.
- **The web app's layout:** palette, sun, sky and sampling on the left; the tool column; the viewport with the camera rail under it; outliner, selection, camera, output, image and the render farm on the right; the timeline on top. Every column folds away (toolbar buttons, right); the History column is right of the viewport.
- **Model and Render views** (keys 1 and 2). Key 5 (or 6) turns the view square to the nearest side, or straight down or up when it looks down or up more than 45°, with no roll; the target, zoom and projection stay. The camera rail's reset button goes back to the view a scene opens with. The Model view is redrawn only when something changes; the Render view path-traces progressively through the camera's frame, adding as many samples per screen refresh as keeps the window smooth, and stops at the sample limit. Only the camera moves in the Render view.
- **MagicaVoxel's world view:** click selects a group or model, double-click goes in (opens a group, or starts editing a model's voxels), Esc or Tab goes back out; the breadcrumb at the top left shows where you are. The outliner does the same. A click or double-click always takes the model whose voxel is under the pointer, however many boxes overlap there; only where there is no voxel (an empty model, or just off a model's edge) does it go by the nearest model's box. New scenes, the scene the app starts with and opened files all start here, with nothing being edited. The ground stays at the height the scene opened with (z 0 for a new scene; for a file, its lowest voxel then, or the ground it was saved with) while you move and edit things, in both views. In the Model view a model moved below the ground is still drawn (darker under the ground) and can be clicked and edited. The Render view, Save image, Render animation and the farm leave out everything below the ground (with the render's Ground on): a model half sunk into it is cut off at the ground. When the ground isn't the scene's lowest voxel it is saved in the .vox (`_ground_z` in Magic Mirror's own `_magic_mirror` entry, which MagicaVoxel ignores), so the farm and `prism render` put it in the same place; other files are saved exactly as before.
- **Voxel editing:** Attach, Erase, Paint (A, E, P) with the Voxel, Face and Box brushes (V, G, B), mirror on X, Y and Z, and undo and redo (Ctrl+Z, Ctrl+Y). Rotated and shared models edit in their own coordinates; every copy updates.
- **Selecting voxels** (Select mode, S): click a voxel, a face (G) or drag a box that goes all the way through the model (B), or drag a rectangle on screen (R): it takes every voxel with a face you can see inside it, even in part, and none hidden behind others (in the world view, a rectangle takes the objects with a visible voxel inside it, or an empty model's box); Shift adds, Ctrl removes; Ctrl+A all, Ctrl+I invert, Esc deselects, Del deletes. Commands work on the selection when there is one.
- **Copy, cut, paste and the pattern brush:** Ctrl+C copies the selection (or the whole model; in the world view, the selected model), Ctrl+X cuts. While editing, Ctrl+V turns the copy into the Pattern brush (T): it stamps centred on the face under the cursor, attach stacks it outwards, paint and erase reach in, turn it a quarter at a time about X, Y or Z, optionally in the brush colour; mirror applies. In the world view, Ctrl+V makes a new model from the copy.
- **Resize** the model being edited (Selection panel, up to 256 a side): it grows or shrinks on the far side and the voxels stay where they are. Undoable.
- **Model commands** while editing: Fill, Paint all, Clear, Hollow, turn 90° around Z, Flip and Loop on X, Y and Z, all undoable.
- **Objects** in the world view: drag to move (Alt+drag: up and down), arrow keys and Page Up/Down to nudge (Shift: 10), Ctrl+D duplicate, Del delete, H hide, and New model (32 × 32 × 32 at the camera's target, opened for editing). All undoable. When something moves outside the scene's bounds the grid is rebuilt when you let go.
- **Layers** (tool column): show, hide and rename. The layer row last clicked on the timeline or in the Outliner is the current layer: pasted objects, new models and library assets go on it. Drag rows in the Outliner or on the timeline to reorder objects and layers, or use Move up / Move down (Ctrl+[ / Ctrl+]).
- **Palette and materials:** pick the brush colour; change a colour; set its material (Diffuse, Metal, Glass, Emit, Blend, Cloud/media) and that material's properties, as in MagicaVoxel. Swatches with a material have a corner mark (grey metal, cyan glass, yellow emit, violet blend, white cloud); a dot marks colours in use. Changes are undoable and saved in the .vox (RGBA and MATL).
- **Saving** (Ctrl+S, Ctrl+Shift+S to save as): only the models, palette, layers and camera slots you changed are rewritten; everything else is copied byte for byte. When objects were added, moved or removed, the scene graph is written again depth-first with ids renumbered in chunk order (MagicaVoxel silently drops parts of a graph that isn't), keeping every node's original keys. Unsaved changes are marked in the title and asked about before closing or opening another file.
- **The file's render settings and cameras:** sun, sky, atmosphere, fog, lens, film, bloom, bounce and ground come from the .vox, and the view from camera slot 0. The camera rail has Perspective, Orthographic and Isometric, framing, and slots 0-9: click to load, Shift+click (or the bookmark, then a slot) to store the view; stored slots are saved in the .vox for MagicaVoxel too.
- **Timeline:** play and pause (Space), step (`,` and `.`), FPS, loop, and samples per frame while playing in the Render view. Only what moved is re-uploaded. The length field counts frames from 0: with a length of 30 the counter reads "0 / 29" beside a "30 frames" length field, and playback, scrubbing, stepping and rendering all stop at frame 29 (shaded past it on the track). A key at frame 30 (a loop's key that repeats frame 0) stays on the timeline and shapes the motion up to 29; make the length 31 to see or render it.
- **Camera keyframes:** the diamond on the timeline keys the camera at the current frame (or updates the key there); markers show the keys, click one to jump to it. Playback and farm renders move the camera between keys (eased), and keys are saved in the .vox where the web app keeps them (an rOBJ MagicaVoxel ignores). Keys also hold the Camera panel's Aperture and Focus distance, so depth of field can animate (a rack focus from a near object to a far one): key a frame, change Focus distance (or click a voxel in the Render view to focus on it), key another frame. Older keys without lens values use the scene's Aperture and Focus distance as before.
- **Exporting** (Output section, or the picture button next to Model/Render): **Save image** renders the current frame and saves a PNG; **Render animation** renders a range of frames to numbered PNGs in a folder and then an MP4 if ffmpeg is installed. Exports are always at the output size (Output > Size: a preset or any custom width × height); pick the samples per pixel. Exports run in the background on their own GPU device, with progress, time left and Cancel, and include unsaved edits.
- **Making-of intro** (Output section): with **Start with a making-of intro** on, Render animation starts with a few seconds (1 to 15, default 3) of the scene's numbered saves beside it (`noir bar scene v1.vox` … `v27.vox`; markers like ` v3`, `_v3`, `-3`, `(3)` and `v03` all count, a file whose name only starts the same doesn't), each drawn in the Model view's flat look with edges, ground and grid, from the animation's first camera, one after another, then dissolving over the last second into the path-traced first frame, so the animation follows with no seam. With more saves than frames allow, saves are dropped evenly, first and last kept. The intro's frames are `<name>_intro_0000.png…` beside the animation's usual `<name>_0000.png…`, and the MP4 holds both; **Render the intro only** writes just the intro and `<name>_intro.mp4`. The intro is made on this PC only (the render farm renders the animation without it). The switch and length are kept in the scene's `.mm.json`.
- **HDR skies:** Sky → HDR image → Open HDR.
- **Driving the open app from Claude desktop** (the MCP tools on 127.0.0.1): besides the scene tools there are open_file and new_scene (refused while the open scene has unsaved changes, unless the call says save_first or, after asking you, discard_unsaved), import_file (another .vox's objects into the open scene as one undo step, grouped when there are several, on the current layer, with its colours matched into free palette slots and a warning if the palette is full), get_selection, select_objects, get_view (the live camera and what the middle of the view points at, for "put it here") and set_current_layer. When another program rewrites the open .vox (or its .mm.json) the app reloads it, keeping the camera, frame and selection; with unsaved changes it asks in a bar under the toolbar instead (Reload, discarding your changes, or Keep mine). Turn it off at the foot of the Recent files menu.
- **Render farm,** built in: **Start the farm** runs the coordinator inside the app (frames and the finished video go to Documents/Magic Mirror farm, or a folder you pick); **Send to farm** sends the open scene (and its HDR) as a job and shows its progress; **Work for the farm** renders frames on this PC. Other PCs join with `prism http://<this-pc>:8080`, and need the same build as this app: the worker list shows each PC's version and marks other builds and unknown versions, which get no frames (the web app and Node workers don't send a version, so they don't render for the app's farm). Same protocol as the Node coordinator, the web app and `prism`, so they all mix under the Node coordinator.

- **History** (clock button, top right; the column right of the viewport): like Photoshop's History panel. One row per undo step, oldest at the top ("Open pond.vox" or "New scene"), the current state highlighted and the steps undone dimmed below it. Each row names what was done ("Move slab 42", "Paint voxels", "Set material 12", "Rename layer 3 to trees") and who did it: you (person icon) or Claude (orange sparkle; hover for the tool, the Claude app and when). Click a row to go to that state in one go, however many steps away; changing anything then drops the dimmed steps. **Step back** / **Step forward** and Ctrl+Z / Ctrl+Y move one row at a time. Selection changes are rows too, drawn quieter: "Select tower", "Select 3 objects", "Deselect", "Select 12 voxels" / "Deselect voxels" inside a model being edited, "Open group trees" / "Leave trees" (starting and finishing editing a model are not steps). More than three selection changes in a row by the same maker fold into one row showing the last ("Select tower · 7 changes"): click its arrow to list them; it opens by itself when the current row is inside it. Steps Claude made one after another (the selections its tool calls leave included) are bracketed under "Claude · 6 steps", which folds; hover it for the Claude app's name (the header shows a short form only when two Claude apps have steps here); right-click them for **Undo these steps** while they are the latest. The row the file was last saved at has a **saved** mark. The history keeps the last 500 steps (older ones become "Earlier steps (not kept)"), lives in memory only and starts again when a scene is opened or made. Under the connection line, above the rows, **Claude activity** shows Claude's latest tool call that changed nothing (looking, previews, saving) on one line, tinted for a moment when a new one comes; hover or click it for the earlier ones.
- **Connecting Claude:** Claude desktop and Claude Code on this PC can work on the open scene, with your own Claude login, skills and memory: the app serves its tools (get_scene, list_objects, get_object, draw_shapes, set_voxels, add_model, set_object, duplicate, resize, layers, palette, settings, camera keyframes, render_preview, undo, save, the farm, the library, …) over MCP at `http://127.0.0.1:8791/mcp`, on this PC only. For Claude Code run `claude mcp add --transport http magic-mirror http://127.0.0.1:8791/mcp` once. For Claude desktop the simplest way is the one-click install: double-click `magic-mirror.mcpb` (from the [toolkit repository](https://github.com/timkim/ai-magicavoxel-creative-toolkit), or build it with `python3 connector/pack.py`), or in Claude desktop use Settings > Extensions > Advanced settings > Install Extension. The other way is by hand: Claude desktop can't use that address itself (its custom connectors connect from the cloud); it starts local servers as programs, so `magic-mirror.exe --claude-bridge` is a small bridge that speaks MCP over stdin/stdout and passes tool calls on to the open app. To set it up: in Claude desktop open Settings > Developer > Edit Config, paste the entry from **Connect Claude** inside `"mcpServers"` (or the whole block if the file is empty), then quit Claude desktop completely and start it again. The entry looks like this, with the path of your `magic-mirror.exe` (it must point at the copy you run; copy it again if you move or rebuild the app to another folder):

  ```json
  { "mcpServers": { "magic-mirror": { "command": "C:\\path\\to\\magic-mirror.exe", "args": ["--claude-bridge"] } } }
  ```

  Claude desktop starts the bridge when it starts, so it lists the tools even before Magic Mirror is open; a tool call while the app is closed (or its **Claude apps** switch is off) tells Claude to ask you to open it. **Connect Claude** in the History panel shows the address, the Claude Code command and the Claude desktop entry with copy buttons, and opens Claude desktop's config folder. The **Claude apps** switch in the History panel's header turns the server off (remembered in `preferences.json`). A second Magic Mirror finds the address taken and runs without the server, saying so in the History panel and the log. Every change Claude makes is one undo step, shown as Claude's in the History.

- **Since 0.14.0:** the app starts in an empty scene (New scene: Ctrl+N) and remembers its layout, window and recent files in `%APPDATA%\Magic Mirror\preferences.json`. The Selection panel has Name, Position, Turn (R / Shift+R) and Resize; the outliner has an eye per row. Brushes repeat along an axis (Ctrl+1 / 2 / 3), follow the surface (Surface shape), and Shift swaps Attach and Erase; region select has Volume and Face modes; 6 aligns the view and K keys the camera. Haze has a Mie colour, atmosphere settings are saved into the .vox, and Scene info (bottom of the right column) shows what `prism inspect` prints.
- **Library:** browse your library folder (index.json + .vox + .ppm, category folders optional) or the built-in starter set (embedded from `rust/app/assets/library`); click or drag an asset to place it, **Add selection to library**, right-click to remove. Claude has list_assets, place_asset and save_asset.
- **Since 0.14.1:** render settings are saved in the .vox in MagicaVoxel's own format, so MagicaVoxel opens the scene with the same sky, sun, fog, bloom and exposure; a few settings MagicaVoxel doesn't have are kept in a `_magic_mirror` entry it ignores. The sampling settings (bounces 10 / 10 / 10, energy 3, MIS-Reflect, MIS-Scatter and TR-Shadow on) are the app's own: they stay as you set them across files and restarts, in `preferences.json`, and are not saved in the file. The open or folded state of every section is remembered. 5 resets the camera to the default framing.

Not there yet: the cloud connector for the phone. CI builds the installer, `magic-mirror.exe` and `prism.exe` on every push (Actions → the latest run → **magic-mirror-windows**).

## How it's built

```
src/
  vox/        parser.ts (reads .vox), grid.ts (sparse brick grid), scene.ts (scene graph → grid; SceneBaker
              updates only what moved between animation frames),
              serialize.ts (writes a scene back to .vox), writer.ts (test files), empty.ts
              (new scenes), renderSettings.ts (file settings → app settings)
  library/    library.ts (starter and saved assets, placing), thumbnail.ts (isometric previews)
  anim/       camera.ts (camera keyframes: interpolation, saving in the .vox)
  assistant/  toolDefs.ts (the tools Claude can use), tools.ts (runs them), client.ts (chat panel
              and the tab's connection to the bridge)
  edit/       editor.ts (voxel tools and the scripting API), history.ts (undo/redo),
              volume.ts (dense model editing), pick.ts (camera rays, projection, picking)
  render/     renderer.ts (GPU, no DOM), shaders/ (path tracer, model view, bloom, present pass),
              params.ts (settings → renderer inputs), materials.ts, hdr.ts, readback.ts
  core/       settings.ts (schema-driven settings), feature.ts (the extension interface)
  features/   core.ts (camera, sun, sky, ground & fog, render, image), viewport.ts,
              sceneInfo.ts, environment.ts (HDR sky), timeline.ts, farm.ts (render farm panel),
              editor.ts (edit toolbar, panels and outlines)
  farm/       queue.ts (job queue and frame leases)
  ui/         App.svelte (shell), components/ (Viewport, Panel, SettingControl), stores.ts
  lib/        shadcn-svelte components and utils
tools/        make-test-scenes.ts, make-library.ts (the starter asset library), render-headless.ts, inspect-vox.ts, coordinator.ts, worker.ts,
              assistant.ts (MCP server and chat bridge, part of the coordinator)
cloud/        Cloudflare Worker: the claude.ai connector (sign-in, MCP, relay to your tab)
rust/         native wgpu renderer and farm worker (vox, scene, materials, hdr, settings, renderer, farm)
test-scenes/  one small scene per feature being matched
```

**Rendering:** progressive path tracing, one sample per pixel per pass, accumulated and then tone mapped. The scene is stored sparsely (`src/vox/grid.ts`): its box is split into 8×8×8 bricks and only bricks with voxels take memory, so the 1.3-million-voxel city is about 3 MB instead of 38 MB, and scenes can be up to 16,384 voxels on a side. Rays skip empty bricks, then step voxel by voxel inside occupied ones. Direct light (sun or HDR sky) is traced through a single shadow-ray call in the shader, which keeps GPU compile times short. The renderer only needs a `GPUDevice`, so the same code runs in the browser and headless.

**Lamps:** glowing voxels with an open face are light sources the path tracer aims at directly (picked by brightness, weighed against bounce rays that find them), so lamp-lit scenes clean up far faster; lamp light is otherwise unchanged. The ground's fade into the horizon is blended rather than picked per sample, which removed most of the grain in the far ground. Before/after: `test-scenes/reference/quality-2026-11-29.png`.

**Denoising:** on by default (Image panel → Denoise). The path tracer also records what each pixel's camera ray first hits (colour, surface direction, depth); an edge-aware à-trous filter (`rust/shaders/denoise.wgsl`) smooths the noise in the lighting without crossing voxel edges, then puts the colours back. It estimates each pixel's noise from its own samples, so it fades out as a frame converges. At 4 samples per pixel the result is closer to a 1,024-sample reference than 16 raw samples are, so farm frames can use far fewer samples. Browser, Node and Rust renderers run the same shader. Volumes (fog, clouds) have no surface to guide it, so they clean up less.

**Animation:** the voxel grid covers every frame's bounds, and moving to another frame rewrites and re-uploads only the regions where models moved (well under 1% of the grid per frame for a typical city scene).

### Adding a feature

A feature is one object, listed in `src/main.ts`:

```ts
export const myFeature: Feature = {
  id: 'fog',
  settings: [{ id: 'fog', label: 'Fog', defs: [
    { key: 'fog.density', label: 'Density', type: 'number', default: 0, min: 0, max: 1 },
  ]}],
  ui: [{ slot: 'left', title: 'Fog tools', component: FogPanel }], // optional Svelte components
  init(app) { /* optional: file handlers, event listeners */ },
  onSceneLoaded(file, grid, settings) { /* optional: read values from the .vox */ },
  onFrame(app, dt) { /* optional: per-frame work, e.g. animation playback */ },
};
```

Declared settings get UI controls automatically, and changing them restarts the progressive render (set `resetsRender: false` for display-only settings). A feature adds UI by listing Svelte components in `ui`, each with a slot: `toolbar`, `left` or `right` (a collapsible panel), `stage` (an overlay on the render) or `bottom` (a strip under the viewport, like the timeline). Components get the `app` prop; `settingStore(app.settings, key)` gives a two-way Svelte store for any setting.

## Roadmap

- **Cloud:** the public site (accounts, uploads, storage on R2); finished videos viewable from the phone.
- **Editor:** multi-select and grouping, drag-and-drop in the outliner, pattern brush.
- **Camera:** import and export MagicaVoxel-Animation-Script camera files; roll and focus keys.
- **Look:** calibrate the items listed above against MagicaVoxel renders; fog and subsurface media; edges and grid.
- **Magic Prism farm:** job queue page, pause/resume, per-worker GPU info, resuming jobs after a coordinator restart.
- **Big scenes:** streaming bricks in and out for scenes bigger than GPU memory; a coarser brick level for very wide, sparse scenes.


## Licence

MIT
