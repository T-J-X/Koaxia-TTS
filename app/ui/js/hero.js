// The hero stage: one scene per tab ($HeroSpec in install/helper-ui.ps1), crossfaded on a tab change. C3 adds
// the clean plate and mask for depth, rings, threads, sheen and parallax, all paused while the window is hidden.

export const SCENES = {
  studio: { art: 'assets/kafka_hero_lace_mic.jpg', focus: [0.77, 0.20] },
  studio_wow: { art: 'assets/kafka_hero_lace_finger.jpg', focus: [0.73, 0.18] },
  studio_health: { art: 'assets/kafka_hero_lace_exam.jpg', focus: [0.73, 0.17] },
  studio_models: { art: 'assets/kafka_hero_lace_runway.jpg', focus: [0.74, 0.12] },
};

let stage = null;
let shown = '';
let pending = Promise.resolve();

export function init(stageEl) {
  stage = stageEl;
}

/** Shows a scene; resolves once its art is decoded (or failed to load). */
export function show(id) {
  const scene = SCENES[id];
  if (!stage || !scene) return Promise.resolve();
  if (shown === id) return pending;
  shown = id;
  const img = new Image();
  img.className = 'stage-art';
  img.alt = '';
  img.decoding = 'async';
  img.style.setProperty('--focus-x', `${scene.focus[0] * 100}%`);
  img.style.setProperty('--focus-y', `${scene.focus[1] * 100}%`);
  img.dataset.scene = id;
  img.src = scene.art;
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

/** Stops (or restarts) everything that moves only for show. */
export function setAwake(awake) {
  document.body.classList.toggle('is-asleep', !awake);
}
