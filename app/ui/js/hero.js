// The hero stage behind the window, through the interface the rest of the page uses:
//   init(stageEl), setScene(id), setVoice(level 0..1), setState(colour), pause(), resume(), isPaused().
//
// The stage is drawn on the GPU (js/hero/stage.js, WebGL2): Kafka in her scene with the WPF window's layer
// stack, her threads from heroes/<scene>.json (tools/hero_threads.py), mouse parallax, the camera drift, the
// cross-fade with torn tape on a scene change, and the frosted glass of the left column (.lens): the stage
// draws the blurred copy of itself under the column, so the lens element keeps only its tint and edge (its
// CSS backdrop blur is switched off while the GPU draws it).
//
// Without WebGL2, or if the GPU stage fails (a scene does not load, the GPU context is lost for good), a
// static picture stands in: the scene's art, filling the stage and right-aligned (UniformToFill), crossfaded
// on a scene change, with the lens's CSS blur.
//
// Motion stops with prefers-reduced-motion, while the window is hidden or minimised (pause() and resume(),
// and the page's visibility), and in a screenshot run (window.__kafkaShot, set by tools/shot_app.js, or
// ?shot=1): one still frame is drawn.

import { Stage } from './hero/stage.js';

// Screens to scenes, as in $HeroSpec: the art each scene shows (the static picture) and its layout.
export const SCENES = {
  studio: 'assets/kafka_hero_lace_mic.jpg',
  studio_wow: 'assets/kafka_hero_lace_finger.jpg',
  studio_health: 'assets/kafka_hero_lace_exam.jpg',
  studio_models: 'assets/kafka_hero_lace_runway.jpg',
};

// The glass's blur when the CSS draws it (no GPU stage): frame.css's own, which the GPU's matches.
const LENS_BLUR = '';

let stage = null;   // the stage element
let gpu = null;     // the GPU stage, when there is one
let lens = null;
let shown = '';
let pending = Promise.resolve();
let paused = false;

/** Who draws the glass's blur: the GPU stage ('none' here) or the CSS backdrop filter. The element keeps
 *  its tint, edge and shadow either way. */
function setLens(filter, by) {
  if (!lens) return;
  lens.style.backdropFilter = filter;
  lens.style.webkitBackdropFilter = filter;
  lens.dataset.hero = by;
}

/** Whether this is a screenshot run (one still frame, nothing moves). */
export function isShot() {
  return window.__kafkaShot === true || new URLSearchParams(location.search).has('shot');
}

export function init(stageEl, lensEl) {
  stage = stageEl;
  lens = lensEl || (stageEl && stageEl.parentElement && stageEl.parentElement.querySelector('.lens')) || null;
  if (!stage) return;
  try {
    gpu = new Stage(stage, { lens, still: isShot(), onFail: toPicture });
  } catch (err) {
    console.warn('hero: the stage is drawn as a still picture:', err.message);
    gpu = null;
  }
  if (gpu) setLens('none', 'gpu');
  else setLens(LENS_BLUR, 'picture');
  if (isShot()) {
    window.__kafkaHero = {
      probe: () => (gpu ? gpu.probe() : { mode: 'image', scene: shown }),
    };
  }
}

/** Shows a scene; resolves once it is drawn (or failed to load). */
export function setScene(id) {
  if (!stage || !SCENES[id]) return Promise.resolve();
  if (shown === id) return pending;
  shown = id;
  if (!gpu) {
    pending = showPicture(id);
    return pending;
  }
  const drawing = gpu.setScene(id).then((drawn) => {
    // The GPU stage gave up on this scene: wait for the picture that stands in
    if (!drawn && !gpu && shown === id && pending !== drawing) return pending;
    return undefined;
  });
  pending = drawing;
  return pending;
}

/** The GPU stage cannot go on: the still picture and the lens's own blur take over. */
function toPicture(reason) {
  if (!gpu) return;
  console.warn('hero: the stage is drawn as a still picture:', reason);
  const dead = gpu;
  gpu = null;
  setLens(LENS_BLUR, 'picture');
  pending = (shown ? showPicture(shown) : Promise.resolve()).then(() => dead.destroy());
}

function showPicture(id) {
  const img = new Image();
  img.className = 'stage-art';
  img.alt = '';
  img.decoding = 'async';
  img.dataset.scene = id;
  img.src = SCENES[id];
  stage.appendChild(img);
  return img.decode().catch(() => {}).then(() => {
    if (shown !== id) { img.remove(); return; }
    img.classList.add('is-on');
    for (const old of stage.querySelectorAll('img.stage-art')) {
      if (old !== img) setTimeout(() => old.remove(), 700);
    }
  });
}

/** How loud her voice is now (0..1): the threads brighten, quicken and open out with it. Call it as the
 *  level changes (about 15 times a second while she speaks); it falls back to rest by itself when the calls
 *  stop. */
export function setVoice(level) {
  if (gpu) gpu.setVoice(level);
}

/** The state colour (green, amber, red, grey): the threads and her rim light take it. */
export function setState(colour) {
  if (stage) stage.dataset.state = colour;
  if (gpu) gpu.setState(colour);
}

/** Stops everything that moves only for show (window hidden or minimised). */
export function pause() {
  paused = true;
  document.body.classList.add('is-asleep');
  if (gpu) gpu.pause();
}

/** Starts it again. */
export function resume() {
  paused = false;
  document.body.classList.remove('is-asleep');
  if (gpu) gpu.resume();
}

/** An in-app "reduce motion" setting: false keeps the stage still (the Windows setting is followed anyway). */
export function setMotion(on) {
  if (gpu) gpu.setMotion(on);
}

export function isPaused() {
  return paused;
}
