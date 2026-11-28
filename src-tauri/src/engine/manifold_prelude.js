(() => {
  const NAME = 'Manifold';
  const hid = (m, what) => {
    if (!m || typeof m._h !== 'number' || !(m instanceof Manifold)) throw new Error(what + ': expected a Manifold');
    return m._h;
  };
  const sid = (c, what) => {
    if (!c || typeof c._s !== 'number' || !(c instanceof CrossSection)) throw new Error(what + ': expected a CrossSection');
    return c._s;
  };
  const vec3 = (a, b, c, what) => (Array.isArray(a) ? __vec3(a, what) : [__num(a, what), __num(b, what, 0), __num(c, what, 0)]);
  const vec2 = (a, b, what) => (Array.isArray(a) ? __vec2(a, what) : [__num(a, what), __num(b, what, 0)]);
  const list = (a, b) => (Array.isArray(a) ? a : b === undefined ? [a] : [a, b]);

  class Manifold {
    constructor(h) {
      if (typeof h !== 'number') throw new Error('Manifold cannot be built from a mesh here: use Manifold.cube(), extrude() and friends, or importStl(name)');
      this._h = h;
    }
    static cube(size, center = false) {
      const [x, y, z] = __vec3(size === undefined ? [1, 1, 1] : size, 'Manifold.cube size');
      return new Manifold(m_cube(x, y, z, !!center));
    }
    static sphere(radius, circularSegments = 0) {
      return new Manifold(m_sphere(__num(radius, 'Manifold.sphere radius'), circularSegments | 0));
    }
    static cylinder(height, radiusLow, radiusHigh = -1, circularSegments = 0, center = false) {
      return new Manifold(
        m_cylinder(__num(height, 'Manifold.cylinder height'), __num(radiusLow, 'Manifold.cylinder radiusLow'), __num(radiusHigh, 'Manifold.cylinder radiusHigh'), circularSegments | 0, !!center),
      );
    }
    /** An extruded string: height along Z. */
    static text(string, height, options = {}) {
      return Manifold.extrude(CrossSection.text(string, options), __num(height, 'Manifold.text height'));
    }
    static tetrahedron() {
      return new Manifold(m_tetrahedron());
    }
    static extrude(cs, height, nDivisions = 0, twistDegrees = 0, scaleTop = [1, 1], center = false) {
      const [sx, sy] = typeof scaleTop === 'number' ? [scaleTop, scaleTop] : __vec2(scaleTop, 'Manifold.extrude scaleTop');
      let m = new Manifold(m_extrude(sid(cs, 'Manifold.extrude'), __num(height, 'Manifold.extrude height'), nDivisions | 0, twistDegrees, sx, sy));
      return center ? m.translate(0, 0, -height / 2) : m;
    }
    static revolve(cs, circularSegments = 0, revolveDegrees = 360) {
      return new Manifold(m_revolve(sid(cs, 'Manifold.revolve'), circularSegments | 0, revolveDegrees));
    }
    static union(a, b) {
      return Manifold._batch(0, list(a, b), 'Manifold.union');
    }
    static difference(a, b) {
      return Manifold._batch(1, list(a, b), 'Manifold.difference');
    }
    static intersection(a, b) {
      return Manifold._batch(2, list(a, b), 'Manifold.intersection');
    }
    static compose(parts) {
      return Manifold._batch(3, parts, 'Manifold.compose');
    }
    static hull(items) {
      if (!Array.isArray(items)) throw new Error('Manifold.hull: expected an array of Manifolds or of [x, y, z] points');
      if (items.length && Array.isArray(items[0])) return new Manifold(m_hull_points(items.flatMap((p) => __vec3(p, 'Manifold.hull point'))));
      return Manifold._batch(4, items, 'Manifold.hull');
    }
    static _batch(op, items, what) {
      if (!items.length) return new Manifold(m_empty());
      return new Manifold(m_batch(op, items.map((m) => hid(m, what))));
    }

    add(o) { return new Manifold(m_boolean(0, this._h, hid(o, 'add'))); }
    union(o) { return this.add(o); }
    subtract(o) { return new Manifold(m_boolean(1, this._h, hid(o, 'subtract'))); }
    difference(o) { return this.subtract(o); }
    intersect(o) { return new Manifold(m_boolean(2, this._h, hid(o, 'intersect'))); }
    intersection(o) { return this.intersect(o); }
    translate(x, y, z) { const v = vec3(x, y, z, 'translate'); return new Manifold(m_translate(this._h, v[0], v[1], v[2])); }
    rotate(x, y, z) { const v = vec3(x, y, z, 'rotate'); return new Manifold(m_rotate(this._h, v[0], v[1], v[2])); }
    scale(x, y, z) {
      const v = typeof x === 'number' && y === undefined ? [x, x, x] : vec3(x, y, z, 'scale');
      return new Manifold(m_scale(this._h, v[0], v[1], v[2]));
    }
    mirror(n) { const v = __vec3(n, 'mirror normal'); return new Manifold(m_mirror(this._h, v[0], v[1], v[2])); }
    transform(m) {
      if (!Array.isArray(m) || m.length !== 16) throw new Error('transform: expected a 4x4 matrix as 16 numbers, column-major');
      return new Manifold(m_transform(this._h, m));
    }
    hull() { return new Manifold(m_hull(this._h)); }
    refine(n) { return new Manifold(m_refine(this._h, n | 0)); }
    simplify(tolerance = 0) { return new Manifold(m_simplify(this._h, tolerance)); }
    setTolerance(t) { return new Manifold(m_set_tolerance(this._h, t)); }
    trimByPlane(normal, offset = 0) { const v = __vec3(normal, 'trimByPlane normal'); return new Manifold(m_trim_by_plane(this._h, v[0], v[1], v[2], offset)); }
    minkowskiSum(o) { return new Manifold(m_minkowski(true, this._h, hid(o, 'minkowskiSum'))); }
    minkowskiDifference(o) { return new Manifold(m_minkowski(false, this._h, hid(o, 'minkowskiDifference'))); }
    decompose() { return m_decompose(this._h).map((h) => new Manifold(h)); }
    project() { return new CrossSection(undefined, undefined, m_project(this._h)); }
    slice(height = 0) { return new CrossSection(undefined, undefined, m_slice(this._h, height)); }
    asOriginal() { return this; }
    status() { return 'NoError'; }
    delete() {}
    volume() { return m_volume(this._h); }
    surfaceArea() { return m_surface_area(this._h); }
    isEmpty() { return m_is_empty(this._h); }
    numVert() { return m_num_vert(this._h); }
    numTri() { return m_num_tri(this._h); }
    numEdge() { return m_num_edge(this._h); }
    genus() { return m_genus(this._h); }
    boundingBox() {
      const b = m_bbox(this._h);
      return b.length ? { min: [b[0], b[1], b[2]], max: [b[3], b[4], b[5]] } : { min: [0, 0, 0], max: [0, 0, 0] };
    }
    minGap(o, searchLength) { return m_min_gap(this._h, hid(o, 'minGap'), searchLength); }
  }

  const RULES = { Positive: 0, EvenOdd: 1, NonZero: 2, Negative: 3 };
  const JOINS = { Round: 0, Square: 1, Miter: 2 };
  const contours = (p) => {
    if (!Array.isArray(p)) throw new Error('CrossSection: expected polygons as arrays of [x, y] points');
    const polys = p.length && Array.isArray(p[0]) && typeof p[0][0] === 'number' ? [p] : p;
    return polys.map((c) => c.flatMap((pt) => __vec2(pt, 'CrossSection point')));
  };

  class CrossSection {
    constructor(polygons, fillRule = 'Positive', handle) {
      if (typeof handle === 'number') this._s = handle;
      else {
        if (!(fillRule in RULES)) throw new Error('CrossSection: fillRule must be Positive, EvenOdd, NonZero or Negative');
        this._s = c_polygons(contours(polygons), RULES[fillRule]);
      }
    }
    static square(size = [1, 1], center = false) {
      const [x, y] = typeof size === 'number' ? [size, size] : __vec2(size, 'CrossSection.square size');
      return new CrossSection(undefined, undefined, c_square(x, y, !!center));
    }
    static circle(radius, circularSegments = 0) {
      return new CrossSection(undefined, undefined, c_circle(__num(radius, 'CrossSection.circle radius'), circularSegments | 0));
    }
    static ofPolygons(polygons, fillRule = 'Positive') { return new CrossSection(polygons, fillRule); }
    /** The outline of a string (the glyphs of text() in OpenSCAD). font: 'Liberation Sans', 'Liberation Serif:style=Bold', ... or an installed family. */
    static text(string, { size = 10, font = '', halign = 'left', valign = 'baseline', spacing = 1, segments = 16 } = {}) {
      return new CrossSection(undefined, undefined, c_text(String(string), String(font), String(halign), String(valign), [__num(size, 'text size'), __num(spacing, 'text spacing'), segments | 0]));
    }
    static union(a, b) { return CrossSection._batch(0, list(a, b)); }
    static difference(a, b) { return CrossSection._batch(1, list(a, b)); }
    static intersection(a, b) { return CrossSection._batch(2, list(a, b)); }
    static compose(parts) { return CrossSection._batch(3, parts); }
    static hull(parts) { return CrossSection._batch(4, parts); }
    static _batch(op, items) {
      if (!items.length) return new CrossSection([]);
      return new CrossSection(undefined, undefined, c_batch(op, items.map((c) => sid(c, 'CrossSection'))));
    }
    _w(h) { return new CrossSection(undefined, undefined, h); }
    add(o) { return this._w(c_boolean(0, this._s, sid(o, 'add'))); }
    union(o) { return this.add(o); }
    subtract(o) { return this._w(c_boolean(1, this._s, sid(o, 'subtract'))); }
    difference(o) { return this.subtract(o); }
    intersect(o) { return this._w(c_boolean(2, this._s, sid(o, 'intersect'))); }
    intersection(o) { return this.intersect(o); }
    translate(x, y) { const v = vec2(x, y, 'translate'); return this._w(c_translate(this._s, v[0], v[1])); }
    rotate(deg) { return this._w(c_rotate(this._s, __num(deg, 'rotate'))); }
    scale(x, y) {
      const v = typeof x === 'number' && y === undefined ? [x, x] : vec2(x, y, 'scale');
      return this._w(c_scale(this._s, v[0], v[1]));
    }
    mirror(axis) { const v = __vec2(axis, 'mirror axis'); return this._w(c_mirror(this._s, v[0], v[1])); }
    offset(delta, joinType = 'Round', miterLimit = 2, circularSegments = 0) {
      if (!(joinType in JOINS)) throw new Error('offset: joinType must be Round, Square or Miter');
      return this._w(c_offset(this._s, __num(delta, 'offset delta'), JOINS[joinType], miterLimit, circularSegments | 0));
    }
    hull() { return this._w(c_hull(this._s)); }
    simplify(epsilon = 1e-6) { return this._w(c_simplify(this._s, epsilon)); }
    decompose() { return c_decompose(this._s).map((h) => this._w(h)); }
    area() { return c_area(this._s); }
    isEmpty() { return c_is_empty(this._s); }
    numVert() { return c_num_vert(this._s); }
    bounds() { const b = c_bounds(this._s); return { min: [b[0], b[1]], max: [b[2], b[3]] }; }
    toPolygons() { return c_to_polygons(this._s).map((flat) => flat.reduce((acc, v, i) => (i % 2 ? (acc[acc.length - 1].push(v), acc) : (acc.push([v]), acc)), [])); }
    extrude(height, nDivisions = 0, twistDegrees = 0, scaleTop = [1, 1], center = false) { return Manifold.extrude(this, height, nDivisions, twistDegrees, scaleTop, center); }
    revolve(circularSegments = 0, revolveDegrees = 360) { return Manifold.revolve(this, circularSegments, revolveDegrees); }
    delete() {}
  }

  const flatten = (v, out) => {
    if (Array.isArray(v)) v.forEach((x) => flatten(x, out));
    else if (v instanceof Manifold) out.push(v);
    else if (v instanceof CrossSection) throw new Error('the script returned a CrossSection; extrude or revolve it into a Manifold first');
    else if (v !== undefined && v !== null) throw new Error('the script must return a Manifold or an array of them (got ' + typeof v + ')');
    return out;
  };

  globalThis.Manifold = Manifold;
  globalThis.CrossSection = CrossSection;
  globalThis.importStl = (name) => new Manifold(m_import(String(name)));
  globalThis.setCircularSegments = (n) => g_set_circular_segments(n | 0);
  globalThis.setMinCircularAngle = (d) => g_set_min_circular_angle(d);
  globalThis.setMinCircularEdgeLength = (l) => g_set_min_circular_edge_length(l);
  globalThis.Module = { Manifold, CrossSection, setCircularSegments, setMinCircularAngle, setMinCircularEdgeLength };
  globalThis.__finish = (value) => {
    const parts = flatten(value, []);
    if (!parts.length) throw new Error('the script must return a Manifold (or an array of them) with return');
    const m = parts.length === 1 ? parts[0] : Manifold.union(parts);
    return m._h;
  };
})();
