(() => {
  const rad = (deg) => (__num(deg, 'angle') * Math.PI) / 180;
  const sid = (s, what) => {
    if (!(s instanceof Shape)) throw new Error(what + ': expected a Shape');
    return s._id;
  };
  const wid = (w, what) => {
    if (!(w instanceof Wire)) throw new Error(what + ': expected a Wire');
    return w._id;
  };
  const p3 = (v, what, d) => __vec3(v, what, d);
  const refs = (items, what) =>
    items.map((e) => {
      const i = typeof e === 'number' ? e : e && e.index;
      if (!Number.isInteger(i)) throw new Error(what + ': expected items from shape.edges() / shape.faces()');
      return i;
    });
  const KINDS = ['other', 'plane', 'cylinder', 'cone', 'sphere', 'torus'];

  class Wire {
    constructor(id) { this._id = id; }
    static line(a, b) { const [x0, y0, z0] = p3(a, 'Wire.line start'), [x1, y1, z1] = p3(b, 'Wire.line end'); return new Wire(w_line(x0, y0, z0, x1, y1, z1)); }
    static arc(a, mid, b) { return new Wire(w_arc([a, mid, b].flatMap((p) => p3(p, 'Wire.arc point')))); }
    static circle(radius, axis = [0, 0, 1]) { const [x, y, z] = p3(axis, 'Wire.circle axis'); return new Wire(w_circle(__num(radius, 'Wire.circle radius'), x, y, z)); }
    static polygon(points) {
      if (!Array.isArray(points) || points.length < 3) throw new Error('Wire.polygon: at least three points are needed');
      return new Wire(w_polygon(points.flatMap((p) => p3(p, 'Wire.polygon point'))));
    }
    static rect(size, center = true) {
      const [w, h] = __vec2(size, 'Wire.rect size');
      const [x0, y0] = center ? [-w / 2, -h / 2] : [0, 0];
      return Wire.polygon([[x0, y0, 0], [x0 + w, y0, 0], [x0 + w, y0 + h, 0], [x0, y0 + h, 0]]);
    }
    static bspline(points, closed = false) { return new Wire(w_bspline(points.flatMap((p) => p3(p, 'Wire.bspline point')), !!closed)); }
    static helix(radius, pitch, height, axis = [0, 0, 1], xRef = [1, 0, 0]) {
      const a = p3(axis, 'Wire.helix axis'), x = p3(xRef, 'Wire.helix xRef');
      return new Wire(w_helix([__num(radius, 'radius'), __num(pitch, 'pitch'), __num(height, 'height'), a[0], a[1], a[2], x[0], x[1], x[2]]));
    }
    static join(...wires) { return new Wire(w_join(wires.flat().map((w) => wid(w, 'Wire.join')))); }
    add(...others) { return Wire.join(this, ...others); }
    translate(v) { const [x, y, z] = p3(v, 'translate'); return new Wire(w_translate(this._id, x, y, z)); }
    rotate(deg, axis = [0, 0, 1], origin = [0, 0, 0]) { return new Wire(w_rotate(this._id, [...p3(origin, 'rotate origin'), ...p3(axis, 'rotate axis')], rad(deg))); }
    scale(f, center = [0, 0, 0]) { const c = p3(center, 'scale center'); return new Wire(w_scale(this._id, c[0], c[1], c[2], __num(f, 'scale'))); }
    mirror(normal, origin = [0, 0, 0]) { return new Wire(w_mirror(this._id, [...p3(origin, 'mirror origin'), ...p3(normal, 'mirror normal')])); }
    get start() { const e = w_ends(this._id); return e.slice(0, 3); }
    get end() { const e = w_ends(this._id); return e.slice(3, 6); }
    isClosed() { return w_closed(this._id); }
    extrude(v) { return Shape.extrude(this, v); }
    revolve(origin, axis, degrees = 360) { return Shape.revolve(this, origin, axis, degrees); }
  }

  class Shape {
    constructor(id) { this._id = id; }
    static box(size, center = false) {
      const [w, d, h] = __vec3(size, 'Shape.box size');
      return center ? new Shape(o_box(-w / 2, -d / 2, -h / 2, w / 2, d / 2, h / 2)) : new Shape(o_box(0, 0, 0, w, d, h));
    }
    static boxCorners(a, b) { return new Shape(o_box(...p3(a, 'Shape.boxCorners a'), ...p3(b, 'Shape.boxCorners b'))); }
    static sphere(radius) { return new Shape(o_sphere(__num(radius, 'Shape.sphere radius'))); }
    static cylinder(radius, height, axis = [0, 0, 1]) {
      const a = p3(axis, 'Shape.cylinder axis'), n = Math.hypot(...a) || 1, h = __num(height, 'Shape.cylinder height');
      return new Shape(o_cylinder(__num(radius, 'Shape.cylinder radius'), (a[0] / n) * h, (a[1] / n) * h, (a[2] / n) * h));
    }
    static cone(r1, r2, height, axis = [0, 0, 1]) {
      const a = p3(axis, 'Shape.cone axis'), n = Math.hypot(...a) || 1, h = __num(height, 'Shape.cone height');
      return new Shape(o_cone(__num(r1, 'Shape.cone r1'), __num(r2, 'Shape.cone r2'), (a[0] / n) * h, (a[1] / n) * h, (a[2] / n) * h));
    }
    static torus(majorRadius, minorRadius, axis = [0, 0, 1]) { const a = p3(axis, 'Shape.torus axis'); return new Shape(o_torus(__num(majorRadius, 'major radius'), __num(minorRadius, 'minor radius'), a[0], a[1], a[2])); }
    static halfSpace(origin, normal) { return new Shape(o_half_space(...p3(origin, 'origin'), ...p3(normal, 'normal'))); }
    static extrude(wire, vector) { return new Shape(o_extrude(wid(wire, 'Shape.extrude'), ...p3(vector, 'Shape.extrude vector'))); }
    static revolve(wire, origin = [0, 0, 0], axis = [0, 0, 1], degrees = 360) {
      return new Shape(o_revolve(wid(wire, 'Shape.revolve'), [...p3(origin, 'origin'), ...p3(axis, 'axis')], rad(degrees)));
    }
    static sweep(profile, spine, options = {}) {
      const mode = { fixed: 0, torsion: 1, up: 2 }[options.orient || 'fixed'];
      if (mode === undefined) throw new Error("Shape.sweep: orient must be 'fixed', 'torsion' or 'up'");
      const up = p3(options.up || [0, 0, 1], 'up');
      return new Shape(o_sweep(wid(profile, 'Shape.sweep profile'), wid(spine, 'Shape.sweep spine'), mode, up[0], up[1], up[2]));
    }
    static loft(sections, ruled = false) {
      if (!Array.isArray(sections) || sections.length < 2) throw new Error('Shape.loft: at least two sections are needed');
      return new Shape(o_loft(sections.map((w) => wid(w, 'Shape.loft')), !!ruled));
    }
    /** An extruded string (depth along Z, the baseline on y = 0). font: 'Liberation Sans', 'Liberation Serif:style=Bold', ... or an installed family. */
    static text(string, depth, { size = 10, font = '', halign = 'left', valign = 'baseline', spacing = 1, segments = 16 } = {}) {
      return new Shape(o_text(String(string), String(font), String(halign), String(valign), [__num(size, 'text size'), __num(spacing, 'text spacing'), segments | 0, __num(depth, 'Shape.text depth')]));
    }
    static union(shapes) { return new Shape(o_union_all(shapes.map((s) => sid(s, 'Shape.union')))); }

    fuse(o) { return new Shape(o_boolean(0, this._id, sid(o, 'fuse'))); }
    union(o) { return this.fuse(o); }
    cut(o) { return new Shape(o_boolean(1, this._id, sid(o, 'cut'))); }
    subtract(o) { return this.cut(o); }
    common(o) { return new Shape(o_boolean(2, this._id, sid(o, 'common'))); }
    intersect(o) { return this.common(o); }
    /** translate([x, y, z]) or translate(x, y, z), as in Replicad. */
    translate(x, y, z) { const v = Array.isArray(x) ? p3(x, 'translate') : [__num(x, 'translate'), y === undefined ? 0 : y, z === undefined ? 0 : z]; return new Shape(o_translate(this._id, v[0], v[1], v[2])); }
    translateX(d) { return this.translate(d, 0, 0); }
    translateY(d) { return this.translate(0, d, 0); }
    translateZ(d) { return this.translate(0, 0, d); }
    /** Replicad's order: angle in degrees, a point of the axis, the axis direction. */
    rotate(deg, position = [0, 0, 0], direction = [0, 0, 1]) { return new Shape(o_rotate(this._id, [...p3(position, 'rotate position'), ...p3(direction, 'rotate direction')], rad(deg))); }
    rotateX(deg) { return this.rotate(deg, [0, 0, 0], [1, 0, 0]); }
    rotateY(deg) { return this.rotate(deg, [0, 0, 0], [0, 1, 0]); }
    rotateZ(deg) { return this.rotate(deg, [0, 0, 0], [0, 0, 1]); }
    scale(f, center = [0, 0, 0]) { const c = p3(center, 'scale center'); return new Shape(o_scale(this._id, c[0], c[1], c[2], __num(f, 'scale'))); }
    /** mirror('YZ') or mirror([1, 0, 0]): across the plane with that name, or the plane with that normal. */
    mirror(plane = 'YZ', origin = [0, 0, 0]) {
      const normal = typeof plane === 'string' ? planeOf(plane).z : p3(plane, 'mirror normal');
      return new Shape(o_mirror(this._id, [...p3(origin, 'mirror origin'), ...normal]));
    }
    clone() { return this; }
    intersect(o) { return this.common(o); }
    clean() { return new Shape(o_clean(this._id)); }
    /** Rounds edges; without a list, all of them. */
    fillet(radius, edges) { return new Shape(o_fillet(this._id, __num(radius, 'fillet radius'), refs(this._pick(edges, EdgeFinder), 'fillet'))); }
    chamfer(distance, edges) { return new Shape(o_chamfer(this._id, __num(distance, 'chamfer distance'), refs(this._pick(edges, EdgeFinder), 'chamfer'))); }
    /**
     * Hollows the shape. shell(-1, faces) (a negative number grows inward) or, as in Replicad,
     * shell({ thickness: 1, filter: (f) => f.inPlane('XY', 10) }): inward, the faces the filter picks are left open.
     */
    shell(arg, openFaces = []) {
      if (arg && typeof arg === 'object') return new Shape(o_shell(this._id, -Math.abs(__num(arg.thickness, 'shell thickness')), refs(this._pick(arg.filter, FaceFinder, false), 'shell')));
      return new Shape(o_shell(this._id, __num(arg, 'shell thickness'), refs(this._pick(openFaces, FaceFinder, false), 'shell')));
    }
    /** The edges (or faces) a list or a Replicad-style finder function stands for; with no argument all of them when `all`. */
    _pick(sel, Finder, all = true) {
      const items = Finder === EdgeFinder ? this.edges() : this.faces();
      if (sel === undefined || sel === null) return all ? items : [];
      if (typeof sel === 'function') return sel(new Finder()).select(items);
      if (sel instanceof Finder) return sel.select(items);
      return sel;
    }
    offset(distance, faces = []) { return new Shape(o_offset(this._id, __num(distance, 'offset distance'), refs(faces, 'offset'))); }

    edges() {
      const f = o_edges(this._id), out = [];
      for (let i = 0; i < f.length; i += 10) {
        const start = f.slice(i, i + 3), end = f.slice(i + 3, i + 6), mid = f.slice(i + 6, i + 9);
        out.push({ index: i / 10, start, end, mid, closed: f[i + 9] === 1 });
      }
      return out;
    }
    faces() {
      const f = o_faces(this._id), out = [];
      for (let i = 0; i < f.length; i += 9) {
        out.push({ index: i / 9, center: f.slice(i, i + 3), area: f[i + 3], axis: f.slice(i + 4, i + 7), kind: KINDS[f[i + 7]], radius: f[i + 8] });
      }
      return out;
    }
    volume() { return o_volume(this._id); }
    area() { return o_area(this._id); }
    center() { return o_center(this._id); }
    solidCount() { return o_count(this._id); }
    contains(p) { return o_contains(this._id, ...p3(p, 'contains')); }
    boundingBox() {
      const b = o_bbox(this._id);
      return b.length ? { min: b.slice(0, 3), max: b.slice(3, 6) } : { min: [0, 0, 0], max: [0, 0, 0] };
    }
  }


  // ---- Replicad-style API: planes, drawings, sketches and finders -------------------------------------------------

  const unit = (v) => { const n = Math.hypot(...v) || 1; return v.map((x) => x / n); };
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const near = (a, b, eps = 1e-6) => Math.abs(a - b) <= eps * Math.max(1, Math.abs(a), Math.abs(b));
  const DIRS = { X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1] };
  const dirOf = (d, what) => (typeof d === 'string' ? DIRS[d.toUpperCase()] || (() => { throw new Error(what + ': direction must be X, Y, Z or a vector'); })() : p3(d, what));
  // Replicad's named planes: x and z directions
  const PLANES = {
    XY: { x: [1, 0, 0], z: [0, 0, 1] }, YZ: { x: [0, 1, 0], z: [1, 0, 0] }, ZX: { x: [0, 0, 1], z: [0, 1, 0] },
    XZ: { x: [1, 0, 0], z: [0, -1, 0] }, YX: { x: [0, 1, 0], z: [0, 0, -1] }, ZY: { x: [0, 0, 1], z: [-1, 0, 0] },
  };
  const planeOf = (name) => {
    const p = PLANES[String(name).toUpperCase()];
    if (!p) throw new Error('unknown plane ' + JSON.stringify(name) + ': use XY, YZ, ZX, XZ, YX or ZY');
    return { x: p.x, z: p.z, y: cross(p.z, p.x) };
  };
  /** A frame from a plane name and an origin (a point, or a number: the offset along the plane's normal). */
  const frameOf = (plane, origin) => {
    const f = planeOf(plane);
    const o = origin === undefined ? [0, 0, 0] : typeof origin === 'number' ? f.z.map((c) => c * origin) : p3(origin, 'plane origin');
    return { ...f, o, at: (x, y) => [o[0] + f.x[0] * x + f.y[0] * y, o[1] + f.x[1] * x + f.y[1] * y, o[2] + f.x[2] * x + f.y[2] * y] };
  };

  /** A flat outline made of lines and arcs, or a circle, to be placed on a plane with sketchOnPlane(). */
  class Drawing {
    constructor(parts, closed) { this.parts = parts; this.closed = closed; }
    translate(dx, dy = 0) {
      const [x, y] = Array.isArray(dx) ? dx : [dx, dy];
      return new Drawing(this.parts.map((p) => (p.type === 'circle' ? { ...p, c: [p.c[0] + x, p.c[1] + y] } : { ...p, pts: p.pts.map(([a, b]) => [a + x, b + y]) })), this.closed);
    }
    rotate(deg, center = [0, 0]) {
      const a = (deg * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a);
      const r = ([x, y]) => [center[0] + (x - center[0]) * c - (y - center[1]) * s, center[1] + (x - center[0]) * s + (y - center[1]) * c];
      return new Drawing(this.parts.map((p) => (p.type === 'circle' ? { ...p, c: r(p.c) } : { ...p, pts: p.pts.map(r) })), this.closed);
    }
    sketchOnPlane(plane = 'XY', origin) { return new Sketch(this, frameOf(plane, origin)); }
  }

  /** draw([x, y]).hLine(10).vLine(5).lineTo([0, 0]).close() */
  class DrawingPen {
    constructor(origin = [0, 0]) { this.start = [origin[0], origin[1]]; this.at = this.start; this.parts = []; }
    _line(to) { this.parts.push({ type: 'line', pts: [this.at, to] }); this.at = to; return this; }
    lineTo(p) { return this._line([p[0], p[1]]); }
    line(dx, dy) { return this._line([this.at[0] + dx, this.at[1] + dy]); }
    hLine(d) { return this.line(d, 0); }
    vLine(d) { return this.line(0, d); }
    hLineTo(x) { return this._line([x, this.at[1]]); }
    vLineTo(y) { return this._line([this.at[0], y]); }
    polarLine(distance, angle) { const a = (angle * Math.PI) / 180; return this.line(distance * Math.cos(a), distance * Math.sin(a)); }
    /** An arc to `end` through `mid`. */
    threePointsArcTo(end, mid) { this.parts.push({ type: 'arc', pts: [this.at, [mid[0], mid[1]], [end[0], end[1]]] }); this.at = [end[0], end[1]]; return this; }
    threePointsArc(dx, dy, vx, vy) { return this.threePointsArcTo([this.at[0] + dx, this.at[1] + dy], [this.at[0] + vx, this.at[1] + vy]); }
    close() {
      if (Math.hypot(this.at[0] - this.start[0], this.at[1] - this.start[1]) > 1e-9) this._line(this.start);
      return new Drawing(this.parts, true);
    }
    done() { return new Drawing(this.parts, false); }
  }

  const draw = (origin) => new DrawingPen(origin);
  const drawCircle = (radius) => new Drawing([{ type: 'circle', r: __num(radius, 'drawCircle radius'), c: [0, 0] }], true);
  const polygonDrawing = (pts) => new Drawing(pts.map((p, i) => ({ type: 'line', pts: [p, pts[(i + 1) % pts.length]] })), true);
  /** Centred on the origin, as in Replicad. */
  const drawRectangle = (width, height = width) => {
    const w = __num(width, 'drawRectangle width') / 2, h = __num(height, 'drawRectangle height') / 2;
    return polygonDrawing([[-w, -h], [w, -h], [w, h], [-w, h]]);
  };
  const drawRoundedRectangle = (width, height, radius = 0) => {
    const w = width / 2, h = height / 2, r = Math.min(radius, w, h);
    if (r <= 0) return drawRectangle(width, height);
    const k = r * (1 - Math.SQRT1_2);
    const pen = draw([-w + r, -h]).lineTo([w - r, -h]).threePointsArcTo([w, -h + r], [w - k, -h + k]).lineTo([w, h - r]).threePointsArcTo([w - r, h], [w - k, h - k])
      .lineTo([-w + r, h]).threePointsArcTo([-w, h - r], [-w + k, h - k]).lineTo([-w, -h + r]).threePointsArcTo([-w + r, -h], [-w + k, -h + k]);
    return pen.close();
  };
  const drawPolysides = (radius, sides) => {
    const pts = [];
    for (let i = 0; i < sides; i++) { const a = (2 * Math.PI * i) / sides; pts.push([radius * Math.cos(a), radius * Math.sin(a)]); }
    return polygonDrawing(pts);
  };

  /** A drawing on a plane: extrude() or revolve() it into a Shape. */
  class Sketch {
    constructor(drawing, frame) { this.drawing = drawing; this.frame = frame; }
    _wire() {
      const f = this.frame, wires = this.drawing.parts.map((p) => {
        if (p.type === 'circle') return Wire.circle(p.r, f.z).translate(f.at(p.c[0], p.c[1]));
        if (p.type === 'line') return Wire.line(f.at(...p.pts[0]), f.at(...p.pts[1]));
        return Wire.arc(f.at(...p.pts[0]), f.at(...p.pts[1]), f.at(...p.pts[2]));
      });
      return wires.length === 1 ? wires[0] : Wire.join(...wires);
    }
    /** Along the plane's normal (a negative height goes the other way). */
    extrude(height) { const h = __num(height, 'extrude height'); return Shape.extrude(this._wire(), this.frame.z.map((c) => c * h)); }
    /** About an axis in the sketch's plane, given in the plane's own x and y: revolve([0, 1]) turns about the plane's y axis. Default: the plane's y axis. */
    revolve(axis = [0, 1], { origin = [0, 0], angle = 360 } = {}) {
      const f = this.frame, a = f.at(axis[0], axis[1]), o0 = f.at(origin[0], origin[1]);
      return Shape.revolve(this._wire(), o0, sub(a, f.o), angle);
    }
  }

  // Finders: build a filter by chaining, e.g. fillet(1, (e) => e.inDirection('Z').not((e) => e.ofLength(5)))
  class Finder {
    constructor() { this.tests = []; }
    _add(fn) { this.tests.push(fn); return this; }
    not(build) { const f = build(new this.constructor()); return this._add((x) => !f.test(x)); }
    either(builds) { const fs = builds.map((b) => b(new this.constructor())); return this._add((x) => fs.some((f) => f.test(x))); }
    test(x) { return this.tests.every((t) => t(x)); }
    select(items) { return items.filter((x) => this.test(x)); }
  }
  const lineLike = (e) => !e.closed && near(Math.hypot(...sub(e.mid, e.start)) + Math.hypot(...sub(e.end, e.mid)), Math.hypot(...sub(e.end, e.start)), 1e-5);
  const onPlane = (pt, fr) => near(dot(sub(pt, fr.o), fr.z), 0, 1e-6);
  class EdgeFinder extends Finder {
    inDirection(direction) { const d = unit(dirOf(direction, 'inDirection')); return this._add((e) => lineLike(e) && near(Math.hypot(...cross(unit(sub(e.end, e.start)), d)), 0, 1e-6)); }
    ofLength(length) { return this._add((e) => lineLike(e) && near(Math.hypot(...sub(e.end, e.start)), length, 1e-5)); }
    ofCurveType(type) { return this._add((e) => (String(type).toUpperCase() === 'LINE' ? lineLike(e) : !lineLike(e))); }
    inPlane(plane, origin) { const fr = frameOf(plane, origin); return this._add((e) => onPlane(e.start, fr) && onPlane(e.end, fr) && onPlane(e.mid, fr)); }
    containsPoint(point) {
      const p = p3(point, 'containsPoint');
      return this._add((e) => {
        if (lineLike(e)) { const d = sub(e.end, e.start), t = dot(sub(p, e.start), d) / (dot(d, d) || 1); return t >= -1e-9 && t <= 1 + 1e-9 && Math.hypot(...sub(p, e.start.map((c, i) => c + d[i] * t))) < 1e-6; }
        return [e.start, e.mid, e.end].some((q) => Math.hypot(...sub(p, q)) < 1e-6);
      });
    }
    atDistance(distance, point = [0, 0, 0]) { const p = p3(point, 'atDistance'); return this._add((e) => near(Math.hypot(...sub(e.mid, p)), distance, 1e-5)); }
  }
  class FaceFinder extends Finder {
    inPlane(plane, origin) { const fr = frameOf(plane, origin); return this._add((f) => f.kind === 'plane' && near(Math.abs(dot(unit(f.axis), fr.z)), 1, 1e-6) && onPlane(f.center, fr)); }
    parallelTo(plane) { const z = typeof plane === 'string' ? planeOf(plane).z : unit(p3(plane, 'parallelTo')); return this._add((f) => f.kind === 'plane' && near(Math.abs(dot(unit(f.axis), z)), 1, 1e-6)); }
    ofSurfaceType(type) { const t = { PLANE: 'plane', CYLINDRE: 'cylinder', CYLINDER: 'cylinder', CONE: 'cone', SPHERE: 'sphere', TORUS: 'torus' }[String(type).toUpperCase()]; return this._add((f) => f.kind === t); }
    containsPoint(point) { const p = p3(point, 'containsPoint'); return this._add((f) => f.kind === 'plane' && onPlane(p, { o: f.center, z: unit(f.axis) })); }
    atDistance(distance, point = [0, 0, 0]) { const p = p3(point, 'atDistance'); return this._add((f) => near(Math.hypot(...sub(f.center, p)), distance, 1e-5)); }
  }

  const unitSpin = (d) => unit(p3(d, 'direction'));
  /** Base at `location`, pointing along `direction`: makeCylinder(2, 10) is along Z from the origin. */
  const makeCylinder = (radius, height, location = [0, 0, 0], direction = [0, 0, 1]) => orient(Shape.cylinder(radius, height, [0, 0, 1]), location, direction);
  const makeCone = (radius, secondRadius, height, location = [0, 0, 0], direction = [0, 0, 1]) => orient(Shape.cone(radius, secondRadius, height, [0, 0, 1]), location, direction);
  const makeSphere = (radius) => Shape.sphere(radius);
  /** The corner at the origin, sizes along X, Y, Z. */
  const makeBaseBox = (xLength, yLength, zLength) => Shape.box([xLength, yLength, zLength]);
  const makeTorus = (majorRadius, minorRadius) => Shape.torus(majorRadius, minorRadius);
  // a shape built along +Z, turned to `direction` and moved to `location`
  function orient(shape, location, direction) {
    const d = unitSpin(direction), loc = p3(location, 'location');
    let s = shape;
    if (near(d[2], -1)) s = s.rotate(180, [0, 0, 0], [1, 0, 0]);
    else if (!near(d[2], 1)) { const axis = cross([0, 0, 1], d); s = s.rotate((Math.acos(Math.max(-1, Math.min(1, d[2]))) * 180) / Math.PI, [0, 0, 0], axis); }
    return s.translate(loc);
  }

  const flatten = (v, out) => {
    if (Array.isArray(v)) v.forEach((x) => flatten(x, out));
    else if (v instanceof Shape) out.push(v);
    else if (v instanceof Wire) throw new Error('the script returned a Wire; extrude or revolve it into a Shape first');
    else if (v !== undefined && v !== null) throw new Error('the script must return a Shape or an array of them (got ' + typeof v + ')');
    return out;
  };

  Object.assign(globalThis, { Shape, Wire, Drawing, Sketch, EdgeFinder, FaceFinder, draw, drawCircle, drawRectangle, drawRoundedRectangle, drawPolysides, makeCylinder, makeCone, makeSphere, makeBaseBox, makeTorus });
  /** Mesh quality of the result: linear deflection (a fraction of the feature size unless relative is false) and angular, in degrees. */
  globalThis.setTessellation = ({ linear = 0.001, angular = 11, relative = true } = {}) => o_set_tessellation(linear, angular, !!relative);
  globalThis.__finish = (value) => {
    const parts = flatten(value, []);
    if (!parts.length) throw new Error('the script must return a Shape (or an array of them) with return');
    return (parts.length === 1 ? parts[0] : Shape.union(parts))._id;
  };
})();
