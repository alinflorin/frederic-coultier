(() => {
  const sid = (s, what) => {
    if (!(s instanceof Solid)) throw new Error(what + ': expected a Solid');
    return s._id;
  };
  const fid = (p, what) => {
    if (!(p instanceof Profile)) throw new Error(what + ': expected a Profile');
    return p._id;
  };
  const p3 = (v, what, d) => __vec3(v, what, d);
  // a 4x4 row-major matrix
  const mul = (a, b) => {
    const r = new Array(16).fill(0);
    for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) for (let k = 0; k < 4; k++) r[i * 4 + j] += a[i * 4 + k] * b[k * 4 + j];
    return r;
  };
  const trans = (x, y, z) => [1, 0, 0, x, 0, 1, 0, y, 0, 0, 1, z, 0, 0, 0, 1];
  const scal = (x, y, z) => [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1];
  const rot = (axis, deg) => {
    const n = Math.hypot(...axis);
    if (n === 0) throw new Error('rotate: the axis is zero');
    const [x, y, z] = axis.map((v) => v / n), a = (deg * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a), t = 1 - c;
    return [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0, t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0, t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0, 0, 0, 0, 1];
  };

  class Profile {
    constructor(id) { this._id = id; }
    /** A flat polygon through the points (3D, all in one plane). */
    static polygon(points) {
      if (!Array.isArray(points) || points.length < 3) throw new Error('Profile.polygon: at least three points are needed');
      return new Profile(kp_polygon(points.flatMap((p) => p3(p, 'Profile.polygon point'))));
    }
    static rect(size, center = true) {
      const [w, h] = __vec2(size, 'Profile.rect size');
      const [x0, y0] = center ? [-w / 2, -h / 2] : [0, 0];
      return Profile.polygon([[x0, y0, 0], [x0 + w, y0, 0], [x0 + w, y0 + h, 0], [x0, y0 + h, 0]]);
    }
    /** A disc in the XY plane, centred on the origin. */
    static circle(radius) { return new Profile(kp_circle(__num(radius, 'Profile.circle radius'))); }
  }

  class Solid {
    constructor(id) { this._id = id; }
    static box(size, center = false) {
      const [w, d, h] = __vec3(size, 'Solid.box size');
      const b = new Solid(k_box(w, d, h));
      return center ? b.translate([-w / 2, -d / 2, -h / 2]) : b;
    }
    /** Along Z from the origin. */
    static cylinder(radius, height) { return new Solid(k_cylinder(__num(radius, 'Solid.cylinder radius'), __num(height, 'Solid.cylinder height'))); }
    static cone(r1, r2, height) { return new Solid(k_cone(__num(r1, 'r1'), __num(r2, 'r2'), __num(height, 'Solid.cone height'))); }
    static sphere(radius) { return new Solid(k_sphere(__num(radius, 'Solid.sphere radius'))); }
    static torus(majorRadius, minorRadius) { return new Solid(k_torus(__num(majorRadius, 'major radius'), __num(minorRadius, 'minor radius'))); }
    static extrude(profile, vector) { return new Solid(k_extrude(fid(profile, 'Solid.extrude'), ...p3(vector, 'Solid.extrude vector'))); }
    static revolve(profile, origin = [0, 0, 0], axis = [0, 0, 1], degrees = 360) {
      return new Solid(k_revolve(fid(profile, 'Solid.revolve'), [...p3(origin, 'origin'), ...p3(axis, 'axis')], __num(degrees, 'degrees')));
    }
    static union(solids) {
      if (!solids.length) throw new Error('Solid.union: nothing to join');
      return solids.reduce((a, b) => a.fuse(b));
    }
    fuse(o) { return new Solid(k_boolean(0, this._id, sid(o, 'fuse'))); }
    union(o) { return this.fuse(o); }
    cut(o) { return new Solid(k_boolean(1, this._id, sid(o, 'cut'))); }
    subtract(o) { return this.cut(o); }
    common(o) { return new Solid(k_boolean(2, this._id, sid(o, 'common'))); }
    intersect(o) { return this.common(o); }
    transform(m) { return new Solid(k_transform(this._id, m)); }
    translate(v) { const [x, y, z] = p3(v, 'translate'); return this.transform(trans(x, y, z)); }
    rotate(deg, axis = [0, 0, 1], origin = [0, 0, 0]) {
      const [ox, oy, oz] = p3(origin, 'rotate origin');
      return this.transform(mul(trans(ox, oy, oz), mul(rot(p3(axis, 'rotate axis'), __num(deg, 'angle')), trans(-ox, -oy, -oz))));
    }
    scale(f, origin = [0, 0, 0]) {
      const [sx, sy, sz] = p3(f, 'scale'), [ox, oy, oz] = p3(origin, 'scale origin');
      return this.transform(mul(trans(ox, oy, oz), mul(scal(sx, sy, sz), trans(-ox, -oy, -oz))));
    }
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
  globalThis.setTolerance = (mm) => k_set_deflection(__num(mm, 'setTolerance'));
  globalThis.__finish = (value) => {
    const parts = flatten(value, []);
    if (!parts.length) throw new Error('the script must return a Solid (or an array of them) with return');
    return (parts.length === 1 ? parts[0] : Solid.union(parts))._id;
  };
})();
