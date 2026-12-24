// How the hero looks: each scene's light, the thread colours per state, the voice-to-look mapping, the layer
// depths, and the small timing helpers (easing, key frames, a seeded random) the stage shares. The look is the
// approved "Stage" design (docs/REDESIGN.md, section 6); the depths, the drift, the dust and the heartbeat
// follow the HERO block of install/helper-ui.ps1.

/** What the design adds to each scene's fitted layout (heroes/<scene>.json holds what the masks give):
 *  scrim  where the dark behind the text column starts to ease off and where it ends, in art px;
 *  key    where her key light comes from (x right, y down): the rim light lies on the edges that face it;
 *  shift  how far the scene stands to the right of its place, css px: Health and Models make room for the
 *         sheet under their text (hero.js slides it in for a scene that has a shift). */
export const SCENE_LIGHT = {
  studio: { scrim: [892, 1108], key: [-1, -1], shift: 0 },
  studio_penthouse: { scrim: [900, 1118], key: [1, -0.6], shift: 0 },
  studio_wow: { scrim: [741, 957], key: [1, -0.6], shift: 0 },
  studio_health: { scrim: [1003, 1261], key: [1, -0.4], shift: 90 },
  studio_models: { scrim: [1003, 1304], key: [0, -1], shift: 90 },
  install: { scrim: [820, 1010], key: [-1, -0.6], shift: 0 },
};
const PLAIN_LIGHT = { scrim: [892, 1108], key: [-1, -1], shift: 0 };

export const lightOf = (id) => SCENE_LIGHT[id] || PLAIN_LIGHT;

/** How far each layer moves with the mouse, in art pixels; nearer layers move further and grow more as
 *  the camera drifts in. Kafka and both halves of her threads move together. */
export const DEPTH = { plate: 4, shade: 6, dust: 7, back: 11, fig: 11, front: 11, near: 20 };

/** The camera: the whole stage grows from 1.03 to 1.075 about the scene's focus and back, 27 s each way;
 *  each layer grows 0.2% more per art pixel of depth on the same beat. */
export const DRIFT = { from: 1.03, to: 1.075, seconds: 27, perDepth: 0.002 };

// The threads' colours run along the picture: A at art x 950, B 55% of the way, C at 1900. The last two are the
// heartbeat's: its light and the glow round it.
const INKS = {
  default: ['#FF5FB4', '#B48CFF', '#4FC3FF', '#F2FCFF', '#3EE6FF'],
  amber: ['#FFB84D', '#FFD48A', '#FF9A5C', '#FFF4D6', '#FFD166'],
  red: ['#FF5C77', '#9A6CA8', '#5C6AA0', '#FFE1E7', '#FF6B86'],
};
/** The two faint echoes of a thread, the same run of colour in every state. */
export const ECHOES = [
  { scale: 1.035, opacity: 0.22, inks: ['#FF6FD0', '#C79CFF', '#5FE0FF'].map(rgb) },
  { scale: 0.965, opacity: 0.12, inks: ['#FF5F86', '#998CFF', '#4F9CFF'].map(rgb) },
];

export function rgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** The colours of a state (green, amber, red, grey): the five inks as [r, g, b], then [how offline it is]
 *  (1 for red: the threads go faint and the scene behind her dims). Amber and red have their own inks, every
 *  other state the magenta to blue of the ready look. One list of numbers, so a change of state can ease. */
export function inksFor(state) {
  return [...(INKS[state] || INKS.default).map(rgb), [state === 'red' ? 1 : 0]];
}

/** How the stage looks for a voice of 0 (at rest) to 1 (speaking loudly). */
export function lookFor(voice) {
  return {
    over: 0.78 + 0.22 * voice,    // the threads' stretches over her
    under: 0.42 + 0.14 * voice,   // and under her
    glow: voice,                  // how much more the soft light round them spreads
    rim: 0.34 + 0.1 * voice,      // her rim light
    speed: 0.6 + 0.6 * voice,     // how fast the lights run, against each thread's seconds per turn
    tremble: 0.64 * voice,        // the threads over her tremble: css px each way (0.75 at most, both axes)
    dust: 0.6 + 0.4 * voice,
    pulse: 1.0 + 0.5 * voice,     // a heart that races a little while she speaks
  };
}

// Her voice as the look follows it: up in about 40 ms, held for 400 ms after the last level heard, then down
// over about 280 ms.
const VOICE = { attack: 0.04, release: 0.28, holdMs: 400 };

/** The voice the look shows, `dt` seconds on: `now` on its way to the level last heard (`heard` ms ago). */
export function followVoice(now, level, heard, dt) {
  const aim = heard > VOICE.holdMs ? 0 : level;
  return now + (aim - now) * (1 - Math.exp(-dt / (aim > now ? VOICE.attack : VOICE.release)));
}

export const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
export const mix = (a, b, k) => a + (b - a) * k;

/** The ease of a scene change, cubic-bezier(.2, 0, 0, 1): quick away, long to settle. */
export function easeSlip(t) {
  const x = clamp(t, 0, 1);
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 20; i++) {   // the curve's own parameter for this x
    const k = (lo + hi) / 2;
    if (3 * (1 - k) * (1 - k) * k * 0.2 + k * k * k < x) lo = k;
    else hi = k;
  }
  return 3 * (1 - lo) * lo * lo + lo * lo * lo;
}

/** A loop that goes from `a` to `b` and back with a sine ease, `seconds` each way (an AutoReverse loop). */
export function swing(a, b, seconds, t) {
  return a + (b - a) * (1 - Math.cos((Math.PI * t) / seconds)) / 2;
}

/** Linear key frames [[share of the beat, value], ...] at share `u` (0..1). */
export function keyframes(frames, u) {
  for (let i = 1; i < frames.length; i++) {
    const [u1, v1] = frames[i];
    if (u <= u1) {
      const [u0, v0] = frames[i - 1];
      return u1 > u0 ? v0 + (v1 - v0) * ((u - u0) / (u1 - u0)) : v1;
    }
  }
  return frames[frames.length - 1][1];
}

/** A small seeded random (mulberry32) so each scene's dust is the same every time. */
export function seeded(text) {
  let seed = 7;
  for (const ch of text) seed = (seed * 31 + ch.charCodeAt(0)) % 1000003;
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
