"""Export assets/models/dragon.glb (textured, rigged, Fly_New + Idel_New).

Run from the repository root (Blender 5.3):

    blender -b --factory-startup assets/models/dragons/Dragon_Baked_Actions.blend \
        --python scripts/export_dragon.py

Optional arguments after `--`: output .glb path, then a directory for the baked
intermediates (default: a new temporary directory). The .blend is not saved.

The source .blend only has placeholder materials, so this script bakes two
2048x2048 textures in the `UV_NO_mirror` layout from assets/models/dragons/textures:

* albedo: painted ground colour x scale pattern (Dragon_Bump_Col2, sampled with
  `UV_mirror`, luminance only, body only), brightened; the body is desaturated so
  the game can tint it. The eye island holds an amber/red version of the painted
  eye, also used as the emissive texture.
* tangent-space normals: Dragon_Nor, plus (body only) the fine detail of
  Dragon_Nor_mirror2 re-oriented from `UV_mirror` into the `UV_NO_mirror` tangents.

Only `UV_NO_mirror` is exported (as TEXCOORD_0).
"""

import sys
import tempfile
from pathlib import Path

import bmesh
import bpy
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
TEXTURES = ROOT / "assets/models/dragons/textures"

ARGS = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
OUTPUT = Path(ARGS[0]).resolve() if ARGS else ROOT / "assets/models/dragon.glb"
WORK = Path(ARGS[1]).resolve() if len(ARGS) > 1 else Path(tempfile.mkdtemp(prefix="dragon_bake_"))
WORK.mkdir(parents=True, exist_ok=True)

SIZE = 2048
MARGIN = 24
JPEG_QUALITY = 90
ANIMATIONS = ("Fly_New", "Idel_New")
BODY, WING, EYES = "Game_dragon.002", "Game_dragon.003", "EYES.001"
UV_UNIQUE, UV_TILED = "UV_NO_mirror", "UV_mirror"

BODY_MEAN_ALBEDO = 0.19     # linear luminance after brightening
BODY_SATURATION = 0.45
WING_SATURATION = 0.85
SCALE_CONTRAST = 1.0        # exponent on the scale luminance ratio
SCALE_CLAMP = (0.55, 1.5)
SCALE_NORMAL_STRENGTH = 1.0
LUMA = np.array([0.2126, 0.7152, 0.0722], np.float32)


# --- image helpers (rows are bottom-up, like UVs) ----------------------------

def load(name, non_color=False):
    img = bpy.data.images.load(str(TEXTURES / name), check_existing=False)
    if non_color:
        img.colorspace_settings.name = "Non-Color"
    return img


def pixels(img):
    w, h = img.size
    buf = np.empty(w * h * 4, np.float32)
    img.pixels.foreach_get(buf)
    return buf.reshape(h, w, 4)


def new_image(name, rgb, non_color=True, float_buffer=False):
    h, w = rgb.shape[:2]
    img = bpy.data.images.new(name, w, h, alpha=True, float_buffer=float_buffer)
    if non_color:
        img.colorspace_settings.name = "Non-Color"
    rgba = np.ones((h, w, 4), np.float32)
    rgba[..., :3] = rgb
    img.pixels.foreach_set(rgba.ravel())
    img.update()
    return img


def save(img, filename, file_format):
    img.filepath_raw = str(WORK / filename)
    img.file_format = file_format
    img.save(quality=JPEG_QUALITY)
    return WORK / filename


def box_blur(a, radius):
    """Three box passes per axis, close to a Gaussian."""
    for axis in (0, 1):
        for _ in range(3):
            pad = [(radius + 1, radius) if i == axis else (0, 0) for i in range(a.ndim)]
            c = np.cumsum(np.pad(a, pad, mode="edge"), axis=axis, dtype=np.float64)
            n = a.shape[axis]
            hi = np.take(c, range(2 * radius + 1, 2 * radius + 1 + n), axis=axis)
            lo = np.take(c, range(0, n), axis=axis)
            a = ((hi - lo) / (2 * radius + 1)).astype(np.float32)
    return a


def masked_blur(a, mask, radius):
    """Local mean of `a` over texels inside `mask` only."""
    weight = box_blur(mask.astype(np.float32), radius)
    if a.ndim == 3:
        weight = weight[..., None]
        mask = mask[..., None]
    return box_blur(a * mask, radius) / np.maximum(weight, 1e-4)


def uv_coverage(mesh, uv_name, material_index, size):
    """Rasterise the UV triangles of one material."""
    uv = np.empty(len(mesh.loops) * 2, np.float32)
    mesh.uv_layers[uv_name].uv.foreach_get("vector", uv)
    uv = uv.reshape(-1, 2) * size
    mask = np.zeros((size, size), bool)
    for poly in mesh.polygons:
        if poly.material_index != material_index:
            continue
        t = uv[list(poly.loop_indices)]
        lo = np.clip(np.floor(t.min(0)).astype(int), 0, size)
        hi = np.clip(np.ceil(t.max(0)).astype(int), 0, size)
        if (hi <= lo).any():
            continue
        x = np.arange(lo[0], hi[0]) + 0.5
        y = (np.arange(lo[1], hi[1]) + 0.5)[:, None]
        e = [(t[(i + 1) % 3][0] - t[i][0]) * (y - t[i][1])
             - (t[(i + 1) % 3][1] - t[i][1]) * (x - t[i][0]) for i in range(3)]
        inside = ((e[0] >= 0) & (e[1] >= 0) & (e[2] >= 0)) | ((e[0] <= 0) & (e[1] <= 0) & (e[2] <= 0))
        mask[lo[1]:hi[1], lo[0]:hi[0]] |= inside
    return mask


# --- shader helpers ----------------------------------------------------------

def fresh_tree(material):
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    return tree


def texture(tree, image, uv_name=None):
    node = tree.nodes.new("ShaderNodeTexImage")
    node.image = image
    if uv_name:
        uv = tree.nodes.new("ShaderNodeUVMap")
        uv.uv_map = uv_name
        tree.links.new(uv.outputs["UV"], node.inputs["Vector"])
    return node


def emit_setup(material, color):
    """color: a constant RGB tuple or (image, uv_name, scale_rgb, add_rgb)."""
    tree = fresh_tree(material)
    out = tree.nodes.new("ShaderNodeOutputMaterial")
    emission = tree.nodes.new("ShaderNodeEmission")
    tree.links.new(emission.outputs[0], out.inputs["Surface"])
    if len(color) == 3:
        emission.inputs["Color"].default_value = (*color, 1.0)
        return tree
    image, uv_name, scale, add = color
    tex = texture(tree, image, uv_name)
    mad = tree.nodes.new("ShaderNodeVectorMath")
    mad.operation = "MULTIPLY_ADD"
    mad.inputs[1].default_value = scale
    mad.inputs[2].default_value = add
    tree.links.new(tex.outputs["Color"], mad.inputs[0])
    tree.links.new(mad.outputs[0], emission.inputs["Color"])
    return tree


def normal_setup(material, base_image, detail_image):
    tree = fresh_tree(material)
    out = tree.nodes.new("ShaderNodeOutputMaterial")
    bsdf = tree.nodes.new("ShaderNodeBsdfDiffuse")
    tree.links.new(bsdf.outputs[0], out.inputs["Surface"])
    if base_image is None:
        return tree

    def normal_map(image, uv_name, strength=1.0):
        node = tree.nodes.new("ShaderNodeNormalMap")
        node.uv_map = uv_name
        node.inputs["Strength"].default_value = strength
        tree.links.new(texture(tree, image, uv_name).outputs["Color"], node.inputs["Color"])
        return node.outputs["Normal"]

    normal = normal_map(base_image, UV_UNIQUE)
    if detail_image is not None:
        def vmath(operation, a, b=None):
            node = tree.nodes.new("ShaderNodeVectorMath")
            node.operation = operation
            tree.links.new(a, node.inputs[0])
            if b is not None:
                tree.links.new(b, node.inputs[1])
            return node.outputs[0]

        geometry = tree.nodes.new("ShaderNodeNewGeometry")
        detail = normal_map(detail_image, UV_TILED, SCALE_NORMAL_STRENGTH)
        delta = vmath("SUBTRACT", detail, geometry.outputs["Normal"])
        normal = vmath("NORMALIZE", vmath("ADD", normal, delta))
    tree.links.new(normal, bsdf.inputs["Normal"])
    return tree


def bake(obj, name, bake_type, trees, samples=16):
    img = bpy.data.images.new(name, SIZE, SIZE, alpha=True, float_buffer=True)
    img.colorspace_settings.name = "Non-Color"
    for tree in trees:
        target = tree.nodes.new("ShaderNodeTexImage")
        target.image = img
        tree.nodes.active = target
    bpy.context.scene.cycles.samples = samples
    bpy.ops.object.bake(type=bake_type, margin=MARGIN, margin_type="EXTEND",
                        normal_space="TANGENT", uv_layer=UV_UNIQUE, use_clear=True)
    return pixels(img)[..., :3].copy()


# --- preparation -------------------------------------------------------------

scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
armature = bpy.data.objects["Armature"]
obj = bpy.data.objects["Dragon_Mesh"]
mesh = obj.data
materials = [bpy.data.materials[n] for n in (BODY, WING, EYES)]

assert [s.material.name for s in obj.material_slots][:3] == [BODY, WING, EYES]
assert all(p.material_index < 3 for p in mesh.polygons)
while len(mesh.materials) > 3:
    mesh.materials.pop(index=len(mesh.materials) - 1)

# Triangulate before baking so the bake and the export share tangents.
bm = bmesh.new()
bm.from_mesh(mesh)
bmesh.ops.triangulate(bm, faces=bm.faces[:])
bm.to_mesh(mesh)
bm.free()

mesh.uv_layers.active = mesh.uv_layers[UV_UNIQUE]
mesh.uv_layers[UV_UNIQUE].active_render = True

bpy.ops.object.select_all(action="DESELECT")
obj.select_set(True)
bpy.context.view_layer.objects.active = obj
armature.data.pose_position = "REST"

# --- scale detail maps (in the UV_mirror layout) -----------------------------

scale_color = load("Dragon_Bump_Col2.jpg", non_color=True)
scale_normal = load("Dragon_Nor_mirror2.jpg", non_color=True)
tiled_size = scale_color.size[0]
body_tiled = uv_coverage(mesh, UV_TILED, 0, tiled_size)

srgb = pixels(scale_color)[..., :3]
linear = np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)
luma = linear @ LUMA
ratio = luma / np.maximum(masked_blur(luma, body_tiled, 40), 1e-3)
ratio = np.clip(ratio, *SCALE_CLAMP) ** SCALE_CONTRAST
ratio[~body_tiled] = 1.0
ratio = box_blur(ratio, 1)  # the bake halves the resolution
ratio_image = new_image("scale_ratio", np.repeat(ratio[..., None] / 2.0, 3, axis=2), float_buffer=True)
del srgb, linear, luma, ratio

# Keep only the fine relief: the map's broad gradients repeat what Dragon_Nor holds.
n = pixels(scale_normal)[..., :3] * 2.0 - 1.0
slope = n[..., :2] / np.maximum(n[..., 2:], 0.2)
slope = np.clip(slope - masked_blur(slope, body_tiled, 20), -1.5, 1.5)
slope[~body_tiled] = 0.0
detail = np.dstack([slope, np.ones(slope.shape[:2], np.float32)])
detail /= np.linalg.norm(detail, axis=2, keepdims=True)
detail_image = new_image("scale_normal_detail", detail * 0.5 + 0.5)
del n, slope, detail

# --- bakes -------------------------------------------------------------------

ground = load("Dragon_ground_color.jpg")
ground_normal = load("Dragon_Nor.jpg", non_color=True)
eye_source = load("Dragon_Bump_Col2.jpg")

color = bake(obj, "bake_color", "EMIT", [
    emit_setup(materials[0], (ground, UV_UNIQUE, (1, 1, 1), (0, 0, 0))),
    emit_setup(materials[1], (ground, UV_UNIQUE, (1, 1, 1), (0, 0, 0))),
    emit_setup(materials[2], (eye_source, UV_TILED, (1, 1, 1), (0, 0, 0))),
])
# R = scale ratio / 2, G = body mask, B = eye mask
aux = bake(obj, "bake_aux", "EMIT", [
    emit_setup(materials[0], (ratio_image, UV_TILED, (1, 0, 0), (0, 1, 0))),
    emit_setup(materials[1], (0.5, 0.0, 0.0)),
    emit_setup(materials[2], (0.5, 0.0, 1.0)),
])
normals = bake(obj, "bake_normal", "NORMAL", [
    normal_setup(materials[0], ground_normal, detail_image),
    normal_setup(materials[1], ground_normal, None),
    normal_setup(materials[2], None, None),
], samples=32)

# --- albedo composition ------------------------------------------------------

covered = aux[..., 0] > 0.05
body = aux[..., 1] > 0.5
eye = aux[..., 2] > 0.5
wing = covered & ~body & ~eye

luma = (color @ LUMA)[..., None]
saturation = np.where(wing, WING_SATURATION, BODY_SATURATION)[..., None]
albedo = np.maximum(luma + (color - luma) * saturation, 0.0)
scale = np.where(body, aux[..., 0] * 2.0, 1.0)[..., None].astype(np.float32)
albedo *= scale

# Soft-shoulder exposure 1 - exp(-gain * L): lifts the dark paint without
# clipping the pale belly and spikes. Solve the gain for the body mean.
luma = albedo @ LUMA
low, high = 0.5, 60.0
for _ in range(30):
    gain = 0.5 * (low + high)
    if (0.7 * (1.0 - np.exp(-gain * luma[body]))).mean() < BODY_MEAN_ALBEDO:
        low = gain
    else:
        high = gain
albedo *= (0.7 * (1.0 - np.exp(-gain * luma)) / np.maximum(luma, 1e-5))[..., None]
albedo = np.clip(albedo, 0.0, 1.0)

# Eyes: recolour the painted eye (pale sclera, red iris, black pupil) amber/red.
painted = color[eye]
value = painted @ LUMA
redness = np.clip((painted[:, 0] - painted[:, 1]) / np.maximum(painted[:, 0], 1e-4) * 1.6 - 0.3, 0, 1)
amber = np.array([1.0, 0.36, 0.02], np.float32) * np.clip(value * 4.0, 0.08, 1.0)[:, None]
red = np.array([0.9, 0.03, 0.0], np.float32) * np.clip(painted[:, 0] * 5.0, 0.0, 1.0)[:, None]
albedo[eye] = amber * (1.0 - redness[:, None]) + red * redness[:, None]

print(f"BAKE gain={gain:.2f} body mean linear albedo={(albedo[body] @ LUMA).mean():.3f} "
      f"wing mean={(albedo[wing] @ LUMA).mean():.3f}")

albedo_srgb = np.where(albedo <= 0.0031308, albedo * 12.92, 1.055 * albedo ** (1 / 2.4) - 0.055)
albedo_path = save(new_image("dragon_albedo_raw", albedo_srgb, non_color=False), "dragon_albedo.jpg", "JPEG")

normals[~covered & (normals.sum(axis=2) < 0.1)] = (0.5, 0.5, 1.0)
normal_path = save(new_image("dragon_normal_raw", normals), "dragon_normal.jpg", "JPEG")

# --- final materials ---------------------------------------------------------

albedo_image = bpy.data.images.load(str(albedo_path))
albedo_image.name = "dragon_albedo"
normal_image = bpy.data.images.load(str(normal_path))
normal_image.name = "dragon_normal"
normal_image.colorspace_settings.name = "Non-Color"


def principled(material, roughness):
    tree = fresh_tree(material)
    out = tree.nodes.new("ShaderNodeOutputMaterial")
    bsdf = tree.nodes.new("ShaderNodeBsdfPrincipled")
    tree.links.new(bsdf.outputs[0], out.inputs["Surface"])
    bsdf.inputs["Roughness"].default_value = roughness
    bsdf.inputs["Metallic"].default_value = 0.0
    material.use_backface_culling = False
    return tree, bsdf


for material, roughness in ((materials[0], 0.55), (materials[1], 0.7)):
    tree, bsdf = principled(material, roughness)
    tree.links.new(texture(tree, albedo_image).outputs["Color"], bsdf.inputs["Base Color"])
    normal_node = tree.nodes.new("ShaderNodeNormalMap")
    normal_node.uv_map = UV_UNIQUE
    tree.links.new(texture(tree, normal_image).outputs["Color"], normal_node.inputs["Color"])
    tree.links.new(normal_node.outputs["Normal"], bsdf.inputs["Normal"])

tree, bsdf = principled(materials[2], 0.25)
eye_texture = texture(tree, albedo_image)
tree.links.new(eye_texture.outputs["Color"], bsdf.inputs["Base Color"])
tree.links.new(eye_texture.outputs["Color"], bsdf.inputs["Emission Color"])
bsdf.inputs["Emission Strength"].default_value = 1.0

# --- export ------------------------------------------------------------------

mesh.uv_layers.remove(mesh.uv_layers[UV_TILED])
armature.data.pose_position = "POSE"
for action in list(bpy.data.actions):
    if action.name not in ANIMATIONS:
        bpy.data.actions.remove(action)
armature.animation_data_create()
armature.animation_data.action = bpy.data.actions[ANIMATIONS[0]]
armature.animation_data.action_slot = armature.animation_data.action.slots[0]
scene.frame_set(0)

bpy.ops.export_scene.gltf(
    filepath=str(OUTPUT),
    export_format="GLB",
    export_yup=True,
    export_texcoords=True,
    export_normals=True,
    export_tangents=True,
    export_materials="EXPORT",
    export_image_format="AUTO",
    export_skins=True,
    export_animations=True,
    export_animation_mode="ACTIONS",
    export_force_sampling=True,
    export_cameras=False,
    export_lights=False,
)
print(f"EXPORTED {OUTPUT} ({OUTPUT.stat().st_size / 1e6:.2f} MB), intermediates in {WORK}")
