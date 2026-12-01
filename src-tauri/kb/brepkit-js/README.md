# brepkit (.brepkit.js): scripting notes for this app

## How scripts run here (QuickJS, not Node, not a browser)

- A `.brepkit.js` file is the **body of a function**, run in an embedded QuickJS engine. It must `return` a solid or an array of solids; arrays and the other files of the project are joined (union) into one model.
- **No** `import` / `export` / `require`, **no** `async` / `await` / `Promise` code, no `fetch`, `window`, `document`, `setTimeout`, no Node APIs (`fs`, `Buffer`). Everything below is already in scope as a global. Code copied from the upstream library docs that starts with `import ... from`, `export default`, `async function main()` or `await` must be rewritten: drop the import, remove the async, and `return` the result.
- Plain modern JavaScript works (arrow functions, destructuring, classes, template strings, `Math`, array methods). `console.log(...)` shows up as echo output; an exception is reported with its file and line.
- Units are millimetres, **Z is up**. Make parameters top-level `const name = 1.5; // [min:step:max]` lines: they become sliders. Keep `let` out of that block.
- Limits: 120 s per script, about 1.5 GB of memory.

## API

API (basics only): `Solid.box/cylinder/cone/sphere/torus`, `Solid.extrude(profile, v)`, `Solid.revolve(profile, origin, axis, degrees)`, `Solid.union([...])`, `Profile.polygon(points)/rect(size)/circle(r)` (flat, in the XY plane), `fuse/cut/common` (aliases `union/subtract/intersect`), `translate/rotate/scale/transform`, `setTolerance(mm)`. **No fillets, no text, no `edges()`**, no arcs in profiles: use `.occt.js` for those. Revolving about `[0,1,0]` gives a ring with its axis along Y: `.rotate(90, [1,0,0])` turns it to Z.

## Tested recipes (jewelry shapes)

Every recipe below was rendered by this engine; the volume and bounding box are the measured result.

### brepkit: a band revolved from a rectangle profile (in XY, about Y), turned so the axis is Z.

`ring.brepkit.js` (rendered OK: vol=531.37 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// brepkit: a band revolved from a rectangle profile (in XY, about Y), turned so the axis is Z.
const size = 17, width = 5, wall = 1.8;
const prof = Profile.polygon([[size/2, -width/2], [size/2 + wall, -width/2], [size/2 + wall, width/2], [size/2, width/2]]);
return Solid.revolve(prof, [0, 0, 0], [0, 1, 0], 360).rotate(90, [1, 0, 0]);
```

### const p = Profile.polygon([[8.5,-2.5],[10.3,-2.5],[10.3,2.5],[8.5,2.5]]);

`revolve.brepkit.js` (rendered OK: undefined)

```js
const p = Profile.polygon([[8.5,-2.5],[10.3,-2.5],[10.3,2.5],[8.5,2.5]]);
return Solid.revolve(p, [0,0,0], [0,1,0], 360);
```

### const a = Solid.cylinder(10, 4);

`primitives.brepkit.js` (rendered OK: undefined)

```js
const a = Solid.cylinder(10, 4);
const b = Solid.cylinder(8, 6).translate([0, 0, -1]);
return a.cut(b);
```
