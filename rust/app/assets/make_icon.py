# Magic Mirror's icon: an isometric voxel cube in the app's blue on its dark tile, with a
# mirror-like glint across the top face. Drawn large and scaled down for each size.
from PIL import Image, ImageDraw, ImageFilter
import math, sys
S = 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
# Tile.
r = 200
d.rounded_rectangle([40, 40, S - 40, S - 40], radius=r, fill=(29, 30, 34, 255))
cx, cy, a = S / 2, S / 2 + 40, 300  # centre and edge length
c30, s30 = math.cos(math.radians(30)), math.sin(math.radians(30))
top = (cx, cy - a)
left = (cx - a * c30, cy - a * s30)
right = (cx + a * c30, cy - a * s30)
mid = (cx, cy)
bl = (cx - a * c30, cy + a * s30)
br = (cx + a * c30, cy + a * s30)
bottom = (cx, cy + a)
# Faces: top light blue, left the accent, right deep.
d.polygon([top, right, mid, left], fill=(120, 214, 248, 255))
d.polygon([left, mid, bottom, bl], fill=(16, 183, 240, 255))
d.polygon([mid, right, br, bottom], fill=(10, 110, 168, 255))
# Voxel seams: split each face into 2×2.
def lerp(p, q, t): return (p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t)
seam = (29, 30, 34, 255)
w = 14
for (p0, p1, p2, p3) in [(top, right, mid, left), (left, mid, bottom, bl), (mid, right, br, bottom)]:
    d.line([lerp(p0, p1, .5), lerp(p3, p2, .5)], fill=seam, width=w)
    d.line([lerp(p0, p3, .5), lerp(p1, p2, .5)], fill=seam, width=w)
for (p, q) in [(left, mid), (mid, right), (mid, bottom)]:
    d.line([p, q], fill=seam, width=w)
# Glint across the top face.
g = Image.new("L", (S, S), 0)
gd = ImageDraw.Draw(g)
gd.polygon([lerp(top, left, .25), lerp(top, left, .42), lerp(right, mid, .58), lerp(right, mid, .41)], fill=200)
g = g.filter(ImageFilter.GaussianBlur(6))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).polygon([top, right, mid, left], fill=255)
from PIL import ImageChops
g = ImageChops.multiply(g, mask)
img.paste(Image.new("RGBA", (S, S), (255, 255, 255, 255)), (0, 0), g)
img.save("icon-1024.png")
img.resize((256, 256), Image.LANCZOS).save("icon.png")
img.resize((256, 256), Image.LANCZOS).save("icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
