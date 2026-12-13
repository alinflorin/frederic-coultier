# Sculta-Pipe (.sculta): scripting notes for this app

Sculta (https://github.com/wrong-nebula/sculta, GPL-3.0-or-later) is a pure-Rust polyhedral modeling kernel with a small declarative language. In this app it is linked natively (`sculta-core`, `sculta-lang`): a `.sculta` file is **Sculta-Pipe**, evaluated in process, no command line.

## How scripts run here

- A `.sculta` file is a list of lines `name = expr | op | op ...`. Each assignment makes a **named part**. The model of the file is every part except the helpers: a part another operation consumed (`add`, `cut`, ... with a named operand) and any name that starts with `_` (`_tool = cyl(2, 10)`).
- Units are **millimetres** (the app sets them), **Z is up**. `units("cm")` inside the script changes the unit for what follows; avoid it.
- `#` starts a comment. No `;`, no braces. A line may continue with a leading `|`.
- Top-level `name = 12  # [min:step:max]` lines (a plain number) become sliders, like the Python engines. A test can override them: `build('plate.sculta', { w: 20 })`.
- An error names its line (`line 3: ...`), and a failed script changes nothing (the evaluation is transactional). Operations are **strict by default**: a boolean that would leave a non-watertight part fails instead of passing on bad geometry.
- Not available here (exist in the Sculta CLI/server only): file output (`--out`), the studio renderer, `.glb` import by path. The app shows, checks and exports the model itself. Instances (`inst`) and several parts are joined into one model.
- Unit tests: write them in JavaScript, `plate.test.sculta` for `plate.sculta`, with `build('plate.sculta')` (volume, size, shells, watertight) as for the other engines. Sculta-Pipe has no `assert` of its own.

## Reference (the language summary of Sculta itself)

```
Sculta-Pipe (Z-up, watertight, default m [mm in this app]; scalars persist):
# starts a comment. // is floor division.
name = expr | op (multi-line |; _tmp local; del("name"); def f(a=1)=expr; [e for i in range(n)], [e for i in xs], [e for (x,z) in pairs] (a mesh list pipes as its union; [..]+[..]; add/cut/union([..])); len(list or string), sum(numbers); math +-*/ // % sqrt sin cos tan asin acos atan atan2 abs pi; + joins strings and numbers ("tile_"+i); last exports; pass --scene (CLI) or scene=true (MCP) to export/render ALL parts).
Prims (at=(x,y,z)|[...], z0=Z, rot=(rx,ry,rz)):
box(sx,sy,sz) cyl(r,h,segs=32,axis=z) [6:k*60deg] cone(r0,r1,h,segs=32) sphere(r,segs=32,rings=) icosphere(r,subdiv=1) torus(R,r,segs=32,rings=) pipe(ro,ri,h)
revolve([(r,z),...],segs=32) extrude2d([(x,y),...],z0,z1,holes=) loft([(z,[(x,y),...]),...],t=0) sheet([[(x,y,z),...],...],t=0.02,closed=false) gear(z,m=,h=,bore=)
arc_tube(center=,rx=,rz=,start=-90,end=90,r=) tube([(x,y,z),...],r=) thread(r0,r1,pitch,turns) text3d("T",height=,depth=)
Ops (| or op(m,...); add/cut take at=):
add(b,at=) cut(b,at=) intersect(b) mirror(x|y|z) array(n,step) radial(n,r=,axis=z) shell(t,open_top=true) subsurf(levels=1,crease=false)
bevel(edges,w,segs=1) [vertical|top_rim|bottom_rim|outer_rim|sharp|seam|between(a,b)|all] extrude(faces,d) inset(faces,amt,depth=0) [top|bottom|sides|all]
move(x,y,z) rot(rx,ry,rz) scale(sx,sy,sz) align(x|y|z,min|center|max,val) on(base) align_z0(z)
mat(name,color=(r,g,b[,a]),metallic=0,roughness=0.5,alpha=1,emissive=(r,g,b),transmission=0,double_sided=false) color(r,g,b[,a]) smooth(angle=35) flat() group(path) inst(p,at=,rot=,group=) units("mm") [m|cm|mm|um|in|ft] clearance(a,b) section(part,z) features(part)
Topics (inspect): deform(solidify,deform) curves(bezier,nurbs,sweep) uv(unwrap,tangents,decimate,vcolor) remesh(remesh,bisect,load) scene(group,inst,decal_anchor)
```

## Topic: deform

Sculta-Pipe // Deform & Solidify:
- `solidify(t, offset=-1.0, open_top=false)` — true vertex-normal offset shell (safe on concave/curved shapes)
- `deform("bend"|"twist"|"taper", axis=x|y|z, angle=45, factor=0.5, subdivs=0)` — auto-subdivides & deforms
- `deform("curve", path=[(x,y,z),...], axis=x|y|z)` — parallel-transport curve warp (accepts `bezier()`/`nurbs()`)
- `deform("lattice", corners=[8 Vec3 points in (x,y,z) bit order: 000,100,010,110,001,101,011,111])` — trilinear 3D FFD cage

## Topic: curves

Sculta-Pipe // Curves & Sketch Holes:
- `bezier([(x,y,z),...], segs=24)` -> returns 3D path list for `tube()`, `sweep()`, `deform("curve")`
- `nurbs([(x,y,z),...], degree=3, segs=32, weights=)` -> clamped Cox-de Boor NURBS 3D path
- `extrude2d(outer, z0, z1, holes=[[(x,y),...], ...])` -> watertight extrusion with inner holes (no booleans)
- `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)` -> tapered/twisted 3D rail sweep

## Topic: uv (also: normals)

Sculta-Pipe // Smooth Normals, Tangents & LSCM UVs:
- `smooth(angle=35, weighted=true)` / `flat()` — auto-smooth & area/angle-weighted normals in GLB
- Bare `smooth(50)` or bare `flat()` (no part) changes the default for every part that never calls `smooth()`/`flat()`
- `unwrap(angle=45, margin=0.01)` — pure-Rust LSCM conformal UV unwrap + MaxRects atlas pack into [0,1]^2 (auto-emits MikkTSpace glTF `TANGENT`)
- `tangents(mode="mikk"|"radial", origin=, axis=)` — emit glTF `TANGENT` (`VEC4`); `"radial"` infers revolution axis for spun-metal anisotropy
- `vcolor(color=, low=, high=, axis=z, sun=, shadow=, ambient=0.35, steps=0, ao=0, faces=, multiply=false)` — bake per-corner vertex colors (gradients, directional/toon ramps, base/underside AO) exported as glTF 2.0 `COLOR_0`
- `decimate(ratio=0.5, faces=)` — Link-Condition QEM LOD reduction keeping WT=ok NM=0

## Topic: remesh

Sculta-Pipe // Remesh, Bisect & Import:
- `remesh(voxel_size=0.0)` — Surface Nets voxel remesh (0 = auto diag/28; heals dirty/multi-shell meshes to watertight)
- `bisect(normal=(0,0,1), offset=0.0, clear_inner=false)` — plane cut with a planar cap unless an existing opening survives
- `load("path.glb|obj|stl")` — import external 3D asset (or uploaded key in sculta-server)
- `features(part)` — compile & cache compact CAD facts (planes, bores/bosses, symmetry, wall thickness)

## Topic: scene

Sculta-Pipe // Multi-Object Scene Graph, Hierarchy & Instancing:
- `part = expr | group("pavilion/drum")` or `group("pavilion/drum", ["a", "b"])` — build nested glTF parents. Both forms accept pivot="origin" (default), "base", "center" or (x,y,z) in world units. Bounds include all descendants.
- `inst(proto, at=[(x,y,z),...], rot=[(rx,ry,rz),...], scale=..., group="pavilion/grille", name="bar")` — spawn lightweight instances sharing 1 `Arc<PolyMesh>` prototype (O(1) RAM, 1-line observe summary, shared glTF mesh).
- `part | decal_anchor("label", size=(w,h[,d]), at=(x,y,z), normal=(0,0,1), up=(0,1,0), mode="foil_sticker")` — attach an OBB decal projection frame (auto-transforms with part & exports in glTF `extras` / `asset.extras.sculta_decals`).
- For three instances, use `scale=[(sx,sy,sz)]` for a shared scale or `scale=[(s,s,s), ...]` for individual sizes. A flat triple of unequal numbers is ambiguous.
- Automatic O(V) GLB deduplication also collapses identical/translated/rotated/scaled parts into 1 shared glTF mesh automatically.
- Engine-ready GLB nodes: bare `pivot("base"|"center"|"origin")` sets every part's origin (geometry is stored relative to it; world placement unchanged); per part `| pivot("base")` or a hinge point `| pivot((x,y,z))` (set last). A scene that uses part pivots keeps one mesh per part (no deduplication).
- Pass `scene: true` to MCP `export` (or `--scene` in `sculta eval` / `sculta render` / `sculta draw`) to export ALL named parts & instances together (`.glb`/`.blend` hierarchy, `.obj` `o <name>` groups, multi-`<object>` `.3mf`, multi-solid `.step`, combined `.stl`, and full-scene `.png`/`.svg` previews). Without `--scene`, only the last-modified part exports.
- Prefix temporary/helper meshes with `_` (e.g. `_bar = ...`) so they stay local and do not appear in `scene.parts` or `scene: true` exports; remove an existing named part or instance set with `del("name")`.

## One-line usage of the less common ops

- `solidify`: `solidify(t, offset=-1.0, open_top=false)`
- `deform`: `deform("bend"|"twist"|"taper", axis=x|y|z, angle=45, factor=0.5, subdivs=0) | deform("curve", path=[(x,y,z),...], axis=x|y|z) | deform("lattice", corners=[8 pts])`
- `bezier`: `bezier([(x,y,z),...], segs=24)`
- `nurbs` / `bspline`: `nurbs([(x,y,z),...], degree=3, segs=32, weights=)`
- `sweep`: `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)`
- `unwrap` / `uv`: `unwrap(angle=45, margin=0.01)`
- `tangents`: `tangents(mode="mikk"|"radial", origin=(x,y,z), axis=z)`
- `decal_anchor` / `anchor`: `decal_anchor(name, size=(w,h[,d]), at=(x,y,z), normal=(0,0,1), up=(0,1,0), mode=)`
- `vcolor` / `bake_color`: `vcolor(color=(r,g,b), low=, high=, axis=z, sun=(x,y,z), shadow=, ambient=0.35, steps=0, ao=0, faces=, multiply=false)`
- `decimate` / `lod`: `decimate(ratio=0.5, faces=)`
- `remesh`: `remesh(voxel_size=0.0)`
- `bisect`: `bisect(normal=(0,0,1), offset=0.0, clear_inner=false)`
- `load_scene`: `load_scene("path.glb", yup=, frames=)`
- `load_solid`: `load_solid("path.glb", yup=)`
- `load` / `import`: `load("path.glb|obj|stl", yup=)`
- `group`: `group("parent/child") or group("parent/child", ["a", "b"])`
- `inst` / `instance`: `inst(proto, at=[(x,y,z),...], rot=[(rx,ry,rz),...], scale=, group=, name=)`
