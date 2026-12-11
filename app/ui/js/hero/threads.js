// The threads as geometry: each thread of a scene's JSON (app/ui/heroes/<scene>.json, made by
// tools/hero_threads.py; the format is described there) becomes one triangle strip along its path, split into
// its far halves (drawn under Kafka) and its near halves (drawn over her). The light that runs along it is
// drawn by the thread shader from each vertex's place along the path.
//
// A vertex is 9 floats: centre x, y (the ring's centre: the thread opens out about it with her voice), offset
// x, y from that centre, normal x, y (across the path), side (-1 or 1: which edge of the strip), s (share of
// the path's length from its start) and |cos t| (0 at the middle of a half, 1 at its ends: the halves fade
// towards their ends as in the WPF window).

export const FLOATS = 9;
const STEPS_PER_TURN = 192;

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

/** The points of a thread from its start to its end: [{cx, cy, ox, oy, angle}], with a point exactly at
 *  every half turn (where it passes from far to near). A ring's last point is its first again. */
export function pathPoints(thread) {
  const turns = turnsOf(thread);
  const total = 2 * Math.PI * turns;
  const count = Math.ceil(STEPS_PER_TURN * turns);
  const angles = new Set();
  for (let i = 0; i <= count; i++) angles.add(Math.min(total, (total * i) / count));
  for (let k = 0; k * Math.PI <= total + 1e-9; k++) angles.add(Math.min(total, k * Math.PI));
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

/** A strip along points [{cx, cy, ox, oy, angle?}]: vertices, the share of the length at each point, and
 *  the total length (art pixels). `closed`: the first and last point are the same place. */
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
    const [xb, yb] = at(next);
    let tx = xb - xa;
    let ty = yb - ya;
    const tl = Math.hypot(tx, ty) || 1;
    tx /= tl;
    ty /= tl;
    const p = points[i];
    const fade = p.angle === undefined ? 0 : Math.abs(Math.cos(p.angle));
    for (let side = 0; side < 2; side++) {
      const o = (i * 2 + side) * FLOATS;
      data.set([p.cx, p.cy, p.ox, p.oy, -ty, tx, side ? 1 : -1, lengths[i] / length, fade], o);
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

/** A thread's geometry: {data (vertices), far, near (index lists), length (art px), turns, open}. */
export function threadGeometry(thread) {
  const points = pathPoints(thread);
  const open = thread.kind === 'helix';
  const { data, length } = strip(points, !open);
  const far = [];
  const near = [];
  // Split at every half turn: angles in (0, pi) are the near half (the lower half before tilt).
  let start = 0;
  for (let i = 1; i < points.length; i++) {
    const halfTurn = Math.round(points[i].angle / Math.PI);
    const boundary = Math.abs(points[i].angle - halfTurn * Math.PI) < 1e-9;
    if (boundary || i === points.length - 1) {
      const mid = (points[start].angle + points[i].angle) / 2;
      (Math.sin(mid) > 0 ? near : far).push(...indices(start, i));
      start = i;
    }
  }
  return { data, far, near, length, turns: turnsOf(thread), open };
}

/** The heartbeat's path (the stethoscope tube) as a strip: s is in art pixels here, not a share. */
export function spotGeometry(spot) {
  const pts = spot.path.map(([x, y]) => ({ cx: x, cy: y, ox: 0, oy: 0 }));
  if (pts.length < 2) return null;
  const { data, length } = strip(pts, false);
  for (let i = 0; i < data.length; i += FLOATS) data[i + 7] *= length;
  return { data, all: indices(0, pts.length - 1), length };
}
