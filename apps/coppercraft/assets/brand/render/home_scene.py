# Blender lights and renders the board home.py had meshed; 1 unit is 1 mm, the chip is U1.
# blender -b --factory-startup --python home_scene.py -- <meshes> <font.ttf> <dir> new|lit|drop
import bpy, json, math, sys
import numpy as np
from bpy_extras.object_utils import world_to_camera_view
from mathutils import Vector
MESHES, FONT, D, WHAT = sys.argv[sys.argv.index("--") + 1:]
FILM = WHAT == "drop"
SIZE, SAMPLES = ((1599, 999), 40) if FILM else ((2400, 1500), 110)
TITLE = (-8, -26, 20, -13)  # the example's own title on the silkscreen, where our logo goes
FIT = dict(x=.66, y=.56, w=.60, h=.62)  # where the board is in the picture, and how large

bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene; sc.render.engine = "CYCLES"; c = sc.cycles
if sys.platform == "darwin":
    pr = bpy.context.preferences.addons["cycles"].preferences; pr.compute_device_type = "METAL"; pr.get_devices()
    for d in pr.devices: d.use = d.type == "METAL"
    c.device = "GPU"
c.samples = SAMPLES; c.use_denoising = True; c.max_bounces = 8
sc.render.threads_mode = "FIXED"; sc.render.threads = 4
sc.view_settings.view_transform = "AgX"; sc.view_settings.look = "AgX - Punchy"; sc.view_settings.exposure = .45
sc.render.resolution_x, sc.render.resolution_y = SIZE; sc.render.image_settings.file_format = "PNG"

def mat(name, col, rough=.5, metal=0, coat=0, spec=.5):
    m = bpy.data.materials.new(name); m.use_nodes = True; b = m.node_tree.nodes["Principled BSDF"].inputs
    b["Base Color"].default_value = (*col, 1); b["Roughness"].default_value = rough; b["Metallic"].default_value = metal
    b["Coat Weight"].default_value = coat; b["Coat Roughness"].default_value = .16; b["Specular IOR Level"].default_value = spec
    return m
def linear(v):
    v = v / 255; return v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4
def part(rgb):
    r, g, b = rgb; hi, lo = max(rgb), min(rgb); col = [linear(v) for v in rgb]
    if hi < 100: return mat("plastic", [max(v * .55, .006) for v in col], .42)
    if hi - lo < 22 and 150 < lo < 236: return mat("metal", (.78, .78, .80), .24, 1)
    if r > g > b and r > 170 and r - b > 70: return mat("gold", (.95, .62, .24), .22, 1)
    return mat("part", col, .4)
BOARD = {"Core": mat("core", (.42, .33, .16), .65), "Mask": mat("mask", (.002, .052, .23), .36, 0, .7), "CoveredCopper": mat("copper", (.02, .13, .36), .3, .3, .7),
         "Finish": mat("finish", (.96, .66, .27), .2, 1), "Plating": mat("plating", (.96, .66, .27), .25, 1), "Silk": mat("silk", (.86, .86, .84), .6)}
if WHAT == "lit":
    b = BOARD["CoveredCopper"].node_tree.nodes["Principled BSDF"].inputs
    b["Emission Color"].default_value = (1, .33, .03, 1); b["Emission Strength"].default_value = 3

# The board, its middle at the origin.
root = bpy.data.objects.new("board", None); sc.collection.objects.link(root); parts = {}; colors = {}
def add(name, me, m):
    me.materials.append(m); ob = bpy.data.objects.new(name, me); ob.parent = root; sc.collection.objects.link(ob); return ob
J = json.load(open(MESHES + ".json")); data = np.fromfile(MESHES + ".bin", dtype="<u4"); at = 0
def take(n):
    global at
    at += 3 * n; return data[at - 3 * n:at].reshape(-1, 3).copy()
for q in J["pieces"]:
    P, N, T = take(q["vertices"]).view("<f4"), take(q["normals"]).view("<f4"), take(q["triangles"]).astype(np.int32)
    if len(N):  # a model's own winding can disagree with its normals, which renders black
        flat = np.cross(P[T[:, 1]] - P[T[:, 0]], P[T[:, 2]] - P[T[:, 0]]); bad = (flat * N[T].sum(1)).sum(1) < 0; T[bad] = T[bad][:, [0, 2, 1]]
    P[:, :2] -= [(J["min"][i] + J["max"][i]) / 2 for i in (0, 1)]
    if q["what"] == "Silk":
        top = float(P[:, 2].max()); x, y = P[T].mean(1)[:, :2].T; x0, y0, x1, y1 = TITLE; T = T[~((x > x0) & (x < x1) & (y > y0) & (y < y1))]
    if not len(T): continue
    me = bpy.data.meshes.new("mesh"); me.vertices.add(len(P)); me.vertices.foreach_set("co", P.ravel()); me.loops.add(T.size); me.loops.foreach_set("vertex_index", T.ravel())
    me.polygons.add(len(T)); me.polygons.foreach_set("loop_start", np.arange(0, T.size, 3, dtype=np.int32)); me.update(calc_edges=True)
    body = q["what"] not in BOARD
    if body and len(N): me.polygons.foreach_set("use_smooth", np.ones(len(T), dtype=bool)); me.normals_split_custom_set_from_vertices(N.tolist())
    rgb = tuple(q["rgb"]); m = (colors.get(rgb) or colors.setdefault(rgb, part(rgb))) if body else BOARD[q["what"]]
    ob = add(q["what"], me, m)
    if body: parts.setdefault(q["what"], []).append((ob, P.mean(0)))
middle = {k: np.mean([c for _, c in v], 0) for k, v in parts.items()}

# Our logo (its shapes as in brand.py) and name.
def shapes(name, faces, m, x=-4, y=-16.5, k=8.6 / 56):
    me = bpy.data.meshes.new(name); V = [(x + (a - 2) * k, y + (60 - b) * k, top + .03) for f in faces for a, b in f]; n = 0; F = []
    for f in faces: F.append(list(range(n, n + len(f)))[::-1]); n += len(f)
    me.from_pydata(V, [], F); me.update(); add(name, me, m)
shapes("mark", [[(22, 4), (50, 4), (40, 20), (29, 20), (20, 32), (29, 44), (40, 44), (50, 60), (22, 60), (2, 32)]], BOARD["Finish"])
shapes("cuts", [[(54, 4), (72, 4), (62, 20), (44, 20)], [(44, 44), (62, 44), (72, 60), (54, 60)]], BOARD["Silk"])
t = bpy.data.curves.new("name", "FONT"); t.body = "CopperCraft"; t.font = bpy.data.fonts.load(FONT); t.size = 10; t.extrude = .02
o = add("name", t, BOARD["Finish"]); bpy.context.view_layer.update(); k = 28 / o.dimensions.x; o.scale = (k, k, 1); o.location = (-4, -22.6, top + .03)
root.rotation_euler.z = math.radians(30)

# The studio: a floor, three lights, and a sky that only shows in what shines.
bpy.ops.mesh.primitive_plane_add(size=6000, location=(0, 0, -1.44)); bpy.context.object.data.materials.append(mat("floor", (.016, .019, .026), .5, spec=.12))
def look(ob, at): ob.rotation_euler = (Vector(at) - ob.location).to_track_quat("-Z", "Y").to_euler()
for at, x, y, watts, col in [((-120, 90, 130), 140, 140, 900000, (1, .96, .90)), ((170, 90, 70), 60, 200, 700000, (.55, .74, 1)), ((60, -190, 60), 160, 30, 160000, (1, .66, .40))]:
    l = bpy.data.lights.new("area", "AREA"); l.energy = watts; l.color = col; l.shape = "RECTANGLE"; l.size = x; l.size_y = y
    o = bpy.data.objects.new("area", l); o.location = at; look(o, (0, 0, 0)); sc.collection.objects.link(o)
w = bpy.data.worlds.new("world"); sc.world = w; w.use_nodes = True; nt = w.node_tree; bg = nt.nodes["Background"]
bg.inputs[0].default_value = (.5, .55, .65, 1); bg.inputs[1].default_value = .12
path, where, split, ramp, sky, mix = (nt.nodes.new("ShaderNode" + n) for n in ("LightPath", "TexCoord", "SeparateXYZ", "ValToRGB", "Background", "MixShader"))
e = ramp.color_ramp.elements; e[0].color = (.02, .02, .025, 1); e[1].position = .9; e.new(.35).color = (.16, .19, .25, 1); sky.inputs[1].default_value = 1.1
for a, b in [(where.outputs["Generated"], split.inputs[0]), (split.outputs["Z"], ramp.inputs[0]), (ramp.outputs[0], sky.inputs[0]), (path.outputs["Is Glossy Ray"], mix.inputs[0]),
             (bg.outputs[0], mix.inputs[1]), (sky.outputs[0], mix.inputs[2]), (mix.outputs[0], nt.nodes["World Output"].inputs[0])]: nt.links.new(a, b)

# The camera, moved until the board is where FIT says.
cd = bpy.data.cameras.new("camera"); cam = bpy.data.objects.new("camera", cd); sc.collection.objects.link(cam); sc.camera = cam
cam.location = (6, -165, 112); look(cam, (-10, 2, 0)); cd.clip_end = 20000; cd.lens = 64
cd.dof.use_dof = True; cd.dof.aperture_fstop = 4; cd.dof.focus_distance = (Vector((4, -10, 2)) - cam.location).length
seen = lambda v: world_to_camera_view(sc, cam, v)
bpy.context.view_layer.update(); corners = [ob.matrix_world @ Vector(p) for ob in root.children for p in ob.bound_box]
for _ in range(3):
    cd.shift_x = cd.shift_y = 0; bpy.context.view_layer.update(); xs, ys, _z = zip(*map(seen, corners))
    cd.lens *= min(FIT["w"] / (max(xs) - min(xs)), FIT["h"] / (max(ys) - min(ys)))
cd.shift_x = (max(xs) + min(xs)) / 2 - FIT["x"]; cd.shift_y = ((max(ys) + min(ys)) / 2 - FIT["y"]) * SIZE[1] / SIZE[0]

if not FILM:
    bpy.context.view_layer.update(); chip = seen(root.matrix_world @ Vector(map(float, middle["U1"]))); json.dump([chip.x, 1 - chip.y], open(f"{D}/chip.json", "w"))
    sc.render.filepath = f"{D}/{WHAT}.png"; bpy.ops.render.render(write_still=True); sys.exit()
# The film: the parts drop in from the chip outwards, connectors last, while the board turns.
FRAMES, RATE, HOLD, SPREAD, FALL, LIFT, TURN = 108, 30, .35, 1.7, .95, 13, 14
ease = lambda t: 0 if t <= 0 else 1 if t >= 1 else 4 * t ** 3 if t < .5 else 1 - (2 - 2 * t) ** 3 / 2
order = sorted(parts, key=lambda k: (k.startswith("J"), np.hypot(*(middle[k] - middle["U1"])[:2]))); turned = root.rotation_euler.z
sc.render.use_persistent_data = True; sc.frame_start, sc.frame_end = 0, FRAMES - 1
for f in range(FRAMES):
    t = f / RATE
    for i, k in enumerate(order):
        z = LIFT * (1 + .45 * (i % 5) / 4) * (1 - ease((t - HOLD - i / len(order) * SPREAD) / FALL))
        for ob, _ in parts[k]: ob.location.z = z; ob.keyframe_insert("location", index=2, frame=f)
    root.rotation_euler.z = turned - math.radians(TURN) * (1 - min(1, t / (FRAMES / RATE - .15))) ** 3; root.keyframe_insert("rotation_euler", index=2, frame=f)
for f in range(FRAMES): sc.frame_set(f); sc.render.filepath = f"{D}/drop/{f:04d}.png"; bpy.ops.render.render(write_still=True)
