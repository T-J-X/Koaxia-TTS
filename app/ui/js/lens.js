// Liquid Glass lens for the pill buttons (docs/REDESIGN.md, section 5; docs/design/recipes/lens.js).
//
// For each distinct button size: an edge map drawn once on a canvas (red/green = the outward normal, strongest
// in the outer 46% of the height), wrapped in an SVG filter (feImage -> feDisplacementMap in user-space pixels,
// sRGB) with two passes (scale -44 red, -52 green-blue, screen-blended) for a hint of dispersion. The button's
// --lens becomes url(#id); kit.css uses it in backdrop-filter. Maps are built on resize only, never per frame.
// The feImage loads a data: URL, which the CSP allows (img-src 'self' data: blob:). With html.fg-lite (the hero
// stage found software rendering) there is no lens.

// The rail's tabs are watched too: CSS gives only the open one (and an open Settings button) the lens.
const SELECTOR = '.btn-primary, .btn-ghost, .btn-accent, .tab, .rail-btn, .stop-btn';
const NS = 'http://www.w3.org/2000/svg';
const cache = new Map();
let defs = null;
let next = 0;

// The edge map of a rounded rectangle of radius r (a pill when r is half the height): for each pixel, how far
// it is inside the edge and the outward normal there.
function edgeMap(w, h, r, bezel) {
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d');
  const img = ctx.createImageData(w, h);
  for (let j = 0; j < h; j++) {
    for (let i = 0; i < w; i++) {
      const px = i + 0.5;
      const py = j + 0.5;
      const cx = Math.min(Math.max(px, r), w - r);
      const cy = Math.min(Math.max(py, r), h - r);
      let nx;
      let ny;
      let edge;
      if (cx !== px && cy !== py) {
        // a corner: the distance to its arc
        const dx = px - cx;
        const dy = py - cy;
        const d = Math.hypot(dx, dy);
        edge = r - d;
        nx = d ? dx / d : 0;
        ny = d ? dy / d : 0;
      } else {
        // a straight side: the nearest one
        const sides = [[px, -1, 0], [w - px, 1, 0], [py, 0, -1], [h - py, 0, 1]];
        sides.sort((a, b) => a[0] - b[0]);
        [edge, nx, ny] = sides[0];
      }
      const t = edge < 0 ? 0 : Math.max(0, 1 - edge / bezel);
      const f = Math.pow(t, 1.6);
      const k = (j * w + i) * 4;
      img.data[k] = 128 + nx * f * 127;
      img.data[k + 1] = 128 + ny * f * 127;
      img.data[k + 2] = 128;
      img.data[k + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  return canvas.toDataURL();
}

function lensFor(w, h, r) {
  const key = `${w}x${h}r${r}`;
  if (cache.has(key)) return cache.get(key);
  if (!defs) {
    defs = document.createElementNS(NS, 'svg');
    defs.setAttribute('width', '0');
    defs.setAttribute('height', '0');
    defs.setAttribute('aria-hidden', 'true');
    defs.setAttribute('class', 'lens-defs');
    document.body.appendChild(defs);
  }
  const id = `btn-lens-${next++}`;
  const f = document.createElementNS(NS, 'filter');
  for (const [k, v] of [['id', id], ['x', 0], ['y', 0], ['width', w], ['height', h], ['filterUnits', 'userSpaceOnUse'],
    ['primitiveUnits', 'userSpaceOnUse'], ['color-interpolation-filters', 'sRGB']]) f.setAttribute(k, v);
  const add = (tag, attrs) => {
    const n = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
    f.appendChild(n);
  };
  add('feImage', { href: edgeMap(w, h, r, Math.min(h, w) * 0.46), x: 0, y: 0, width: w, height: h, result: 'm' });
  add('feDisplacementMap', { in: 'SourceGraphic', in2: 'm', scale: -44, xChannelSelector: 'R', yChannelSelector: 'G', result: 'd1' });
  add('feColorMatrix', { in: 'd1', values: '1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0', result: 'r' });
  add('feDisplacementMap', { in: 'SourceGraphic', in2: 'm', scale: -52, xChannelSelector: 'R', yChannelSelector: 'G', result: 'd2' });
  add('feColorMatrix', { in: 'd2', values: '0 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 1 0', result: 'gb' });
  add('feBlend', { in: 'r', in2: 'gb', mode: 'screen' });
  defs.appendChild(f);
  const value = `url(#${id})`;
  cache.set(key, value);
  return value;
}

const lite = () => document.documentElement.classList.contains('fg-lite');

/** Gives every Liquid Glass button its lens, now and as tabs build their markup. */
export function start() {
  if (typeof ResizeObserver !== 'function') return;
  const ro = new ResizeObserver((entries) => {
    if (lite()) return;
    for (const e of entries) {
      const b = e.target;
      const w = Math.round(b.offsetWidth);
      const h = Math.round(b.offsetHeight);
      const radius = Math.min(parseFloat(getComputedStyle(b).borderTopLeftRadius) || h / 2, h / 2, w / 2);
      if (w > 0 && h > 0) b.style.setProperty('--lens', lensFor(w, h, Math.round(radius)));
    }
  });
  const watch = () => document.querySelectorAll(SELECTOR).forEach((b) => {
    if (!b.dataset.lensed) {
      b.dataset.lensed = '1';
      ro.observe(b);
    }
  });
  watch();
  new MutationObserver(watch).observe(document.body, { childList: true, subtree: true });
  // A soft highlight follows the pointer across a button; nothing moves while the pointer is still.
  document.addEventListener('pointermove', (e) => {
    const b = e.target instanceof Element && e.target.closest(SELECTOR);
    if (!b) return;
    const r = b.getBoundingClientRect();
    b.style.setProperty('--mx', `${(((e.clientX - r.left) / r.width) * 100).toFixed(1)}%`);
    b.style.setProperty('--my', `${(((e.clientY - r.top) / r.height) * 100 - 40).toFixed(1)}%`);
  }, { passive: true });
}
