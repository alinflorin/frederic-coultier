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
    static union(shapes) { return new Shape(o_union_all(shapes.map((s) => sid(s, 'Shape.union')))); }

    fuse(o) { return new Shape(o_boolean(0, this._id, sid(o, 'fuse'))); }
    union(o) { return this.fuse(o); }
    cut(o) { return new Shape(o_boolean(1, this._id, sid(o, 'cut'))); }
    subtract(o) { return this.cut(o); }
    common(o) { return new Shape(o_boolean(2, this._id, sid(o, 'common'))); }
    intersect(o) { return this.common(o); }
    translate(v) { const [x, y, z] = p3(v, 'translate'); return new Shape(o_translate(this._id, x, y, z)); }
    rotate(deg, axis = [0, 0, 1], origin = [0, 0, 0]) { return new Shape(o_rotate(this._id, [...p3(origin, 'rotate origin'), ...p3(axis, 'rotate axis')], rad(deg))); }
    rotateX(deg) { return this.rotate(deg, [1, 0, 0]); }
    rotateY(deg) { return this.rotate(deg, [0, 1, 0]); }
    rotateZ(deg) { return this.rotate(deg, [0, 0, 1]); }
    scale(f, center = [0, 0, 0]) { const c = p3(center, 'scale center'); return new Shape(o_scale(this._id, c[0], c[1], c[2], __num(f, 'scale'))); }
    mirror(normal, origin = [0, 0, 0]) { return new Shape(o_mirror(this._id, [...p3(origin, 'mirror origin'), ...p3(normal, 'mirror normal')])); }
    clean() { return new Shape(o_clean(this._id)); }
    /** Rounds edges; without a list, all of them. */
    fillet(radius, edges) { return new Shape(o_fillet(this._id, __num(radius, 'fillet radius'), refs(edges || this.edges(), 'fillet'))); }
    chamfer(distance, edges) { return new Shape(o_chamfer(this._id, __num(distance, 'chamfer distance'), refs(edges || this.edges(), 'chamfer'))); }
    /** Hollows the shape: negative thickness grows inward. The faces listed are left open. */
    shell(thickness, openFaces = []) { return new Shape(o_shell(this._id, __num(thickness, 'shell thickness'), refs(openFaces, 'shell'))); }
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

  const flatten = (v, out) => {
    if (Array.isArray(v)) v.forEach((x) => flatten(x, out));
    else if (v instanceof Shape) out.push(v);
    else if (v instanceof Wire) throw new Error('the script returned a Wire; extrude or revolve it into a Shape first');
    else if (v !== undefined && v !== null) throw new Error('the script must return a Shape or an array of them (got ' + typeof v + ')');
    return out;
  };

  globalThis.Shape = Shape;
  globalThis.Wire = Wire;
  /** Mesh quality of the result: linear deflection (a fraction of the feature size unless relative is false) and angular, in degrees. */
  globalThis.setTessellation = ({ linear = 0.001, angular = 11, relative = true } = {}) => o_set_tessellation(linear, angular, !!relative);
  globalThis.__finish = (value) => {
    const parts = flatten(value, []);
    if (!parts.length) throw new Error('the script must return a Shape (or an array of them) with return');
    return (parts.length === 1 ? parts[0] : Shape.union(parts))._id;
  };
})();
