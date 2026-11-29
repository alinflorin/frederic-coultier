# Runs inside FreeCADCmd. The script sees App, FreeCAD, Part, doc (a new document) and print.
# Its geometry is `result` (a shape, an object or a list of them) or else every solid left in the document.
_triangles = []
try:
    import FreeCAD as App
    import Part

    doc = App.newDocument("model")
    scope = {"__name__": "model", "App": App, "FreeCAD": App, "Part": Part, "doc": doc, "print": _print}
    try:
        import Mesh
        scope["Mesh"] = Mesh
    except Exception:
        pass
    _run(scope)

    def shapes_of(v):
        if v is None:
            return []
        if isinstance(v, (list, tuple)):
            return [s for x in v for s in shapes_of(x)]
        if isinstance(v, Part.Shape):
            return [v]
        if hasattr(v, "Shape"):
            return [v.Shape]
        return []

    if scope.get("result") is not None:
        shapes = shapes_of(scope["result"])
    else:
        shapes = [o.Shape for o in doc.Objects if hasattr(o, "Shape") and not o.InList]
    for shape in shapes:
        if not shape.Faces:
            continue
        points, facets = shape.tessellate(0.02)
        for a, b, c in facets:
            _triangles.append(tuple((points[i].x, points[i].y, points[i].z) for i in (a, b, c)))
    _finish(_triangles)
except BaseException as e:
    _finish([], e)
