// The hero stage behind the window, through the interface the rest of the page uses:
//   init(stageEl), setScene(id), setVoice(level 0..1), setState(colour), pause(), resume().
// C7 fills it in with the WebGL stage (ui/js/hero/: layers, parallax, threads, heartbeat, scene changes).
// Until then a static picture stands in: the scene's art, filling the stage and right-aligned (UniformToFill,
// as $HeroSpec in install/helper-ui.ps1 places it), crossfaded on a scene change.

// Screens to scenes, as in $HeroSpec.
export const SCENES = {
  studio: 'assets/kafka_hero_lace_mic.jpg',
  studio_wow: 'assets/kafka_hero_lace_finger.jpg',
  studio_health: 'assets/kafka_hero_lace_exam.jpg',
  studio_models: 'assets/kafka_hero_lace_runway.jpg',
};

let stage = null;
let shown = '';
let pending = Promise.resolve();
let paused = false;

export function init(stageEl) {
  stage = stageEl;
}

/** Shows a scene; resolves once its art is decoded (or failed to load). */
export function setScene(id) {
  const art = SCENES[id];
  if (!stage || !art) return Promise.resolve();
  if (shown === id) return pending;
  shown = id;
  const img = new Image();
  img.className = 'stage-art';
  img.alt = '';
  img.decoding = 'async';
  img.dataset.scene = id;
  img.src = art;
  stage.appendChild(img);
  pending = img.decode().catch(() => {}).then(() => {
    if (shown !== id) { img.remove(); return; }
    img.classList.add('is-on');
    for (const old of stage.querySelectorAll('.stage-art')) {
      if (old !== img) setTimeout(() => old.remove(), 700);
    }
  });
  return pending;
}

/** How loud her voice is now (0..1): the threads follow it (C7). */
export function setVoice(level) {
  void level;
}

/** The state colour (green, amber, red, grey): the threads and rim light take it (C7). */
export function setState(colour) {
  if (stage) stage.dataset.state = colour;
}

/** Stops everything that moves only for show (window hidden or minimised). */
export function pause() {
  paused = true;
  document.body.classList.add('is-asleep');
}

/** Starts it again. */
export function resume() {
  paused = false;
  document.body.classList.remove('is-asleep');
}

export function isPaused() {
  return paused;
}
