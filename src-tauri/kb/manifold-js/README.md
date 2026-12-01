# Manifold (.manifold.js): scripting notes for this app

## How scripts run here (QuickJS, not Node, not a browser)

- A `.manifold.js` file is the **body of a function**, run in an embedded QuickJS engine. It must `return` a solid or an array of solids; arrays and the other files of the project are joined (union) into one model.
- **No** `import` / `export` / `require`, **no** `async` / `await` / `Promise` code, no `fetch`, `window`, `document`, `setTimeout`, no Node APIs (`fs`, `Buffer`). Everything below is already in scope as a global. Code copied from the upstream library docs that starts with `import ... from`, `export default`, `async function main()` or `await` must be rewritten: drop the import, remove the async, and `return` the result.
- Plain modern JavaScript works (arrow functions, destructuring, classes, template strings, `Math`, array methods). `console.log(...)` shows up as echo output; an exception is reported with its file and line.
- Units are millimetres, **Z is up**. Make parameters top-level `const name = 1.5; // [min:step:max]` lines: they become sliders. Keep `let` out of that block.
- Limits: 120 s per script, about 1.5 GB of memory.

## API

- **Manifold** (`.manifold.js`): `Manifold.cube([x,y,z], center)`, `sphere(r, segments)`, `cylinder(h, rLow, rHigh, segments, center)`, `tetrahedron()`, `extrude(crossSection, h, divisions, twistDeg, scaleTop, center)`, `revolve(crossSection, segments, degrees)` (turns about the **Y** axis of the 2D shape: x is the radius), `union/difference/intersection([...])`, `hull([...])`, `compose`; methods `add`, `subtract`, `intersect`, `translate([x,y,z])`, `rotate([x,y,z])` (degrees), `scale`, `mirror(normal)`, `transform(mat4)`, `hull()`, `refine(n)`, `simplify()`, `trimByPlane(normal, offset)`, `minkowskiSum`, `project()`, `slice(z)`, `volume()`, `surfaceArea()`, `boundingBox()`, `minGap(other, searchLength)`. `CrossSection.square([w,h], center)`, `circle(r, segments)`, `ofPolygons([[ [x,y], ... ]])`, `offset(delta, 'Round'|'Square'|'Miter')`, booleans, `translate/rotate/scale/mirror`, `hull()`, `area()`. `CrossSection.text(string, {size, font, halign, valign, spacing})` and `Manifold.text(string, height, options)` make text. `importStl(name)` loads an imported mesh (it must be closed).

Not available here (it exists in upstream manifold-3d): building a Manifold from a mesh (`new Manifold(mesh)`), `levelSet`, `smooth`, `warp`, `setProperties`, `getMesh`. Use `importStl(name)` for imported meshes.

Revolve note: `Manifold.revolve(cs, segments, degrees)` turns the 2D shape about the shape's **Y axis**, the result's axis is **Z**: x is the radius, y becomes height.

## Tested recipes (jewelry shapes)

Every recipe below was rendered by this engine; the volume and bounding box are the measured result.

### Plain band: the profile (x = radius, y = height) revolved about Z. Comfort-fit: rounded outside.

`band_profile.manifold.js` (rendered OK: vol=488.84 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// Plain band: the profile (x = radius, y = height) revolved about Z. Comfort-fit: rounded outside.
const size = 17;      // [14:0.5:24] inner diameter, mm
const width = 5;      // [2:0.1:10]
const wall = 1.8;     // [1:0.1:4]
const r = size / 2;
const outer = CrossSection.square([wall, width]).translate([r, -width / 2]);
const rounded = outer.offset(-0.6, 'Round').offset(0.6, 'Round');   // round the corners
return Manifold.revolve(rounded, 128);
```

### Round bezel: a ring with a conical seat for a stone of diameter d (girdle sits on the seat).

`bezel.manifold.js` (rendered OK: vol=118.49 bbox=[-3.80, -3.80, 0.00]..[3.80, 3.80, 4.00])

```js
// Round bezel: a ring with a conical seat for a stone of diameter d (girdle sits on the seat).
const d = 6;          // [3:0.1:12] stone diameter
const wall = 0.8;     // [0.6:0.1:2]
const h = 4;          // [2:0.1:8]
const outerR = d / 2 + wall;
const body = Manifold.cylinder(h, outerR, outerR, 96);
const seat = Manifold.cylinder(h * 0.6, d / 2 - 0.4, d / 2, 96).translate([0, 0, h * 0.4 + 0.01]);
const top = Manifold.cylinder(h * 0.4 + 0.1, d / 2, d / 2, 96).translate([0, 0, h * 0.6]);
return body.subtract(seat).subtract(top);
```

### Four prongs around a stone: tapered posts with a ball tip, evenly spaced with a loop.

`prongs.manifold.js` (rendered OK: vol=46.27 bbox=[-3.90, -3.90, -0.80]..[3.90, 3.90, 4.34])

```js
// Four prongs around a stone: tapered posts with a ball tip, evenly spaced with a loop.
const stone = 6;      // [3:0.1:12] stone diameter
const n = 4;          // [3:1:8] number of prongs
const prongD = 0.9;   // [0.7:0.05:1.5]
const h = 4;          // [2:0.1:8]
const parts = [];
for (let i = 0; i < n; i++) {
  const post = Manifold.cylinder(h, prongD / 2, prongD / 2 * 0.75, 24);
  const tip = Manifold.sphere(prongD / 2 * 0.75, 24).translate([0, 0, h]);
  parts.push(post.add(tip).translate([stone / 2 + prongD * 0.2, 0, 0]).rotate([0, 0, (360 / n) * i]));
}
parts.push(Manifold.cylinder(0.8, stone / 2 + prongD, stone / 2 + prongD, 96).translate([0, 0, -0.8]));
return Manifold.union(parts);
```

### A round brilliant-style stone: crown, girdle, pavilion, as one revolved profile.

`gem.manifold.js` (rendered OK: vol=45.54 bbox=[-3.00, -3.00, -2.58]..[3.00, 3.00, 1.16])

```js
// A round brilliant-style stone: crown, girdle, pavilion, as one revolved profile.
const d = 6;          // [3:0.1:12] diameter
const girdle = 0.2 * d / 6;
const crown = 0.16 * d;   // crown height
const pav = 0.43 * d;     // pavilion depth
const r = d / 2;
const profile = CrossSection.ofPolygons([[
  [0, -pav], [r, 0], [r, girdle], [r * 0.55, girdle + crown], [0, girdle + crown],
]]);
return Manifold.revolve(profile, 16);   // 16 facets around
```

### Twisted band: extrude a star-like section with twist.

`twist.manifold.js` (rendered OK: vol=164.43 bbox=[-2.40, -2.40, 0.00]..[2.40, 2.40, 18.00])

```js
// Twisted band: extrude a star-like section with twist.
const twist = 90;     // [0:5:360] degrees
const section = CrossSection.square([4, 1.4], true).offset(0.3, 'Round');
return Manifold.extrude(section, 18, 40, twist);
```

### Text engraved on the outside of a band: extruded text, rotated onto the surface, subtracted.

`engrave.manifold.js` (rendered OK: vol=530.79 bbox=[-10.30, -10.30, -2.50]..[10.30, 10.30, 2.50])

```js
// Text engraved on the outside of a band: extruded text, rotated onto the surface, subtracted.
const r = 8.5, w = 5, wall = 1.8;
const band = Manifold.revolve(CrossSection.square([wall, w]).translate([r, -w / 2]), 128);
const txt = Manifold.text('LOVE', 0.5, { size: 2, halign: 'center', valign: 'center' })  // flat in XY, 0.5 tall in Z
  .rotate([90, 0, 0])                   // stand it up: now it faces -Y
  .translate([0, -(r + wall - 0.3), 0]);// sink 0.3 mm into the outer surface at the -Y side
return band.subtract(txt);
```

### A ring of beads (a pearl-string look): spheres on a circle, unioned.

`beads.manifold.js` (rendered OK: vol=35.20 bbox=[-9.90, -9.90, -0.90]..[9.90, 9.90, 0.90])

```js
// A ring of beads (a pearl-string look): spheres on a circle, unioned.
const n = 12;         // [4:1:40]
const R0 = 9, br = 0.9;
const beads = [];
for (let i = 0; i < n; i++) {
  const a = (i / n) * Math.PI * 2;
  beads.push(Manifold.sphere(br, 24).translate([Math.cos(a) * R0, Math.sin(a) * R0, 0]));
}
return Manifold.union(beads);
```

### Hollow a solid with a wall: subtract a shrunken copy (here a scaled one; for exact walls use CrossSection offset).

`hollow.manifold.js` (rendered OK: vol=814.40 bbox=[-8.00, -8.00, -8.00]..[8.00, 8.00, 7.86])

```js
// Hollow a solid with a wall: subtract a shrunken copy (here a scaled one; for exact walls use CrossSection offset).
const outer = Manifold.sphere(8, 64);
const inner = Manifold.sphere(8 - 1.2, 64);
return outer.subtract(inner).subtract(Manifold.cylinder(4, 1.5, 1.5, 32).translate([0, 0, 6]));  // a drain hole
```
