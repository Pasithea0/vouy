"""Makes the filled version of each sidebar icon, shown only while its page is
open. The shapes come from the outline icons, so both always match.
Run: python3 design-3d/active_icons.py
"""
import pathlib, re

DIR = pathlib.Path(__file__).parent.parent / "app/assets/icons"
# Shape number in the outline file and how to paint it, in order:
# b solid body, s line, k line cut out of the body, h hole, g hole with a gap.
SPEC = {
    "list": "1b 0k", "tides": "1b 2k 0s 3g 3b 4k", "crew": "0b 2b 1s 3s", "puzzle": "0b",
    "s-general": "1b 0h", "import-stack": "0b", "s-shortcuts": "0b 1s 2k 3k 4k 5k", "s-providers": "0b 1s",
    "s-about": "0b 1k 2k", "ext-addons": "0b", "pet": "0b 1b 2k", "mem-leaf": "0b",
}
PAINT = {
    "b": 'fill="#fff" stroke="#fff"', "s": 'fill="none" stroke="#fff"', "k": 'fill="none" stroke="#000"',
    "h": 'fill="#000" stroke="none"', "g": 'fill="#000" stroke="#000" stroke-width="4.5"',
}
# Icons whose body and details share one path are split by hand.
SPLIT = {
    "ext-server": [("M5 3h14q2 0 2 2v3q0 2-2 2H5q-2 0-2-2V5q0-2 2-2ZM5 14h14q2 0 2 2v3q0 2-2 2H5q-2 0-2-2v-3q0-2 2-2Z", "b"), ("M7 6.5h2m7 0h1M7 17.5h2m7 0h1", "k")],
    "ext-skills": [("M12 6.5c-1.8-1.4-4.2-2-7-2A1.5 1.5 0 0 0 3.5 6v11.5A1.500 1.5 0 0 0 5 19c2.8 0 5.2.6 7 2 1.8-1.4 4.2-2 7-2a1.5 1.5 0 0 0 1.500-1.5V6A1.5 1.5 0 0 0 19 4.500c-2.800 0-5.200.600-7 2Z", "b"), ("M12 6.500V21M7 9.500h2.500M7 13h2.500M14.500 9.500H17M14.500 13H17", "k")],
    "ext-join": [("M3 9h8v3a4 4 0 01-8 0zM13 9a4 4 0 018 0v4h-8z", "b"), ("M5 9V5m4 4V5M7 16v1a5 5 0 0010 0v-2", "s")],
    "ext-agents": [("M3 20v-1a6 6 0 0112 0v1zM9 4a3.500 3.500 0 100 7 3.500 3.500 0 000-7Z", "b"), ("M16 5a3 3 0 010 6m1 3q4 0 4 6", "s")],
    "run-node": [("M12 2 21 7v10l-9 5-9-5V7Z", "b"), ("M10 8l6 4-6 4z", "h")],
    "s-appearance": [("M12 3a9 9 0 100 18 9 9 0 000-18Z", "s"), ("M12 3a9 9 0 010 18z", "b")],
    "s-usage": [("M3 3V13C3 16.800 3 18.700 4.200 19.800C5.300 21 7.200 21 11 21H21", "s"), ("M7 9h2v8H7zM12 5h2v12h-2zM17 13h2v4h-2z", "b")],
}

def shapes(name):
    svg = (DIR / f"{name}.svg").read_text()
    out = []
    for tag, body in re.findall(r"<(path|circle|ellipse)\b([^>]*?)/>", svg):
        geometry = re.findall(r'\b(?:d|cx|cy|r|rx|ry)="[^"]*"', body)
        out.append(f"<{tag} {' '.join(geometry)}")
    return out

for name in [*SPEC, *SPLIT]:
    if name in SPLIT:
        parts = [f'<path d="{d}" {PAINT[k]}/>' for d, k in SPLIT[name]]
    else:
        all_ = shapes(name)
        parts = [f"{all_[int(s[:-1])]} {PAINT[s[-1]]}/>" for s in SPEC[name].split()]
    (DIR / f"{name}-active.svg").write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">'
        '<g stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">' + "".join(parts) + '</g></mask><rect width="24" height="24" fill="currentColor" mask="url(#m)"/></svg>\n')
