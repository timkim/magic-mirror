#!/usr/bin/env python3
"""Score Magic Prism against the MagicaVoxel reference renders.

  npm run render -- test-scenes/01-diffuse.vox /tmp/x.png --samples 1   (builds .build/render.mjs)
  python3 tools/match-score.py [--samples 256] [--out match-out] [--only glass,fog] [--no-denoise]

For every test-scenes/reference/<name>.magicavoxel.png with a test-scenes/<name>.vox it renders
the scene at the reference's size and prints the mean absolute difference in 8-bit levels
(overall, and for the R, G, B means: positive = we are brighter). It also writes
<out>/<name>.sheet.png: MagicaVoxel | Magic Prism | difference ×4. Lower is better; about 1.5 is
the noise floor of two converged renders.
"""
import argparse, glob, json, os, subprocess, sys
from PIL import Image, ImageChops
import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--samples', type=int, default=256)
    ap.add_argument('--out', default='match-out')
    ap.add_argument('--only', default='')
    ap.add_argument('--set', action='append', default=[], help='extra key=value for every render')
    ap.add_argument('--json', default='')
    a = ap.parse_args()
    out = os.path.join(ROOT, a.out) if not os.path.isabs(a.out) else a.out
    os.makedirs(out, exist_ok=True)
    only = [s for s in a.only.split(',') if s]
    rows = {}
    for ref in sorted(glob.glob(os.path.join(ROOT, 'test-scenes/reference/*.magicavoxel.png'))):
        name = os.path.basename(ref)[:-len('.magicavoxel.png')]
        vox = os.path.join(ROOT, 'test-scenes', name + '.vox')
        if not os.path.exists(vox) or (only and not any(o in name for o in only)):
            continue
        r = Image.open(ref).convert('RGB')
        png = os.path.join(out, name + '.prism.png')
        cmd = ['node', os.path.join(ROOT, '.build/render.mjs'), vox, png, '--samples', str(a.samples),
               '--set', f'out.resolution={r.width}x{r.height}', '--set', 'out.previewScale=1']
        for s in a.set:
            cmd += ['--set', s]
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
        if p.returncode != 0 or not os.path.exists(png):
            print(f'{name}: render failed\n{p.stderr[-400:]}')
            continue
        m = Image.open(png).convert('RGB')
        if m.size != r.size:
            print(f'{name}: size {m.size} != reference {r.size}')
            continue
        ra, ma = np.asarray(r, dtype=np.float32), np.asarray(m, dtype=np.float32)
        d = ma - ra
        mad = float(np.abs(d).mean())
        bias = [round(float(d[..., c].mean()), 2) for c in range(3)]
        rows[name] = {'mad': round(mad, 2), 'bias_rgb': bias}
        print(f'{name:24s} diff {mad:6.2f}   bias R{bias[0]:+.1f} G{bias[1]:+.1f} B{bias[2]:+.1f}')
        diff = Image.fromarray(np.clip(np.abs(d) * 4, 0, 255).astype(np.uint8))
        sheet = Image.new('RGB', (r.width * 3, r.height))
        for i, im in enumerate((r, m, diff)):
            sheet.paste(im, (i * r.width, 0))
        sheet.save(os.path.join(out, name + '.sheet.png'))
    if a.json:
        json.dump(rows, open(a.json, 'w'), indent=1)

if __name__ == '__main__':
    main()
