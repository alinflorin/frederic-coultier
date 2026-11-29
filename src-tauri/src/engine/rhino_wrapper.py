# Runs inside Rhino (-_RunPythonScript). The script sees rs (rhinoscriptsyntax), Rhino, sc (scriptcontext) and print.
# Every visible object (breps, extrusions, surfaces, meshes, SubDs) is the model, in the units of the document (mm).
_triangles = []
_failure = None
try:
    import rhinoscriptsyntax as rs
    import scriptcontext as sc
    import Rhino

    _run({"__name__": "model", "rs": rs, "Rhino": Rhino, "sc": sc, "print": _print})
    G = Rhino.Geometry

    def meshes_of(geo):
        if isinstance(geo, G.Mesh):
            return [geo]
        if isinstance(geo, G.Extrusion):
            geo = geo.ToBrep(True)
        if isinstance(geo, G.Surface):
            geo = geo.ToBrep()
        if isinstance(geo, G.SubD):
            m = G.Mesh.CreateFromSubD(geo, 4)
            return [m] if m else []
        if isinstance(geo, G.Brep):
            parts = G.Mesh.CreateFromBrep(geo, G.MeshingParameters.Default)
            return list(parts) if parts else []
        return []

    for obj in sc.doc.Objects:
        if obj.IsDeleted or obj.IsHidden or not sc.doc.Layers[obj.Attributes.LayerIndex].IsVisible:
            continue
        for m in meshes_of(obj.Geometry):
            for f in m.Faces:
                idx = [(f.A, f.B, f.C)] if not f.IsQuad else [(f.A, f.B, f.C), (f.A, f.C, f.D)]
                for tri in idx:
                    pts = [m.Vertices[i] for i in tri]
                    _triangles.append(tuple((p.X, p.Y, p.Z) for p in pts))
except BaseException as e:
    _failure = e
_finish(_triangles, _failure)
if not globals().get("_KEEP"):  # started for this one script (not by the watcher): close Rhino
    try:
        sc.doc.Modified = False
        Rhino.RhinoApp.Exit()
    except Exception:
        pass
