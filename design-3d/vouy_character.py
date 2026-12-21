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
a, b = (map(int, A.frames.split(":")) if A.frames else (0, LEN))
for f in range(a, b, A.step):
    pose(f); S.render.filepath = os.path.join(A.out, f"{A.look}-{A.action}-{f:03d}.png"); bpy.ops.render.render(write_still=True)
print("DONE", len(range(a, b)))
