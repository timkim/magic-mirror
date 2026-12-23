These `.wgsl` files are the single copy of Magic Mirror's shaders: Rust embeds them with `include_str!` (`rust/src/renderer.rs`).

| File | What it is |
| --- | --- |
| `pathtrace.wgsl` | Progressive voxel path tracer. One sample per pixel per dispatch, summed into `accum`. A coarse 8×8×8 "brick" occupancy grid lets rays skip empty space, then a fine DDA walks voxels inside occupied bricks; rays inside glass use the same walk but stop at the first voxel that isn't the glass they are in. Lighting is the sun (sampled directly, with soft shadows that pass through glass) plus a sky that is uniform, an analytic atmosphere, or an HDR environment image. |
| `shapes.wgsl` | The voxel shapes (Round, Sphere, Cylinder, Lego, Marching, Clay): the surface inside each grid cell, worked out from the cell and its neighbours. Appended to `pathtrace.wgsl` (`pathtrace_wgsl()` in `renderer.rs`); the shape is a pipeline constant, so cubes have none of it in their pipeline. |
| `near.wgsl` | For Marching and Clay: marks which 2×2×2 blocks of the grid have a voxel in or next to them, so rays step over the rest cheaply. Runs when the voxels change. |
| `preview.wgsl` | Model view: a fast, non-path-traced look for editing, like MagicaVoxel's Model tab (one ray per pixel: palette colour, fixed per-face shading, soft corner shading, thin voxel edges, a ground grid). **Not a whole shader**: it is appended to `pathtrace.wgsl` cut at the line `// ---------- materials ----------`, so both views share the header, bindings and voxel traversal (`preview_wgsl()` in `renderer.rs`, `PREVIEW_WGSL` in `preview.wgsl.ts`). Don't remove or duplicate that marker line. |
| `passes.wgsl` | The render passes (depth, normal, albedo, material and object mattes): follows the camera's rays once more for the picture's own samples and records what each first met. Used only when passes are asked for. |
| `guide.wgsl` | For outlines and toon shading: one clean view of what the camera sees first (place, normal, object, how matt), all pixels' rays from the same place in the pixel, on the lens and in time. Appended to the path tracer (`look.rs`), run 16 times a picture (48 with depth of field or motion blur). used only when one of the two is on. |
| `lines.wgsl` | Outlines: finds the edges between neighbouring pixels of one such view and draws antialiased lines along them, summed over the views. |
| `tone.wgsl` | Toon shading and white balance, on the light before bloom. |
| `finish.wgsl` | Everything after the tone curve: lens distortion, colour fringes, outlines over the picture, the colour grade (LUT), pixel art, film grain. The order and why are at the top of `look.rs`. |
| `present_alpha.wgsl` | `present.wgsl` for a transparent background: divides the light of covered samples by coverage (straight alpha), lets bloom raise alpha past an edge, and draws the shadow catcher. Used only when Transparent is on. |
| `present.wgsl` | Turns the accumulated radiance into display pixels: average, exposure, bloom, vignette, tone map, gamma. |
| `bloom.wgsl` | Bloom in scene light (before the tone curve), fitted against MagicaVoxel's renders: downsample to quarter resolution keeping the light above the threshold, then add up nine Gaussian blurs, each twice as wide as the last (`bloom_weights` in `renderer.rs`). |
| `denoise.wgsl` | Edge-avoiding à-trous wavelet denoiser guided by what each pixel's camera ray first hit (albedo, normal, depth). |

Notes for editing:

- Each file starts with a blank line; that is how the text has always reached the GPU, and it keeps line numbers in shader errors the same as before the move.
- These are plain WGSL: no template `${...}` and no escaped backticks.
- A change here changes every renderer at once. Check it with `python3 tools/match-score.py --renderer rust` (and without `--renderer` for the web renderer while it still exists).
