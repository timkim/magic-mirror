# Match baseline

How far Magic Prism was from the MagicaVoxel 0.99.7
references in this folder on the date below, measured with the TypeScript renderer the project had
then (since removed; `prism` is the renderer now). Numbers are 8-bit levels (0-255); lower is better.

- Date: 2026-12-03
- Commit: 6c8b40a (renderer unchanged since 186dba9, version 0.12.0)
- Command: `python3 tools/match-score.py --scale 0.5 --samples 64`, denoise on
- Machine: lavapipe (software Vulkan), 2 cores; the whole run took 133 s. The scores came out the
  same on two runs.

| scene | size | diff | blur | p99 | bias R | bias G | bias B | secs |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 01-diffuse | 480x400 | 1.59 | 1.50 | 15.3 | +0.64 | +0.59 | +0.68 | 4 |
| 02-materials | 480x400 | 1.57 | 1.44 | 9.6 | +0.78 | +0.13 | +0.05 | 8 |
| 03-rotations | 480x400 | 2.01 | 1.93 | 34.4 | +0.28 | +0.35 | +0.35 | 2 |
| 04-glass | 480x400 | 15.18 | 14.81 | 92.6 | -3.38 | -3.84 | -3.74 | 6 |
| 05-fog-media | 480x400 | 8.73 | 7.46 | 53.7 | -5.04 | -3.47 | -1.56 | 6 |
| bloom/lamp-test-mix100-size10-asp0 | 270x480 | 8.06 | 7.94 | 34.7 | -6.32 | +1.07 | +3.87 | 5 |
| bloom/lamp-test-mix25-size10-asp0 | 270x480 | 5.06 | 4.94 | 30.7 | -2.09 | +0.84 | +1.96 | 6 |
| bloom/lamp-test-mix50-size1-asp0 | 270x480 | 7.87 | 7.71 | 48.1 | -5.51 | -1.47 | +0.25 | 6 |
| bloom/lamp-test-mix50-size10-asp0 | 270x480 | 6.52 | 6.39 | 34.8 | -4.06 | +0.75 | +2.52 | 5 |
| bloom/lamp-test-mix50-size10-asp100 | 270x480 | 7.96 | 7.85 | 68.4 | +0.94 | +3.61 | +4.07 | 5 |
| bloom/lamp-test-mix50-size10-asp50 | 270x480 | 7.08 | 6.97 | 31.9 | -1.48 | +2.65 | +3.97 | 5 |
| bloom/lamp-test-mix50-size100-asp0 | 270x480 | 7.01 | 6.90 | 35.6 | -6.85 | -1.46 | +0.42 | 6 |
| bloom/lamp-test-mix50-size3-asp0 | 270x480 | 7.13 | 6.99 | 39.9 | -4.72 | -0.34 | +1.41 | 6 |
| bloom/lamp-test-mix50-size30-asp0 | 270x480 | 6.27 | 6.13 | 31.4 | -4.25 | +0.89 | +2.68 | 5 |
| lamp-flux | 540x960 | 0.33 | 0.32 | 4.3 | +0.27 | +0.27 | +0.27 | 21 |
| lamp-test-bloom | 540x960 | 8.02 | 7.95 | 52.8 | -5.57 | -1.61 | +0.11 | 18 |
| lamp-test | 540x960 | 1.97 | 1.94 | 8.5 | +1.59 | +1.62 | +1.54 | 18 |
| **mean of 17** | | 6.02 | 5.83 | 36.9 | | | | 133 |

Columns: `diff` mean absolute difference; `blur` the same after blurring both images (sigma 2 px
at full size), the number to track; `p99` the 99th percentile of the blurred difference; `bias`
ours minus MagicaVoxel per channel. `lamp-test-bloom` is the same MagicaVoxel render as
`bloom/lamp-test-mix50-size3-asp0` at twice the size.

Half size with 64 samples is close to full size: the five 960x800 scenes at `--scale 1
--samples 256` gave blur 1.44, 1.37, 1.87, 14.04 and 7.59.

## Cameras

Edges were checked at full size by finding the shift between the two images' edge maps.

| references | camera | edges off by |
|---|---|---|
| 01 to 05 | MagicaVoxel's camera for a .vox with no stored camera (below) | under 0.1 px |
| lamp-test, lamp-flux, lamp-test-bloom, bloom/* | slot 0 stored in the .vox by MagicaVoxel | under 0.1 px |

The five test scenes were written by the scene generator (now `prism scenes`) and hold no camera, so MagicaVoxel used its
own. Fitting yaw, pitch, distance and target to each render by edge alignment gave the same rule
for all five, exact to the fit's precision (0.03 in distance):

- perspective, field of view 45
- yaw 0 (our `cam.yaw` -90), looking down 20 degrees (`cam.pitch` 20)
- aimed at the centre of the scene's bounding box
- distance = the bounding box's diagonal + 20 voxels

The lamp files line up with their stored cameras as they are, which confirms the perspective slot
mapping (`YAW_OFFSET` -90, pitch negated, `_radius` as distance) at
yaw 0. Other yaws and orthographic slots have no reference yet.

## Known geometry mismatch: 03-rotations

Three of the four L shapes sit one voxel off MagicaVoxel's (the floor and the unrotated L line
up). At the time, the scene code placed cell `v` at `R * (v - floor(size / 2)) + T`.
MagicaVoxel turns the voxel's cube, not its corner: the cell is
`floor(R * (v + 0.5 - floor(size / 2)) + T)`, which is one less along every world axis the
rotation flips. With the three translations moved by that much (rotation 17: x - 1; 52: x - 1 and
y - 1; 33: y - 1) the full-size render lines up everywhere and the plain difference drops from
1.93 to 0.94. Both an even size (10) and an odd one (9) were flipped in this scene. The renderer
was left as it is, so the 03 score above includes the offset.

## Adding a reference

Put `<name>.magicavoxel.png` here (or in a subfolder) with `<name>.settings.json` beside it. Best
is a .vox saved by MagicaVoxel with the render's camera in a slot: copy it here as `<name>.vox`
and write `{"cam.slot": "0"}`. `"vox"` in the sidecar names a scene somewhere else, and any other
key is a render setting (see `tools/match-score.py`).

## Checking a change against the baseline

`baseline-scores.json` in this folder holds the scores of every reference with the native
renderer (`prism`, 0.5 scale, 64 samples, denoise on; lavapipe, 2026-12-03, mean blur 1.14: the
same numbers the TypeScript renderer gives). After a change to the renderer:

    python3 tools/match-score.py --check test-scenes/reference/baseline-scores.json

lists the scenes whose blur got worse by more than 0.3 (`--tolerance`) and exits with status 1 if
there are any. To make a new baseline after an improvement, run with `--json` and replace the file.
