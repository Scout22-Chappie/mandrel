extends SceneTree

func _initialize():
    var dir = OS.get_cmdline_user_args()[0]
    var manifest = JSON.parse_string(FileAccess.get_file_as_string(dir.path_join("godot.godot.json")))
    var doc = GLTFDocument.new()
    var state = GLTFState.new()
    if doc.append_from_file(dir.path_join("godot.glb"), state) != OK:
        quit(1)
        return
    var scene = doc.generate_scene(state)
    var meshes = scene.find_children("*", "MeshInstance3D", true, false)
    if scene is MeshInstance3D:
        meshes.append(scene)
    if meshes.size() != 1 or meshes[0].mesh.get_faces().size() != 36:
        quit(2)
        return
    var imported = meshes[0].get_active_material(0)
    if not imported is StandardMaterial3D or not imported.albedo_texture or not imported.normal_texture or not imported.roughness_texture or not imported.metallic_texture or not imported.ao_texture:
        quit(3)
        return
    var mat = ORMMaterial3D.new()
    mat.normal_enabled = true
    var slots = {"base_color":"albedo_texture", "normal":"normal_texture", "orm_2":"orm_texture"}
    for role in slots:
        var image = Image.load_from_file(dir.path_join(manifest.bindings[0].maps[role].file))
        if not image or image.get_size() != Vector2i(2048,2048):
            quit(4)
            return
        var tex = ImageTexture.create_from_image(image)
        mat.set(slots[role], tex)
        if mat.get(slots[role]) != tex:
            quit(5)
            return
    meshes[0].set_surface_override_material(0, mat)
    if meshes[0].get_active_material(0) != mat:
        quit(6)
        return
    var report = FileAccess.open(dir.path_join("godot-host.json"), FileAccess.WRITE)
    report.store_string(JSON.stringify({"version":Engine.get_version_info().string,"meshes":meshes.size(),"sidecars":slots.size()}))
    report.close()
    scene.free()
    quit(0)
