// How the hero looks: the thread inks per state, the voice-to-look mapping, the layer depths, and the small
// timing helpers (easing, key frames, a seeded random) the stage shares. Values follow the HERO block of
// install/helper-ui.ps1 (Set-HeroTint, Get-HeroLook, $HeroDepth, Add-HeroMotes, Add-HeroSpot).

/** How far each layer moves with the mouse, in art pixels; nearer layers move further and grow more as
 *  the camera drifts in. Kafka and both halves of her threads move together. */
export const DEPTH = { plate: 4, shade: 6, dust: 7, aura: 11, back: 11, fig: 11, front: 11, near: 20 };

/** The camera: the whole stage grows from 1.03 to 1.075 about the scene's focus and back, 27 s each way;
 *  each layer grows 0.2% more per art pixel of depth on the same beat. */
export const DRIFT = { from: 1.03, to: 1.075, seconds: 27, perDepth: 0.002 };

// Thread inks: silk (the faint whole thread), tail, body, head (white-hot) and glow (the halo).
const INKS = {
  default: ['#E86AC8', '#C82E86', '#B44CFF', '#F2FCFF', '#3EE6FF'],
  amber: ['#F5B726', '#D97706', '#F59E0B', '#FFF4D6', '#FFD166'],
  red: ['#FF4265', '#9F1239', '#E11D48', '#FFE1E7', '#FF6B86'],
};

export function rgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** The five inks for a state colour (green, amber, red, grey) as [r, g, b] arrays: amber and red have their
 *  own, every other state the magenta and cyan of the ready look (as Set-HeroTint). */
export function inksFor(state) {
  return (INKS[state] || INKS.default).map(rgb);
}

/** How the threads look for a voice of 0 (at rest) to 1 (speaking loudly) (Get-HeroLook). */
export function lookFor(voice) {
  return {
    threads: 0.6 + 0.4 * voice,   // every thread (WPF 0.5 at rest: a little more, so they read as silk)
    glow: 0.28 + 0.72 * voice,    // the soft halo round the light
    swell: 1.0 + 0.05 * voice,    // the rings open out
    speed: 0.45 + 1.4 * voice,    // how fast the light runs, against each thread's seconds per turn
    dust: 0.6 + 0.4 * voice,
    aura: 0.3 + 0.35 * voice,     // her halo and rim light (WPF 0.45 at rest: softer, no cut-out outline)
    pulse: 1.0 + 0.5 * voice,     // a heart that races a little while she speaks
  };
}

export const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
export const mix = (a, b, k) => a + (b - a) * k;
export const easeOutCubic = (t) => 1 - (1 - clamp(t, 0, 1)) ** 3;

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
