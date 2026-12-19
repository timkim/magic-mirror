# Magic Mirror's icon: an ornate voxel wall mirror (blue glass with glints, a gold rim, and gold
# webbing round it like a spider's web), path traced by prism and set on the app's dark tile.
#
#   python3 rust/app/assets/make_icon.py        (needs rust/target/release/prism, Pillow, numpy)
#
# Writes, beside this file: icon.vox (the model: open it in Magic Mirror to edit the design by
# hand, then run with --from-vox to re-render it), icon.png (256), icon.ico (16 to 256), and
# connector/icon.png (512).
# Model axes: x right, y depth (the glass faces -y), z up.
import sys, os, math, struct, subprocess, tempfile, pathlib
import numpy as np

GLASS, GOLD, GOLD_HI, GEM, BACK, G1, G2, G3, GLINT = 1, 2, 3, 4, 5, 6, 7, 8, 9
PALETTE = {GLASS: (196, 226, 246), GOLD: (214, 150, 40), GOLD_HI: (255, 214, 110), GEM: (16, 183, 240), BACK: (120, 84, 30),
           G1: (150, 226, 250), G2: (40, 190, 242), G3: (12, 118, 180), GLINT: (245, 252, 255)}
MATL = {
    GLASS: {'_type': '_metal', '_metal': 1, '_rough': 0.02, '_weight': 1},
    GOLD: {'_type': '_metal', '_metal': 0.45, '_rough': 0.45, '_weight': 0.45},
    GOLD_HI: {'_type': '_metal', '_metal': 0.45, '_rough': 0.35, '_weight': 0.45},
    GEM: {'_type': '_emit', '_emit': 0.3, '_flux': 1, '_weight': 0.3},
    BACK: {'_type': '_diffuse'},
    G1: {'_type': '_diffuse'},
    G2: {'_type': '_diffuse'},
    G3: {'_type': '_diffuse'},
    GLINT: {'_type': '_emit', '_emit': 0.12, '_flux': 1, '_weight': 0.12},
}

def wstr(s): s = s.encode(); return struct.pack('<i', len(s)) + s
def wdict(d): return struct.pack('<i', len(d)) + b''.join(wstr(k) + wstr(str(v)) for k, v in d.items())
def chunk(cid, body, kids=b''): return cid + struct.pack('<ii', len(body), len(kids)) + body + kids

def save(path, vol):
    sx, sy, sz = vol.shape
    xs, ys, zs = np.nonzero(vol)
    vox = np.stack([xs, ys, zs, vol[xs, ys, zs]], 1).astype(np.uint8)
    kids = chunk(b'SIZE', struct.pack('<iii', sx, sy, sz)) + chunk(b'XYZI', struct.pack('<i', len(vox)) + vox.tobytes())
    rgba = bytearray()
    for i in range(1, 257):
        r, g, b = PALETTE.get(i, (75, 75, 75)); rgba += bytes([r, g, b, 255])
    kids += chunk(b'RGBA', bytes(rgba))
    for i, m in MATL.items(): kids += chunk(b'MATL', struct.pack('<i', i) + wdict(m))
    open(path, 'wb').write(b'VOX ' + struct.pack('<i', 200) + chunk(b'MAIN', b'', kids))
    print(path, vol.shape, len(vox), 'voxels')

def mirror(variant):
    hand = variant == 'hand'
    a, b = (15, 19) if hand else (16, 22)        # glass radii (x, z)
    web = 13                                      # how far the webbing reaches past the rim
    spokes = 12
    pad = web + 3
    W, D = 2 * (a + pad) + 1, 11
    handle = 30 if hand else 0
    H = 2 * (b + pad) + 1 + handle
    cx, cz = W // 2, handle + b + pad
    vol = np.zeros((W, D, H), np.uint8)
    X, Z = np.meshgrid(np.arange(W) - cx, np.arange(H) - cz, indexing='ij')
    re = np.sqrt((X / a) ** 2 + (Z / b) ** 2)
    th = np.arctan2(Z / b, X / a)                 # angle on the stretched circle: even spacing round the rim
    R = np.where(re > 1e-6, np.hypot(X, Z) / np.maximum(re, 1e-6), min(a, b))     # rim radius along this ray
    d = (re - 1) * R                              # distance past the rim, in voxels
    step = 2 * math.pi / spokes
    k = np.round((th - math.pi / 2) / step)
    off = (th - math.pi / 2) - k * step           # angle from the nearest spoke (one points straight up)
    t = off / step + 0.5                          # 0..1 between spoke mid-gaps
    across = np.abs(off) * np.hypot(X, Z)         # voxels sideways from the spoke
    sag = np.abs(np.sin(math.pi * (off / step)))  # 0 on a spoke, 1 midway
    def put(mask, colour, y0, y1): vol[:, y0:y1, :][np.repeat(mask[:, None, :], y1 - y0, 1)] = colour
    # Glass, and a backing plate behind it.
    put(re <= 1, BACK, 5, 7)
    put(re <= 1, GLASS, 3, 5)
    # The glass face: light at the top left running to deep blue at the bottom right, with two glints.
    diag = (X / a - Z / b) / 2                     # -1 top left .. 1 bottom right
    face = np.where(diag < -0.25, G1, np.where(diag < 0.35, G2, G3))
    band = (X / a + Z / b)                         # runs across the diagonal
    glint = ((np.abs(diag + 0.42) < 0.09) & (np.abs(band) < 0.75)) | ((np.abs(diag + 0.16) < 0.045) & (np.abs(band - 0.1) < 0.5))
    face = np.where(glint, GLINT, face)
    for c in (G1, G2, G3, GLINT): put((re <= 1) & (face == c), c, 3, 4)
    # Webbing: spokes, two sagging threads, beads on the spoke tips.
    put((d >= 2) & (d <= web) & (across < 1.1), GOLD, 3, 7)
    for reach, dip in ((web - 0.2, 3.2), (web - 6.5, 1.8)):
        put((np.abs(d - (reach - dip * sag)) < 1.1), GOLD, 3, 7)
    put((np.abs(d - web) < 2.2) & (across < 2.4), GOLD_HI, 2, 8)
    # Rim: a raised ring round the glass, with a bright inner lip.
    put((d >= 0) & (d < 3.2), GOLD, 2, 8)
    put((d >= 0) & (d < 1.2), GOLD_HI, 1, 8)
    # Crest gem at the top, and a smaller one at the bottom.
    top = (np.hypot(X, Z - (b + web)) < 2.6)
    put(np.hypot(X, Z - (b + web)) < 3.6, GOLD_HI, 2, 8); put(top, GEM, 1, 8)
    if hand:
        zz = Z + b                                 # 0 at the rim's lowest point, negative down the handle
        hw = 2.2 + 1.6 * np.cos((zz + 3) / handle * math.pi * 2) ** 2  # a turned handle
        hmask = (zz < -1) & (zz > -(handle + web - 4)) & (np.abs(X) < hw)
        put(hmask, GOLD, 3, 8)
        put(hmask & (np.abs(X) < hw - 1.6), GOLD_HI, 2, 8)
        put(np.hypot(X, zz + handle + web - 5) < 3.4, GOLD_HI, 2, 9)
    else:
        put(np.hypot(X, Z + (b + web)) < 2.8, GOLD_HI, 2, 8); put(np.hypot(X, Z + (b + web)) < 1.8, GEM, 1, 8)
    return vol


def render(prism, vox, png, extra, samples):
    cam = ['--set', 'out.resolution=1024x1024', '--set', 'out.previewScale=1', '--set', 'ground.enabled=false', '--set', 'cam.yaw=-112',
           '--set', 'cam.pitch=10', '--set', 'cam.distance=215', '--set', 'cam.target=[0,0,0]', '--set', 'cam.fov=30']
    subprocess.run([prism, 'render', vox, png, '--samples', str(samples), *cam, *extra], check=True, capture_output=True)

def main():
    global PALETTE, MATL
    here = pathlib.Path(__file__).resolve().parent
    root = here.parents[2]
    prism = str(root / 'rust' / 'target' / 'release' / ('prism.exe' if os.name == 'nt' else 'prism'))
    tmp = pathlib.Path(tempfile.mkdtemp())
    vox = here / 'icon.vox'
    if '--from-vox' not in sys.argv:
        save(vox, mirror('wall'))
    # The picture.
    render(prism, str(vox), str(tmp / 'beauty.png'), ['--set', 'sun.yaw=20', '--set', 'sun.pitch=45', '--set', 'sun.intensity=1.0',
                                                      '--set', 'sky.intensity=0.45', '--set', 'rt.misReflect=true'], 400)
    # Its cut-out: the same voxels, every colour glowing white, on black.
    data = bytearray(vox.read_bytes())
    i = data.index(b'RGBA'); data[i + 12:i + 12 + 1024] = bytes([255, 255, 255, 255]) * 256
    while b'MATL' in data: data = data[:data.index(b'MATL')]
    kids = bytes(data[20:]) + b''.join(chunk(b'MATL', struct.pack('<i', k) + wdict({'_type': '_emit', '_emit': 1, '_flux': 2, '_weight': 1})) for k in range(1, 256))
    (tmp / 'matte.vox').write_bytes(b'VOX ' + struct.pack('<i', 200) + b'MAIN' + struct.pack('<ii', 0, len(kids)) + kids)
    render(prism, str(tmp / 'matte.vox'), str(tmp / 'matte.png'), ['--set', 'sun.enabled=false', '--set', 'sky.intensity=0', '--set', 'bg.mode=color',
                                                                   '--set', 'bg.color=[0,0,0]', '--set', 'dn.enabled=false'], 32)
    from PIL import Image, ImageDraw, ImageFilter
    rgb = Image.open(tmp / 'beauty.png').convert('RGB')
    a = Image.open(tmp / 'matte.png').convert('L').point(lambda v: min(255, int(v * 1.6)))
    cut = rgb.copy(); cut.putalpha(a)
    cut = cut.crop(a.point(lambda v: 255 if v > 40 else 0).getbbox())
    S = 1024
    tile = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(tile).rounded_rectangle([40, 40, S - 40, S - 40], radius=200, fill=(29, 30, 34, 255))
    k = min(780 / cut.width, 780 / cut.height)
    cut = cut.resize((round(cut.width * k), round(cut.height * k)), Image.LANCZOS)
    x, y = (S - cut.width) // 2, (S - cut.height) // 2
    shadow = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    shadow.paste((0, 0, 0, 150), (x + 10, y + 18), cut.split()[3])
    shadow = shadow.filter(ImageFilter.GaussianBlur(16))
    out = Image.alpha_composite(tile, Image.composite(shadow, Image.new('RGBA', (S, S), (0, 0, 0, 0)), tile.split()[3]))
    out.alpha_composite(cut, (x, y))
    out.resize((256, 256), Image.LANCZOS).save(here / 'icon.png')
    out.resize((256, 256), Image.LANCZOS).save(here / 'icon.ico', sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    out.resize((512, 512), Image.LANCZOS).save(root / 'connector' / 'icon.png')
    print('wrote icon.vox, icon.png, icon.ico and connector/icon.png')

if __name__ == '__main__':
    main()
