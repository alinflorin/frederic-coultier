(() => {
  const sid = (s, what) => {
    if (!(s instanceof Solid)) throw new Error(what + ': expected a Solid');
    return s._id;
  };
  const pid = (p, what) => {
    if (!(p instanceof Profile)) throw new Error(what + ': expected a Profile');
    return p._id;
  };
  const p3 = (v, what, d) => __vec3(v, what, d);

  class Profile {
    constructor(id) { this._id = id; }
    /** A closed flat polygon through the points (3D points; a flat profile in the XY plane has z = 0). */
    static polygon(points) {
      if (!Array.isArray(points) || points.length < 3) throw new Error('Profile.polygon: at least three points are needed');
      return new Profile(tw_polygon(points.flatMap((p) => p3(p, 'Profile.polygon point'))));
    }
    static rect(size, center = true) {
      const [w, h] = __vec2(size, 'Profile.rect size');
      const [x0, y0] = center ? [-w / 2, -h / 2] : [0, 0];
      return Profile.polygon([[x0, y0, 0], [x0 + w, y0, 0], [x0 + w, y0 + h, 0], [x0, y0 + h, 0]]);
    }
    static circle(radius, axis = [0, 0, 1]) { return new Profile(tw_circle(__num(radius, 'Profile.circle radius'), p3(axis, 'Profile.circle axis'))); }
    static line(a, b) { return new Profile(tw_line([...p3(a, 'Profile.line a'), ...p3(b, 'Profile.line b')])); }
    static arc(a, mid, b) { return new Profile(tw_arc([a, mid, b].flatMap((p) => p3(p, 'Profile.arc point')))); }
    /** Lines and arcs joined end to end into one closed outline. */
    static join(...parts) { return new Profile(tw_join(parts.flat().map((p) => pid(p, 'Profile.join')))); }
    translate(v) { const [x, y, z] = p3(v, 'translate'); return new Profile(tw_translate(this._id, x, y, z)); }
    rotate(deg, axis = [0, 0, 1], origin = [0, 0, 0]) { return new Profile(tw_rotate(this._id, [...p3(origin, 'rotate origin'), ...p3(axis, 'rotate axis')], __num(deg, 'angle'))); }
    scale(f, origin = [0, 0, 0]) { const s = p3(f, 'scale'); return new Profile(tw_scale(this._id, [...p3(origin, 'scale origin'), ...s])); }
  }

  class Solid {
    constructor(id) { this._id = id; }
    static box(size, center = false) {
      const [w, d, h] = __vec3(size, 'Solid.box size');
      return center ? new Solid(t_box(-w / 2, -d / 2, -h / 2, w / 2, d / 2, h / 2)) : new Solid(t_box(0, 0, 0, w, d, h));
    }
    /** An extruded string (depth along Z, the baseline on y = 0). font: 'Liberation Sans', 'Liberation Serif:style=Bold', ... or an installed family. */
    static text(string, depth, { size = 10, font = '', halign = 'left', valign = 'baseline', spacing = 1, segments = 16 } = {}) {
      return new Solid(t_text(String(string), String(font), String(halign), String(valign), [__num(size, 'text size'), __num(spacing, 'text spacing'), segments | 0, __num(depth, 'Solid.text depth')]));
    }
    static extrude(profile, vector) { return new Solid(t_extrude(pid(profile, 'Solid.extrude'), ...p3(vector, 'Solid.extrude vector'))); }
    static revolve(profile, origin = [0, 0, 0], axis = [0, 0, 1], degrees = 360) {
      return new Solid(t_revolve(pid(profile, 'Solid.revolve'), [...p3(origin, 'origin'), ...p3(axis, 'axis')], __num(degrees, 'degrees')));
    }
    static cylinder(radius, height) { return Solid.extrude(Profile.circle(radius), [0, 0, __num(height, 'Solid.cylinder height')]); }
    static cone(r1, r2, height) {
      const h = __num(height, 'Solid.cone height');
      return Solid.revolve(Profile.polygon([[0, 0, 0], [__num(r1, 'r1'), 0, 0], [__num(r2, 'r2'), 0, h], [0, 0, h]]));
    }
    static sphere(radius) {
      const r = __num(radius, 'Solid.sphere radius');
      if (r <= 0) throw new Error('Solid.sphere: the radius must be positive');
      return Solid.revolve(Profile.join(Profile.arc([0, 0, -r], [r, 0, 0], [0, 0, r]), Profile.line([0, 0, r], [0, 0, -r])));
    }
    static torus(majorRadius, minorRadius) {
      return Solid.revolve(Profile.circle(minorRadius, [0, 1, 0]).translate([majorRadius, 0, 0]));
    }
    static union(solids) {
      if (!solids.length) throw new Error('Solid.union: nothing to join');
      return solids.reduce((a, b) => a.fuse(b));
    }

    fuse(o) { return new Solid(t_boolean(0, this._id, sid(o, 'fuse'))); }
    union(o) { return this.fuse(o); }
    cut(o) { return new Solid(t_boolean(1, this._id, sid(o, 'cut'))); }
    subtract(o) { return this.cut(o); }
    common(o) { return new Solid(t_boolean(2, this._id, sid(o, 'common'))); }
    intersect(o) { return this.common(o); }
    translate(v) { const [x, y, z] = p3(v, 'translate'); return new Solid(t_translate(this._id, x, y, z)); }
    rotate(deg, axis = [0, 0, 1], origin = [0, 0, 0]) { return new Solid(t_rotate(this._id, [...p3(origin, 'rotate origin'), ...p3(axis, 'rotate axis')], __num(deg, 'angle'))); }
    scale(f, origin = [0, 0, 0]) { return new Solid(t_scale(this._id, [...p3(origin, 'scale origin'), ...p3(f, 'scale')])); }
    /** Rounds edges (all of them when none are given): pick them from edges(). */
    fillet(radius, edges) {
      const list = (edges || this.edges()).map((e) => (typeof e === 'number' ? e : e.index));
      return new Solid(t_fillet(this._id, __num(radius, 'fillet radius'), list));
    }
    edges() {
      const f = t_edges(this._id), out = [];
      for (let i = 0; i < f.length; i += 6) out.push({ index: i / 6, start: f.slice(i, i + 3), end: f.slice(i + 3, i + 6) });
      return out;
    }
    boundingBox() { const b = t_bbox(this._id); return { min: b.slice(0, 3), max: b.slice(3, 6) }; }
    volume() { return t_volume(this._id); }
  }

  const flatten = (v, out) => {
    if (Array.isArray(v)) v.forEach((x) => flatten(x, out));
    else if (v instanceof Solid) out.push(v);
    else if (v instanceof Profile) throw new Error('the script returned a Profile; extrude or revolve it into a Solid first');
    else if (v !== undefined && v !== null) throw new Error('the script must return a Solid or an array of them (got ' + typeof v + ')');
    return out;
  };

  globalThis.Solid = Solid;
  globalThis.Profile = Profile;
  /** Chord tolerance of the mesh, in mm (default 0.005). */
  globalThis.setTolerance = (mm) => t_set_tolerance(__num(mm, 'setTolerance'));
  globalThis.__finish = (value) => {
    const parts = flatten(value, []);
    if (!parts.length) throw new Error('the script must return a Solid (or an array of them) with return');
    return (parts.length === 1 ? parts[0] : Solid.union(parts))._id;
  };
})();
