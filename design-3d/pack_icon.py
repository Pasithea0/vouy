"""Composes the app icon from the Blender render: pack_icon.py RENDER.png OUT.png"""
import sys
import numpy as np
from PIL import Image, ImageFilter

N, IN = 2048, 1648  # Apple's grid: an 824 px tile on a 1024 px canvas
yy, xx = np.mgrid[0:IN, 0:IN].astype(float)
u, v = xx / IN, yy / IN
stops = [(0, (150, 218, 255)), (.22, (70, 162, 255)), (.55, (24, 92, 240)), (1, (10, 32, 130))]
rgb = np.stack([np.interp(v, [s[0] for s in stops], [s[1][c] for s in stops]) for c in range(3)], -1)
glow = np.exp(-(((u - .5) / .42) ** 2 + ((v - .24) / .30) ** 2))[..., None]
rgb = rgb + (np.array([205, 240, 255]) - rgb) * glow * .55
tile = Image.fromarray(np.clip(rgb, 0, 255).astype("uint8")).convert("RGBA")
vouy = Image.open(sys.argv[1]).convert("RGBA").resize((IN, IN), Image.LANCZOS)
# Deeper fur keeps the eyes readable at 16 px; whites stay white.
f = np.asarray(vouy).astype(float); lum = f[..., :3].max(-1, keepdims=True) / 255
f[..., :3] *= np.clip(lum, .02, 1) ** .75 * (1 - .35 * np.clip((v[..., None] - .62) / .38, 0, 1) * (lum < .85))
f[..., :3] *= np.where(lum < .85, np.array([.86, .97, 1.16]), 1.); vouy = Image.fromarray(np.clip(f, 0, 255).astype("uint8"))
shade = Image.new("RGBA", (IN, IN), (4, 18, 80, 0)); shade.putalpha(vouy.getchannel("A").filter(ImageFilter.GaussianBlur(60)).point(lambda a: int(a * .55)))
tile.alpha_composite(shade); tile.alpha_composite(vouy)
d = (np.abs(2 * u - 1) ** 5 + np.abs(2 * v - 1) ** 5) ** .2  # superellipse
mask = np.clip((1 - d) * IN / 2 + .5, 0, 1)
rim = np.clip(1 - (1 - d) * IN / 2 / 9, 0, 1) * (1 - v) ** 2 * .55
px = np.asarray(tile).astype(float); px[..., :3] += (255 - px[..., :3]) * rim[..., None]; px[..., 3] = mask * 255
out = Image.new("RGBA", (N, N)); at = (N - IN) // 2
drop = Image.new("RGBA", (N, N)); m = Image.new("L", (N, N)); m.paste(Image.fromarray((mask * 255).astype("uint8")), (at, at + 18))
drop.putalpha(m.filter(ImageFilter.GaussianBlur(24)).point(lambda a: int(a * .30)))
out.alpha_composite(drop); out.alpha_composite(Image.fromarray(px.astype("uint8")), (at, at))
out.resize((1024, 1024), Image.LANCZOS).save(sys.argv[2])
