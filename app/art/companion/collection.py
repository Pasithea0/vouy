from skimage.measure import marching_cubes
import numpy as np
from pathlib import Path
import struct

D = Path("app/art/companion/frames")
x, y, z = np.mgrid[-1.7:1.71:0.048, -1.7:1.71:0.048, -1.7:1.71:0.048].astype("f")


def ball(x0, y0, z0, w, h, d, r=0, p=2):
    u = x - x0
    t = y - y0
    a = u * np.cos(r) + t * np.sin(r)
    b = t * np.cos(r) - u * np.sin(r)
    return (
        (abs(a / w) ** p + abs(b / h) ** p + abs((z - z0) / d) ** p) ** (1 / p) - 1
    ) * min(w, h, d)


def join(a, b, k=0.08):
    return np.minimum(a, b) - np.maximum(k - abs(a - b), 0) ** 2 / (4 * k)


def bake(i, a):
    pts, tri, _, _ = marching_cubes(a, level=0)
    pts = pts * 0.048 - 1.7
    assert len(pts) < 65536 and abs(pts).max() < 1.65
    print(i, len(pts))
    (D / f"pal{i}.mesh").write_bytes(
        struct.pack("<I", len(pts))
        + np.round(pts * 18000).astype("<i2").tobytes()
        + tri.astype("<u2").tobytes()
    )


def leaves(a, top, count=3):
    for i in range(count):
        angle = (i - (count - 1) / 2) * 0.84
        a = join(
            a,
            ball(
                -0.149 * np.sin(angle),
                top + 0.15 * np.cos(angle),
                0.012,
                0.104,
                0.245,
                0.079,
                angle,
            ),
            0.047,
        )
    return a


for i in range(20):
    width = [0.765, 0.656, 0.594, 0.769, 0.64, 0.812, 0.663, 0.651][i % 8]
    a = ball(0, -0.407, 0.016, width, 0.638, 0.617, p=2.18)
    if i == 0:
        a = join(a, ball(0, 0.331, 0, 0.841, 0.879, 0.743), 0.324)
    else:
        skull = [0.84, 0.839, 0.718, 0.906, 0.923, 0.934, 0.822, 0.857][i % 8]
        a = join(a, ball(0, 0.492, 0, skull, 0.69, 0.723, p=2.29), 0.12)
        if i in [1, 3, 4, 7]:
            a = join(a, ball(0, 0.308, 0.647, 0.337, 0.226, 0.15), 0.096)
        if i == 4:
            a = join(a, ball(0.61, -0.58, -0.59, 0.357, 0.624, 0.288, -0.864), 0.115)
        if i == 2:
            a = join(a, ball(0, -0.674, -0.577, 0.229, 0.239, 0.229), 0.064)
    if i == 0:
        a = join(a, ball(0.094, 1.185, 0, 0.121, 0.289, 0.114, -0.84), 0.08)
    if i in (1, 2, 3, 4, 5, 6, 7):
        for s in [-1, 1]:
            if i == 1:
                a = join(
                    a,
                    ball(0.82 * s, 0.595, -0.051, 0.241, 0.584, 0.206, s * 0.439),
                    0.062,
                )
            if i == 2:
                a = join(
                    a, ball(0.368 * s, 1.158, 0, 0.19, 0.476, 0.152, -s * 0.275), 0.07
                )
            if i == 3:
                a = join(a, ball(0.531 * s, 1.009, 0, 0.258, 0.255, 0.184), 0.048)
            if i == 4:
                ear = ball(0.55 * s, 1.012, -0.013, 0.242, 0.335, 0.189, -s * 0.46)
                a = join(
                    a, np.maximum(ear, (abs(x) - 0.73) + (0.18 * (y - 1.0))), 0.125
                )
            if i == 5:
                a = join(a, ball(0.484 * s, 1.013, 0, 0.246, 0.266, 0.233), 0.097)
            if i == 6:
                a = join(a, ball(s * 0.63, 0.83, -0.076, 0.349, 0.377, 0.247), 0.033)
            if i == 7:
                a = join(
                    a,
                    ball(0.48 * s, 1.015, -0.095, 0.237, 0.323, 0.141, -s * 0.34),
                    0.122,
                )
    if i >= 8:
        if i == 8:
            a = ball(0, 0.02, 0, 0.856, 1.092, 0.705, p=2.6)
            a = join(a, ball(-0.05, 1.14, 0, 0.068, 0.232, 0.072, 0.28), 0.035)
            a = join(a, ball(0.177, 1.287, 0, 0.097, 0.245, 0.062, -1.2), 0.024)
        if i == 9:
            a = ball(0, -0.15, 0, 0.854, 1.036, 0.725)
            a = join(a, ball(0, 0.585, 0, 0.596, 0.68, 0.57), 0.29)
            a = join(a, ball(0.022, 1.298, 0, 0.061, 0.175, 0.059, -0.31))
        if i == 10:
            a = ball(0, 0.28, 0, 0.863, 0.846, 0.721)
            a = join(a, ball(0, -0.333, 0, 0.637, 0.781, 0.575), 0.32)
            a = leaves(a, 0.994, 5)
        if i == 11:
            a = leaves(ball(0, -0.189, 0, 0.858, 0.89, 0.762), 0.602)
        if i == 12:
            a = join(
                ball(0, 0.413, 0, 0.751, 0.644, 0.628),
                ball(0, -0.194, 0, 0.567, 0.944, 0.538),
                0.315,
            )
            a = leaves(a, 0.99, 5)
        if i == 13:
            a = leaves(ball(0, -0.123, 0, 1.006, 0.901, 0.81, p=2.32), 0.697, 5)
        if i == 14:
            a = ball(0, -0.435, 0, 0.623, 0.757, 0.551)
            a = join(a, ball(0, 0.287, 0, 0.786, 0.866, 0.699), 0.26)
            a = leaves(a, 1.015)
        if i == 15:
            a = ball(0, -0.25, 0, 0.686, 0.965, 0.627)
            for s in [-1, 0, 1]:
                a = join(
                    a,
                    ball(s * 0.49, 0.634 - 0.17 * abs(s), 0, 0.49, 0.59, 0.605),
                    0.145,
                )
        if i == 16:
            a = ball(0, -0.246, 0, 0.621, 0.901, 0.599)
            a = join(a, ball(0, 0.626, 0, 1.055, 0.688, 0.811), 0.066)
        if i == 17:
            a = ball(0, -0.13, 0, 0.91, 0.937, 0.721, p=2.44)
            for s in [-1, 0, 1]:
                a = join(
                    a,
                    ball(s * 0.52, -0.142, 0.232, 0.523, 0.933 - 0.084 * abs(s), 0.598),
                    0.082,
                )
            a = leaves(a, 0.717, 3)
        if i == 18:
            a = ball(0, -0.085, 0, 0.945, 0.948, 0.824)
            a = join(a, ball(0.169, 0.9, 0.034, 0.12, 0.295, 0.09, -1.0), 0.06)
        if i == 19:
            a = ball(0, -0.115, 0, 0.879, 1.013, 0.72, p=2.7)
            for s in [-1, 1]:
                a = join(a, ball(s * 0.686, 0.098, 0, 0.53, 0.608, 0.53), 0.18)
            a = join(a, ball(-0.077, 0.61, 0.036, 0.599, 0.584, 0.5), 0.21)
    for s in [-1, 1]:
        if i != 19:
            w = [
                0.747,
                0.687,
                0.622,
                0.763,
                0.665,
                0.799,
                0.68,
                0.679,
                0.835,
                0.79,
                0.73,
                0.831,
                0.611,
                0.954,
                0.7,
                0.65,
                0.608,
                0.99,
                0.886,
            ]
            arm = w[i]
            if i == 0:
                a = join(
                    a,
                    ball(s * 0.802, -0.368, 0.157, 0.176, 0.456, 0.245, s * 0.365),
                    0.15,
                )
                a = join(
                    a,
                    ball(s * 0.859, -0.558, 0.245, 0.151, 0.241, 0.219, s * 0.218),
                    0.115,
                )
            else:
                a = join(
                    a,
                    ball(
                        s * (arm + 0.041), -0.31, 0.185, 0.174, 0.34, 0.202, s * 0.46
                    ),
                    0.145,
                )
                a = join(
                    a,
                    ball(
                        s * (arm + 0.153), -0.456, 0.36, 0.21, 0.218, 0.212, s * 0.20
                    ),
                    0.074,
                )
        ankle = 0.316 if i in [0, 3, 5, 13, 17] else 0.273
        a = join(a, ball(s * ankle, -0.935, 0.035, 0.214, 0.211, 0.239), 0.109)
        a = join(
            a,
            ball(s * (ankle + 0.012), -1.089, 0.133, 0.23, 0.145, 0.278, p=2.05),
            0.14,
        )
    bake(i, a)
rng = np.random.default_rng(819)
y, x = np.mgrid[:256, :256]
pile = rng.normal(0, 1, (256, 256))
pile = pile + 0.53 * np.roll(pile, 1, 0) + 0.29 * np.roll(pile, 2, 0)
weave = np.cos((y + x) * np.pi / 4) * np.cos((y - x) * np.pi / 4)
tex = np.uint8(np.clip(128 + pile * 28 + weave * 27, 0, 255))
(D / "velour.bin").write_bytes(tex.tobytes())
