"""Run in Blender's factory-startup background session, never in the user's scene."""
import json
from pathlib import Path
import sys
import bpy

work = Path(sys.argv[-1])
manifest = json.loads((work / 'blender.blender.json').read_bytes())
previous = set(bpy.data.objects)
assert bpy.ops.import_scene.gltf(filepath=str(work / 'blender.glb')) == {'FINISHED'}
meshes = [o for o in bpy.data.objects if o not in previous and o.type == 'MESH']
assert len(meshes) == 1
mesh = meshes[0].data
assert len(mesh.polygons) == 12 and mesh.uv_layers.active and len(mesh.materials) == 1
material = mesh.materials[0]
tree = material.node_tree
bsdf = next(n for n in tree.nodes if n.type == 'BSDF_PRINCIPLED')
slots = {'base_color': 'Base Color', 'normal': 'Normal', 'metallic': 'Metallic', 'roughness': 'Roughness'}
assert all(bsdf.inputs[s].is_linked for s in slots.values())
assert all(tuple(n.image.size) == (2048, 2048) for n in tree.nodes if n.type == 'TEX_IMAGE')
for role, desc in manifest['bindings'][0]['maps'].items():
    image = bpy.data.images.load(str(work / desc['file']), check_existing=False)
    assert tuple(image.size) == (2048, 2048)
    image.colorspace_settings.name = 'sRGB' if desc['space'] == 'sRGB' else 'Non-Color'
    tex = tree.nodes.new('ShaderNodeTexImage')
    tex.image = image
    socket = tex.outputs['Color']
    if role == 'normal':
        normal = tree.nodes.new('ShaderNodeNormalMap')
        tree.links.new(socket, normal.inputs['Color'])
        socket = normal.outputs['Normal']
    if role == 'ao':
        # Principled has no AO input; use the glTF importer's occlusion socket.
        target = next(n.inputs['Occlusion'] for n in tree.nodes if n.type == 'GROUP' and 'Occlusion' in n.inputs)
    else:
        target = bsdf.inputs[slots[role]]
    tree.links.new(socket, target)
    assert target.links[0].from_socket == socket
(work / 'blender-host.json').write_text(json.dumps(dict(version=bpy.app.version_string, meshes=len(meshes), sidecars=len(manifest['bindings'][0]['maps']))))
