"""Run in Blender background mode with --factory-startup --disable-autoexec.

With -- --rebuild, regenerate the mesh and embedded maps first (Node >=22.15).
Otherwise render the exact checked-in asset, with no external dependencies.
"""
from pathlib import Path
import subprocess
import sys

import bpy
from mathutils import Vector

tools = Path(__file__).resolve().parent
asset = tools.parent / "assets" / "dartboard.glb"
output = Path(r"C:\NVForever\test-data\codemods\minigames-dartboard\v2")
if "--rebuild" in sys.argv:
    subprocess.run(["node", "make_dartboard.mjs"], cwd=tools, check=True)

output.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=str(asset))
scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.samples = 24
scene.cycles.use_denoising = True
scene.render.resolution_x = scene.render.resolution_y = 1200
scene.render.resolution_percentage = 100
scene.render.image_settings.file_format = "PNG"
scene.world = bpy.data.worlds.new("Studio")
scene.world.color = (.18, .17, .16)


def aim(obj, target):
    obj.rotation_euler = (Vector(target) - obj.location).to_track_quat("-Z", "Y").to_euler()


def softbox(position, watts, size, color):
    bpy.ops.object.light_add(type="AREA", location=position)
    lamp = bpy.context.object
    lamp.data.energy = watts
    lamp.data.size = size
    lamp.data.color = color
    aim(lamp, (0, 1, 0))


softbox((-30, -10, 14), 26000, 9, (1, .85, .68))
softbox((17, -32, 5), 9000, 22, (.78, .88, 1))
softbox((10, 2, 26), 11500, 10, (1, .94, .81))
bpy.ops.object.camera_add()
camera = scene.camera = bpy.context.object
camera.data.type = "ORTHO"
for name, position, target, span in [
    ("front", (0, -70, 0), (0, 1, 0), 36),
    ("angle", (-57, -42, 16), (0, 2, 0), 36),
    ("wires", (27, -24, 12), (0, 1, 7), 5),
]:
    camera.location = position
    aim(camera, target)
    camera.data.ortho_scale = span
    scene.render.filepath = str(output / (name + ".png"))
    bpy.ops.render.render(write_still=True)
