// The live readout in the footer's #sys-stats (owner, 2026-12-11): CPU use, GPU use and its dedicated memory. The
// host reads the numbers natively (the system_stats command: GetSystemTimes, the GPU performance counters, DXGI).
// The top bar's chip names the model in words; here it is in the hint and the description, from the /health the
// frame already reads (its 'kafka:status' event), so the readout adds no call to the server.
//
// It asks every 2 s while the window can be seen, and not at all while it cannot (the page's visibility, or the
// host's 'app://visibility'); then the host closes its GPU query (system_stats_pause) until the next reading.
// Each reading goes out as the 'kafka:sysstats' event for the Models tab's detail.

import { call, listen } from './api.js';

const POLL_MS = 2000;

let strip = null;
let parts = null;
let timer = 0;
let busy = false;
let awake = true;
let health = null;
let counted = false; // the GPU's use has been read once (a PC without its counters never says it)
let known = false;   // a 'kafka:status' has come: the model can be named

function span(cls, text = '') {
  const el = document.createElement('span');
  el.className = cls;
  el.textContent = text;
  el.setAttribute('data-tauri-drag-region', '');   // the bar still moves the window
  return el;
}

const stat = () => span('stat');

/** Builds the strip and starts reading. */
export function init() {
  strip = document.getElementById('sys-stats');
  if (!strip) return;
  strip.setAttribute('data-tauri-drag-region', '');   // the gaps and the empty part still move the window
  parts = { cpu: stat(), gpu: stat(), vram: stat() };

  window.addEventListener('kafka:status', (e) => {
    health = e.detail.health;
    known = true;
  });
  document.addEventListener('visibilitychange', () => setAwake(document.visibilityState === 'visible'));
  listen('app://visibility', (v) => setAwake(v === 'shown'));
  awake = document.visibilityState === 'visible';
  if (awake) schedule(0);
}

function setAwake(on) {
  if (on === awake) return;
  awake = on;
  clearTimeout(timer);
  if (on) schedule(0);
  else if (!busy) pause();   // a reading on its way pauses when it is back (poll's finally)
}

// The next reading waits for a pause on its way, so a quick hide and show never closes the query after it.
let pausing = Promise.resolve();

function pause() {
  pausing = call('system_stats_pause').catch((err) => console.warn('system_stats_pause', err));
}

function schedule(delay = POLL_MS) {
  clearTimeout(timer);
  timer = setTimeout(poll, delay);
}

async function poll() {
  if (busy) return;
  busy = true;
  try {
    await pausing;
    const stats = await call('system_stats', { health: known ? health : null });
    render(stats);
    window.dispatchEvent(new CustomEvent('kafka:sysstats', { detail: { stats, known } }));
  } catch (err) {
    console.warn('system_stats', err);
  } finally {
    busy = false;
    if (awake) schedule();
    else pause();
  }
}

function setText(el, text) {
  if (el.textContent !== text) el.textContent = text;
}

/** The whole readout's hint, for the pointer and for a screen reader. */
function setHint(text) {
  if (strip.getAttribute('aria-description') !== text) strip.setAttribute('aria-description', text);
  // The frame's tooltips move a title to data-tip once shown; a newer title wins.
  if (strip.dataset.tip !== text && strip.title !== text) strip.title = text;
}

/** Plain words for each number, and one hint that says them in full with the voice model. Without GPU counters
 *  (or its memory's) those parts are not there. */
function render(s) {
  const { cpu, gpu, vram } = parts;
  const hint = [s.cpu_pct == null ? 'CPU in use: reading...' : `CPU in use, all cores: ${s.cpu_text}.`];
  setText(cpu, `CPU ${s.cpu_text}`);

  const memory = (s.gpu && s.gpu.vram_text) || '';
  if (s.gpu) {
    if (s.gpu.busy_pct != null) counted = true;
    setText(gpu, `GPU ${s.gpu.busy_text}`);
    setText(vram, `VRAM ${memory}`);
    hint.push(`${s.gpu.name}: ${s.gpu.busy_text === '--' ? 'reading...' : `${s.gpu.busy_text} busy`}${memory ? `, ${memory} dedicated memory in use` : ''}.`);
  }
  gpu.hidden = !s.gpu || !counted;
  vram.hidden = !memory;

  const m = known ? s.model : { text: 'checking', detail: 'Checking the TTS server...' };
  hint.push(`Voice model: ${m.text}. ${m.detail}`);
  setHint(hint.join(' '));

  if (!strip.firstChild) strip.append(cpu, gpu, vram);
}

/** Reads again now (the Models tab freed VRAM or switched models). */
export function poke() {
  if (awake && !busy) schedule(0);
}
