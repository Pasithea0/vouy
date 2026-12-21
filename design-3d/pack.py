"""Packs rendered frames into app/assets/character/<look>-<action>.pack. Usage: pack.py FRAMES_DIR [quality]"""
import collections, pathlib, struct, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
src = pathlib.Path(sys.argv[1]); q = sys.argv[2] if len(sys.argv) > 2 else "80"
out = pathlib.Path(__file__).resolve().parent.parent / "app/assets/character"; out.mkdir(parents=True, exist_ok=True)
clips = collections.defaultdict(list)
for p in sorted(src.glob("*.png")): clips[p.stem.rsplit("-", 1)[0]].append(p)
with tempfile.TemporaryDirectory() as t:
    def enc(p):
        o = pathlib.Path(t) / (p.stem + ".webp")
        subprocess.run(["cwebp", "-quiet", "-q", q, "-alpha_q", "85", "-m", "6", str(p), "-o", str(o)], check=True); return o.read_bytes()
    with ThreadPoolExecutor(4) as ex:
        for name, ps in clips.items():
            f = list(ex.map(enc, ps)); step = int(ps[1].stem[-3:]) - int(ps[0].stem[-3:]) if len(ps) > 1 else 1
            (out / f"{name}.pack").write_bytes(b"VSPR" + struct.pack("<HH", 24 // step, len(f)) + b"".join(struct.pack("<I", len(x)) for x in f) + b"".join(f))
            print(f"{name}: {len(f)} frames, {sum(map(len, f)) // 1024} KB, {24 // step} fps")
