#!/usr/bin/env python3
"""Measure the media calibration scenes (test-scenes/reference/match/media-*) cube by cube.

  python3 tools/media-probe.py [--only glass,cloud-absorb] [--samples 64] [--out match-out/probe]
                               [--set key=value] [--vox other.vox --ref name] [--no-render]
                               [--renderer rust|node] [--no-build]

Renders with the native renderer, rust/target/release/prism (built with cargo when missing or
out of date); `--renderer node` uses the headless TypeScript one (.build/render.mjs) instead.

For each scene it reports, for MagicaVoxel's reference and for Magic Prism, in linear light
(the ACES curve and gamma undone), for each of the three cubes (d = 0.01, 0.05, 0.25):
  T     how much of the wall shows through the cube's front, per channel: the slope of
        cube pixel = T x wall + E over the stripe colours (and the dark post) behind it
  E     what the cube adds on top (scattered or emitted light, reflections): the intercept
  top   the cube's top face, front the lower part of its front (floor behind), as plain colours
  shad  the floor in the cube's shadow divided by the lit floor beside it
Global brightness differences between the two renderers mostly cancel in T and shad.

Where the cubes, stripes and shadows are on screen comes from two extra Magic Prism renders of
the same file: one with the cubes emptied, one with them opaque magenta.
"""
import argparse, glob, json, os, struct, subprocess, sys
import renderers
from PIL import Image
import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MATCH = os.path.join(ROOT, 'test-scenes', 'reference', 'match')
W, H = 270, 480
RENDER = None  # the render command, set from --renderer in main()


def linear(img):
    """8-bit display pixels to linear radiance: undo gamma 2.2 and the ACES fit."""
    y = np.clip((np.asarray(img, dtype=np.float64) / 255.0) ** 2.2, 0, 0.999)
    a, b, c = 2.43 * y - 2.51, 0.59 * y - 0.03, 0.14 * y
    return (-b - np.sqrt(np.maximum(b * b - 4 * a * c, 0))) / (2 * a)


def chunks(data):
    """The children of MAIN as [id, content] (none of them has children of its own)."""
    out, i = [], 20
    while i < len(data):
        cid = data[i:i + 4]
        n, m = struct.unpack('<ii', data[i + 4:i + 12])
        out.append([cid, data[i + 12:i + 12 + n]])
        i += 12 + n + m
    return out


def write(path, cs):
    body = b''.join(c + struct.pack('<ii', len(d), 0) + d for c, d in cs)
    open(path, 'wb').write(b'VOX ' + struct.pack('<i', 200) + b'MAIN' + struct.pack('<ii', 0, len(body)) + body)


def dict_bytes(d):
    out = struct.pack('<i', len(d))
    for k, v in d.items():
        out += struct.pack('<i', len(k)) + k.encode() + struct.pack('<i', len(v)) + v.encode()
    return out


def variant(src, dst, empty=False, material=None, colour=None, each=None):
    """A copy of a media scene with its cubes emptied, or their material / palette colour replaced.
    `each` is a list of three dicts merged into `material`, one per cube."""
    cs = chunks(open(src, 'rb').read())
    cube = False
    for c in cs:
        if c[0] == b'SIZE':
            cube = struct.unpack('<iii', c[1]) == (14, 14, 14)
        elif c[0] == b'XYZI' and cube and empty:
            c[1] = struct.pack('<i', 0)
        elif c[0] == b'MATL' and material is not None:
            mid = struct.unpack('<i', c[1][:4])[0]
            if 20 <= mid <= 22:
                d = dict(material)
                if each:
                    d.update(each[mid - 20])
                c[1] = struct.pack('<i', mid) + dict_bytes(d)
        elif c[0] == b'RGBA' and colour is not None:
            p = bytearray(c[1])
            for mid in (20, 21, 22):
                p[(mid - 1) * 4:(mid - 1) * 4 + 3] = bytes(colour)
            c[1] = bytes(p)
    write(dst, cs)


def render(vox, png, samples, sets, denoise=True):
    cmd = RENDER + [vox, png, '--samples', str(samples), '--set', 'cam.slot=0']
    for s in sets:
        cmd += ['--set', s]
    cmd += ['--set', f'out.resolution={W}x{H}', '--set', 'out.previewScale=1']
    if not denoise:
        cmd += ['--set', 'dn.enabled=false']
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if p.returncode != 0:
        sys.exit(p.stderr[-600:])


def erode(m, n):
    for _ in range(n):
        m = m & np.roll(m, 1, 0) & np.roll(m, -1, 0) & np.roll(m, 1, 1) & np.roll(m, -1, 1)
    return m


def layout(out, samples):
    """Screen regions shared by every media scene (same geometry and camera)."""
    cache = os.path.join(out, 'layout.npz')
    if os.path.exists(cache):
        return dict(np.load(cache))
    src = os.path.join(MATCH, 'media-cloud-absorb.vox')
    e_vox, m_vox = os.path.join(out, 'empty.vox'), os.path.join(out, 'mask.vox')
    variant(src, e_vox, empty=True)
    variant(src, m_vox, material={'_type': '_diffuse'}, colour=(255, 0, 255))
    render(e_vox, os.path.join(out, 'empty.png'), max(samples, 128), [])
    render(m_vox, os.path.join(out, 'mask.png'), max(samples, 128), [])
    e = linear(Image.open(os.path.join(out, 'empty.png')).convert('RGB'))
    m = linear(Image.open(os.path.join(out, 'mask.png')).convert('RGB'))
    cubes = (m[..., 1] < 0.35 * np.minimum(m[..., 0], m[..., 2])) & (m[..., 0] > 0.02)
    r, g, b = e[..., 0], e[..., 1], e[..., 2]
    lum = e.mean(-1)
    ys = np.where(cubes.any(1))[0]
    wall_rows = np.zeros((H, W), bool)
    # The wall is the striped band; find it as the rows where red stripes exist.
    red = (r > 2.5 * g) & (r > 2.5 * b)
    green = (g > 1.6 * r) & (g > 1.4 * b)
    blue = (b > 1.8 * r) & (b > 1.3 * g)
    rows = np.where(red.sum(1) > 20)[0]
    wall_rows[rows.min():rows.max() + 1] = True
    grey = ~red & ~green & ~blue & (np.abs(r - b) < 0.12 * lum + 0.004)
    med = np.median(lum[wall_rows & grey])
    white = wall_rows & grey & (lum > 0.6 * med)
    post = wall_rows & grey & (lum < 0.35 * med)
    cls = np.zeros((H, W), np.uint8)  # 1 red 2 white 3 blue 4 green 5 post 6 floor
    for i, k in enumerate((red & wall_rows, white, blue & wall_rows, green & wall_rows, post)):
        cls[erode(k, 1)] = i + 1
    floor = np.zeros((H, W), bool)
    floor[rows.max() + 3:] = True
    floor &= grey & (lum > 0.25)
    cls[erode(floor, 1)] = 6
    ident = np.zeros((H, W), np.uint8)
    xs = np.where(cubes.any(0))[0]
    cuts = [xs[0]] + [int((xs[i] + xs[i + 1]) / 2) for i in range(len(xs) - 1) if xs[i + 1] - xs[i] > 4] + [xs[-1] + 1]
    assert len(cuts) == 4, cuts
    part = np.zeros((H, W), np.uint8)  # 1 top face, 2 front
    for i in range(3):
        sel = np.zeros((H, W), bool)
        sel[:, cuts[i]:cuts[i + 1]] = True
        ident[erode(cubes & sel, 2)] = i + 1
    top_h = int(round((ys.max() - ys.min() + 1) * 0.175))
    part[ys.min():ys.min() + top_h - 1] = 1
    part[ys.min() + top_h + 2:] = 2
    # The cubes' shadows: floor that the opaque cubes darken.
    shadow = (cls == 6) & ~cubes & (m.mean(-1) < 0.6 * lum)
    sid = np.zeros((H, W), np.uint8)
    for i in range(3):
        sel = np.zeros((H, W), bool)
        lo = 0 if i == 0 else cuts[i] - (cuts[i] - cuts[i - 1]) // 2
        sel[:, lo:cuts[i + 1]] = True
        # A cube's shadow lies to its left; keep the part not under the next cube's silhouette.
        sid[erode(shadow & sel, 3) & (sid == 0)] = i + 1
    lit = erode((cls == 6) & (m.mean(-1) > 0.93 * lum) & ~cubes, 3)
    lit[:ys.max() - 6] = False
    lit[ys.max() + 30:] = False
    res = {'cls': cls, 'ident': ident, 'part': part, 'sid': sid, 'lit': lit}
    np.savez(cache, **res)
    dbg = np.zeros((H, W, 3), np.uint8)
    dbg[..., 0] = cls * 40
    dbg[..., 1] = ident * 80 + sid * 40
    dbg[..., 2] = part * 100 + lit * 55
    Image.fromarray(dbg).save(os.path.join(out, 'layout.png'))
    return res


NAMES = ['red', 'white', 'blue', 'green', 'post']


def measure(img, L):
    x = linear(img)
    res = []
    for i in (1, 2, 3):
        cube = L['ident'] == i
        pts_bg, pts_c = [], []
        for c in range(1, 6):
            bgm = (L['cls'] == c) & (L['ident'] == 0) & (L['sid'] == 0)
            cm = cube & (L['cls'] == c) & (L['part'] == 2)
            if cm.sum() < 12 or bgm.sum() < 12:
                continue
            rows = np.where(cm.any(1))[0]
            band = np.zeros_like(bgm)
            band[rows.min():rows.max() + 1] = True
            if (bgm & band).sum() < 12:
                continue
            pts_bg.append(np.median(x[bgm & band], 0))
            pts_c.append(np.median(x[cm], 0))
        bg, cu = np.array(pts_bg), np.array(pts_c)
        T, E = np.zeros(3), np.zeros(3)
        for ch in range(3):
            A = np.stack([bg[:, ch], np.ones(len(bg))], 1)
            sol = np.linalg.lstsq(A, cu[:, ch], rcond=None)[0]
            T[ch], E[ch] = sol
        top = np.median(x[cube & (L['part'] == 1)], 0)
        fm = cube & (L['cls'] == 6) & (L['part'] == 2)
        front = np.median(x[fm], 0) if fm.sum() > 10 else np.full(3, np.nan)
        lit = np.median(x[L['lit']], 0)
        sm = L['sid'] == i
        shad = np.median(x[sm], 0) / lit if sm.sum() > 10 else np.full(3, np.nan)
        res.append({'T': T, 'E': E, 'top': top, 'front': front, 'shad': shad, 'lit': lit})
    return res


def fmt(v):
    return ' '.join(f'{a:6.3f}' for a in v)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--only', default='')
    ap.add_argument('--samples', type=int, default=64)
    ap.add_argument('--out', default='match-out/probe')
    ap.add_argument('--set', action='append', default=[])
    ap.add_argument('--vox', default='', help='measure this file with Magic Prism only (a variant made with --make)')
    ap.add_argument('--make', default='', help='write a variant: out.vox:source-scene:{"_type":...}[:r,g,b]')
    ap.add_argument('--no-render', action='store_true', help='reuse the Magic Prism images already in --out')
    ap.add_argument('--no-denoise', action='store_true')
    ap.add_argument('--json', default='')
    ap.add_argument('--renderer', default='rust', choices=['rust', 'node'],
                    help='rust (default): rust/target/release/prism; node: the headless TypeScript renderer (.build/render.mjs)')
    ap.add_argument('--no-build', action='store_true', help="don't rebuild prism, use the binary that is there")
    a = ap.parse_args()
    global RENDER
    out = a.out if os.path.isabs(a.out) else os.path.join(ROOT, a.out)
    os.makedirs(out, exist_ok=True)
    if a.make:
        dst, src, rest = a.make.split(':', 2)
        mat, _, col = rest.rpartition(':') if rest.rstrip().endswith(tuple('0123456789')) and '}:' in rest else (rest, '', '')
        variant(os.path.join(MATCH, src + '.vox'), dst, material=json.loads(mat), colour=tuple(int(c) for c in col.split(',')) if col else None)
        return
    if not a.no_render or a.vox or not os.path.exists(os.path.join(out, 'layout.npz')):
        RENDER = renderers.command(a.renderer, build=not a.no_build)
    L = layout(out, a.samples)
    allres = {}
    if a.vox:
        png = os.path.join(out, os.path.basename(a.vox) + '.png')
        render(a.vox, png, a.samples, a.set, not a.no_denoise)
        for i, r in enumerate(measure(Image.open(png).convert('RGB'), L)):
            print(f"  cube{i + 1}  T {fmt(r['T'])}  E {fmt(r['E'])}  top {fmt(r['top'])}  front {fmt(r['front'])}  shad {fmt(r['shad'])}")
        return
    only = [s for s in a.only.split(',') if s]
    for ref in sorted(glob.glob(os.path.join(MATCH, 'media-*.magicavoxel.png'))):
        name = os.path.basename(ref)[:-len('.magicavoxel.png')]
        if only and not any(o in name for o in only):
            continue
        side = os.path.join(MATCH, name + '.settings.json')
        sets = json.load(open(side)) if os.path.exists(side) else {}
        vox = os.path.join(MATCH, sets.pop('vox', name + '.vox'))
        extra = [f'{k}={v}' for k, v in sets.items() if not k.startswith('_') and k != 'cam.slot'] + a.set
        png = os.path.join(out, name + '.png')
        if not a.no_render:
            render(vox, png, a.samples, extra, not a.no_denoise)
        mv = measure(Image.open(ref).convert('RGB').resize((W, H), Image.BOX), L)
        us = measure(Image.open(png).convert('RGB'), L)
        print(f'{name}   (lit floor: MagicaVoxel {fmt(mv[0]["lit"])}  Prism {fmt(us[0]["lit"])})')
        for i in range(3):
            for who, r in (('MV', mv[i]), ('us', us[i])):
                print(f"  d={['0.01', '0.05', '0.25'][i]} {who}  T {fmt(r['T'])}  E {fmt(r['E'])}  top {fmt(r['top'])}  front {fmt(r['front'])}  shad {fmt(r['shad'])}")
        allres[name] = {'mv': [{k: v.tolist() for k, v in r.items()} for r in mv], 'us': [{k: v.tolist() for k, v in r.items()} for r in us]}
    if a.json:
        json.dump(allres, open(a.json, 'w'), indent=1)


if __name__ == '__main__':
    main()
