"""Builds and renders the Vouy character. Run with:
blender -b --python vouy_character.py -- --look vouy --action still --out DIR [--size 640] [--samples 64] [--frames a:b]"""
import bpy, sys, math, os, argparse
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

ap = argparse.ArgumentParser()
ap.add_argument("--look", default="vouy"); ap.add_argument("--action", default="still")
ap.add_argument("--out", required=True); ap.add_argument("--size", type=int, default=640)
ap.add_argument("--samples", type=int, default=64); ap.add_argument("--frames", default="")
ap.add_argument("--step", type=int, default=1); ap.add_argument("--hairs", type=int, default=150000)
ap.add_argument("--parts", default="", help="furs and clothes to render as separate layers, comma separated, or 'all'")
ap.add_argument("--actions", default="idle,work,happy")
A = ap.parse_args(sys.argv[sys.argv.index("--") + 1:])

# fur colour, tip colour, rim colour, extra, eye glow
LOOKS = {
    "vouy":   ((.010, .012, .018), (.05, .07, .12), (.16, .42, 1.), None),
    "scout":  ((.75, .20, .03), (1., .50, .16), (1., .45, .12), "visor"),
    "maker":  ((.03, .16, .75), (.18, .45, 1.), (.2, .55, 1.), "headphones"),
    "critic": ((.60, .58, .54), (.95, .93, .88), (1., .9, .75), "glasses"),
    "tester": ((.42, .62, .04), (.75, .95, .25), (.7, 1., .2), "antenna"),
    "writer": ((.62, .05, .16), (1., .28, .38), (1., .25, .4), "beret"),
    "keeper": ((.13, .06, .42), (.42, .28, .95), (.5, .35, 1.), "cap"),
}
# Plain furs for the wardrobe. Clothes are layers on top, so any fur can wear any of them.
FURS = {
    "fur-ink": LOOKS["vouy"][:3], "fur-orange": LOOKS["scout"][:3], "fur-blue": LOOKS["maker"][:3], "fur-snow": LOOKS["critic"][:3],
    "fur-lime": LOOKS["tester"][:3], "fur-red": LOOKS["writer"][:3], "fur-violet": LOOKS["keeper"][:3],
    "fur-pink": ((.85, .20, .42), (1., .58, .74), (1., .45, .7)),
    "fur-teal": ((.01, .36, .33), (.15, .80, .70), (.2, 1., .85)),
    "fur-gold": ((.85, .45, .02), (1., .78, .22), (1., .8, .25)),
    "fur-cocoa": ((.13, .05, .02), (.42, .20, .09), (1., .55, .3)),
    "fur-mint": ((.34, .66, .46), (.72, .98, .82), (.6, 1., .8)),
}
base, tip, rim, extra = LOOKS[A.look]
rng = np.random.default_rng(7)

bpy.ops.wm.read_factory_settings(use_empty=True)
S = bpy.context.scene
C = bpy.context

def mat(name, color, rough=.5, metal=0., coat=0., emit=None, sheen=0.):
    m = bpy.data.materials.new(name); m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    b.inputs["Coat Weight"].default_value = coat
    b.inputs["Sheen Weight"].default_value = sheen
    if emit:
        b.inputs["Emission Color"].default_value = (*color, 1)
        b.inputs["Emission Strength"].default_value = emit
    return m

def fur_mat():
    m = bpy.data.materials.new("fur"); m.use_nodes = True
    n, l = m.node_tree.nodes, m.node_tree.links
    n.clear()
    o = n.new("ShaderNodeOutputMaterial"); h = n.new("ShaderNodeBsdfHairPrincipled")
    h.parametrization = "COLOR"
    info = n.new("ShaderNodeHairInfo"); mix = n.new("ShaderNodeMix"); mix.data_type = "RGBA"
    cols = [s for s in mix.inputs if s.type == "RGBA"]
    cols[0].default_value = (*base, 1); cols[1].default_value = (*tip, 1)
    l.new(info.outputs["Intercept"], mix.inputs[0])
    l.new([s for s in mix.outputs if s.type == "RGBA"][0], h.inputs["Color"])
    h.inputs["Roughness"].default_value = .38
    h.inputs["Radial Roughness"].default_value = .5
    if "Random Color" in h.inputs: h.inputs["Random Color"].default_value = .15
    l.new(h.outputs[0], o.inputs[0])
    return m

FUR = fur_mat()
SKIN = mat("under", tuple(c * .6 for c in base), .9)

def paint(low, high, _rim):
    """Recolours the fur without growing it again."""
    mix = next(n for n in FUR.node_tree.nodes if n.type == "MIX"); cols = [q for q in mix.inputs if q.type == "RGBA"]
    cols[0].default_value = (*low, 1); cols[1].default_value = (*high, 1)
    SKIN.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (*(c * .6 for c in low), 1)

root = bpy.data.objects.new("root", None); S.collection.objects.link(root)

def shape(name, parts, voxel=.03, smooth=8):
    objs = []
    for (loc, r) in parts:
        bpy.ops.mesh.primitive_uv_sphere_add(segments=64, ring_count=40, location=loc)
        o = C.object; o.scale = r; objs.append(o)
    for o in objs: o.select_set(True)
    C.view_layer.objects.active = objs[0]
    if len(objs) > 1: bpy.ops.object.join()
    o = C.object; o.name = name
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    r = o.modifiers.new("r", "REMESH"); r.mode = "VOXEL"; r.voxel_size = voxel
    s = o.modifiers.new("s", "SMOOTH"); s.iterations = smooth; s.factor = .6
    bpy.ops.object.modifier_apply(modifier="r"); bpy.ops.object.modifier_apply(modifier="s")
    bpy.ops.object.shade_smooth(); o.data.materials.append(SKIN)
    bpy.ops.object.select_all(action="DESELECT")
    return o

def furry(o, count, length, keep=None, seed=1, comb=(0, 0, -.5)):
    g = np.random.default_rng(seed); me = o.data; me.calc_loop_triangles()
    v = np.array([x.co for x in me.vertices]); nv = np.array([x.normal for x in me.vertices])
    t = np.array([x.vertices for x in me.loop_triangles])
    a = np.linalg.norm(np.cross(v[t[:, 1]] - v[t[:, 0]], v[t[:, 2]] - v[t[:, 0]]), axis=1)
    i = g.choice(len(t), count, p=a / a.sum())
    u = g.random((count, 2)); f = u.sum(1) > 1; u[f] = 1 - u[f]
    w = np.stack([1 - u.sum(1), u[:, 0], u[:, 1]], 1)[..., None]
    p = (v[t[i]] * w).sum(1); n = (nv[t[i]] * w).sum(1); n /= np.linalg.norm(n, axis=1, keepdims=True)
    if keep is not None:
        k = keep(p); p, n = p[k], n[k]
    c = np.array(comb, float); tang = c - (n @ c)[:, None] * n
    # slow swirls make clumps read as real pelt instead of static noise
    s = np.stack([np.sin(p[:, 1] * 9 + p[:, 2] * 7), np.cos(p[:, 0] * 8 - p[:, 2] * 5), np.sin(p[:, 0] * 7 + p[:, 1] * 6)], 1) * .28
    d = n + tang * .9 + s + g.normal(0, .16, p.shape); d /= np.linalg.norm(d, axis=1, keepdims=True)
    L = (length * g.uniform(.65, 1.15, len(p)))[:, None]
    pts = np.stack([p - n * .004, p + (n * .7 + d * .3) * L * .35, p + (n * .35 + d * .65) * L * .7, p + d * L + c * L * .12], 1)
    cu = bpy.data.hair_curves.new(o.name + "_fur"); cu.add_curves([4] * len(p))
    cu.attributes["position"].data.foreach_set("vector", pts.astype(np.float32).ravel())
    rad = cu.attributes.get("radius") or cu.attributes.new("radius", "FLOAT", "POINT")
    rad.data.foreach_set("value", np.tile(np.array([.0026, .0022, .0015, .0003], np.float32), len(p)))
    cu.materials.append(FUR)
    h = bpy.data.objects.new(o.name + "_fur", cu); S.collection.objects.link(h); h.parent = o
    return h

body = shape("body", [((0, 0, .78), (1.04, .80, .80)), ((0, 0, .50), (1.07, .82, .52)),
                      ((-.10, .02, 1.70), (.27, .25, .30)), ((.23, .02, 1.63), (.19, .19, .21)), ((.03, .02, 1.50), (.33, .27, .20))], .028, 14)
body.parent = root
bvh = BVHTree.FromObject(body, C.evaluated_depsgraph_get())

def front(x, z, off=0.):
    hit = bvh.ray_cast(Vector((x, -4, z)), Vector((0, 1, 0)))
    y = hit[0].y if hit[0] else -.3
    return Vector((x, y - off, z))

# Eyes and smile use the exact logo outline.
def cubic(a, b, c, d, n): return [tuple((1-t)**3*a[k]+3*(1-t)**2*t*b[k]+3*(1-t)*t*t*c[k]+t**3*d[k] for k in (0, 1)) for t in np.linspace(0, 1, n, endpoint=False)]
def quad(a, b, c, n): return [tuple((1-t)**2*a[k]+2*(1-t)*t*b[k]+t*t*c[k] for k in (0, 1)) for t in np.linspace(0, 1, n, endpoint=False)]
def line(a, b, n): return [tuple(a[k]+(b[k]-a[k])*t for k in (0, 1)) for t in np.linspace(0, 1, n, endpoint=False)]
LEFT = quad((2, 7), (1, 3), (7, 5), 8) + line((7, 5), (33, 11), 26) + cubic((33, 11), (36, 24), (4, 23), (2, 7), 44)
FACE = 1.34 / 80
def place(p): return ((p[0] - 40) * FACE, .93 - (p[1] - 14) * FACE)

EYE = mat("eye", (1, 1, 1), .16, 0, 1., .9)
MOUTH = mat("mouth", (.92, .95, 1.), .2, 0, 1., .7)

def pillow(name, outline, m, bulge):
    P = np.array([place(p) for p in outline]); c = P.mean(0)
    rings = [1., .97, .9, .78, .6, .4, .2]
    def verts(openness):
        out = []
        for r in rings:
            for q in P:
                x, z = c + (q - c) * r
                z = c[1] + (z - c[1]) * openness
                out.append(front(x, z, .012 + bulge * math.sqrt(max(0, 1 - r * r))))
        out.append(front(c[0], c[1], .012 + bulge)); return out
    n = len(P); faces = []
    for k in range(len(rings) - 1):
        for i in range(n):
            j = (i + 1) % n; faces.append((k*n+i, k*n+j, (k+1)*n+j, (k+1)*n+i))
    for i in range(n): faces.append(((len(rings)-1)*n+i, (len(rings)-1)*n+(i+1) % n, len(rings)*n))
    me = bpy.data.meshes.new(name); me.from_pydata(verts(1), [], faces); me.materials.append(m)
    o = bpy.data.objects.new(name, me); S.collection.objects.link(o); o.parent = body
    for p in me.polygons: p.use_smooth = True
    o.shape_key_add(name="Basis"); k = o.shape_key_add(name="shut")
    for i, q in enumerate(verts(.07)): k.data[i].co = q
    s = o.modifiers.new("s", "SOLIDIFY"); s.thickness = .02
    return o

eyes = [pillow("eyeL", LEFT, EYE, .05), pillow("eyeR", [(80 - x, y) for x, y in LEFT], EYE, .05)]
sm = quad((31.6, 21.6), (40, 32.5), (48.4, 21.6), 24) + [(48.4, 21.6)]
cd = bpy.data.curves.new("smile", "CURVE"); cd.dimensions = "3D"; cd.bevel_depth = .034; cd.bevel_resolution = 8; cd.use_fill_caps = True
sp = cd.splines.new("POLY"); sp.points.add(len(sm) - 1)
for i, p in enumerate(sm): sp.points[i].co = (*front(*place(p), .02), 1)
smile = bpy.data.objects.new("smile", cd); S.collection.objects.link(smile); smile.parent = body; cd.materials.append(MOUTH)
for e in (0, -1):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=.034, location=front(*place(sm[e]), .02)); o = C.object; o.parent = body; o.data.materials.append(MOUTH); bpy.ops.object.shade_smooth()

# Fur is trimmed around the face so the logo stays crisp.
polys = [np.array([place(p) for p in q]) for q in (LEFT, [(80 - x, y) for x, y in LEFT])]
smp = np.array([place(p) for p in sm])
def inside(P, q):
    x, z = P[:, 0], P[:, 1]; r = np.zeros(len(P), bool); j = len(q) - 1
    for i in range(len(q)):
        c = ((q[i, 1] > z) != (q[j, 1] > z)) & (x < (q[j, 0]-q[i, 0])*(z-q[i, 1])/(q[j, 1]-q[i, 1]+1e-9)+q[i, 0]); r ^= c; j = i
    return r
def keep(p):
    P = p[:, [0, 2]]; f = p[:, 1] < 0; bad = np.zeros(len(p), bool)
    for q in polys:
        bad |= inside(P, q); bad |= (np.linalg.norm(P[:, None] - q[None, ::2], axis=2).min(1) < .022)
    low = P - np.array([0, .03]); bad |= np.linalg.norm(low[:, None] - (smp[None] - np.array([0, .0])), axis=2).min(1) < .05
    bad |= np.linalg.norm(P[:, None] - smp[None], axis=2).min(1) < .05
    return ~(bad & f)
furry(body, A.hairs, .075, keep)

hands = []
for sx in (-1, 1):
    h = shape(f"hand{sx}", [((0, 0, 0), (.20, .17, .19)), ((-sx * .13, -.05, .10), (.075, .07, .11))], .016, 8)
    h.location = (sx * 1.27, -.30, .52); h.rotation_euler = (0, sx * .35, 0); h.parent = root
    furry(h, A.hairs // 9, .05, None, 3); hands.append(h)
feet = []
for sx in (-1, 1):
    f = shape(f"foot{sx}", [((0, 0, 0), (.27, .34, .14))], .02, 4); f.location = (sx * .42, -.32, .06); f.parent = root
    furry(f, A.hairs // 9, .045, None, 5); feet.append(f)

# Role props
def prim(op, m, parent=body, **k):
    op(**k); o = C.object; o.parent = parent; o.data.materials.append(m); bpy.ops.object.shade_smooth(); return o
METAL = mat("metal", (.8, .8, .82), .22, 1.); DARK = mat("dark", (.012, .012, .016), .28, 0, .8); ACC = mat("acc", tip, .35, 0, .6)
if extra == "glasses":
    for sx in (-1, 1): prim(bpy.ops.mesh.primitive_torus_add, DARK, major_radius=.33, minor_radius=.034, major_segments=96, minor_segments=20, location=front(sx * .42, .955, .10), rotation=(math.pi/2 - .12, 0, sx * .42))
    prim(bpy.ops.mesh.primitive_cylinder_add, DARK, radius=.026, depth=.20, location=front(0, 1.0, .12), rotation=(0, math.pi/2, 0))
if extra == "headphones":
    band = bpy.data.curves.new("band", "CURVE"); band.dimensions = "3D"; band.bevel_depth = .055; band.bevel_resolution = 10; band.materials.append(DARK)
    q = band.splines.new("POLY"); n = 60; q.points.add(n)
    for i in range(n + 1):
        w = math.pi * i / n; q.points[i].co = (1.10 * math.cos(w), .06, .90 + 1.17 * math.sin(w), 1)
    bo = bpy.data.objects.new("band", band); S.collection.objects.link(bo); bo.parent = body
    for sx in (-1, 1):
        prim(bpy.ops.mesh.primitive_uv_sphere_add, DARK, location=(sx * 1.08, 0, .88), scale=(.15, .33, .33), segments=64, ring_count=32)
        prim(bpy.ops.mesh.primitive_uv_sphere_add, ACC, location=(sx * 1.17, 0, .88), scale=(.10, .22, .22), segments=64, ring_count=32)
if extra == "antenna":
    prim(bpy.ops.mesh.primitive_cylinder_add, METAL, radius=.02, depth=.42, location=(-.10, 0, 2.10))
    prim(bpy.ops.mesh.primitive_uv_sphere_add, mat("bulb", (.85, 1., .3), .2, 0, 1., 5.), radius=.085, location=(-.10, 0, 2.34))
if extra == "beret":
    felt = mat("felt", (.93, .90, .84), .95, sheen=.6)
    prim(bpy.ops.mesh.primitive_uv_sphere_add, felt, location=(-.12, -.04, 1.83), scale=(.68, .60, .24), rotation=(.10, -.20, 0), segments=64, ring_count=32)
    prim(bpy.ops.mesh.primitive_torus_add, felt, major_radius=.44, minor_radius=.06, major_segments=96, minor_segments=20, location=(0, -.03, 1.64), rotation=(.10, -.12, 0))
    prim(bpy.ops.mesh.primitive_cylinder_add, felt, radius=.03, depth=.16, location=(-.17, -.04, 2.09), rotation=(0, -.25, 0))
if extra == "cap":
    c = mat("cloth", (.93, .90, .84), .85, sheen=.4); k = mat("brim", tuple(x * .9 for x in tip), .7)
    prim(bpy.ops.mesh.primitive_uv_sphere_add, c, location=(.02, .02, 1.56), scale=(.56, .52, .50), segments=64, ring_count=32)
    prim(bpy.ops.mesh.primitive_uv_sphere_add, k, location=(.02, -.56, 1.50), scale=(.47, .42, .05), rotation=(.10, 0, 0), segments=64, ring_count=32)
    prim(bpy.ops.mesh.primitive_uv_sphere_add, k, location=(.02, .02, 2.06), scale=(.06, .06, .04))
if extra == "visor":
    for sx in (-1, 1):
        prim(bpy.ops.mesh.primitive_torus_add, METAL, major_radius=.20, minor_radius=.045, major_segments=72, location=(sx * .24, -.60, 1.44), rotation=(math.pi/2 - .5, 0, 0))
        prim(bpy.ops.mesh.primitive_uv_sphere_add, mat("lens", (.02, .06, .12), .05, 0, 1.), location=(sx * .24, -.60, 1.44), scale=(.19, .19, .05), rotation=(-.5, 0, 0))

# Light
def area(loc, size, power, color, target=(0, 0, .8)):
    d = bpy.data.lights.new("a", "AREA"); d.size = size; d.energy = power; d.color = color
    o = bpy.data.objects.new("a", d); o.location = loc; o.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat("-Z", "Y").to_euler(); S.collection.objects.link(o)
boost = 2.6 if A.look == "vouy" else .8
area((-2.6, -3.6, 4.2), 2.6, 260 * boost, (1, .97, .93))
area((3.6, -2.6, 1.6), 3., 70 * boost, (.85, .92, 1))
R = 620 if A.look == "vouy" else 210
area((-3.2, 2.6, 2.6), 1.6, R, rim); area((3.2, 2.6, 2.8), 1.6, R, rim); area((0, 2.6, 4.4), 2., R * .6, rim)
W = bpy.data.worlds.new("w"); S.world = W; W.use_nodes = True
W.node_tree.nodes["Background"].inputs[0].default_value = (.5, .58, .7, 1); W.node_tree.nodes["Background"].inputs[1].default_value = .22
cam = bpy.data.cameras.new("c"); cam.lens = 82; co = bpy.data.objects.new("c", cam); co.location = (0, -8.6, 1.75)
co.rotation_euler = (Vector((0, 0, 1.12)) - co.location).to_track_quat("-Z", "Y").to_euler(); S.collection.objects.link(co); S.camera = co

if A.action == "icon":
    # Face-on crop for the app icon; pack_icon.py puts it on the blue tile.
    cam.type = "ORTHO"; cam.ortho_scale = 2.12; co.location = (0, -8, 1.10); co.rotation_euler = (math.pi / 2, 0, 0)
    for o in hands + feet:
        o.hide_render = True
        for k in o.children: k.hide_render = True
    area((0, -5, 3.6), 3., 420, (.75, .87, 1.))

# Motion: every action is a seamless loop
FPS = 24; LEN = {"still": 1, "icon": 1, "idle": 72, "wave": 48, "work": 36, "happy": 36}[A.action]
def pose(f):
    p = f / LEN; w = 2 * math.pi * p; s = math.sin
    b = s(w * (2 if A.action == "work" else 1)); sq = .016 * b
    tilt = turn = hop = 0.; shut = 0.
    lh = [-1.27, -.30, .52 + .03 * s(w - .6)]; rh = [1.27, -.30, .52 + .03 * s(w - .9)]; lr = -.35; rr = .35
    if A.action == "idle":
        turn = .10 * s(w); tilt = .035 * s(w + .8); shut = max(max(0, 1 - abs(f - c) / 2.4) for c in (30, 60, 65))
    if A.action == "wave":
        e = .5 - .5 * math.cos(w); rh = [1.27 + .10 * e, -.42, .52 + .98 * e]; rr = .35 + e * .45 * s(w * 4); tilt = -.09 * e; turn = -.12 * e; shut = max(0, 1 - abs(f - 25) / 2.4)
    if A.action == "work":
        lh = [-.62, -1.12, .48 + .09 * abs(s(w * 3))]; rh = [.62, -1.12, .48 + .09 * abs(math.cos(w * 3))]; turn = .05 * s(w); shut = max(0, 1 - abs(f - 20) / 2.2)
    if A.action == "happy":
        hop = .30 * abs(s(w)); sq = .06 * (abs(s(w)) - .45); lh[2] += .55 * abs(s(w)); rh[2] += .55 * abs(s(w)); shut = .55; tilt = .07 * s(w)
    body.scale = (1 - sq * .7, 1 - sq * .7, 1 + sq); body.rotation_euler = (0, tilt, turn); body.location = (0, 0, hop)
    for o, l, r in ((hands[0], lh, lr), (hands[1], rh, rr)): o.location = (l[0], l[1], l[2] + hop); o.rotation_euler = (0, r, 0)
    for o in feet: o.location.z = .06 + hop
    for e in eyes: e.data.shape_keys.key_blocks["shut"].value = min(1, shut)

S.render.engine = "CYCLES"; S.cycles.samples = A.samples; S.cycles.use_denoising = True; S.cycles.device = "GPU"
S.render.use_persistent_data = True
pr = bpy.context.preferences.addons["cycles"].preferences; pr.compute_device_type = "METAL"; pr.get_devices()
for d in pr.devices: d.use = d.type == "METAL"
S.cycles.max_bounces = 6; S.render.film_transparent = True
S.render.resolution_x = S.render.resolution_y = A.size
S.view_settings.view_transform = "AgX"; S.view_settings.look = "AgX - Medium High Contrast"
S.render.image_settings.file_format = "PNG"; S.render.image_settings.color_mode = "RGBA"
os.makedirs(A.out, exist_ok=True)

# Wardrobe: each piece is its own layer, cut out where the body hides it.
def ball(m, loc, scale, rot=(0, 0, 0), parent=None): return prim(bpy.ops.mesh.primitive_uv_sphere_add, m, parent or body, location=loc, scale=scale, rotation=rot, segments=64, ring_count=32)
def ring(m, R, r, loc, rot=(0, 0, 0), scale=(1, 1, 1), parent=None): return prim(bpy.ops.mesh.primitive_torus_add, m, parent or body, major_radius=R, minor_radius=r, major_segments=96, minor_segments=24, location=loc, rotation=rot) if scale == (1, 1, 1) else squash(prim(bpy.ops.mesh.primitive_torus_add, m, parent or body, major_radius=R, minor_radius=r, major_segments=96, minor_segments=24, location=loc, rotation=rot), scale)
def squash(o, k): o.scale = k; return o
def cone(m, r1, r2, d, loc, rot=(0, 0, 0)): return prim(bpy.ops.mesh.primitive_cone_add, m, radius1=r1, radius2=r2, depth=d, location=loc, rotation=rot, vertices=96)
def tube(m, pts, r, closed=False):
    c = bpy.data.curves.new("tube", "CURVE"); c.dimensions = "3D"; c.bevel_depth = r; c.bevel_resolution = 8; c.use_fill_caps = True; c.materials.append(m)
    q = c.splines.new("POLY"); q.points.add(len(pts) - 1); q.use_cyclic_u = closed
    for k, v in enumerate(pts): q.points[k].co = (*v, 1)
    o = bpy.data.objects.new("tube", c); S.collection.objects.link(o); o.parent = body; return o
def sheet(m, verts, w, thick=.03):
    f = [(i*w+j, i*w+j+1, (i+1)*w+j+1, (i+1)*w+j) for i in range(len(verts)//w - 1) for j in range(w - 1)]
    me = bpy.data.meshes.new("sheet"); me.from_pydata(verts, [], f); me.materials.append(m); o = bpy.data.objects.new("sheet", me); S.collection.objects.link(o); o.parent = body
    for p in me.polygons: p.use_smooth = True
    k = o.modifiers.new("s", "SOLIDIFY"); k.thickness = thick; return o
def belt(z, grow, n=96):
    """Points around the body at height z."""
    out = []
    for i in range(n):
        w = 2 * math.pi * i / n; d = Vector((math.cos(w), math.sin(w), 0)); hit = bvh.ray_cast(d * 5 + Vector((0, 0, z)), -d)
        q = hit[0] if hit[0] else d; out.append((q.x + d.x * grow, q.y + d.y * grow, z))
    return out

def wardrobe():
    cream = mat("cream", (.93, .90, .84), .9, sheen=.5); gold = mat("gold", (1., .62, .14), .18, 1.); red = mat("red", (.72, .03, .05), .85, sheen=.5)
    navy = mat("navy", (.02, .04, .16), .85, sheen=.4); white = mat("white", (.92, .92, .92), .4, 0, .4); pink = mat("pinkc", (1., .28, .5), .6, sheen=.4)
    green = mat("leaf", (.05, .35, .10), .6); steel = mat("steel", (.8, .8, .82), .22, 1.); dark = mat("darkw", (.012, .012, .016), .22, 0, .9); lens = mat("lensw", (.01, .012, .02), .04, 0, 1.)
    yellow = mat("yellow", (1., .68, .04), .6); purple = mat("purple", (.16, .04, .42), .8, sheen=.5); lime = mat("bulbw", (.85, 1., .3), .2, 0, 1., 5.)
    top = 1.56
    def goggles():
        for sx in (-1, 1): ring(steel, .20, .045, (sx * .24, -.60, 1.44), (math.pi/2 - .5, 0, 0)); ball(mat("gl", (.02, .06, .12), .05, 0, 1.), (sx * .24, -.60, 1.44), (.19, .19, .05), (-.5, 0, 0))
    def headphones():
        tube(dark, [(1.10 * math.cos(math.pi * i / 60), .06, .90 + 1.17 * math.sin(math.pi * i / 60)) for i in range(61)], .055)
        for sx in (-1, 1): ball(dark, (sx * 1.08, 0, .88), (.15, .33, .33)); ball(white, (sx * 1.17, 0, .88), (.10, .22, .22))
    def glasses():
        for sx in (-1, 1): ring(dark, .33, .034, front(sx * .42, .955, .10), (math.pi/2 - .12, 0, sx * .42))
        prim(bpy.ops.mesh.primitive_cylinder_add, dark, radius=.026, depth=.20, location=front(0, 1.0, .12), rotation=(0, math.pi/2, 0))
    def shades():
        for sx in (-1, 1): ball(lens, front(sx * .40, .93, .13), (.36, .07, .23), (-.12, sx * .06, sx * .40)); ring(dark, .30, .03, front(sx * .40, .93, .15), (math.pi/2 - .12, 0, sx * .40), (1.18, .80, 1))
        tube(dark, [front(x, 1.02, .14) for x in np.linspace(-.12, .12, 8)], .035)
    def monocle():
        ring(gold, .33, .03, front(.42, .955, .10), (math.pi/2 - .12, 0, .42)); tube(gold, [front(.70 + .10 * math.sin(k * .5), .80 - k * .045, .06) for k in range(9)], .012)
    def antenna():
        prim(bpy.ops.mesh.primitive_cylinder_add, steel, radius=.02, depth=.42, location=(-.10, 0, 2.10)); ball(lime, (-.10, 0, 2.34), (.085, .085, .085))
    def beret():
        ball(red, (-.12, -.04, 1.83), (.68, .60, .24), (.10, -.20, 0)); ring(red, .44, .06, (0, -.03, 1.64), (.10, -.12, 0)); prim(bpy.ops.mesh.primitive_cylinder_add, red, radius=.03, depth=.16, location=(-.17, -.04, 2.09), rotation=(0, -.25, 0))
    def cap():
        ball(navy, (.02, .02, top), (.56, .52, .50)); ball(white, (.02, -.56, 1.50), (.47, .42, .05), (.10, 0, 0)); ball(white, (.02, .02, 2.06), (.06, .06, .04))
    def beanie():
        ball(yellow, (0, .02, top), (.58, .54, .56))
        for k in range(28):
            w = 2 * math.pi * k / 28; ball(yellow, (.56 * math.cos(w), .02 + .52 * math.sin(w), 1.50), (.075, .075, .13))
        for k in range(26):
            g = 2.4 * k; z = 1 - 2 * (k + .5) / 26; q = math.sqrt(1 - z * z); ball(cream, (.10 * q * math.cos(g), .02 + .10 * q * math.sin(g), 2.20 + .10 * z), (.07, .07, .07))
    def crown():
        n = 120; v = []
        for lvl in range(2):
            for i in range(n + 1):
                w = 2 * math.pi * i / n; h = 1.60 if lvl == 0 else 1.86 + .17 * abs(math.sin(w * 3.5 + .4)) ** .8; k = .44 + .05 * lvl; v.append((k * math.cos(w), .02 + k * .95 * math.sin(w), h))
        sheet(gold, v, n + 1, .035); ring(gold, .45, .04, (0, .02, 1.61), scale=(1, .95, 1))
        for i in range(7):
            w = 2 * math.pi * i / 7 - math.pi / 2; ball(mat(f"gem{i}", [(.9, .02, .08), (.05, .2, .95), (.02, .6, .25)][i % 3], .08, 0, 1.), (.48 * math.cos(w), .02 + .46 * math.sin(w), 1.73), (.055, .055, .07))
    def wizard():
        ring(purple, .60, .10, (0, .02, 1.56), scale=(1.12, 1.05, .35)); cone(purple, .50, .16, .62, (0, .02, 1.86)); cone(purple, .165, .02, .42, (.09, .02, 2.33), (0, .42, 0)); ring(gold, .465, .045, (0, .02, 1.66))
        for a, z in ((-.5, 1.86), (.35, 1.98), (-.05, 2.08)): ball(gold, (.42 * math.sin(a) * (2.35 - z) / .5 * .8, .02 - .42 * math.cos(a) * (2.4 - z) / .55 * .85, z), (.045, .02, .045))
    def tophat():
        prim(bpy.ops.mesh.primitive_cylinder_add, dark, radius=.66, depth=.05, location=(0, .02, 1.60), vertices=96); cone(dark, .42, .47, .62, (0, .02, 1.92)); ring(red, .43, .05, (0, .02, 1.69), scale=(1, 1, 1.4))
    def party():
        cone(pink, .50, .015, .98, (0, .02, 1.98))
        for k in range(18):
            z = 1.55 + k * .045; q = .50 * (2.47 - z) / .98 + .012; w = k * 2.4; ball(white if k % 2 else yellow, (q * math.cos(w), .02 + q * math.sin(w), z), (.045, .045, .045))
        for k in range(20): g = 2.4 * k; z = 1 - 2 * (k + .5) / 20; q = math.sqrt(1 - z * z); ball(yellow, (.09 * q * math.cos(g), .02 + .09 * q * math.sin(g), 2.47 + .09 * z), (.05, .05, .05))
    def flower():
        c = Vector((.50, -.52, 1.36))
        for k in range(6): w = 2 * math.pi * k / 6; ball(pink, c + Vector((.15 * math.cos(w), 0, .15 * math.sin(w))), (.11, .05, .11))
        ball(yellow, c + Vector((0, -.05, 0)), (.085, .05, .085)); ball(green, c + Vector((.20, .03, -.17)), (.14, .03, .06), (0, .7, 0))
    def bow():
        c = Vector((.34, -.40, 1.56))
        for sx in (-1, 1): ball(red, c + Vector((sx * .19, 0, .02)), (.19, .09, .15), (0, sx * -.35, 0))
        ball(red, c + Vector((0, -.05, 0)), (.075, .07, .085))
    def scarf():
        # Two soft wraps, a knot off to one side and two tails.
        pts = belt(.40, .02)
        for k, (z, grow, r) in enumerate(((.42, .02, .085), (.31, .045, .095))):
            pts = belt(z, grow)
            for q in range(0, 96, 8): tube(red if (q // 8 + k) % 2 else cream, [pts[(q + j) % 96] for j in range(-1, 10)], r)
        q = front(.40, .34, .13); ball(red, q, (.15, .11, .14))
        for sx, turn in ((-1, .22), (1, -.30)):
            for k in range(4): z = .24 - k * .075; w = front(.40 + sx * (.07 + k * .035), max(z, .10), .13); ball(cream if k % 2 else red, (w.x, w.y - .02, z), (.095, .05, .065), (0, turn, 0))
    def bowtie():
        c = front(0, .33, .10)
        for sx in (-1, 1): ball(navy, c + Vector((sx * .20, 0, 0)), (.20, .08, .14), (0, sx * -.25, 0))
        ball(navy, c + Vector((0, -.05, 0)), (.08, .07, .09))
    def medal():
        tube(red, [q for q in belt(.42, .035)], .035, True); c = front(0, .24, .11); ball(gold, c, (.17, .05, .17)); ring(gold, .16, .025, c, (math.pi/2, 0, 0))
    def cape():
        v = []; n = 40; m = 16
        for i in range(m):
            t = i / (m - 1)
            for j in range(n + 1):
                w = -.12 + (math.pi + .24) * j / n; k = 1.02 + .38 * t; v.append((k * 1.02 * math.cos(w), .10 + k * .86 * math.sin(w) + .05 * t * math.sin(j * 1.1), 1.02 - 1.06 * t))
        sheet(red, v, n + 1, .035); tube(gold, belt(.40, .03), .03, True)
    def shoes():
        for sx, f in zip((-1, 1), feet):
            for a in (ball(white, (0, -.03, -.06), (.31, .40, .07), parent=f), ball(red, (0, -.02, .03), (.29, .37, .15), parent=f), ball(white, (0, -.27, .03), (.20, .15, .10), parent=f)): pass
            for k in range(3): ball(white, (0, -.24 + k * .10, .16 + k * .012), (.13, .022, .022), parent=f)
    def boots():
        for f in feet: ball(yellow, (0, -.02, -.01), (.31, .39, .15), parent=f); ring(yellow, .22, .07, (0, .04, .13), scale=(1.1, 1.1, 1), parent=f); ball(dark, (0, -.03, -.10), (.32, .41, .05), parent=f)
    return dict(goggles=goggles, headphones=headphones, glasses=glasses, shades=shades, monocle=monocle, antenna=antenna, beret=beret, cap=cap, beanie=beanie, crown=crown, wizard=wizard, tophat=tophat, party=party, flower=flower, bow=bow, scarf=scarf, bowtie=bowtie, medal=medal, cape=cape, shoes=shoes, boots=boots)

if A.parts:
    LENS = {"still": 1, "idle": 72, "work": 36, "happy": 36, "wave": 48}; STEP = {"still": 1, "idle": 3, "work": 2, "happy": 2, "wave": 2}
    W_ = wardrobe(); want = [*FURS, *W_] if A.parts == "all" else A.parts.split(",")
    me = [body, *hands, *feet]; me += [k for o in list(me) for k in o.children_recursive]; me = list(dict.fromkeys(me))
    nodes = FUR.node_tree.nodes
    def shoot(name):
        global LEN
        for act in A.actions.split(","):
            A.action = act; LEN = LENS[act]; a, b = map(int, A.frames.split(":")) if A.frames else (0, LEN)
            for f in range(a, b, STEP[act] if not A.frames else 1):
                out = os.path.join(A.out, f"{name}-{act}-{f:03d}.png")
                if os.path.exists(out): continue
                pose(f); S.render.filepath = out; bpy.ops.render.render(write_still=True)
        print("DONE", name, flush=True)
    lights = [o for o in S.objects if o.type == "LIGHT"]; key = [(o, o.data.energy) for o in lights]
    for name in [w for w in want if w in FURS]:
        paint(*FURS[name]); ink = name == "fur-ink"
        for n, (o, _) in enumerate(key):
            o.data.energy = [260 * (2.6 if ink else .8), 70 * (2.6 if ink else .8), 620 if ink else 210, 620 if ink else 210, (620 if ink else 210) * .6][n]
            if n > 1: o.data.color = FURS[name][2]
        shoot(name)
    for o in me: o.is_holdout = True
    for n, (o, _) in enumerate(key): o.data.energy = [260 * .8, 70 * .8, 210, 210, 126][n]; o.data.color = o.data.color if n < 2 else (1, .95, .9)
    for name in [w for w in want if w in W_]:
        had = set(S.objects); W_[name](); new = [o for o in S.objects if o not in had]
        shoot(name)
        for o in new: bpy.data.objects.remove(o, do_unlink=True)
    sys.exit(0)

a, b = (map(int, A.frames.split(":")) if A.frames else (0, LEN))
for f in range(a, b, A.step):
    pose(f); S.render.filepath = os.path.join(A.out, f"{A.look}-{A.action}-{f:03d}.png"); bpy.ops.render.render(write_still=True)
print("DONE", len(range(a, b)))
