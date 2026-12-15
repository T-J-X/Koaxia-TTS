// The live readout in the frame (owner, 2026-12-11): CPU use, GPU use with its dedicated memory, and the model
// the server has loaded, on every tab, in the drag bar's #sys-stats slot. The host reads the numbers natively
// (the system_stats command: GetSystemTimes, the GPU performance counters, DXGI); the model comes from the
// /health the frame already reads (its 'kafka:status' event), so the readout adds no call to the server.
//
// It asks every 2 s while the window can be seen, and not at all while it cannot (the page's visibility, or the
// host's 'app://visibility'); then the host closes its GPU query (system_stats_pause) until the next reading.
// Each reading goes out as the 'kafka:sysstats' event for the Models tab's detail.

import { call, listen } from './api.js';

const POLL_MS = 2000;
const DOT = '·';

let strip = null;
let parts = null;
let timer = 0;
let busy = false;
let awake = true;
let health = null;
let known = false;   // a 'kafka:status' has come: the model can be named

function span(cls, text = '') {
  const el = document.createElement('span');
  el.className = cls;
  el.textContent = text;
  el.setAttribute('data-tauri-drag-region', '');   // the bar still moves the window
  return el;
}

function stat(key) {
  const el = span('stat');
  el.append(span('stat-k', key), span('stat-v'));
  return el;
}

/** Builds the strip and starts reading. */
export function init() {
  strip = document.getElementById('sys-stats');
  if (!strip) return;
  strip.setAttribute('data-tauri-drag-region', '');   // the gaps and the empty part still move the window
  parts = { cpu: stat('CPU'), gpu: stat('GPU'), model: span('stat stat-model') };
  parts.model.append(span('stat-k', 'Model'), span('model-dot'), span('stat-v'));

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

function setTip(el, text) {
  // The frame's tooltips move a title to data-tip once shown; a newer title wins.
  if (el.dataset.tip !== text && el.title !== text) el.title = text;
}

/** One line of words for each part; the hint says it in full. */
function render(s) {
  const { cpu, gpu, model } = parts;
  setText(cpu.lastChild, s.cpu_text);
  setTip(cpu, s.cpu_pct == null ? 'CPU in use: reading...' : `CPU in use, all cores: ${s.cpu_text}`);

  if (s.gpu) {
    const mem = s.gpu.vram_used_text ? `  ${DOT}  ${s.gpu.vram_used_text}` : '';
    setText(gpu.lastChild, `${s.gpu.busy_text}${mem}`);
    const memTip = s.gpu.vram_text ? `, ${s.gpu.vram_text} dedicated memory in use` : '';
    setTip(gpu, `${s.gpu.name}: ${s.gpu.busy_text === '--' ? 'reading' : `${s.gpu.busy_text} busy`}${memTip}`);
  }
  gpu.hidden = !s.gpu;

  const m = known ? s.model : { state: 'checking', text: 'checking', detail: 'Checking the server...' };
  model.dataset.state = m.state;
  setText(model.lastChild, m.text);
  setTip(model, `Voice model: ${m.text}. ${m.detail}`);

  if (!strip.firstChild) strip.append(cpu, gpu, model);
  // Words that would be cut ("Qwen 1.7B Neural, loading" beside the Models tab's caption) lose the MODEL key
  // first: the dot and the words still say what it is, and the hint says it in full.
  strip.classList.remove('is-tight');
  const words = model.lastChild;
  strip.classList.toggle('is-tight', words.scrollWidth > words.clientWidth);
}

/** Reads again now (the Models tab freed VRAM or switched models). */
export function poke() {
  if (awake && !busy) schedule(0);
}
