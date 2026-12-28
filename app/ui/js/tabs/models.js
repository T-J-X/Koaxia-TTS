// The Models tab (the WPF app's "Voice Model Swapper", TAB 3): what this PC is doing now (CPU, GPU, VRAM and the
// loaded model, from js/sysstats.js), a row per model the server lists (engines are data: GET /models decides how
// many and which, owner 2026-12-14), voice stability and memory with one status line under them, and Find more
// voices (a Hugging Face search, checked against this PC, one download at a time, Use for the models Kafka can
// speak with), which is one greyed line while the host allows only the kit's voices. The host does every call to
// the server and writes every word from the server's answer (kafka_app_core::models); this module draws what it
// gets, says what it is doing while a call is out, and asks again when the frame's status says something changed.
//
// It reads the server only while the tab is open and the window can be seen: the cards when the frame's status
// (every 3.5 s) says the server, the model in use or a download changed, else every 20 s (the server answers
// GET /models with a fresh GPU check, nvidia-smi or a CIM query, so not on every status), and every 1.2 s while
// a model downloads; voice settings every 20 s, this PC every 60 s. F5 reads it all again.

import { call, errorText, listen } from '../api.js';
import { poke as pokeStats } from '../sysstats.js';
import { hint } from './hint.js';

export const id = 'models';
export const title = 'Models';

const DOT = '·';
// The host's words in capitals ("USE MODEL", "HALF VRAM") as the design sets them: sentence case, units kept.
const KEEP = new Set(['GB', 'MB', 'KB', 'VRAM', 'GPU', 'CPU', 'TTS', 'RT', 'HF', 'PC']);
const DL_POLL_MS = 1200;
const CARDS_EVERY_MS = 20000;
const SETTINGS_EVERY_MS = 20000;
const HARDWARE_EVERY_MS = 60000;
const CONFIRM_MS = 4000;
// The heading's line: what the tab is for, unless there is something to say (the note).
const SUB_TEXT = "Hot-swap Kafka models. Switching frees the old model's VRAM.";
// The words that change while the voice in use is SoVITS (the panel's `sovits`): it may run on the processor, so they
// name no VRAM, and it keeps the settings it was tuned with, so Voice stability rests.
const FREE = { text: 'Free VRAM now', busy: 'Freeing VRAM...' };
const UNLOAD = { text: 'Unload now', busy: 'Unloading the voice...' };
const SUB_TEXT_SOVITS = 'Hot-swap Kafka models. Switching unloads the old one.';
// The longest note that fits the pill beside the heading ("Active: Qwen3-TTS 1.7B").
const PILL_CHARS = 26;
// (it stands under both settings, so it says which one it is about)
const STABILITY_HINT = 'Voice stability is for Qwen3-TTS models. A change reloads the voice; Piper speaks until it is back.';
const STABILITY_RESTS = 'Voice stability is fixed. Speed and pause apply to all SoVITS voices.';
const HF_LOCKED_TEXT = "Find more voices on Hugging Face (only the kit's voices for now)";
// Phosphor icons (regular, MIT): a download arrow, a lock.
const ICON_DOWNLOAD = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M224,144v64a8,8,0,0,1-8,8H40a8,8,0,0,1-8-8V144a8,8,0,0,1,16,0v56H208V144a8,8,0,0,1,16,0Zm-101.66,5.66a8,8,0,0,0,11.32,0l40-40a8,8,0,0,0-11.32-11.32L136,124.69V32a8,8,0,0,0-16,0v92.69L93.66,98.34a8,8,0,0,0-11.32,11.32Z"/></svg>';
const ICON_LOCK = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M208,80H176V56a48,48,0,0,0-96,0V80H48A16,16,0,0,0,32,96V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V96A16,16,0,0,0,208,80ZM96,56a32,32,0,0,1,64,0V80H96ZM208,208H48V96H208V208Z"/></svg>';

const STABILITY = [
  { preset: 'deterministic', label: 'Steady', tip: 'The same line comes out the same way every time' },
  { preset: 'consistent', label: 'Balanced', tip: 'A little variety, still close to her reference clip (default)' },
  { preset: 'expressive', label: 'Expressive', tip: 'More feeling and more variety from line to line' },
];
const IDLE = [
  { minutes: 0, label: 'Never', tip: 'Keep the voice loaded' },
  { minutes: 5, label: '5 min', tip: 'Unload after 5 idle minutes' },
  { minutes: 10, label: '10 min', tip: 'Unload after 10 idle minutes (good for a GPU model)' },
  { minutes: 30, label: '30 min', tip: 'Unload after 30 idle minutes' },
];

let el = {};
let api = null;
let shown = false;
let awake = true;
let health;              // the last /health (null: offline; undefined until the frame's first status)
let online = false;
let activeId = '';
let renderedActive = null;
let searched = false;
let cardsDownloading = false;
let hfDownloading = false;
let settingsAt = 0;
let failedOn = null;        // the model in use when a Use or a Remove failed, while its reason shows
let saveGen = 0;           // counts stability and idle saves: a settings read from before one is dropped
let hardwareAt = 0;
let hardwareText = '';     // this PC in one line (hardware_line), for the hint on the live line
let fastTimer = 0;
let cardsKey = null;       // cardsKeyOf the /health the cards were last read with
let cardsAt = 0;
let lastStats = null;
let settings = null;         // the stability and memory rows as last read
let native = false;          // the included voice is the first card in a kit without Python
let sovits = false;          // the voice in use is SoVITS (the panel says so)
let tuningCalls = Promise.resolve();   // file reads and button presses keep their order
const inflight = new Set();
let cardSerial = 0;          // DOM ids for the cards' names (model ids may hold any character)
const confirming = new Map();   // card id -> timer while its Remove waits for a second press

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'class') node.className = value;
    else if (key === 'text') node.textContent = value;
    else if (key === 'html') node.innerHTML = value;
    else if (key.startsWith('aria') || key.startsWith('data') || key === 'role' || key === 'for') node.setAttribute(key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), value);
    else node[key] = value;
  }
  node.append(...children);
  return node;
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

/** Words in capitals as a sentence ("USE MODEL" -> "Use model"); anything already in mixed case is kept. */
function sentence(text) {
  const s = String(text || '');
  if (/[a-z]/.test(s)) return s;
  const out = s.split(' ').map((w) => (KEEP.has(w) || /\d/.test(w) ? w : w.toLowerCase())).join(' ');
  return out.charAt(0).toUpperCase() + out.slice(1);
}

/** The note beside the heading: a short "Active: ..." is a pill there; anything longer (offline, a swap, what went
 *  wrong) takes the place of the line under the heading, so it is read whole. */
/** Why a Use or a Remove failed: it stays until the player's next step here, or until another model speaks. */
function setFailure(line) {
  failedOn = activeId;
  setNote(line);
}

function setNote(line) {
  const pill = line.text.length <= PILL_CHARS && /^(?:Active|Selected): /.test(line.text);
  setLine(el.note, line, `models-note ${pill ? 'is-pill' : line.text.length > 90 ? 'is-line is-long' : 'is-line'}`);
  el.sub.hidden = !pill;
}

/** A model's spec line without its download size, and that size ("2.2 GB VRAM · 1.7x RT", "2.4 GB"), which the
 *  Download button says. The host writes the line (kafka_app_core::models); one that ends differently stays whole. */
function splitSpec(spec) {
  // (an engine added by hand may leave its speed or its size out: no empty part, no "?" and no "0 GB" then)
  const parts = String(spec || '').split('·').map((part) => part.trim()).filter((part) => part && part !== '?');
  const at = parts.findIndex((part) => /^\d+(?:\.\d+)? GB HF$/.test(part));
  const size = at < 0 ? '' : parts.splice(at, 1)[0].replace(/ HF$/, '');
  return { spec: parts.join('  ·  '), size: parseFloat(size) > 0 ? size : '' };
}

/** A line from the host ({ text, tone }) into a node: its words and its colour. */
function setLine(node, line, base) {
  setText(node, line.text);
  const cls = `${base} tone-${line.tone}`;
  if (node.className !== cls) node.className = cls;
}

function setClass(node, cls) {
  if (node.className !== cls) node.className = cls;
}

function setTip(node, text) {
  if (node.dataset.tip !== text && node.getAttribute('title') !== text) node.title = text;
}

/** A button whose call is out: it reads as unavailable but keeps the keyboard (a disabled one drops it to the
 *  page); a second press does nothing, as once() already ignores it. */
function setBusy(button, busy) {
  if (busy) button.setAttribute('aria-disabled', 'true');
  else button.removeAttribute('aria-disabled');
}

/** One call of a kind at a time (Start-StudioCall's key): a second press while the first is out does nothing. */
async function once(key, fn) {
  if (inflight.has(key)) return undefined;
  inflight.add(key);
  try {
    return await fn();
  } finally {
    inflight.delete(key);
  }
}

// ---- Markup ----

function meter(key, label) {
  const fill = make('i', { class: 'meter-fill' });
  const value = make('span', { class: 'meter-value', id: `live-${key}`, text: '--' });
  // The whole of it is one meter for a screen reader (its name, its bar and its number are drawn in it).
  const row = make('div', { class: 'meter', role: 'meter', ariaLabel: label, ariaValuemin: '0', ariaValuemax: '100', ariaValuenow: '0' },
    make('span', { class: 'meter-key', text: key.toUpperCase() }), make('span', { class: 'meter-bar' }, fill), value);
  el.meters[key] = { row, fill, value };
  return row;
}

function card(id) {
  const c = {
    name: make('h4', { class: 'model-name', id: `model-name-${++cardSerial}` }),
    badge: make('span', { class: 'chip model-badge' }),
    spec: make('span', { class: 'k-meta model-spec' }),
    desc: make('p', { class: 'k-meta model-desc' }),
    fill: make('i', { class: 'progress-fill' }),
    progText: make('p', { class: 'k-meta progress-text' }),
    remove: make('button', { type: 'button', class: 'btn btn-sm btn-quiet model-remove', text: 'Remove', hidden: true, title: 'Delete downloaded model files to free disk space', dataId: id }),
    actText: make('span', { class: 'act-word' }),
    actSize: make('span', { class: 'act-size', hidden: true }),
  };
  // The host's word stays as it is in the page (ACTIVE, DOWNLOAD); CSS sets it in sentence case.
  c.act = make('button', { type: 'button', class: 'btn btn-ghost btn-sm model-act', dataId: id, html: ICON_DOWNLOAD }, c.actText, c.actSize);
  c.remove.setAttribute('aria-describedby', c.name.id);
  c.act.setAttribute('aria-describedby', c.name.id);
  c.track = make('span', { class: 'progress-track', role: 'progressbar', ariaValuemin: '0', ariaValuemax: '100' }, c.fill);
  c.progress = make('div', { class: 'progress', hidden: true }, c.progText, c.track);
  c.root = make('li', { class: 'model-card', dataId: id },
    make('div', { class: 'model-main' },
      make('div', { class: 'model-top' }, c.name, c.badge, c.spec),
      c.desc, c.progress),
    make('div', { class: 'model-actions' }, c.act, c.remove));
  el.cards.set(id, c);
  return c.root;
}

function chipRow(items, label, kind) {
  const row = make('div', { class: 'chip-row seg-track', role: 'group', ariaLabel: label });
  for (const item of items) {
    row.append(make('button', {
      type: 'button', class: 'btn btn-chip', text: item.label, title: item.tip, ariaPressed: 'false',
      dataKind: kind, dataValue: String(kind === 'idle' ? item.minutes : item.preset),
    }));
  }
  return row;
}

function tuningControl(key, name, less, more) {
  const value = make('span', { class: 'tuning-value', id: `tuning-${key}`, text: '–' });
  const step = (symbol, [action, label]) => make('button', {
    type: 'button', class: 'icon-btn', text: symbol, title: label, ariaLabel: label,
    ariaDescribedby: value.id, dataTune: action, ariaDisabled: 'true',
  });
  const down = step('−', less);
  const up = step('+', more);
  el[key] = { value, down, up };
  return make('div', { class: 'seg-track tuning-control', role: 'group', ariaLabel: name }, down, value, up);
}

export function mount(panel, frameApi) {
  api = frameApi;
  el = { meters: {}, cards: new Map() };

  el.note = make('p', { class: 'models-note is-pill tone-accent', id: 'models-note', role: 'status', text: '' });
  el.sub = make('p', { class: 'models-sub', text: SUB_TEXT });
  const head = make('header', { class: 'models-head' },
    make('h2', { class: 'k-title models-heading', text: 'Voice model swapper' }), el.note, el.sub);

  // What this PC is doing now (the frame's strip in full): three meters, then the GPU's name and the model.
  el.gpuName = make('span', { class: 'live-gpu', id: 'live-gpu-name', text: '' });
  el.modelDot = make('span', { class: 'model-dot', ariaHidden: 'true' });
  el.modelName = make('span', { class: 'live-model-name', text: 'Checking the TTS server' });
  el.live = make('p', { class: 'k-meta live-line', id: 'live-model' }, el.gpuName, el.modelDot, el.modelName);
  const live = make('section', { class: 'models-sec live-card', ariaLabelledby: 'live-label' },
    make('h3', { class: 'models-title', id: 'live-label', text: 'This PC now' }),
    make('div', { class: 'meters' }, meter('cpu', 'CPU in use'), meter('gpu', 'GPU in use'), meter('vram', 'Dedicated GPU memory in use')),
    el.live);

  el.cardList = make('ol', { class: 'model-cards', ariaLabel: 'Voice models' });

  // Voice stability and memory: two lines of segmented pills, then what a change just did, or the standing hint.
  el.freeVram = make('button', { type: 'button', class: 'btn btn-sm btn-quiet', id: 'btn-free-vram', text: FREE.text, title: 'Unload the voice model now. The next line loads it again.' });
  el.stabilityRow = chipRow(STABILITY, 'Voice stability', 'stability');
  el.idleRow = chipRow(IDLE, 'Unload when idle', 'idle');
  el.setStatus = make('p', { class: 'k-meta settings-line', id: 'settings-status', role: 'status', text: '' });
  el.setHint = make('p', { class: 'k-meta settings-line tone-muted', id: 'settings-hint', text: STABILITY_HINT });
  el.recipe = make('button', { type: 'button', class: 'btn btn-sm btn-quiet', text: 'Back to the recipe',
    dataTune: 'recipe', ariaDisabled: 'true', title: 'Restore the original speed and sentence pause' });
  el.tuning = make('div', { class: 'set-line tuning-line', hidden: true },
    make('h3', { class: 'set-key', text: 'Speech speed' }),
    tuningControl('speed', 'Speech speed', ['slower', 'Decrease speech speed'], ['faster', 'Increase speech speed']),
    make('h3', { class: 'set-key', text: 'Pause' }),
    tuningControl('pause', 'Sentence pause', ['shorter', 'Shorten the pause after each sentence'], ['longer', 'Lengthen the pause after each sentence']),
    el.recipe);
  el.stability = make('div', { class: 'set-line' }, make('h3', { class: 'set-key', text: 'Voice stability' }), el.stabilityRow);
  const settings = make('section', { class: 'models-sec settings-card', ariaLabel: 'Voice settings and memory' },
    el.stability,
    el.tuning,
    make('div', { class: 'set-line' }, make('h3', { class: 'set-key idle-label', text: 'Unload when idle' }), el.idleRow, el.freeVram),
    el.setStatus, el.setHint);

  // Find more voices: one greyed line while the host allows only the kit's voices (it keeps its place in the tab
  // order, so its hint can be read; pressing it does nothing), else the whole search.
  el.hfLocked = make('button', { type: 'button', class: 'hf-locked', id: 'hf-locked', ariaDisabled: 'true', hidden: true, html: `${ICON_LOCK}<span></span>` });
  el.hfLocked.lastChild.textContent = HF_LOCKED_TEXT;
  el.hardware = make('p', { class: 'k-meta hf-hardware', id: 'hf-hardware', text: 'This PC: checking...' });
  el.query = make('input', {
    class: 'field hf-query', id: 'hf-query', type: 'search', maxLength: 120, autocomplete: 'off', spellcheck: false,
    placeholder: 'Search text-to-speech models', title: 'Search text-to-speech models. Leave it empty for the most downloaded. Press Enter to search.',
  });
  el.search = make('button', { type: 'button', class: 'btn btn-ghost', id: 'btn-hf-search', text: 'Search', title: 'Search Hugging Face and check each model against this PC' });
  el.showAll = make('input', { type: 'checkbox', id: 'hf-show-all' });
  el.hfFill = make('i', { class: 'progress-fill' });
  el.hfTrack = make('span', { class: 'progress-track', role: 'progressbar', ariaValuemin: '0', ariaValuemax: '100', ariaLabel: 'Download' }, el.hfFill);
  el.hfProgText = make('p', { class: 'k-meta progress-text', id: 'hf-progress-text', ariaLive: 'polite' });
  el.hfCancel = make('button', { type: 'button', class: 'btn btn-sm btn-quiet', id: 'btn-hf-cancel', text: 'Cancel', title: 'Stop this download' });
  el.hfProgress = make('div', { class: 'hf-progress', hidden: true }, make('div', { class: 'progress' }, el.hfTrack, el.hfProgText), el.hfCancel);
  el.hfStatus = make('p', { class: 'k-meta tone-muted hf-status', id: 'hf-status', role: 'status', text: 'Search to see which models run well on this PC.' });
  el.results = make('ol', { class: 'hf-results', id: 'hf-results', ariaLabel: 'Hugging Face models' });
  el.showAllLabel = make('label', { class: 'k-meta hf-check', title: 'Models without voice cloning can be downloaded, but Kafka cannot speak with them' },
    el.showAll, make('span', { text: 'Also show models Kafka cannot use' }));
  el.hfCard = make('section', { class: 'models-sec hf-card', ariaLabelledby: 'hf-title', hidden: true },
    make('div', { class: 'card-head' },
      make('h3', { class: 'models-title', id: 'hf-title', text: 'Find more voices' }), make('span', { class: 'k-meta hf-where', text: 'Hugging Face' })),
    el.hardware,
    make('div', { class: 'hf-search' }, make('label', { class: 'sr-only', for: 'hf-query', text: 'Search Hugging Face' }), el.query, el.search),
    el.showAllLabel,
    el.hfProgress, el.hfStatus, el.results,
    make('p', { class: 'k-meta tone-muted hf-foot', text: 'Kafka speaks with Qwen3-TTS Base and LuxTTS models, so those show Use. Other models can be downloaded, but Kafka cannot speak with them yet. Every model Kafka can use clones her from a bundled voice clip: Qwen3-TTS from the 9.5 s clip, LuxTTS from its first 4.75 s.' }));

  panel.append(head, live, el.cardList, settings, el.hfLocked, el.hfCard);
  el.panel = panel;

  el.cardList.addEventListener('click', onCardClick);
  // Esc takes back "Delete files?" at once (as its few seconds running out would), and the note comes back.
  el.cardList.addEventListener('keydown', (e) => {
    const button = e.target.closest('.model-remove');
    if (e.key !== 'Escape' || !button || !confirming.has(button.dataset.id)) return;
    e.preventDefault();
    resetRemove(button.dataset.id, button);
    readCards();
  });
  settings.addEventListener('click', onSettingsClick);
  el.freeVram.addEventListener('click', freeVram);
  el.search.addEventListener('click', search);
  el.query.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      search();
    }
  });
  el.showAll.addEventListener('change', () => { newAction(); drawRows(); });
  el.hfCancel.addEventListener('click', cancelDownload);
  el.results.addEventListener('click', onRowClick);

  window.addEventListener('kafka:status', (e) => onStatus(e.detail.health));
  window.addEventListener('kafka:refresh', () => { if (shown) refreshAll(true); });
  window.addEventListener('kafka:sysstats', (e) => { lastStats = e.detail; if (shown) drawLive(); });
  document.addEventListener('visibilitychange', () => setAwake(document.visibilityState === 'visible'));
  listen('app://visibility', (v) => setAwake(v === 'shown'));
}

export function show({ focus = false } = {}) {
  shown = true;
  failedOn = null;
  sayStatus(null);
  if (lastStats) drawLive();
  refreshAll(false);
  void focus;   // the tab panel keeps the keyboard; nothing here is typed into first
}

export function hide() {
  shown = false;
  clearTimeout(fastTimer);
}

function setAwake(on) {
  awake = on;
  if (!on) clearTimeout(fastTimer);
  else if (shown) refreshAll(false);
}

// ---- Reading the server ----

function onStatus(next) {
  health = next;
  if (online !== Boolean(next)) sayStatus(null);   // what a change said was about the server as it was
  online = Boolean(next);
  activeId = (next && next.model_id) || '';
  if (!shown || !awake) return;
  if (cardsKeyOf(next) !== cardsKey || Date.now() - cardsAt > CARDS_EVERY_MS) readCards();
  readExtras(false);
}

/** What in /health says the cards may have changed: the server up or down, the model in use, a download and
 *  its progress. Anything else (a model folder added or removed by hand) waits for CARDS_EVERY_MS or F5. */
function cardsKeyOf(h) {
  return h ? `${h.model_id || ''}\n${JSON.stringify(h.downloading_model || null)}` : 'offline';
}

function refreshAll(force) {
  if (!shown || !awake) return;
  readCards();
  if (sovits) {
    if (force) sayStatus(null);
    tune();
  }
  readExtras(force);
}

/** Update-StudioExtras: what is due, and the rows again when the model in use changed. */
function readExtras(force) {
  const now = Date.now();
  if (health !== undefined && !online) {
    hardwareAt = 0;   // read the PC as soon as the server answers (Request-Hardware runs only while online)
    setHardware('This PC: start the TTS server to check it');
  } else if (online && (force || now - hardwareAt > HARDWARE_EVERY_MS)) {
    hardwareAt = now;
    once('hardware', async () => setHardware(await call('hardware_line').catch((err) => errorText(err))));
  }
  if (online && (force || now - settingsAt > SETTINGS_EVERY_MS)) {
    settingsAt = now;
    const gen = saveGen;   // a chip pressed while this read is out wins over its answer
    once('settings', async () => {
      const view = await call('voice_settings');
      if (gen === saveGen) drawSettings(view);
    }).catch((err) => console.warn('voice_settings', err));
  } else if (health !== undefined && !online) {
    settingsAt = 0;
    drawSettings(null);
  }
  if (native) return;
  if (health && (health.downloading_model || hfDownloading)) readHfStatus();
  if (searched && activeId !== renderedActive) {
    once('hf-view', async () => drawView(await call('hf_view', { activeId }))).catch((err) => console.warn('hf_view', err));
  }
}

async function readCards() {
  await once('cards', async () => {
    cardsKey = cardsKeyOf(health);   // (here: a read already out is from before this status)
    cardsAt = Date.now();
    try {
      const panel = await call('models_panel');
      // On the first offline read the host has no cached cards yet.
      drawCards(panel, !panel.online && !panel.cards.length && (await api.appInfo).native);
    } catch (err) {
      console.warn('models_panel', err);
    }
  });
  scheduleFast();
}

/** While a model downloads, the cards and the download are read every 1.2 s (the WPF app's fast poll). */
function scheduleFast() {
  clearTimeout(fastTimer);
  if (!shown || !awake || !(cardsDownloading || hfDownloading)) return;
  fastTimer = setTimeout(() => {
    readCards();
    if (hfDownloading) readHfStatus();
  }, DL_POLL_MS);
}

// ---- The live detail ----

function drawMeter(key, pct, text) {
  const m = el.meters[key];
  if (m.value.textContent === text && m.row.classList.contains('is-unknown') === (pct == null)) return;
  setText(m.value, text);
  const p = pct == null ? 0 : Math.max(0, Math.min(100, pct));
  m.fill.style.transform = `scaleX(${(p / 100).toFixed(3)})`;
  m.row.setAttribute('aria-valuenow', String(Math.round(p)));
  m.row.setAttribute('aria-valuetext', text);
  m.row.classList.toggle('is-unknown', pct == null);
}

/** The loaded model's state in the words of the live line; the host's own sentence is in its hint. */
function modelWords(m) {
  if (m.state === 'loaded') return `Model ${m.name || m.text} loaded`;
  if (m.state === 'loading') return `Model ${m.name} loading`;
  if (m.state === 'none') return m.name ? `Model ${m.name} not loaded` : 'No model loaded';
  if (m.state === 'offline') return 'TTS server not running';
  return 'Checking the TTS server';
}

function drawLive() {
  if (!lastStats) return;
  const { stats, known } = lastStats;
  drawMeter('cpu', stats.cpu_pct, stats.cpu_text);
  const g = stats.gpu;
  drawMeter('gpu', g ? g.busy_pct : null, g ? g.busy_text : '--');
  drawMeter('vram', g ? g.vram_pct : null, g && g.vram_text ? g.vram_text : '--');
  const m = known ? stats.model : { state: 'checking', name: '', detail: 'Checking the TTS server...' };
  const waiting = native && m.state !== 'loaded';
  const place = waiting ? '' : m.on_processor ? 'On the processor' : g ? g.name : 'No GPU counters';
  setText(el.gpuName, place);
  el.modelDot.dataset.state = m.state;
  setText(el.modelName, modelWords(m));
  // Its hint: the GPU's whole name (it may be cut short), what the model is doing, and this PC's line, which names the
  // graphics card too.
  hint(el.live, (waiting || m.on_processor ? [m.detail, stats.gpu_error] : [place, stats.gpu_error, m.detail, hardwareText])
    .filter(Boolean).map((part) => part.trim().replace(/[^.!?)]$/, '$&.')).join(' '));
}

/** This PC's line: over the search, and in the live line's hint (the search shows only when the host allows it). */
function setHardware(text) {
  hardwareText = text;
  setText(el.hardware, text);
  if (shown) drawLive();
}

// ---- The cards ----

function drawCards(panel, nativeKit = false) {
  const included = nativeKit || panel.cards[0]?.id === 'sovits-v2pro';
  if (native !== included) {
    native = included;
    el.panel.classList.toggle('is-native', native);
    el.stability.hidden = native;
    if (shown) drawLive();
    window.dispatchEvent(new CustomEvent('kafka:catalog', { detail: { native, sovits: panel.sovits } }));
  }
  cardsDownloading = panel.downloading;
  lockHf(panel.hf_locked);
  // The kit's models fit the window by design, and one more (a voice of the player's own) with the rows a little
  // closer; with more, or with the search, the tab scrolls.
  const searchVisible = !native && !panel.hf_locked;
  el.panel.classList.toggle('is-long', searchVisible || panel.cards.length > 4);
  el.panel.classList.toggle('is-four', !searchVisible && panel.cards.length === 4);
  if (failedOn !== null && failedOn !== activeId) failedOn = null;
  // A personal export being rebuilt can temporarily vanish from the list.
  const tuned = native || panel.sovits;
  if (sovits !== tuned) {
    sovits = tuned;
    el.panel.classList.toggle('has-tuning', sovits);
    el.tuning.hidden = !sovits;
    sayStatus(null);
    if (sovits) tune();
  }
  const intro = native ? 'Choose the included voice or a voice you trained.' : sovits ? SUB_TEXT_SOVITS : SUB_TEXT;
  setText(el.sub, panel.hint || intro);
  setText(el.freeVram, (sovits ? UNLOAD : FREE).text);
  // Speed and pause are local. The server must be running to change its idle time or unload a voice.
  const offline = native && !panel.online;
  el.freeVram.disabled = offline;
  for (const button of el.idleRow.querySelectorAll('button')) button.disabled = offline;
  restStability();
  if (!inflight.has('card-act') && !confirming.size && failedOn === null) setNote(panel.note);
  // What each model holds in VRAM is the VRAM meter's hint; the meter takes the keyboard for it.
  setTip(el.meters.vram.row, panel.vram_note);
  el.meters.vram.row.tabIndex = 0;
  // The list decides the cards: built again only when its models change (a remove keeps its confirm).
  const ids = panel.cards.map((m) => m.id);
  if (ids.join('\n') !== [...el.cards.keys()].join('\n')) {
    for (const t of confirming.values()) clearTimeout(t);
    confirming.clear();
    el.cards.clear();
    const had = el.cardList.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    el.cardList.replaceChildren(...ids.map(card));
    if (had != null) {
      const c = el.cards.get(had) || el.cards.values().next().value;
      if (c) queueMicrotask(() => (c.act.disabled ? nextFocus(c) : c.act).focus());
    }
  }
  for (const m of panel.cards) {
    const c = el.cards.get(m.id);
    if (!c) continue;
    const keyed = document.activeElement === c.act;
    c.root.dataset.state = m.state;
    setText(c.name, m.name);
    setText(c.badge, sentence(m.badge));
    setClass(c.badge, `chip model-badge tone-${m.badge_tone}`);
    // The download's size is on the Download button; on any other row the spec keeps it.
    const offered = m.state === 'download';
    const part = splitSpec(m.spec);
    const size = offered ? part.size : '';
    const spec = offered || !part.size ? part.spec : `${part.spec}  ·  ${part.size} HF`;
    setText(c.spec, spec);
    setText(c.desc, m.desc);
    setText(c.actText, m.button);
    setText(c.actSize, size && ` ${size}`);
    c.actSize.hidden = !size;
    // Not in the kit (0.13.1): greyed out but still in the tab order, so its hint can be read; it does nothing.
    c.act.disabled = !m.enabled && !m.locked;
    if (m.locked) c.act.setAttribute('aria-disabled', 'true');
    else c.act.removeAttribute('aria-disabled');
    setClass(c.act, `btn btn-ghost btn-sm model-act tone-${m.button_tone}${m.locked ? ' is-locked' : ''}${offered ? ' has-icon' : ''}`);
    setTip(c.act, m.button_tip);
    c.remove.hidden = !m.can_delete;
    if (!m.can_delete && confirming.has(m.id)) resetRemove(m.id, c.remove);
    // A download's progress, or why one failed, stands in for the description while it lasts (its hint has both).
    c.progress.hidden = !m.progress;
    c.desc.hidden = Boolean(m.progress);
    if (m.progress) {
      c.fill.style.transform = `scaleX(${(m.progress.pct / 100).toFixed(3)})`;
      c.fill.className = `progress-fill fill-${m.progress.tone}`;
      c.track.hidden = m.state !== 'downloading';
      c.track.setAttribute('aria-valuenow', String(Math.round(m.progress.pct)));
      c.track.setAttribute('aria-label', `${m.name} download`);
      setLine(c.progText, m.progress, 'k-meta progress-text');
      hint(c.progText, `${m.progress.text}${/[.!?]$/.test(m.progress.text) ? '' : '.'} ${m.desc}`);
    } else {
      hint(c.desc);
    }
    hint(c.name);
    // A button that turns off (Download done, now Active) would drop the keyboard to the page: move it on.
    if (keyed && c.act.disabled) nextFocus(c).focus();
  }
}

/** Where the keyboard goes when a card's main button is off: the card's other button, or Free VRAM. */
function nextFocus(c) {
  return c.root.querySelector('button:not(:disabled):not([hidden])') || el.freeVram;
}

function cardName(id) {
  const c = el.cards.get(id);
  return c ? c.name.textContent : id;
}

async function onCardClick(e) {
  const button = e.target.closest('button[data-id]');
  if (!button || button.disabled || button.getAttribute('aria-disabled') === 'true') return;
  const id = button.dataset.id;
  if (button.classList.contains('model-remove')) {
    removeModel(id, button);
    return;
  }
  await once('card-act', async () => {
    failedOn = null;
    setNote({ text: `Switching to ${cardName(id)}...`, tone: 'accent' });
    try {
      const r = await call('model_use', { id });
      afterCardAction(r);
    } catch (err) {
      setFailure({ text: errorText(err), tone: 'bad' });
    }
  });
}

/** Remove asks first (the WPF app's Yes/No box): the button says "Delete files?" for a few seconds. */
async function removeModel(id, button) {
  if (!confirming.has(id)) {
    button.textContent = 'Delete files?';
    button.classList.add('is-confirming');
    failedOn = null;
    setNote({ text: `Delete the downloaded files for ${cardName(id)}? Press again to delete.`, tone: 'warn' });
    confirming.set(id, setTimeout(() => resetRemove(id, button), CONFIRM_MS));
    return;
  }
  resetRemove(id, button);
  await once('card-act', async () => {
    setNote({ text: `Removing ${cardName(id)}...`, tone: 'accent' });
    try {
      afterCardAction(await call('model_remove', { id }));
    } catch (err) {
      setFailure({ text: errorText(err), tone: 'bad' });
    }
  });
}

function resetRemove(id, button) {
  clearTimeout(confirming.get(id));
  confirming.delete(id);
  button.textContent = 'Remove';
  button.classList.remove('is-confirming');
}

function afterCardAction(r) {
  if (r.panel) drawCards(r.panel);
  if (r.note && (r.ok === false || r.note.tone === 'bad')) setFailure(r.note);
  else if (r.note) setNote(r.note);
  else readCards();
  api.refresh();
  pokeStats();
}

// ---- Stability and memory ----

function setPressed(row, value) {
  for (const b of row.querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.value === value));
}

/** The one line under the settings: what a change just did (`line`), or with null the standing hint again. A
 *  failure stays until the player's next action; anything else until the settings are next read. */
function sayStatus(line) {
  const text = line ? line.text : '';
  setLine(el.setStatus, { text, tone: line ? line.tone : 'muted' }, 'k-meta settings-line');
  el.setStatus.hidden = !text;
  el.setHint.hidden = Boolean(text);
  if (text) hint(el.setStatus);
}

/** The standing hint: the server is off, or a setting that none of the pills shows (set by hand), or what a change
 *  does. */
function setStanding(view) {
  const odd = [];
  if (view && !sovits && !view.stability && !/^Now: *$/.test(view.stability_now.text)) odd.push(view.stability_now.text);
  if (view && view.idle == null && view.memory_note.text) odd.push(view.memory_note.text);
  const said = odd.map((t) => `${t.replace(/\.+$/, '')}.`).join(' ');
  const offline = sovits ? 'Speed and pause are saved locally. Start the TTS server to change unloading.' : 'TTS server offline. Start it to change these.';
  const hint = native ? 'Speed and pause apply to all your SoVITS voices.' : sovits ? STABILITY_RESTS : STABILITY_HINT;
  setText(el.setHint, view ? [said, hint].filter(Boolean).join(' ') : offline);
}

function drawSettings(view) {
  if (!view && online) return;
  settings = view;
  restStability();
  setPressed(el.idleRow, !view || view.idle == null ? null : String(view.idle));
  const saving = inflight.has('stability') || inflight.has('idle') || inflight.has('unload');
  if (!saving && !el.setStatus.classList.contains('tone-bad')) sayStatus(null);
}

/** The stability pills and the standing hint: the one in use, or none and nothing to press while the voice has no use
 *  for them. */
function restStability() {
  setPressed(el.stabilityRow, sovits ? null : settings && settings.stability);
  for (const b of el.stabilityRow.querySelectorAll('button')) b.disabled = sovits;
  if (settings || !online) setStanding(online ? settings : null);
  else if (native) setText(el.setHint, 'Reading voice settings...');
}

/** The worker reads these two settings before each line. Let each press finish before the next reads the file.
 *  Keep the last saved numbers on a failure, and the keyboard on the button even when it reaches a limit. */
function tune(change = null) {
  tuningCalls = tuningCalls.then(async () => {
    try {
      const v = await call('voice_tuning', { change });
      if (!sovits) return;
      for (const key of ['speed', 'pause']) {
        const [min, max] = v[`${key}_range`];
        setText(el[key].value, key === 'speed' ? `${v.speed.toFixed(2)}×` : `${v.pause.toFixed(1)} s`);
        setBusy(el[key].down, v[key] <= min);
        setBusy(el[key].up, v[key] >= max);
      }
      setBusy(el.recipe, v.recipe);
      if (change) {
        const prefix = change === 'recipe' ? 'Recipe restored. ' : '';
        sayStatus({ text: `${prefix}Next SoVITS line at ${el.speed.value.textContent} speed with a ${el.pause.value.textContent} pause.`, tone: 'ok' });
      }
    } catch (err) {
      if (sovits) sayStatus({ text: errorText(err), tone: 'bad' });
    }
  });
}

/** The worker reads these two settings before each line. Let each press finish before the next reads the file.
 *  Keep the last saved numbers on a failure, and the keyboard on the button even when it reaches a limit. */
function tune(change = null) {
  tuningCalls = tuningCalls.then(async () => {
    try {
      const v = await call('voice_tuning', { change });
      if (!sovits) return;
      for (const key of ['speed', 'pause']) {
        const [min, max] = v[`${key}_range`];
        setText(el[key].value, key === 'speed' ? `${v.speed.toFixed(2)}×` : `${v.pause.toFixed(1)} s`);
        setBusy(el[key].down, v[key] <= min);
        setBusy(el[key].up, v[key] >= max);
      }
      setBusy(el.recipe, v.recipe);
      if (change) {
        const prefix = change === 'recipe' ? 'Recipe restored. ' : '';
        sayStatus({ text: `${prefix}Next SoVITS line at ${el.speed.value.textContent} speed with a ${el.pause.value.textContent} pause.`, tone: 'ok' });
      }
    } catch (err) {
      if (sovits) sayStatus({ text: errorText(err), tone: 'bad' });
    }
  });
}

function onSettingsClick(e) {
  const tuneButton = e.target.closest('button[data-tune]');
  if (tuneButton && sovits && tuneButton.getAttribute('aria-disabled') !== 'true') {
    tune(tuneButton.dataset.tune);
    return;
  }
  const chip = e.target.closest('button[data-kind]');
  if (!chip) return;
  if (chip.dataset.kind === 'stability') setStability(chip.dataset.value, chip.textContent);
  else setIdle(Number(chip.dataset.value));
}

async function setStability(preset, name) {
  if (inflight.has('stability')) {
    sayStatus({ text: 'Still saving...', tone: 'accent' });
    return;
  }
  saveGen += 1;
  await once('stability', async () => {
    sayStatus({ text: `Setting ${name}...`, tone: 'accent' });
    try {
      const r = await call('set_stability', { preset });
      settingsAt = Date.now();
      inflight.delete('stability');
      drawSettings(r.view);
      sayStatus(r.line);
      if (r.ok) api.refresh();
    } catch (err) {
      sayStatus({ text: errorText(err), tone: 'bad' });
    }
  });
}

async function setIdle(minutes) {
  saveGen += 1;
  await once('idle', async () => {
    sayStatus({ text: 'Saving...', tone: 'accent' });
    try {
      const r = await call('set_idle_unload', { minutes });
      settingsAt = Date.now();
      inflight.delete('idle');
      drawSettings(r.view);
      sayStatus(r.line);
    } catch (err) {
      sayStatus({ text: errorText(err), tone: 'bad' });
    }
  });
}

async function freeVram() {
  await once('unload', async () => {
    setBusy(el.freeVram, true);
    sayStatus({ text: (sovits ? UNLOAD : FREE).busy, tone: 'accent' });
    try {
      sayStatus(await call('free_vram'));
      settingsAt = Date.now();   // (the next read of the settings, which takes the line away, is a while off)
      hardwareAt = 0;
    } catch (err) {
      sayStatus({ text: errorText(err), tone: 'bad' });
    } finally {
      setBusy(el.freeVram, false);
    }
  });
  api.refresh();
  pokeStats();
}

// ---- Find more voices ----

let lastView = null;
let hfWasDownloading = false;
// What the last action said (a download that could not start, a failed search, Use's answer): it stays on the
// status line until the player's next action, however often the rows are drawn again (Start-HfDownload).
let hfNotice = null;
let hfLock = null;          // the host's hint while only the kit's voices are allowed

function drawView(view) {
  lastView = view;
  searched = view.searched;
  renderedActive = activeId;
  drawRows();
}

/** Show-HfResults: the rows Kafka can speak with, and the others too with the box ticked. */
function drawRows() {
  if (!lastView) return;
  const all = el.showAll.checked;
  const rows = lastView.rows.filter((r) => all || r.usable);
  const had = el.results.contains(document.activeElement) ? document.activeElement.dataset.repo : null;
  el.results.replaceChildren(...rows.map(row));
  if (had != null) refocus(el.results.querySelector(`button[data-repo="${CSS.escape(had)}"]`));
  if (hfNotice) {
    setLine(el.hfStatus, hfNotice, 'k-meta hf-status');
    return;
  }
  setLine(el.hfStatus, { text: all ? lastView.status_all : lastView.status, tone: 'muted' }, 'k-meta hf-status');
  el.hfStatus.removeAttribute('title');
}

/** A line on the status that stays until the player's next action. */
function say(line) {
  hfNotice = line;
  setLine(el.hfStatus, line, 'k-meta hf-status');
}

/** The player acted again: the counts come back on the next draw. */
function newAction() {
  hfNotice = null;
  el.hfStatus.removeAttribute('title');
}

function row(r) {
  const button = make('button', {
    type: 'button', class: `btn btn-ghost btn-sm hf-act tone-${r.action.tone}`, text: sentence(r.action.text),
    disabled: !r.action.enabled, title: r.action_tip, dataKind: r.action.kind, dataRepo: r.repo, dataId: r.local_id, dataName: r.name,
  });
  return make('li', { class: `well hf-row${r.action.text === 'ACTIVE' ? ' is-active' : ''}` },
    make('div', { class: 'hf-main' },
      make('div', { class: 'hf-top' },
        make('span', { class: 'hf-name', text: r.name, title: r.repo }),
        make('span', { class: `chip hf-fit tone-${r.fit.tone}`, text: sentence(r.fit.text), title: r.fit_tip || r.fit.text })),
      make('p', { class: 'k-meta hf-meta', text: r.meta, title: r.meta }),
      make('p', { class: `k-meta hf-note tone-${r.note.tone}`, text: r.note.text, title: r.note.text })),
    button);
}

/** Only the kit's voices for now (owner, 2026-12-15): Find more voices is one greyed line that says so, with the
 *  host's hint; the search and its results show once the host allows them. The host refuses its calls as well. */
function lockHf(tip) {
  hfLock = tip || null;
  const lock = Boolean(hfLock);
  el.hfLocked.hidden = native || !lock;
  if (lock) setTip(el.hfLocked, hfLock);
  el.hfCard.hidden = native || lock;
}

async function search() {
  if (native || hfLock) return;
  await once('hf-search', async () => {
    setBusy(el.search, true);
    newAction();
    say({ text: 'Searching Hugging Face...', tone: 'accent' });
    try {
      const r = await call('hf_search', { query: el.query.value.trim(), activeId });
      if (r.hardware) { setHardware(r.hardware); hardwareAt = Date.now(); }
      if (r.ok) {
        hfNotice = null;
        drawView(r.view);
      }
      else {
        say(r.failed);
        if (r.failed_tip) el.hfStatus.title = r.failed_tip;
      }
    } catch (err) {
      say({ text: errorText(err), tone: 'bad' });
    } finally {
      setBusy(el.search, false);
    }
  });
}

/** Focus back on `button` after a redraw; a button that is now disabled hands it to Cancel or the search box. */
function refocus(button) {
  if (button && !button.disabled) button.focus();
  else if (!el.hfProgress.hidden && !el.hfCancel.hidden) el.hfCancel.focus();
  else el.query.focus();
}

/** The progress row. `announce`: say this line (a download starting or ending), not each percentage. */
function drawHfProgress(progress, announce = true) {
  el.hfProgText.setAttribute('aria-live', announce ? 'polite' : 'off');
  el.hfProgress.hidden = !progress;
  if (!progress) return;
  el.hfFill.style.transform = `scaleX(${(Math.max(1, progress.pct) / 100).toFixed(3)})`;
  el.hfFill.className = `progress-fill fill-${progress.tone}`;
  el.hfTrack.setAttribute('aria-valuenow', String(Math.round(progress.pct)));
  setLine(el.hfProgText, progress, 'k-meta progress-text');
}

function applyProgress(r) {
  if (!r) return;
  hfDownloading = r.downloading;
  el.hfCancel.hidden = !r.downloading;
  drawHfProgress(r.progress, !r.downloading || !hfWasDownloading);
  hfWasDownloading = r.downloading;
  if (r.view && r.view.searched) drawView(r.view);
  if (r.status) say(r.status);
  if (r.ended) {
    readCards();
    api.refresh();
  }
  scheduleFast();
}

async function onRowClick(e) {
  const button = e.target.closest('button[data-kind]');
  if (!button || button.disabled) return;
  newAction();
  if (button.dataset.kind === 'use') {
    await once('hf-use', async () => {
      say({ text: `Switching to ${button.dataset.name}...`, tone: 'accent' });
      try {
        say(await call('hf_use', { id: button.dataset.id }));
      } catch (err) {
        say({ text: errorText(err), tone: 'bad' });
      }
      api.refresh();
      pokeStats();
    });
  } else if (button.dataset.kind === 'download') {
    const repo = button.dataset.repo;
    await once('hf-download', async () => {
      el.hfCancel.hidden = true;
      drawHfProgress({ pct: 1, text: `Checking ${repo} on Hugging Face...`, tone: 'accent' });
      try {
        const r = await call('hf_download', { repo, activeId });
        applyProgress(r);
        if (r.downloading) readHfStatus();
      } catch (err) {
        drawHfProgress(null);
        say({ text: errorText(err), tone: 'bad' });
      }
    });
  }
}

function readHfStatus() {
  once('hf-status', async () => {
    try {
      applyProgress(await call('hf_status', { activeId }));
    } catch (err) {
      console.warn('hf_status', err);
    }
  });
}

async function cancelDownload() {
  setText(el.hfProgText, 'Cancelling...');
  await once('hf-cancel', () => call('hf_cancel').catch((err) => console.warn('hf_cancel', err)));
  readHfStatus();
}
