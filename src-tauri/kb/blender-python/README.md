# Blender (.blender.py): modelling notes for this app

The script runs inside `blender --background` in an EMPTY scene (`bpy` and `print` are in scope; no `import` needed, though it works). Every visible mesh, curve, surface, metaball and text object, with its modifiers applied, is the model. 1 unit = 1 mm. Z is up. Nothing is "returned": just leave the objects in the scene. Operators that need a UI (viewport, selection by mouse) do not work in background mode: prefer `bmesh`, modifiers and data-API calls.

Other files here: `api_reference.txt` (operator signatures, bmesh.ops, mathutils: generated from the installed Blender), `examples/` (the official API examples), `guide/` (the official API overview, gotchas, best practice).

## Tested recipes

### Primitive, boolean with a modifier (a ring blank with a hole)
```python
import bpy
bpy.ops.mesh.primitive_cylinder_add(radius=11, depth=6, vertices=128)
ring = bpy.context.active_object
bpy.ops.mesh.primitive_cylinder_add(radius=9, depth=8, vertices=128)
hole = bpy.context.active_object
m = ring.modifiers.new("cut", 'BOOLEAN')
m.operation = 'DIFFERENCE'
m.object = hole
m.solver = 'EXACT'
hole.hide_viewport = True   # hidden objects are not part of the model
```

### Profile revolved around Z (the Screw modifier), then smoothed with a subdivision
```python
import bpy, bmesh
mesh = bpy.data.meshes.new("band")
ob = bpy.data.objects.new("band", mesh)
bpy.context.scene.collection.objects.link(ob)
bm = bmesh.new()
pts = [(8.5, 0, -2), (10.5, 0, -2), (10.5, 0, 2), (8.5, 0, 2)]   # x = radius, z = height
vs = [bm.verts.new(p) for p in pts]
for a, b in zip(vs, vs[1:] + vs[:1]):
    bm.edges.new((a, b))
bm.to_mesh(mesh); bm.free()
s = ob.modifiers.new("rev", 'SCREW')
s.angle = 6.283185307; s.steps = 128; s.render_steps = 128; s.use_merge_vertices = True; s.axis = 'Z'
```

### Curve with thickness (a wire, a prong) from points
```python
import bpy
cu = bpy.data.curves.new("wire", 'CURVE'); cu.dimensions = '3D'
cu.bevel_depth = 0.5; cu.bevel_resolution = 8; cu.use_fill_caps = True
sp = cu.splines.new('POLY'); sp.points.add(3)
for p, xyz in zip(sp.points, [(0,0,0,1),(5,0,3,1),(10,0,3,1),(15,0,0,1)]): p.co = xyz
ob = bpy.data.objects.new("wire", cu); bpy.context.scene.collection.objects.link(ob)
```

### Text
```python
import bpy
bpy.ops.object.text_add(location=(0, 0, 0))
t = bpy.context.active_object; t.data.body = "AB"; t.data.extrude = 0.3; t.data.size = 4
```

## Tips
- Booleans: use `solver='EXACT'`; the cutter must be closed. Hide the cutter (`hide_viewport = True`) or delete it, or it is part of the model.
- Subdivision, bevel, solidify, mirror, array, screw, remesh are modifiers: add them with `ob.modifiers.new(name, TYPE)`; the app applies them when it reads the model.
- Build meshes with `bmesh` (`bmesh.ops.create_cube/create_uvsphere/create_cone/bevel/extrude_face_region/spin`), not with `bpy.ops` that depend on selection or context.
- This is slow (a program start per render): use it for what the built-in engines cannot do (subdivision surfaces, sculpt-like organic shapes, remesh).
