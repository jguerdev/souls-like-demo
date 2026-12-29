"""
Converts a downloaded character pack into the light, game-ready files the game looks for in
assets/private/ (git-ignored: these licenses forbid publishing the files).

    blender -b --python-exit-code 1 -P scripts/build_private_characters.py -- knight

Decimates the mesh, resizes the maps, turns the character to face -Z, keeps only the clips the game
plays, and writes the weapon as its own model with the grip at the origin and the blade along +Y.
"""

import math
import re
import sys
from pathlib import Path

import bpy
from mathutils import Matrix

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ROOT / "target" / "asset_sources"
OUT = ROOT / "assets" / "private" / "models"


def game_clips():
    """Clip names from the `clips!` table in src/animation/clips.rs."""
    table = (ROOT / "src/animation/clips.rs").read_text().split("\nclips! {")[1].split("}")[0]
    return re.findall(r'"([^"]+)"', table)


CHARACTERS = {
    "knight": {
        "source": "darkplates_knight/Knight.glb",
        "out": "player.glb",
        "weapon": ("Longsword_Static", "player_sword.glb", 0.13),
        "triangles": 110_000,
        "texture_size": 2048,
        "clips": game_clips(),
    },
}


def triangles(obj):
    return sum(len(p.vertices) - 2 for p in obj.data.polygons)


def decimate(meshes, target):
    total = sum(map(triangles, meshes))
    for obj in meshes:
        mod = obj.modifiers.new("Decimate", "DECIMATE")
        mod.ratio = min(1.0, target / total)
        # Before the armature, so that the skin still deforms the reduced mesh.
        bpy.context.view_layer.objects.active = obj
        bpy.ops.object.modifier_move_to_index(modifier=mod.name, index=0)
        bpy.ops.object.modifier_apply(modifier=mod.name)
    print("triangles", total, "->", sum(map(triangles, meshes)))


def export(path, objects, clips):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.hide_set(False)
        obj.select_set(True)
    path.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        use_selection=True,
        use_active_scene=True,  # Bevy rejects the empty scenes the other option leaves behind.
        export_image_format="JPEG",
        export_jpeg_quality=93,
        export_tangents=True,
        export_animations=bool(clips),
        export_animation_mode="NLA_TRACKS",
        export_force_sampling=True,
        export_optimize_animation_size=True,
    )
    print("wrote", path, path.stat().st_size // 1024, "KiB")


def export_weapon(obj, path, grip):
    """Points the blade along +Y and its edges along Z, with the middle of the grip at 0."""
    obj.parent = None
    obj.data.transform(Matrix.Translation((0, 0, grip)) @ Matrix.Rotation(math.pi / 2, 4, "Z"))
    obj.matrix_world = Matrix.Identity(4)
    export(path, [obj], [])


def main():
    spec = CHARACTERS[sys.argv[sys.argv.index("--") + 1]]
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(SOURCES / spec["source"]))
    scene = bpy.context.scene
    rig = next(o for o in scene.objects if o.type == "ARMATURE")

    names = {a: a.name.removesuffix("_" + rig.name) for a in bpy.data.actions}
    for action, name in names.items():
        action.name = name
    missing = set(spec["clips"]) - set(names.values())
    if missing:
        sys.exit(f"Clips missing from the pack: {sorted(missing)}")
    rig.animation_data_clear()
    for bone in rig.pose.bones:
        bone.matrix_basis = Matrix.Identity(4)
    for action in list(bpy.data.actions):
        if action.name not in spec["clips"]:
            bpy.data.actions.remove(action)
            continue
        # One muted track per clip; the exporter names each animation after its track.
        track = rig.animation_data_create().nla_tracks.new()
        track.name = action.name
        strip = track.strips.new(action.name, int(action.frame_range[0]), action)
        strip.action_slot = action.slots[0]
        track.mute = True
    for image in bpy.data.images:
        if image.size[0] > spec["texture_size"]:
            image.scale(spec["texture_size"], spec["texture_size"])

    weapon = bpy.data.objects[spec["weapon"][0]]
    if weapon.name not in bpy.context.view_layer.objects:
        scene.collection.objects.link(weapon)  # The pack keeps it in a hidden collection.
    decimate([weapon], 5_000)
    export_weapon(weapon, OUT / spec["weapon"][1], spec["weapon"][2])

    body = [o for o in scene.objects if o.type == "MESH" and any(m.type == "ARMATURE" for m in o.modifiers)]
    decimate(body, spec["triangles"])
    # glTF characters face +Z; the game's characters face -Z.
    rig.rotation_mode = "XYZ"
    rig.rotation_euler.z += math.pi
    export(OUT / spec["out"], [rig, *body], spec["clips"])


main()
