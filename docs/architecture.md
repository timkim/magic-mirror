# How it's built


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

[Back to the README](../README.md)
