# Matching MagicaVoxel's look


Reference renders from MagicaVoxel 0.99.7 are in `test-scenes/reference/`: the five original test scenes and the lamp and bloom sets, and in `match/` the calibration scenes (sky, fog, media, glass, cameras), each saved by MagicaVoxel with the camera and settings it rendered with (see the README there). `python3 tools/match-score.py` (native renderer; `npm run match` for the TypeScript one) renders every one and prints its average difference from MagicaVoxel in levels out of 255, with side-by-side sheets in `match-out/`; about 1.5 is the floor for two converged renders. Fitted so far: the sun's direction (MagicaVoxel's Sun yaw, minus 90°) and strength, exposure (ACES at 0.756), the uniform sky (0.794 per unit of intensity, shown and lighting alike), ground colour (0.078) and its fade into the horizon (1 - e^(-distance / 20000)), emission strength (×12), the atmosphere (a flat layer of even density with single scattering; constants in `src/render/params.ts`), fog (endless, 0.001 per voxel per unit, one scatter of the sun), bloom (nine Gaussians, additive), media densities (absorb, scatter, emissive) and glass shadows with and without TR-Shadow. The mean over all references is 1.15 levels and the worst is 2.3. Subsurface is a matt two-sided skin (0.3 reflected, 0.7 passed through) over the scatter medium, and Rayleigh and Mie depths grow as density^2.5 and density^2 (fitted at 0.4 and 1). Still off: Mie density away from its default (about 2 levels), glass with a scatter medium under TR-Shadow, and anything with no reference yet (ozone, HDR sky with sun, Glass with SSS).


1. Open a scene in MagicaVoxel and in Magic Mirror.
2. Render it in MagicaVoxel at the same resolution and save the image.
3. Compare the two images side by side (the in-app reference overlay was removed; it's in git history before this change if it's wanted back). For the references in `test-scenes/reference/`, `python3 tools/match-score.py` renders each one's scene with the camera and settings in its `.settings.json` and prints how far off it is (see `tools/match-score.py`; the last full run is in `test-scenes/reference/BASELINE.md`).
4. Adjust the renderer until they match. Places that need checking are marked `TODO(match)` in the code:
   - camera yaw zero direction (`YAW_OFFSET`) and orthographic zoom
   - emission strength (`_emit`, `_flux`, `_ldr`)
   - exposure (`_film._expo`), tone curve, bloom blend (mix vs add)
   - atmosphere model (`_atm`), `_env` mode numbers, sun size (`_area`)
   - glass absorption and media density (`_d`), blend coat strength (`_sp`), fog density (`_fog_uni _d`)
   - ground horizon fade (`_hor`)
   - pivot rule for rotated even-sized models

The **File render settings** panel lists the raw `rOBJ`/`rCAM` dictionaries stored in the open file, so you can see which keys MagicaVoxel wrote.

[Back to the README](../README.md)
