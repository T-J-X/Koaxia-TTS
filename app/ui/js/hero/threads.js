// The threads as geometry: each thread of a scene's JSON (app/ui/heroes/<scene>.json, made by
// tools/hero_threads.py; the format is described there) becomes one triangle strip along its path, split into
// the stretches drawn under Kafka and those drawn over her. The thread weaves: where it is drawn over her comes
// from its "front" intervals (the WPF window's rule, near halves over her, when a thread has none). The light
// that runs along it is drawn by the thread shader from each vertex's place along the path.
//
// A vertex is 10 floats: centre x, y (the ring's centre: the thread opens out about it with her voice), offset
// x, y from that centre, normal x, y (across the path), side (-1 or 1: which edge of the strip), s (share of
// the path's length from its start), brightness (a near half 1 at its middle, a far half 0.5, both 0.46 at
// their ends; the WPF window's far half was 0.34, too faint once the threads lie close round her) and the most
// the strip may reach on this side (art px: on the inside of a tight bend the strip stops short of the bend's
// centre, or it would fold over itself).

/** Floats per attribute, in order: centre, offset, normal, side, s, brightness, reach limit. */
export const LAYOUT = [2, 2, 2, 1, 1, 1, 1];
export const FLOATS = LAYOUT.reduce((a, b) => a + b, 0);
const STEPS_PER_TURN = 192;
const NO_LIMIT = 1e4;

function profileAt(profile, angle) {
  if (!profile || !profile.length) return 1;
  const n = profile.length;
  const f = (((angle / (2 * Math.PI)) % 1) + 1) % 1 * n;
  const i = Math.floor(f) % n;
  const k = f - Math.floor(f);
  return profile[i] * (1 - k) + profile[(i + 1) % n] * k;
}

function stationAt(stations, s) {
  const f = Math.min(Math.max(s, 0), 1) * (stations.length - 1);
  const i = Math.min(Math.floor(f), stations.length - 2);
  const k = f - i;
  const a = stations[i];
  const b = stations[i + 1];
  const out = {};
  for (const key of ['cx', 'cy', 'rx', 'ry', 'tilt']) out[key] = a[key] * (1 - k) + b[key] * k;
  return out;
}

function onRing(r, angle, scale) {
  const t = (r.tilt * Math.PI) / 180;
  const dx = scale * r.rx * Math.cos(angle);
  const dy = scale * r.ry * Math.sin(angle);
  return [dx * Math.cos(t) - dy * Math.sin(t), dx * Math.sin(t) + dy * Math.cos(t)];
}

/** How many turns a thread makes along its path. */
export function turnsOf(thread) {
  return thread.kind === 'helix' ? thread.turns : 1;
}

/** Where the thread is drawn over her: [[u0, u1], ...] in share of its angle. */
function frontOf(thread) {
  if (Array.isArray(thread.front)) return thread.front;
  const turns = turnsOf(thread);
  const out = [];
  for (let k = 0; k < 2 * turns; k += 2) out.push([k / (2 * turns), Math.min(1, (k + 1) / (2 * turns))]);
  return out;
}

/** The points of a thread from its start to its end: [{cx, cy, ox, oy, angle}], with a point exactly at
 *  every half turn and every change of layer. A ring's last point is its first again. */
export function pathPoints(thread, front = frontOf(thread)) {
  const turns = turnsOf(thread);
  const total = 2 * Math.PI * turns;
  const count = Math.ceil(STEPS_PER_TURN * turns);
  const angles = new Set();
  for (let i = 0; i <= count; i++) angles.add(Math.min(total, (total * i) / count));
  for (let k = 0; k * Math.PI <= total + 1e-9; k++) angles.add(Math.min(total, k * Math.PI));
  for (const [a, b] of front) {
    angles.add(Math.min(Math.max(a, 0), 1) * total);
    angles.add(Math.min(Math.max(b, 0), 1) * total);
  }
  return [...angles].sort((a, b) => a - b).map((angle) => {
    if (thread.kind === 'helix') {
      const st = stationAt(thread.stations, angle / total);
      const [ox, oy] = onRing(st, angle, 1);
      return { cx: st.cx, cy: st.cy, ox, oy, angle };
    }
    const [ox, oy] = onRing(thread, angle, profileAt(thread.profile, angle));
    return { cx: thread.cx, cy: thread.cy, ox, oy, angle };
  });
}

/** A strip along points [{cx, cy, ox, oy, angle?}]: vertices, and the total length (art pixels).
 *  `closed`: the first and last point are the same place. */
function strip(points, closed) {
  const n = points.length;
  const at = (i) => [points[i].cx + points[i].ox, points[i].cy + points[i].oy];
  const lengths = [0];
  for (let i = 1; i < n; i++) {
    const [x0, y0] = at(i - 1);
    const [x1, y1] = at(i);
    lengths.push(lengths[i - 1] + Math.hypot(x1 - x0, y1 - y0));
  }
  const length = lengths[n - 1] || 1;
  const data = new Float32Array(n * 2 * FLOATS);
  for (let i = 0; i < n; i++) {
    // The direction along the path from the neighbours (round the join for a closed path)
    const prev = i > 0 ? i - 1 : closed ? n - 2 : 0;
    const next = i < n - 1 ? i + 1 : closed ? 1 : n - 1;
    const [xa, ya] = at(prev);
    const [x, y] = at(i);
    const [xb, yb] = at(next);
    let tx = xb - xa;
    let ty = yb - ya;
    const tl = Math.hypot(tx, ty) || 1;
    tx /= tl;
    ty /= tl;
    // How tightly the path bends here, and to which side: the radius of the circle through the neighbours
    const ax = x - xa;
    const ay = y - ya;
    const bx = xb - x;
    const by = yb - y;
    const cross = ax * by - ay * bx;
    const chord = Math.hypot(xb - xa, yb - ya);
    const radius = Math.abs(cross) > 1e-9 ? (Math.hypot(ax, ay) * Math.hypot(bx, by) * chord) / (2 * Math.abs(cross)) : Infinity;
    const inner = cross > 0 ? 1 : -1;   // the side (of normal (-ty, tx)) the bend's centre is on
    const p = points[i];
    let light = 0.46;
    if (p.angle !== undefined) {
      const mid = Math.sin(p.angle) > 0 ? 1 : 0.5;
      light = mid + (0.46 - mid) * Math.abs(Math.cos(p.angle));
    }
    for (let side = 0; side < 2; side++) {
      const sign = side ? 1 : -1;
      const limit = sign === inner && Number.isFinite(radius) ? 0.9 * radius : NO_LIMIT;
      const o = (i * 2 + side) * FLOATS;
      data.set([p.cx, p.cy, p.ox, p.oy, -ty, tx, sign, lengths[i] / length, light, limit], o);
    }
  }
  return { data, length };
}

function indices(from, to) {
  const out = [];
  for (let j = from; j < to; j++) {
    const a = 2 * j;
    out.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
  }
  return out;
}

/** A thread's geometry: {data (vertices), far, near (index lists: under her, over her), length (art px),
 *  open}. */
export function threadGeometry(thread) {
  const front = frontOf(thread);
  const points = pathPoints(thread, front);
  const open = thread.kind === 'helix';
  const { data, length } = strip(points, !open);
  const total = 2 * Math.PI * turnsOf(thread);
  const far = [];
  const near = [];
  for (let i = 0; i < points.length - 1; i++) {
    const u = (points[i].angle + points[i + 1].angle) / 2 / total;
    (front.some(([a, b]) => a <= u && u < b) ? near : far).push(...indices(i, i + 1));
  }
  return { data, far, near, length, open };
}

/** The heartbeat's path (the stethoscope tube, two points at least) as a strip: s is in art pixels here,
 *  not a share. */
export function spotGeometry(spot) {
  const pts = spot.path.map(([x, y]) => ({ cx: x, cy: y, ox: 0, oy: 0 }));
  const { data, length } = strip(pts, false);
  for (let i = 0; i < data.length; i += FLOATS) data[i + 7] *= length;
  return { data, all: indices(0, pts.length - 1), length };
}
