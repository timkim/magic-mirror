# How it's built


```
rust/           magic-prism: the path tracer, the farm worker and coordinator, the prism command
  src/          vox.rs (reads .vox), scene.rs (scene graph to voxel grid), materials.rs, lights.rs,
                hdr.rs, settings.rs, renderer.rs (GPU), farm.rs, coordinator.rs, vox_write.rs
  shaders/      pathtrace, denoise, bloom, present (the farm's shaders); preview (the Model view)
  build.rs      the farm fingerprint: which files can change a frame's pixels
  app/          magic-mirror: the desktop app (egui), editing, history, timeline, export,
                and the connection for Claude (connect.rs, bridge.rs)
connector/      the Claude desktop connector (.mcpb) and its packer
test-scenes/    one small scene per feature being matched, with MagicaVoxel reference renders
tools/          scoring against the references (match-score.py) and scene generators
```

**Rendering:** progressive path tracing, one sample per pixel per pass, accumulated and then tone mapped. The scene is stored sparsely: its box is split into 8×8×8 bricks and only bricks with voxels take memory, so the 1.3-million-voxel city is about 3 MB instead of 38 MB, and scenes can be up to 16,384 voxels on a side. Rays skip empty bricks, then step voxel by voxel inside occupied ones. Direct light (sun or HDR sky) is traced through a single shadow-ray call in the shader, which keeps GPU compile times short.

**Lamps:** glowing voxels with an open face are light sources the path tracer aims at directly (picked by brightness, weighed against bounce rays that find them), so lamp-lit scenes clean up far faster; lamp light is otherwise unchanged. The ground's fade into the horizon is blended rather than picked per sample, which removed most of the grain in the far ground. Before/after: `test-scenes/reference/quality-2026-11-29.png`.

**Denoising:** on by default (Image section, Denoise). The path tracer also records what each pixel's camera ray first hits (colour, surface direction, depth); an edge-aware à-trous filter (`rust/shaders/denoise.wgsl`) smooths the noise in the lighting without crossing voxel edges, then puts the colours back. It estimates each pixel's noise from its own samples, so it fades out as a frame converges. At 4 samples per pixel the result is closer to a 1,024-sample reference than 16 raw samples are, so farm frames can use far fewer samples. Browser, Node and Rust renderers run the same shader. Volumes (fog, clouds) have no surface to guide it, so they clean up less.

**Animation:** the voxel grid covers every frame's bounds, and moving to another frame rewrites and re-uploads only the regions where models moved (well under 1% of the grid per frame for a typical city scene).

[Back to the README](../README.md)
