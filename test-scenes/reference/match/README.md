# MagicaVoxel calibration references

Each `<name>.magicavoxel.png` is a MagicaVoxel 0.99.7 render (540 × 960, 1024 samples) and each
`<name>.vox` is that scene **saved by MagicaVoxel after rendering**, so its render settings (`rOBJ`)
and camera slot 0 (`rCAM`) are exactly what MagicaVoxel used. `<name>.settings.json` tells
`tools/match-score.py` how to render it here (`cam.slot` 0; `-trshadow` references reuse another
scene's `.vox` with TR-Shadow on). Score them with `npm run match` (or
`python3 tools/match-score.py --only match/`).

Sampling switches were MagicaVoxel's defaults (Stochastic, Anti-Aliasing and Shadow on;
MIS-Reflect, MIS-Scatter, Pixelated and TR-Shadow off), bounces 2 / 5 / 5, energy 3.

## What each group measures

- `sky-atm-sun60/25/06`, `sky-atm-sun06-front`: atmosphere sky with the sun high, mid, low behind
  the camera, and low in front of it. `sky-front-expo025` is the last one at exposure 0.25 (glow
  not clipped). `sky-rayd1`, `sky-mied1`: Rayleigh or Mie density 1 instead of 0.4. `sky-sunset`:
  sun 5° below the horizon (MagicaVoxel renders black). `sky-zenith`: camera under the slab looking
  up, for the sky at high elevations.
- `sky-uni-nosun`, `sky-uni-blue-sun`: the uniform sky alone, and a coloured one with the sun.
- `fog-d005`, `fog-d030`: fog density 0.05 and 0.3 with a warm low sun.
- `media-cloud-*`, `media-glass-*`, `media-blend-sss`: one medium per scene on three 14-voxel cubes
  at densities 0.01, 0.05 and 0.25 (left to right) in front of a striped wall. `scatter-thin`,
  `sss-thin`: lower densities. `scatter-orange`, `sss-grey`, `sss-white`: other colours.
  `sss-nosun`, `sss-nosky`: sun or sky switched off.
- `glass-ri` (index 1.0 / 1.5 / 2.5), `glass-rough` (roughness 0.1 / 0.3 / 0.6), `blend-trans`
  (transparency 0.2 / 0.6 / 1.0).
- `cam-orth`, `cam-yaw`: an orthographic camera and a rotated perspective camera.

## Making more

1. Start from a `.vox` in this folder (it has MagicaVoxel's full set of settings) and change only
   what the new reference needs. **Don't hand MagicaVoxel a file with settings missing:** it keeps
   whatever the previously opened scene had for every `rOBJ` the file lacks (fog, sky mode, sun),
   and its panels can show one thing while it renders another. `tools/make-match-scenes.ts` writes
   such minimal files; they are only safe as the first scene opened in a fresh MagicaVoxel.
2. In MagicaVoxel: open the file, Render tab, set the image size, then in the console (F1)
   `set cam_slot 0 | cam load`. Loading a slot marks the file changed, so save (Ctrl+S) before
   opening the next one. Wait for the render, `snap scene`, save the image, save the file.
3. Copy the saved `.vox` and the image here with a `.settings.json`.

Things MagicaVoxel does that are easy to trip over: the default lens `_aperture 0.25` has no
effect while DOF is off; an atmosphere sky with the sun at intensity 0 or below the horizon is
black; `_media_type` is dropped for a material's default medium and `_rough` / `_g` when 0;
`cam zoom` in the console is the camera distance in perspective.
