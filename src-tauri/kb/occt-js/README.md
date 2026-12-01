# OpenCASCADE (.occt.js), Replicad style: scripting notes for this app

## How scripts run here (QuickJS, not Node, not a browser)

- A `.occt.js` file is the **body of a function**, run in an embedded QuickJS engine. It must `return` a solid or an array of solids; arrays and the other files of the project are joined (union) into one model.
- **No** `import` / `export` / `require`, **no** `async` / `await` / `Promise` code, no `fetch`, `window`, `document`, `setTimeout`, no Node APIs (`fs`, `Buffer`). Everything below is already in scope as a global. Code copied from the upstream library docs that starts with `import ... from`, `export default`, `async function main()` or `await` must be rewritten: drop the import, remove the async, and `return` the result.
- Plain modern JavaScript works (arrow functions, destructuring, classes, template strings, `Math`, array methods). `console.log(...)` shows up as echo output; an exception is reported with its file and line.
- Units are millimetres, **Z is up**. Make parameters top-level `const name = 1.5; // [min:step:max]` lines: they become sliders. Keep `let` out of that block.
- Limits: 120 s per script, about 1.5 GB of memory.

## API

- **OpenCASCADE** (`.occt.js`), angles in degrees, in the style of **Replicad** (code written for Replicad mostly runs as it is; every Replicad name below is in scope, no import needed):
  - Sketch and extrude: `drawRectangle(w, h)` / `drawCircle(r)` / `drawRoundedRectangle(w, h, r)` / `drawPolysides(r, n)`, or `draw([x, y]).hLine(d).vLine(d).line(dx, dy).lineTo([x, y]).polarLine(d, angle).threePointsArcTo(end, mid).close()`. Then `.sketchOnPlane('XY' | 'YZ' | 'ZX' | 'XZ', origin)` (origin: a point, or a number = offset along the plane's normal) and `.extrude(h)` or `.revolve([0, 1])` (about the plane's own y axis; `revolve(axis, { origin, angle })`). A drawing also has `translate` and `rotate`.
  - Solids: `makeBaseBox(x, y, z)` (corner at the origin), `makeCylinder(r, h, location, direction)`, `makeSphere(r)`, `makeCone(r1, r2, h, location, direction)`, `makeTorus(R, r)`; also `Shape.box([w,d,h], center)`, `Shape.sphere`, `Shape.cylinder(r, h, axis)`, `Shape.torus`, `Shape.text(string, depth, {size, font, halign, valign, spacing})`, `Shape.extrude(wire, [x,y,z])`, `Shape.revolve(wire, origin, axis, degrees)`, `Shape.sweep(profile, spine, {orient})`, `Shape.loft([wires], ruled)`, `Shape.union([...])`.
  - Methods: `fuse`, `cut`, `intersect`, `translate(x, y, z)` or `translate([x, y, z])`, `translateX/Y/Z`, `rotate(angle, position, direction)` (Replicad's order), `rotateX/Y/Z`, `scale(f, center)`, `mirror('YZ' | normal, origin)`, `fillet(r, finder)`, `chamfer(d, finder)`, `shell({ thickness, filter })` (inward; the faces the filter picks are left open) or `shell(-t, faces)`, `offset(d, faces)`, `clean()`, `volume()`, `boundingBox()`, `contains(p)`.
  - Finders pick edges and faces: `fillet(1, (e) => e.inDirection('Z'))`; edge finders `inDirection`, `ofLength`, `ofCurveType('LINE'|'CIRCLE')`, `inPlane(plane, origin)`, `containsPoint`, `atDistance`; face finders `inPlane`, `parallelTo`, `ofSurfaceType`, `containsPoint`, `atDistance`; both `.not((e) => ...)` and `.either([...])`. Or list them yourself from `shape.edges()` / `shape.faces()` and pass the items.
  - Wires (3D, for `Shape.extrude`/`revolve`/`sweep`/`loft`): `Wire.line(a,b)`, `arc(a,mid,b)`, `circle(r, axis)`, `polygon([...points])`, `rect([w,h])`, `bspline(points, closed)`, `helix(r, pitch, h)`, `Wire.join(...)`, `translate/rotate/scale/mirror`. `setTessellation({linear, angular, relative})` sets the mesh quality of the result.

The folder `replicad-docs/` holds the Replicad tutorials and recipes (concepts: sketching, planes, finders, fillets, shells, sweeps). Its API names match this engine, but its code samples assume a browser/Node project: **drop the `import`, the `main()` wrapper and any `async/await`, and `return` the shape**.

## Tested recipes (jewelry shapes)

Every recipe below was rendered by this engine; the volume and bounding box are the measured result.

### Band by revolving a sketched profile, then rounding the edges. Angles in degrees, mm.

`band.occt.js` (rendered OK: vol=518.51 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// Band by revolving a sketched profile, then rounding the edges. Angles in degrees, mm.
const size = 17;      // [14:0.5:24] inner diameter
const width = 5;      // [2:0.1:10]
const wall = 1.8;     // [1:0.1:4]
const r = size / 2;
// profile in the XZ plane: x = radius, (plane's y) = Z; revolve about the plane's y axis
const profile = draw([r, -width / 2]).hLine(wall).vLine(width).hLine(-wall).close();
let band = profile.sketchOnPlane('XZ').revolve([0, 1]);
band = band.fillet(0.5, (e) => e.ofCurveType('CIRCLE'));   // round both outer and inner rims
return band;
```

### Solid ring made from primitives, with a fillet on every circular edge and a shell-free seat cut.

`ring_cut.occt.js` (rendered OK: vol=518.51 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// Solid ring made from primitives, with a fillet on every circular edge and a shell-free seat cut.
const d = 17, w = 5, t = 1.8;
let ring = makeCylinder(d / 2 + t, w, [0, 0, -w / 2], [0, 0, 1]).cut(makeCylinder(d / 2, w + 2, [0, 0, -w / 2 - 1], [0, 0, 1]));
ring = ring.fillet(0.5);
return ring;
```

### Bezel cup: outer cylinder, seat cone and a top opening, with a fillet on the rim.

`bezel.occt.js` (rendered OK: vol=118.51 bbox=[-3.80, -3.80, 0.00]..[3.80, 3.80, 4.00])

```js
// Bezel cup: outer cylinder, seat cone and a top opening, with a fillet on the rim.
const d = 6, wall = 0.8, h = 4;
let cup = makeCylinder(d / 2 + wall, h);
const seat = makeCone(d / 2 - 0.4, d / 2, h * 0.6, [0, 0, h * 0.4 + 0.01], [0, 0, 1]);
const top = makeCylinder(d / 2, h * 0.4 + 0.1, [0, 0, h * 0.6], [0, 0, 1]);
cup = cup.cut(seat).cut(top);
return cup;
```

### A wire (round section) swept along a spine: a bracelet-like torus knot piece from a bspline.

`sweep.occt.js` (rendered OK: vol=79.41 bbox=[-0.00, -2.37, -4.83]..[40.00, 6.80, 4.83])

```js
// A wire (round section) swept along a spine: a bracelet-like torus knot piece from a bspline.
const spine = Wire.bspline([[0,0,0],[10,0,4],[20,6,0],[30,0,-4],[40,0,0]], false);
const profile = Wire.circle(0.8, [1, 0, 0]);     // circle in the plane normal to X at the start
return Shape.sweep(profile, spine, {});
```

### Loft between a circle and a square section: a pendant bail / transition piece.

`loft.occt.js` (rendered OK: vol=267.43 bbox=[-3.00, -3.00, 0.00]..[3.00, 3.00, 10.00])

```js
// Loft between a circle and a square section: a pendant bail / transition piece.
const a = Wire.circle(3, [0, 0, 1]);
const b = Wire.rect([5, 5]).translate([0, 0, 10]);
return Shape.loft([a, b], false);
```

### Hollow a box: shell with an open top face.

`shell.occt.js` (rendered OK: vol=836.72 bbox=[-10.00, -7.00, -4.00]..[10.00, 7.00, 4.00])

```js
// Hollow a box: shell with an open top face.
let box = Shape.box([20, 14, 8], true);
box = box.fillet(1.5, (e) => e.inDirection('Z'));
return box.shell({ thickness: 1.2, filter: (f) => f.inPlane('XY', 4) });
```

### Text as a solid, fused to a plate.

`text.occt.js` (rendered OK: vol=476.74 bbox=[-15.00, -5.00, -0.75]..[15.00, 5.00, 1.55])

```js
// Text as a solid, fused to a plate.
const plate = Shape.box([30, 10, 1.5], true);
const txt = Shape.text('AB 14K', 0.8, { size: 5, halign: 'center', valign: 'center' }).translate(0, 0, 0.75);
return plate.fuse(txt);
```

### A coil: a small circle swept along a helix (radius, pitch, height).

`helix.occt.js` (rendered OK: vol=168.66 bbox=[-8.92, -8.92, 5.40]..[8.92, 8.92, 18.60])

```js
// A coil: a small circle swept along a helix (radius, pitch, height).
const spine = Wire.helix(6, 3, 12, [0, 0, 1], [1, 0, 0]);
const section = Wire.circle(0.6, [0, 1, 0]).translate(6, 0, 0);   // at the helix start, normal to the path
return Shape.sweep(section, spine, { orient: 'torsion' });
```
