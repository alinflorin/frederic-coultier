# FreeCAD (.freecad.py): modelling notes for this app

The script runs in FreeCAD (`freecadcmd`) with `App`, `Part`, `doc` in scope. Set `result = <shape or list of shapes>`; that is the model (mm, Z up). Other files here: `Part_module_reference.txt` (every Part function and Shape/Face/Edge/Wire/Solid method with its docstring, generated from the installed FreeCAD), and the wiki pages on Part and topological scripting (CC BY 4.0, https://wiki.freecad.org).

## Tested recipes

### Ring band by revolving a profile, then a fillet
```python
import Part
V = App.Vector
profile = Part.makePolygon([V(8.5,0,-2), V(10.5,0,-2), V(10.5,0,2), V(8.5,0,2), V(8.5,0,-2)])
face = Part.Face(profile)
band = face.revolve(V(0,0,0), V(0,0,1), 360)
band = band.makeFillet(0.4, band.Edges)
result = band
```

### Booleans, sweep along a helix, text
```python
import Part
V = App.Vector
a = Part.makeCylinder(11, 6, V(0,0,-3)); b = Part.makeCylinder(9, 8, V(0,0,-4))
ring = a.cut(b)
helix = Part.makeHelix(3, 10, 4)                       # pitch, height, radius
circle = Part.Wire(Part.makeCircle(0.5, V(4,0,0), V(0,1,0)))
thread = Part.Wire(helix).makePipeShell([circle], True, True)
result = [ring, thread]
```

## Tips
- Shapes: `makeBox, makeCylinder, makeSphere, makeCone, makeTorus`; `extrude(vec)`, `revolve(base, axis, deg)`, `makeLoft`, `makePipeShell`, `makeOffsetShape`, `makeThickness`, `makeFillet(r, edges)`, `makeChamfer`; booleans `fuse/cut/common`.
- A fillet on every edge can fail on thin parts: select edges (`[e for e in s.Edges if ...]`).
- It is slow (a program start per render): use it when OpenCASCADE through `.occt.js` is not enough (the full Part API, STEP/IGES import, sheet and thread tools).
