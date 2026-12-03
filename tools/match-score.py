#!/usr/bin/env python3
"""Score Magic Prism against the MagicaVoxel reference renders.

  python3 tools/match-score.py [--scale 0.5] [--samples 64] [--out match-out] [--only a,b]
                               [--no-denoise] [--set key=value] [--json scores.json]
                               [--check baseline.json [--tolerance 0.3]]
                               [--renderer rust|node] [--no-build]
  python3 tools/match-score.py --scale 1 --samples 256 --only glass,fog
  python3 tools/match-score.py --check test-scenes/reference/baseline-scores.json
  npm run match                       (the TypeScript renderer: builds .build/render.mjs, then
                                       scores with --renderer node)

It renders with the native renderer, rust/target/release/prism (built first with cargo when it
is missing or older than its sources); nothing needs Node. `--renderer node` scores the headless
TypeScript renderer instead (.build/render.mjs, a cross-check while the web app exists).

Every test-scenes/reference/**/<name>.magicavoxel.png is a reference. Beside it,
<name>.settings.json (optional) says how MagicaVoxel rendered it: a flat dict of render settings
(the same keys as `prism render --set`: cam.yaw, cam.target, bloom.mix, ...; lists are vectors)
plus two special keys:
  "vox"   the scene, relative to the sidecar (default: <name>.vox beside the PNG, then
          test-scenes/<name>.vox). A .vox saved by MagicaVoxel carries its camera, so
          {"vox": "x.vox", "cam.slot": "0"} scores with the file's own camera, nothing fitted.
  "_..."  keys starting with an underscore are notes and ignored.
"cam.slot" is applied first, then the other settings, then any --set from the command line.

The scene is rendered at the reference's size times --scale (the reference is shrunk to that
size with an area filter) and compared in 8-bit levels:
  diff    mean absolute difference, per pixel and channel (render noise counts in full)
  blur    the same after blurring both images (sigma 2 px at scale 1), so grain and one-pixel
          edge wobble don't dominate; this is the number to track when tuning the look
  p99     the 99th percentile of the blurred difference: how bad the worst areas are
  bias    mean of ours minus the reference for R, G, B (positive = we are brighter)
It writes <out>/<name>.sheet.png (MagicaVoxel | Magic Prism | difference x4) and ends with a
summary table. Lower is better. test-scenes/reference/BASELINE.md records the last full run.

--check compares the run with an earlier one (any file written by --json; the repository's is
test-scenes/reference/baseline-scores.json, 0.5 scale, 64 samples, the native renderer): it lists
the scenes whose blur score is worse than the baseline's by more than --tolerance and exits with
status 1 if there are any, or if a scene of the baseline didn't render (with --only, only the
scenes scored are checked). Use it after any change to the renderer.
"""
import argparse, glob, json, os, subprocess, sys, time
import renderers
from PIL import Image
import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REFS = os.path.join(ROOT, 'test-scenes', 'reference')
SUFFIX = '.magicavoxel.png'
BLUR_SIGMA = 2.0  # pixels at scale 1


def blur(a, sigma):
    """Separable Gaussian blur of an H x W x C float array (edges repeated)."""
    r = max(1, int(round(sigma * 3)))
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2).astype(np.float32)
    k /= k.sum()
    for axis in (0, 1):
        pad = [(0, 0)] * a.ndim
        pad[axis] = (r, r)
        p = np.pad(a, pad, mode='edge')
        n = a.shape[axis]
        a = sum(k[i] * np.take(p, range(i, i + n), axis=axis) for i in range(2 * r + 1))
    return a


def setting_arg(v):
    if isinstance(v, bool):
        return 'true' if v else 'false'
    if isinstance(v, (list, tuple)):
        return ','.join(str(x) for x in v)
    return str(v)


def references(only):
    out = []
    for ref in sorted(glob.glob(os.path.join(REFS, '**', '*' + SUFFIX), recursive=True)):
        name = os.path.relpath(ref, REFS)[:-len(SUFFIX)].replace(os.sep, '/')
        if only and not any(o in name for o in only):
            continue
        base = ref[:-len(SUFFIX)]
        side, sets = base + '.settings.json', {}
        has_side = os.path.exists(side)
        if has_side:
            sets = json.load(open(side))
        vox = sets.pop('vox', None)
        sets = {k: v for k, v in sets.items() if not k.startswith('_')}
        if vox:
            cands = [os.path.normpath(os.path.join(os.path.dirname(side), vox))]
        else:
            cands = [base + '.vox', os.path.join(ROOT, 'test-scenes', os.path.basename(base) + '.vox')]
        vox = next((c for c in cands if os.path.exists(c)), None)
        out.append({'name': name, 'ref': ref, 'vox': vox, 'sets': sets, 'sidecar': has_side})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--samples', type=int, default=64)
    ap.add_argument('--scale', type=float, default=0.5, help='render at this fraction of the reference size')
    ap.add_argument('--out', default='match-out')
    ap.add_argument('--only', default='', help='comma-separated substrings of reference names')
    ap.add_argument('--no-denoise', action='store_true')
    ap.add_argument('--set', action='append', default=[], help='extra key=value for every render')
    ap.add_argument('--json', default='', help='also write the scores here')
    ap.add_argument('--renderer', default='rust', choices=['rust', 'node'],
                    help='rust (default): rust/target/release/prism, built with cargo when missing or out of date; '
                         'node: the headless TypeScript renderer, .build/render.mjs (npm run match builds it)')
    ap.add_argument('--no-build', action='store_true', help="don't rebuild prism, use the binary that is there")
    ap.add_argument('--check', default='', metavar='BASELINE.json',
                    help='compare blur scores with this earlier --json file; exit 1 if any scene got worse by more than --tolerance')
    ap.add_argument('--tolerance', type=float, default=0.3, help='how much worse (in blur levels) a scene may be under --check')
    a = ap.parse_args()
    baseline = None
    if a.check:
        try:
            baseline = json.load(open(a.check))['scenes']
        except (OSError, ValueError, KeyError) as e:
            sys.exit(f'--check {a.check}: not a scores file written by --json ({e})')
    render_cmd = renderers.command(a.renderer, build=not a.no_build)
    out = a.out if os.path.isabs(a.out) else os.path.join(ROOT, a.out)
    os.makedirs(out, exist_ok=True)
    sigma = max(0.5, BLUR_SIGMA * a.scale)
    rows, failed, t_all = {}, [], time.time()
    only = [s for s in a.only.split(',') if s]
    for it in references(only):
        name = it['name']
        if not it['vox']:
            print(f'{name}: no .vox found, skipped')
            continue
        r = Image.open(it['ref']).convert('RGB')
        w, h = max(1, round(r.width * a.scale)), max(1, round(r.height * a.scale))
        if (w, h) != r.size:
            r = r.resize((w, h), Image.BOX)
        png = os.path.join(out, name.replace('/', '-') + '.prism.png')
        sets = dict(it['sets'])
        cmd = render_cmd + [it['vox'], png, '--samples', str(a.samples)]
        if 'cam.slot' in sets:  # loading a slot overwrites the camera, so it goes first
            cmd += ['--set', 'cam.slot=' + setting_arg(sets.pop('cam.slot'))]
        for k, v in sets.items():
            cmd += ['--set', f'{k}={setting_arg(v)}']
        cmd += ['--set', f'out.resolution={w}x{h}', '--set', 'out.previewScale=1']
        if a.no_denoise:
            cmd += ['--set', 'dn.enabled=false']
        for s in a.set:
            cmd += ['--set', s]
        t0 = time.time()
        if os.path.exists(png):
            os.remove(png)
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
        secs = time.time() - t0
        if p.returncode != 0 or not os.path.exists(png):
            print(f'{name}: render failed\n{p.stderr[-400:]}')
            failed.append(name)
            continue
        m = Image.open(png).convert('RGB')
        if m.size != r.size:
            print(f'{name}: size {m.size} != reference {r.size}')
            failed.append(name)
            continue
        d = np.asarray(m, dtype=np.float32) - np.asarray(r, dtype=np.float32)
        bd = np.abs(blur(d, sigma))
        row = {
            'diff': round(float(np.abs(d).mean()), 2),
            'blur': round(float(bd.mean()), 2),
            'p99': round(float(np.percentile(bd, 99)), 1),
            'bias_rgb': [round(float(d[..., c].mean()), 2) for c in range(3)],
            'size': [w, h], 'seconds': round(secs, 1), 'camera': 'sidecar' if it['sidecar'] else 'auto frame (no sidecar)',
        }
        rows[name] = row
        b = row['bias_rgb']
        print(f"{name:40s} diff {row['diff']:6.2f}  blur {row['blur']:6.2f}  p99 {row['p99']:5.1f}  "
              f"bias R{b[0]:+.1f} G{b[1]:+.1f} B{b[2]:+.1f}  {secs:5.1f}s" + ('' if it['sidecar'] else '  (no sidecar: camera not matched)'), flush=True)
        diff = Image.fromarray(np.clip(np.abs(d) * 4, 0, 255).astype(np.uint8))
        sheet = Image.new('RGB', (w * 3, h))
        for i, im in enumerate((r, m, diff)):
            sheet.paste(im, (i * w, 0))
        sheet.save(os.path.join(out, name.replace('/', '-') + '.sheet.png'))

    total = time.time() - t_all
    if rows:
        print(f'\nMagic Prism ({a.renderer}) vs MagicaVoxel: scale {a.scale:g}, {a.samples} samples, denoise {"off" if a.no_denoise else "on"}'
              + (', ' + ' '.join(a.set) if a.set else '') + f' ({total:.0f}s)\n')
        print('| scene | size | diff | blur | p99 | bias R | bias G | bias B | secs |')
        print('|---|---|---:|---:|---:|---:|---:|---:|---:|')
        for name, v in rows.items():
            b = v['bias_rgb']
            flag = '' if v['camera'] == 'sidecar' else ' (camera not matched)'
            print(f"| {name}{flag} | {v['size'][0]}x{v['size'][1]} | {v['diff']:.2f} | {v['blur']:.2f} | {v['p99']:.1f} | "
                  f"{b[0]:+.2f} | {b[1]:+.2f} | {b[2]:+.2f} | {v['seconds']:.0f} |")
        n = len(rows)
        mean = lambda k: sum(v[k] for v in rows.values()) / n
        print(f"| **mean of {n}** | | {mean('diff'):.2f} | {mean('blur'):.2f} | {mean('p99'):.1f} | | | | {total:.0f} |")
    if a.json:
        json.dump({'renderer': a.renderer, 'scale': a.scale, 'samples': a.samples, 'denoise': not a.no_denoise, 'set': a.set, 'seconds': round(total, 1), 'scenes': rows},
                  open(a.json, 'w'), indent=1)
    if baseline is not None:
        sys.exit(check(rows, failed, baseline, a.tolerance, a.check, bool(only)))
    if failed:
        sys.exit(f"\n{len(failed)} scene(s) did not render: {', '.join(failed)}")


def check(rows, failed, baseline, tolerance, path, partial):
    """Compare this run's blur scores with a baseline's; returns the exit status."""
    worse = [(n, baseline[n]['blur'], v['blur']) for n, v in rows.items() if n in baseline and v['blur'] - baseline[n]['blur'] > tolerance]
    better = [(n, baseline[n]['blur'], v['blur']) for n, v in rows.items() if n in baseline and baseline[n]['blur'] - v['blur'] > tolerance]
    new = [n for n in rows if n not in baseline]
    missing = list(failed) + ([] if partial else [n for n in baseline if n not in rows and n not in failed])
    print(f'\nCheck against {path} (blur, tolerance {tolerance:g}): {len(rows) - len(new)} scene(s) compared')
    for n, was, now in better:
        print(f'  better  {n}: {was:.2f} -> {now:.2f} ({now - was:+.2f})')
    for n in new:
        print(f'  new     {n}: {rows[n]["blur"]:.2f} (not in the baseline)')
    for n, was, now in worse:
        print(f'  WORSE   {n}: {was:.2f} -> {now:.2f} ({now - was:+.2f})')
    for n in missing:
        print(f'  MISSING {n}: in the baseline but not scored in this run')
    if worse or missing:
        print(f'FAILED: {len(worse)} scene(s) worse than the baseline by more than {tolerance:g}' + (f', {len(missing)} not scored' if missing else ''))
        return 1
    print('OK: no scene is worse than the baseline' + (' (update the baseline to keep the gains: --json)' if better else ''))
    return 0


if __name__ == '__main__':
    main()
