// The hero stage behind the window, through the interface the rest of the page uses:
//   init(stageEl), setScene(id), setVoice(level 0..1), setState(colour), pause(), resume(), isPaused().
//
// The stage is drawn on the GPU (js/hero/stage.js, WebGL2): Kafka, crisp, over her softened scene, with her
// threads from heroes/<scene>.json (tools/hero_threads.py), the scrim behind the text column, mouse parallax, the
// camera drift, and the slip from one scene to the next. Two things over it are the page's own (css/stage.css):
// the solid sheet that slides in under the text of Health and Models, where the scene stands further right
// (SCENE_LIGHT's shift in js/hero/look.js), and the amber line along the top edge while a voice model loads.
//
// Without WebGL2, or if the GPU stage fails (a scene does not load, the GPU context is lost for good), a
// static picture stands in: the scene's art, filling the stage and right-aligned (UniformToFill), crossfaded
// on a scene change, with a scrim in CSS and Kafka, cut out by her mask, over it.
//
// Motion stops with prefers-reduced-motion, while the window is hidden or minimised (pause() and resume(),
// and the page's visibility), and in a screenshot run (?shot=1, as tools/shot_app.js opens the page): one
// still frame is drawn.

import { Stage } from './hero/stage.js';
import { lightOf } from './hero/look.js';

// The scenes the tabs show, each with its art (the static picture); its layout is heroes/<id>.json. The Voice tab has
// two, which take turns (js/hero/turns.js).
export const SCENES = {
  studio: 'assets/kafka_hero_lace_mic.jpg',
  studio_penthouse: 'assets/kafka_hero_penthouse.jpg',
  studio_wow: 'assets/kafka_hero_lace_finger.jpg',
  studio_health: 'assets/kafka_hero_lace_exam.jpg',
  studio_models: 'assets/kafka_hero_lace_runway.jpg',
  install: 'assets/kafka_hero_lace_walk.jpg',   // (the installer's window, js/installer.js)
};

let stage = null;   // the stage element
let gpu = null;     // the GPU stage, when there is one
let shown = '';
let pending = Promise.resolve();
let paused = false;

/** Starts the stage in its element. */
export function init(stageEl) {
  stage = stageEl;
  if (!stage) return;
  // While a voice model loads, a thin amber line along the top edge says how far it is: the seconds so far against the
  // seconds it took last time (the server says both; a first load has no last time, and then no line).
  const line = stage.parentNode.querySelector('.load-line');
  window.addEventListener('kafka:status', (e) => {
    const { status, health } = e.detail || {};
    const soFar = Number(health && health.loading_s);
    const lastTime = Number(health && health.last_load_s);
    const known = Boolean(status) && status.state === 'loading' && lastTime > 0 && soFar >= 0;
    if (!line) return;
    line.classList.toggle('is-on', known);
    line.style.setProperty('--p', known ? `${Math.min(97, (100 * soFar) / lastTime).toFixed(1)}%` : '0%');
  });
  const shot = new URLSearchParams(location.search).has('shot');
  try {
    gpu = new Stage(stage, { still: shot, onFail: toPicture });
  } catch (err) {
    console.warn('hero: the stage is drawn as a still picture:', err.message);
    gpu = null;
  }
  stage.dataset.drawn = gpu ? 'gpu' : 'picture';
  if (shot) {
    window.__kafkaHero = {
      probe: () => (gpu ? gpu.probe() : { mode: 'image', scene: shown }),
      // A still frame of her speaking at this level (0..1), for the shots of the rest-to-voice range
      voice: (level) => gpu && gpu.showStillVoice(level),
      // How much of each thread shows in the still frame (tools/shot_app.js checks the threads round her)
      threads: () => (gpu ? gpu.threadVisibility() : []),
      // The depth order, the threads' light at a voice level, and the frame pacing (shot_app.js checks them)
      depth: () => (gpu ? gpu.depthOrder() : null),
      light: (level) => (gpu ? gpu.threadLight(level) : 0),
      pacing: (options) => (gpu ? gpu.pacing(options) : null),
      // To look at what moves: a still frame some ms into a scene change, and her voice's envelope over time
      slip: (from, to, ms, options) => (gpu ? gpu.showSlip(from, to, ms, options) : null),
      envelope: (levels, until) => Stage.envelope(levels, until),
    };
  }
}

/** Shows a scene; resolves once it is drawn (or failed to load). */
export function setScene(id) {
  if (!stage || !SCENES[id]) return Promise.resolve();
  if (shown === id) return pending;
  shown = id;
  const { scrim, shift } = lightOf(id);
  stage.classList.toggle('has-sheet', shift > 0);
  // The still picture's own scrim (css/stage.css) lies where the GPU stage draws it: art px to css px, as the art fills
  // the stage. Under the sheet of Health and Models it does not matter.
  const room = stage.getBoundingClientRect();
  const [width, height] = [room.width || 1200, room.height || 676];   // (a window not laid out yet)
  const scale = Math.max(width / 1920, height / 1080);
  ['--scrim-from', '--scrim-to'].forEach((name, i) => {
    if (shift) stage.style.removeProperty(name);
    else stage.style.setProperty(name, `${Math.round(width - (1920 - scrim[i]) * scale)}px`);
  });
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

/** The GPU stage cannot go on: the still picture takes over. */
function toPicture(reason) {
  if (!gpu) return;
  console.warn('hero: the stage is drawn as a still picture:', reason);
  const dead = gpu;
  gpu = null;
  stage.dataset.drawn = 'picture';
  pending = (shown ? showPicture(shown) : Promise.resolve()).then(() => dead.destroy());
}

let pictureTurn = 0;   // only the newest picture asked for takes over the stage

function showPicture(id) {
  const turn = ++pictureTurn;
  // The scene, and Kafka alone (the same picture through her mask) over the scrim, which shades the room and not her
  const layer = (name) => {
    const img = new Image();
    img.className = name;
    img.alt = '';
    img.decoding = 'async';
    img.dataset.scene = id;
    img.src = SCENES[id];
    return stage.appendChild(img);
  };
  const [art, her] = [layer('stage-art'), layer('stage-her')];
  const mask = new Image();
  mask.src = SCENES[id].replace('.jpg', '_mask.png');
  her.style.webkitMaskImage = `url("${mask.src}")`;
  return Promise.allSettled([art, her, mask].map((img) => img.decode())).then(() => {
    // (a picture asked for earlier, even of the same scene, goes: two of them would each remove the other)
    if (shown !== id || turn !== pictureTurn) { art.remove(); her.remove(); return; }
    for (const old of stage.querySelectorAll('img')) {
      if (old === art || old === her) continue;
      if (old.matches('.stage-her')) old.classList.remove('is-on');   // (the new scene does not cover her: she fades)
      setTimeout(() => old.remove(), 700);
    }
    art.classList.add('is-on');
    her.classList.add('is-on');
  });
}

/** How loud her voice is now (0..1): the threads and her rim light brighten with it
 *  and the lights quicken. Call it as the
 *  level changes (about 15 times a second while she speaks); it falls back to rest by itself when the calls
 *  stop. */
export function setVoice(level) {
  if (gpu) gpu.setVoice(level);
}

/** The state colour (green, amber, red, grey): the threads take it; red dims the scene behind her too. */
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

export function isPaused() {
  return paused;
}
