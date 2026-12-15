// The Models tab (the WPF app's "Voice Model Swapper", TAB 3): what this PC is doing now (CPU, GPU, VRAM and the
// loaded model, from js/sysstats.js), a card per model the server lists (engines are data: GET /models decides how
// many and which, owner 2026-12-14), voice stability and memory, and Find more voices
// (a Hugging Face search, checked against this PC, one download at a time, Use for the models Kafka can speak
// with). The host does every call to the server and writes every word from the server's answer
// (kafka_app_core::models); this module draws what it gets, says what it is doing while a call is out, and asks
// again when the frame's status says something changed.
//
// It reads the server only while the tab is open and the window can be seen: the cards when the frame's status
// (every 3.5 s) says the server, the model in use or a download changed, else every 20 s (the server answers
// GET /models with a fresh GPU check, nvidia-smi or a CIM query, so not on every status), and every 1.2 s while
// a model downloads; voice settings every 20 s, this PC every 60 s. F5 reads it all again.

import { call, errorText, listen } from '../api.js';
import { poke as pokeStats } from '../sysstats.js';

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
let saveGen = 0;           // counts stability and idle saves: a settings read from before one is dropped
let hardwareAt = 0;
let fastTimer = 0;
let cardsKey = null;       // cardsKeyOf the /health the cards were last read with
let cardsAt = 0;
let lastStats = null;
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
  const bar = make('span', { class: 'meter-bar', role: 'meter', ariaLabel: label, ariaValuemin: '0', ariaValuemax: '100', ariaValuenow: '0' }, fill);
  const row = make('div', { class: 'meter' }, make('span', { class: 'k-label meter-key', text: key.toUpperCase() }), bar, value);
  el.meters[key] = { row, bar, fill, value };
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
  };
  // The host's word stays as it is in the page (ACTIVE, DOWNLOAD); CSS sets it in sentence case.
  c.act = make('button', { type: 'button', class: 'btn btn-ghost btn-sm model-act', dataId: id }, c.actText);
  c.remove.setAttribute('aria-describedby', c.name.id);
  c.act.setAttribute('aria-describedby', c.name.id);
  c.track = make('span', { class: 'progress-track', role: 'progressbar', ariaValuemin: '0', ariaValuemax: '100' }, c.fill);
  c.progress = make('div', { class: 'progress', hidden: true }, c.track, c.progText);
  c.root = make('li', { class: 'model-card', dataId: id },
    make('div', { class: 'model-main' },
      make('div', { class: 'model-top' }, c.name, c.badge, c.spec),
      c.desc, c.progress),
    make('div', { class: 'model-actions' }, c.remove, c.act));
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

export function mount(panel, frameApi) {
  api = frameApi;
  el = { meters: {}, cards: new Map() };

  el.note = make('p', { class: 'k-meta tone-accent models-note', id: 'models-note', role: 'status', text: `1 active  ${DOT}  Piper covers swaps` });
  const head = make('header', { class: 'models-head' },
    make('div', { class: 'models-head-top' },
      make('h2', { class: 'k-title models-heading', text: 'Voice model swapper' }),
      el.note),
    make('p', { class: 'models-sub', text: "Hot-swap Kafka models from Hugging Face. Switching offloads 100% of the old model's VRAM." }));

  // What this PC is doing now (the frame's strip in full).
  el.gpuName = make('p', { class: 'k-meta live-gpu', id: 'live-gpu-name', text: '' });
  el.modelDot = make('span', { class: 'model-dot', ariaHidden: 'true' });
  el.modelName = make('strong', { class: 'live-model-name', text: 'checking' });
  el.modelDetail = make('span', { class: 'live-model-detail', text: '' });
  const live = make('section', { class: 'models-sec live-card', ariaLabelledby: 'live-label' },
    make('div', { class: 'card-head' }, make('h3', { class: 'models-title', id: 'live-label', text: 'This PC now' }), el.gpuName),
    make('div', { class: 'meters' }, meter('cpu', 'CPU in use'), meter('gpu', 'GPU in use'), meter('vram', 'Dedicated GPU memory in use')),
    make('p', { class: 'k-meta live-model', id: 'live-model' }, el.modelDot, make('span', { class: 'k-label', text: 'Model' }), el.modelName, el.modelDetail));

  el.cardList = make('ol', { class: 'model-cards', ariaLabel: 'Voice models' });

  // Voice stability and memory.
  el.stabilityNow = make('p', { class: 'k-meta tone-accent', id: 'stability-now', role: 'status', text: 'Checking...' });
  el.stabilityHint = make('p', { class: 'k-meta tone-muted settings-hint', id: 'stability-hint', role: 'status', text: 'Qwen3-TTS models only. A change reloads the voice; Piper speaks until it is back.' });
  el.memoryNote = make('p', { class: 'k-meta tone-accent', id: 'memory-note', role: 'status', text: 'Checking...' });
  el.freeVram = make('button', { type: 'button', class: 'btn btn-sm btn-quiet', id: 'btn-free-vram', text: 'Free VRAM now', title: 'Unload the voice model now. The next line loads it again.' });
  el.stabilityRow = chipRow(STABILITY, 'Voice stability', 'stability');
  el.idleRow = chipRow(IDLE, 'Unload when idle', 'idle');
  // Two lines: a name, its segmented control, and its word (or Free VRAM now) at the end.
  const settings = make('section', { class: 'models-sec settings-card', ariaLabel: 'Voice stability and memory' },
    make('div', { class: 'set-line' }, make('h3', { class: 'set-key', text: 'Voice stability' }), el.stabilityRow, el.stabilityNow),
    el.stabilityHint,
    make('div', { class: 'set-line' }, make('span', { class: 'set-key idle-label', text: 'Unload when idle' }), el.idleRow, el.freeVram),
    make('div', { class: 'memory-head' }, make('h3', { class: 'set-key', text: 'Memory' }), el.memoryNote),
    el.vramNote = make('p', { class: 'k-meta tone-muted settings-hint', id: 'vram-note', text: 'VRAM in use: Piper and the bridge use none.' }));

  // Find more voices.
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
  el.hfCard = make('section', { class: 'models-sec hf-card', ariaLabelledby: 'hf-title' },
    make('div', { class: 'card-head' },
      make('h3', { class: 'models-title', id: 'hf-title', text: 'Find more voices' }), make('span', { class: 'k-meta hf-where', text: 'Hugging Face' })),
    el.hardware,
    make('div', { class: 'hf-search' }, make('label', { class: 'sr-only', for: 'hf-query', text: 'Search Hugging Face' }), el.query, el.search),
    el.showAllLabel,
    el.hfProgress, el.hfStatus, el.results,
    make('p', { class: 'k-meta tone-muted hf-foot', text: 'Kafka speaks with Qwen3-TTS Base and LuxTTS models, so those show Use. Other models can be downloaded, but Kafka cannot speak with them yet.' }));

  const reference = make('p', { class: 'k-meta tone-muted reference-note', text: 'Every model Kafka can use clones her from a bundled voice clip: Qwen3-TTS from the 9.5 s clip, LuxTTS from its first 4.75 s. Only one model is loaded in VRAM at a time.' });

  panel.append(head, live, el.cardList, settings, el.hfCard, reference);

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
  for (const control of [el.query, el.search, el.showAllLabel]) control.dataset.openTip = control.title;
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
  readExtras(force);
}

/** Update-StudioExtras: what is due, and the rows again when the model in use changed. */
function readExtras(force) {
  const now = Date.now();
  if (health !== undefined && !online) {
    hardwareAt = 0;   // read the PC as soon as the server answers (Request-Hardware runs only while online)
    setText(el.hardware, 'This PC: start the TTS server to check it');
  } else if (online && (force || now - hardwareAt > HARDWARE_EVERY_MS)) {
    hardwareAt = now;
    once('hardware', async () => setText(el.hardware, await call('hardware_line').catch((err) => errorText(err))));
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
      drawCards(await call('models_panel'));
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
  m.bar.setAttribute('aria-valuenow', String(Math.round(p)));
  m.bar.setAttribute('aria-valuetext', text);
  m.row.classList.toggle('is-unknown', pct == null);
}

function drawLive() {
  const { stats, known } = lastStats;
  drawMeter('cpu', stats.cpu_pct, stats.cpu_text);
  const g = stats.gpu;
  drawMeter('gpu', g ? g.busy_pct : null, g ? g.busy_text : 'no GPU counters');
  drawMeter('vram', g ? g.vram_pct : null, g && g.vram_text ? g.vram_text : '--');
  setText(el.gpuName, g ? g.name : 'No GPU counters');
  if (stats.gpu_error) setTip(el.gpuName, stats.gpu_error);
  else if (el.gpuName.title || el.gpuName.dataset.tip) { el.gpuName.removeAttribute('title'); delete el.gpuName.dataset.tip; }
  const m = known ? stats.model : { state: 'checking', text: 'checking', detail: 'Checking the TTS server...' };
  el.modelDot.dataset.state = m.state;
  setText(el.modelName, m.text);
  setText(el.modelDetail, m.detail);
}

// ---- The cards ----

function drawCards(panel) {
  cardsDownloading = panel.downloading;
  lockHf(panel.hf_locked);
  if (!inflight.has('card-act') && !confirming.size) setLine(el.note, panel.note, 'k-meta models-note');
  setText(el.vramNote, panel.vram_note);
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
    setText(c.spec, m.spec);
    setText(c.desc, m.desc);
    setTip(c.desc, m.desc);
    setText(c.actText, m.button);
    // Not in the kit (0.13.1): greyed out but still in the tab order, so its hint can be read; it does nothing.
    c.act.disabled = !m.enabled && !m.locked;
    if (m.locked) c.act.setAttribute('aria-disabled', 'true');
    else c.act.removeAttribute('aria-disabled');
    setClass(c.act, `btn btn-ghost btn-sm model-act tone-${m.button_tone}${m.locked ? ' is-locked' : ''}`);
    setTip(c.act, m.button_tip);
    c.remove.hidden = !m.can_delete;
    if (!m.can_delete && confirming.has(m.id)) resetRemove(m.id, c.remove);
    c.progress.hidden = !m.progress;
    if (m.progress) {
      c.fill.style.transform = `scaleX(${(m.progress.pct / 100).toFixed(3)})`;
      c.fill.className = `progress-fill fill-${m.progress.tone}`;
      c.track.setAttribute('aria-valuenow', String(Math.round(m.progress.pct)));
      c.track.setAttribute('aria-label', `${m.name} download`);
      setLine(c.progText, m.progress, 'k-meta progress-text');
    }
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
    setLine(el.note, { text: `Switching to ${cardName(id)}...`, tone: 'accent' }, 'k-meta models-note');
    try {
      const r = await call('model_use', { id });
      afterCardAction(r);
    } catch (err) {
      setLine(el.note, { text: errorText(err), tone: 'bad' }, 'k-meta models-note');
    }
  });
}

/** Remove asks first (the WPF app's Yes/No box): the button says "Delete files?" for a few seconds. */
async function removeModel(id, button) {
  if (!confirming.has(id)) {
    button.textContent = 'Delete files?';
    button.classList.add('is-confirming');
    setLine(el.note, { text: `Delete the downloaded files for ${cardName(id)}? Press again to delete.`, tone: 'warn' }, 'k-meta models-note');
    confirming.set(id, setTimeout(() => resetRemove(id, button), CONFIRM_MS));
    return;
  }
  resetRemove(id, button);
  await once('card-act', async () => {
    setLine(el.note, { text: `Removing ${cardName(id)}...`, tone: 'accent' }, 'k-meta models-note');
    try {
      afterCardAction(await call('model_remove', { id }));
    } catch (err) {
      setLine(el.note, { text: errorText(err), tone: 'bad' }, 'k-meta models-note');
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
  if (r.note) setLine(el.note, r.note, 'k-meta models-note');
  else readCards();
  api.refresh();
  pokeStats();
}

// ---- Stability and memory ----

function setPressed(row, value) {
  for (const b of row.querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.value === value));
}

function drawSettings(view) {
  if (!view) {
    setPressed(el.stabilityRow, null);
    setPressed(el.idleRow, null);
    if (!online) {
      setLine(el.stabilityNow, { text: 'TTS server offline', tone: 'muted' }, 'k-meta');
      setLine(el.memoryNote, { text: 'TTS server offline', tone: 'muted' }, 'k-meta');
    }
    return;
  }
  setPressed(el.stabilityRow, view.stability);
  setPressed(el.idleRow, view.idle == null ? null : String(view.idle));
  if (!inflight.has('stability')) setLine(el.stabilityNow, view.stability_now, 'k-meta');
  if (!inflight.has('idle') && !inflight.has('unload')) setLine(el.memoryNote, view.memory_note, 'k-meta');
}

function onSettingsClick(e) {
  const chip = e.target.closest('button[data-kind]');
  if (!chip) return;
  if (chip.dataset.kind === 'stability') setStability(chip.dataset.value, chip.textContent);
  else setIdle(Number(chip.dataset.value));
}

async function setStability(preset, name) {
  if (inflight.has('stability')) {
    setText(el.stabilityNow, 'Still saving...');
    return;
  }
  saveGen += 1;
  await once('stability', async () => {
    setLine(el.stabilityNow, { text: `Setting ${name}...`, tone: 'accent' }, 'k-meta');
    try {
      const r = await call('set_stability', { preset });
      settingsAt = Date.now();
      inflight.delete('stability');
      drawSettings(r.view);
      setLine(el.stabilityHint, r.line, 'k-meta settings-hint');
      if (r.ok) api.refresh();
    } catch (err) {
      setLine(el.stabilityHint, { text: errorText(err), tone: 'bad' }, 'k-meta settings-hint');
    }
  });
}

async function setIdle(minutes) {
  saveGen += 1;
  await once('idle', async () => {
    setLine(el.memoryNote, { text: 'Saving...', tone: 'accent' }, 'k-meta');
    try {
      const r = await call('set_idle_unload', { minutes });
      settingsAt = Date.now();
      inflight.delete('idle');
      drawSettings(r.view);
      setLine(el.memoryNote, r.line, 'k-meta');
    } catch (err) {
      setLine(el.memoryNote, { text: errorText(err), tone: 'bad' }, 'k-meta');
    }
  });
}

async function freeVram() {
  await once('unload', async () => {
    setBusy(el.freeVram, true);
    setLine(el.memoryNote, { text: 'Freeing VRAM...', tone: 'accent' }, 'k-meta');
    try {
      setLine(el.memoryNote, await call('free_vram'), 'k-meta');
      hardwareAt = 0;
    } catch (err) {
      setLine(el.memoryNote, { text: errorText(err), tone: 'bad' }, 'k-meta');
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
let hfLock = null;          // the hint while Find more voices is greyed out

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

/** Only the kit's voices for now (owner, 2026-12-15): Find more voices stays in view, greyed out, with the hint
 *  on each control and on the status line. The host refuses its calls as well. */
function lockHf(tip) {
  if (hfLock === (tip || null)) return;
  hfLock = tip || null;
  const lock = Boolean(hfLock);
  el.hfCard.classList.toggle('is-locked', lock);
  el.query.readOnly = lock;
  for (const control of [el.query, el.search]) {
    if (lock) control.setAttribute('aria-disabled', 'true');
    else control.removeAttribute('aria-disabled');
    control.title = lock ? hfLock : control.dataset.openTip;
    delete control.dataset.tip;
  }
  el.showAll.disabled = lock;
  el.showAllLabel.title = lock ? hfLock : el.showAllLabel.dataset.openTip;
  delete el.showAllLabel.dataset.tip;
  if (lock) say({ text: hfLock, tone: 'muted' });
  else newAction();
}

async function search() {
  if (hfLock) return;
  await once('hf-search', async () => {
    setBusy(el.search, true);
    newAction();
    say({ text: 'Searching Hugging Face...', tone: 'accent' });
    try {
      const r = await call('hf_search', { query: el.query.value.trim(), activeId });
      if (r.hardware) { setText(el.hardware, r.hardware); hardwareAt = Date.now(); }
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
