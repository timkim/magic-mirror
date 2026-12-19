# Magic Mirror in the browser (web app)

The original browser version: Svelte and WebGPU, nothing to install. The native app in [native-app.md](native-app.md) is where new work goes.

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

**From your phone (claude.ai anywhere):** deploy the small Cloudflare Worker in [`cloud/`](../cloud/README.md) (free plan; it also hosts Magic Mirror itself, and redeploys on every push to `main` once set up), pair the tab with the phone button in the Assistant panel, and add the Worker's `/mcp` address as a custom connector in claude.ai. Sign-in asks for your own key, and Magic Mirror only needs to be open on your PC.

The bridge only accepts connections from the PC it runs on. Use `npm run farm -- --assistant-lan` to allow your network, and `--claude <path>` if `claude` isn't on the PATH. Tools are defined in `src/assistant/toolDefs.ts` and run in `src/assistant/tools.ts`.

## Sampling settings

The left column has MagicaVoxel's sampling settings (its Render tab's "Show Sampling Settings"), with the same names and defaults, and they travel with farm jobs:

- **Bounce**: Diffuse (2), Specular (5: reflections and passes through glass), Scatter (5: fog, clouds, subsurface) and Energy (3: a cap on indirect light per sample, which keeps bright speckles down). Files saved by MagicaVoxel bring their own values.
- **Sample**: Stochastic (random samples; off, each sample's first 32 random numbers come from an even sequence instead, which halves the noise at 64 samples in our tests), MIS-Reflect (glossy reflections also aim at the sun: about 4× less noise in highlights on rough metal and coats), MIS-Scatter (fog and media also find the sun by scattering, weighed against sampling it directly), Pixelated (lighting worked out once per voxel face, for a pixel-art look), Anti-Aliasing, Shadow, and TR-Shadow (sunlight passes through glass, tinted; off, glass casts a full shadow as in MagicaVoxel by default).

These switches aren't saved in .vox files (MagicaVoxel keeps them as app settings too).

[Back to the README](../README.md)
