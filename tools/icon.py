"""Рисует assets/aska.ico из знака ASKA (координаты 900x900)."""
import re, sys
from PIL import Image, ImageDraw
L = open('src/art.rs', encoding='utf8').read().split('pub const LOGO: &str = "')[1].split('"')[0]
def draw(n):
    k = 8; s = n * k; im = Image.new('RGBA', (s, s), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    d.rounded_rectangle((0, 0, s - 1, s - 1), s * 0.225, fill=(12, 13, 18, 255), outline=(60, 64, 76, 255), width=max(1, s // 90))
    z = s * 0.64 / 900; ox, oy = (s - 900 * z) / 2, (s - 814 * z) / 2 - 32 * z
    for p in L.split('Z'):
        v = [float(x) for x in re.findall(r'-?[\d.]+', p)]
        if v: d.polygon([(v[i] * z + ox, v[i + 1] * z + oy) for i in range(0, len(v), 2)], fill=(255, 255, 255, 255))
    return im.resize((n, n), Image.LANCZOS)
z = [16, 20, 24, 32, 40, 48, 64, 128, 256]
i = [draw(n) for n in z]; i[-1].save('assets/aska.ico', sizes=[(n, n) for n in z], append_images=i[:-1]); i[-1].save('assets/icon.png')
