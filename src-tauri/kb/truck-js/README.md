# monstertruck (.truck.js): scripting notes for this app

## How scripts run here (QuickJS, not Node, not a browser)

- A `.truck.js` file is the **body of a function**, run in an embedded QuickJS engine. It must `return` a solid or an array of solids; arrays and the other files of the project are joined (union) into one model.
- **No** `import` / `export` / `require`, **no** `async` / `await` / `Promise` code, no `fetch`, `window`, `document`, `setTimeout`, no Node APIs (`fs`, `Buffer`). Everything below is already in scope as a global. Code copied from the upstream library docs that starts with `import ... from`, `export default`, `async function main()` or `await` must be rewritten: drop the import, remove the async, and `return` the result.
- Plain modern JavaScript works (arrow functions, destructuring, classes, template strings, `Math`, array methods). `console.log(...)` shows up as echo output; an exception is reported with its file and line.
- Units are millimetres, **Z is up**. Make parameters top-level `const name = 1.5; // [min:step:max]` lines: they become sliders. Keep `let` out of that block.
- Limits: 120 s per script, about 1.5 GB of memory.

## API

API: `Solid.box(size, center)/cylinder(r, h)/cone(r1, r2, h)/sphere(r)/torus(R, r)`, `Solid.extrude(profile, vector)`, `Solid.revolve(profile, origin, axis, degrees)`, `Solid.text(string, depth, {size, font, halign, valign, spacing, segments})`, `Solid.union([...])`; methods `fuse/cut/common` (aliases `union/subtract/intersect`), `translate([x,y,z])`, `rotate(deg, axis, origin)`, `scale(f, origin)`, `fillet(r, edges)` (experimental: may be refused), `edges()` (items with `index`, `start`, `end`), `boundingBox()`, `volume()`. `Profile.polygon(points)`, `Profile.rect(size, center=true)`, `Profile.circle(r, axis)`, `Profile.line(a,b)`, `Profile.arc(a,mid,b)`, `Profile.join(...)`, with `translate/rotate/scale`. A profile starts in the XY plane; `revolve` about axis `[0,1,0]` gives a ring whose axis is Y, so `.rotate(90, [1,0,0])` turns it to Z.

## Tested recipes (jewelry shapes)

Every recipe below was rendered by this engine; the volume and bounding box are the measured result.

### Truck: a ring revolved from a rectangle, then the rims rounded.

`ring.truck.js` (rendered OK: vol=531.35 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// Truck: a ring revolved from a rectangle, then the rims rounded.
const size = 17, width = 5, wall = 1.8;     // [14:0.5:24] [2:0.1:10] [1:0.1:4]
const profile = Profile.rect([wall, width]).translate([size / 2 + wall / 2, 0, 0]);   // centred rectangle in XY
let ring = Solid.revolve(profile, [0, 0, 0], [0, 1, 0], 360).rotate(90, [1, 0, 0]);   // axis Y -> Z
return ring;
```

### const a = Solid.cylinder(10, 4);

`primitives.truck.js` (rendered OK: vol=452.20 bbox=[-10.00, -10.00, -0.00]..[10.00, 10.00, 4.00])

```js
const a = Solid.cylinder(10, 4);
const b = Solid.cylinder(8, 6).translate([0, 0, -1]);
return a.cut(b);
```

### Truck: fillet one edge (experimental in monstertruck: it may refuse; then use .occt.js).

`fillet.truck.js` (rendered OK: vol=997.85 bbox=[0.00, 0.00, -0.00]..[10.00, 10.00, 10.00])

```js
// Truck: fillet one edge (experimental in monstertruck: it may refuse; then use .occt.js).
const box = Solid.box([10, 10, 10]);
const e = box.edges().filter((e) => Math.abs(e.start[2] - e.end[2]) > 5);   // the vertical edges
return box.fillet(1, [e[0]]);
```
