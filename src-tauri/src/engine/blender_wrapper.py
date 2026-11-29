# Runs inside `blender --background`. The script sees bpy and print, in an empty scene.
# Every visible mesh, curve, surface, metaball and text object, with its modifiers applied, is the model (1 unit = 1 mm).
_triangles = []
try:
    import bpy

    bpy.ops.wm.read_factory_settings(use_empty=True)
    _run({"__name__": "model", "bpy": bpy, "print": _print})
    bpy.context.view_layer.update()
    graph = bpy.context.evaluated_depsgraph_get()
    for ob in bpy.context.scene.objects:
        if ob.type not in {"MESH", "CURVE", "SURFACE", "META", "FONT"} or ob.hide_viewport or ob.hide_get():
            continue
        ev = ob.evaluated_get(graph)
        mesh = ev.to_mesh()
        if mesh is None:
            continue
        mesh.calc_loop_triangles()
        world = ob.matrix_world
        for t in mesh.loop_triangles:
            _triangles.append(tuple(tuple(world @ mesh.vertices[i].co) for i in t.vertices))
        ev.to_mesh_clear()
    _finish(_triangles)
except BaseException as e:
    _finish([], e)
