// The Voice tab has two scenes, and they take turns (owner, 2026-12-23): Kafka in her penthouse, and at her
// microphone. A turn comes only as the tab opens, when the picture changes anyway: nothing changes by itself while
// someone is looking. It comes at most once in TURN_MS, so going round the tabs shows the same scene again, and
// never while she speaks. Which scene is up, and since when, outlives the page (the window's page is made again
// after a while in the tray) and the app.

const SCENES = ['studio_penthouse', 'studio'];
const TURN_MS = 30 * 60 * 1000;
const NOTE = 'koaxia-scene';

let up = null;   // { id, since }

function kept() {
  try {
    const note = JSON.parse(localStorage.getItem(NOTE));
    return note && SCENES.includes(note.id) && Number.isFinite(note.since) ? note : null;
  } catch {
    return null;   // no storage, or what is there is not a note
  }
}

/** The Voice tab's scene, asked for as the tab opens. */
export function voiceScene({ speaking = false } = {}) {
  up = up || kept();
  const now = Date.now();
  // (either way: a clock set back must not hold a scene up for longer)
  if (up && (speaking || Math.abs(now - up.since) < TURN_MS)) return up.id;
  up = { id: SCENES[(up ? SCENES.indexOf(up.id) + 1 : 0) % SCENES.length], since: now };
  try {
    localStorage.setItem(NOTE, JSON.stringify(up));
  } catch { /* without storage they still take turns while this page lives */ }
  return up.id;
}
