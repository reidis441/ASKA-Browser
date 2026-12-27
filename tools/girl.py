"""Картинка стартовой страницы: обрезает надпись справа и продолжает фон. Сам рисунок не меняется.
python tools/girl.py исходник.jpg assets/girl.jpg"""
import sys
from PIL import Image, ImageFilter
im = Image.open(sys.argv[1]).convert('L'); W, H = im.size
K = H / 414; CUT, OUT = round(412.6 * K), round(470 * K)
o = Image.new('L', (OUT, H)); o.paste(im.crop((0, 0, CUT, H)), (0, 0))
px = im.load(); q = o.load()
col = [sorted(px[x, y] for x in range(CUT - 10, CUT))[7] for y in range(H)]
for y in range(H):
    a = sorted(col[max(0, y - 60):y + 61]); a = a[len(a) // 2:]; b = sum(a) / len(a); e = px[CUT - 1, y]
    for x in range(CUT, OUT):
        t = min(1.0, (x - CUT + 1) / 24); q[x, y] = int(e * (1 - t) + b * t + 0.5)
o.save(sys.argv[2], quality=93, optimize=True); print(o.size)
