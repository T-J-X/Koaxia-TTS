// The Health tab: the three ways a line gets spoken (the live one raised, with its ACTIVE word, from the status the
// frame polls), the six checks of this PC's Windows voice (voice_checks: each a tick or an exclamation mark, a word
// for a screen reader, and what was found), the path a chat line takes with the server's real port, and the four
// tools (run_tool: Kafka Doctor, the voice console, the logs folder, Simulate WoW).
//
// The checks read the registry, the engine's signature and SAPI's voice list, so they run when the tab opens and
// on F5 ('kafka:refresh'), on the host's blocking thread, never on a timer and never while the tab is hidden. The
// words are the WPF app's (helper-ui.ps1, PanelTools, Update-PcHealthChecks).

import { errorText } from '../api.js';

export const id = 'health';
export const title = 'Health';

// The voices, each keyed to the state colour that means it speaks (Update-LiveStatus): the cards are also the key
// to the rings round Kafka.
const TIERS = [
  // The GPU voice names the model the server has (engines are data: docs/PHASE2_DECISIONS.md, 14 Dec) and the
  // card the frame's readout reads (DXGI); while either is unknown it says so plainly.
  { key: 'qwen', colour: 'green', title: "Kafka's voice (GPU)", text: "Kafka's neural voice on the GPU. Blue-violet ring.", model: true },
  { key: 'piper', colour: 'amber', title: 'Piper voice (CPU)', text: 'Piper speaks while Kafka warms up. Amber ring.' },
  { key: 'wake', colour: 'red', title: 'Auto-wake', text: 'The Windows backup voice speaks while the TTS server wakes. Red ring.' },
];

// The rows before the first answer (the WPF window's first words).
const ROWS = [
  'Voice registered for WoW (64-bit)',
  'Kafka voice engine (kafka_sapi.dll)',
  'Voice engine signature valid',
  'This PC trusts the voice's signature',
  'Windows lists Kafka voice',
  'WoW allowed to list voices',
];

// Set-CheckBadge's glyphs: a tick, an exclamation mark, and a dash while checking. The shape carries the result.
const MARKS = { ok: 'M3.5,8.5 L6.5,11.5 L12.5,4.5', problem: 'M8,3.5 L8,9 M8,12.3 L8,12.7', pending: 'M5,8 L11,8' };
const WORDS = { ok: 'Passed', problem: 'Failed', pending: 'Checking', none: 'Not checked' };

const TOOLS = [
  { tool: 'doctor', label: 'Kafka Doctor', kind: 'btn-primary', tip: 'Check every part of the voice and write a report to the desktop', done: 'Kafka Doctor started: its report goes to the desktop' },
  { tool: 'console', label: 'Voice console', kind: 'btn-ghost', tip: 'Speak a test line the way WoW does and print a short report', done: 'The voice console started' },
  { tool: 'logs', label: 'Open logs', kind: 'btn-ghost', tip: 'Open the folder that holds the log files', done: 'Opened the logs folder' },
  { tool: 'simulate', label: 'Simulate WoW', kind: 'btn-ghost', tip: 'Drive the voice the way WoW and Spoken Players do, without WoW', done: 'Simulate WoW started' },
];

const ARROW = '→';
const SVG = 'http://www.w3.org/2000/svg';

let api = null;
let el = {};
let open = false;
let checking = null;     // the voice_checks call in flight
let again = false;       // F5 came while it was in flight
let model = '';          // the server's model (/health model_name), '' while it says none
let gpuName = '';        // the card the frame's readout names

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'class') node.className = value;
    else if (key === 'text') node.textContent = value;
    else if (key.startsWith('aria') || key.startsWith('data') || key === 'role') node.setAttribute(key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), value);
    else node[key] = value;
  }
  node.append(...children);
  return node;
}

function mark() {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('check-mark');
  const path = document.createElementNS(SVG, 'path');
  path.setAttribute('d', MARKS.pending);
  svg.append(path);
  return svg;
}

export function mount(panel, frameApi) {
  api = frameApi;

  el.tiers = TIERS.map((tier) => make('li', { class: 'card tier', dataTier: tier.key, ariaLabelledby: `tier-${tier.key}-title` },
    make('div', { class: 'tier-top' },
      make('span', { class: 'tier-dot', ariaHidden: 'true' }),
      make('span', { class: 'k-label tier-tag', text: 'ACTIVE', hidden: true })),
    make('h3', { class: 'tier-title', id: `tier-${tier.key}-title`, text: tier.title }),
    make('p', { class: 'k-meta tier-text', text: tier.text })));

  el.summary = make('p', { class: 'k-meta health-summary tone-muted', id: 'health-summary', role: 'status', text: 'Checking this PC...' });
  el.rows = ROWS.map((label, i) => {
    const row = make('li', { class: 'check', dataLevel: 'pending', id: `check-${i}` },
      mark(),
      make('div', { class: 'check-text' },
        make('p', { class: 'check-label' }, make('span', { class: 'sr-only check-word', text: `${WORDS.pending}: ` }), make('span', { class: 'check-name', text: label })),
        make('p', { class: 'k-meta check-detail', ariaHidden: 'true' }),
        make('p', { class: 'sr-only check-fix' })));
    return row;
  });
  el.list = make('ul', { class: 'checks', ariaLabelledby: 'health-title', ariaBusy: 'true' }, ...el.rows);
  el.pipeline = make('p', { class: 'k-meta pipeline', id: 'pipeline', text: pipeline(41729) });

  el.tools = TOOLS.map((t) => make('button', { type: 'button', class: `btn ${t.kind} btn-caps tool-btn`, dataTool: t.tool, title: t.tip, text: t.label }));

  panel.append(
    make('h2', { class: 'sr-only', text: 'Bridge and health' }),
    make('ul', { class: 'tiers', ariaLabel: 'The three voices' }, ...el.tiers),
    make('section', { class: 'card health-card', ariaLabelledby: 'health-title' },
      make('div', { class: 'health-head' },
        make('h3', { class: 'tier-title', id: 'health-title', text: 'Windows voice health' }),
        el.summary),
      el.list,
      el.pipeline),
    make('div', { class: 'tools', role: 'group', ariaLabel: 'Tools' }, ...el.tools),
  );

  panel.querySelector('.tools').addEventListener('click', (e) => {
    const button = e.target.closest('[data-tool]');
    if (button) runTool(TOOLS.find((t) => t.tool === button.dataset.tool));
  });
  window.addEventListener('kafka:status', (e) => {
    showTier(e.detail.status.colour);
    model = modelName(e.detail.health);
    showModel();
  });
  // The frame's live readout already reads the card's name; nothing more is polled for it.
  window.addEventListener('kafka:sysstats', (e) => {
    const gpu = e.detail && e.detail.stats && e.detail.stats.gpu;
    gpuName = gpu && typeof gpu.name === 'string' ? gpu.name.trim() : '';
    showModel();
  });
  window.addEventListener('kafka:refresh', () => { if (open) check(); });
  // The real port before the checks answer (the server's may not be the default).
  api.call('app_info').then((app) => { if (app.port) setText(el.pipeline, pipeline(app.port)); }).catch(() => {});
}

/** The tab opens: run the checks again (the voice may have been installed or removed since). */
export function show() {
  if (!open) {
    open = true;
    check();
  }
}

export function hide() {
  open = false;
}

function pipeline(port) {
  return `Spoken Players ${ARROW} Windows voice (SAPI 5) ${ARROW} kafka_sapi.dll ${ARROW} TTS server on port ${port} (Qwen3-TTS or LuxTTS, Piper backup)`;
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

// ---- The voice in use ----

function showTier(colour) {
  TIERS.forEach((tier, i) => {
    const on = tier.colour === colour;
    const card = el.tiers[i];
    card.classList.toggle('is-active', on);
    card.querySelector('.tier-tag').hidden = !on;
    if (on) card.setAttribute('aria-current', 'true');
    else card.removeAttribute('aria-current');
  });
}

function modelName(health) {
  return health && typeof health.model_name === 'string' ? health.model_name.trim() : '';
}

/** The GPU tier: the server's model ("Qwen3-TTS 1.7B", "LuxTTS"; none while the server is off) on the card the
 *  readout names ("NVIDIA GeForce RTX 3070 Ti"; "the GPU" until it does). */
function showModel() {
  TIERS.forEach((tier, i) => {
    if (!tier.model) return;
    const voice = model || "Kafka's neural voice";
    const card = gpuName || 'the GPU';
    setText(el.tiers[i].querySelector('.tier-text'), `${voice} on ${card}. Blue-violet ring.`);
  });
}

// ---- The checks ----

/** voice_checks once at a time; an F5 during a run starts one more after it. */
async function check() {
  if (checking) {
    again = true;
    return checking;
  }
  el.list.setAttribute('aria-busy', 'true');
  checking = (async () => {
    try {
      showChecks(await api.call('voice_checks'));
    } catch (err) {
      setText(el.summary, `The checks did not run: ${errorText(err)}`);
      el.summary.className = 'k-meta health-summary tone-warn';
      // Nothing of the last run stays: no tick, no detail, no hint.
      for (const row of el.rows) {
        row.dataset.level = 'none';
        row.querySelector('.check-mark path').setAttribute('d', MARKS.pending);
        setText(row.querySelector('.check-word'), `${WORDS.none}: `);
        setText(row.querySelector('.check-detail'), '');
        setText(row.querySelector('.check-fix'), '');
        delete row.dataset.tip;
      }
    } finally {
      el.list.setAttribute('aria-busy', 'false');
      checking = null;
    }
    // An F5 that came during the run is used up here, open or not: a hidden tab never queues a second run for
    // when it opens again (opening runs one anyway).
    const more = again && open;
    again = false;
    if (more) check();
  })();
  return checking;
}

function showChecks({ checks, summary, pipeline: line }) {
  checks.forEach((c, i) => {
    const row = el.rows[i];
    if (!row) return;
    const level = c.level === 'ok' ? 'ok' : 'problem';
    row.dataset.level = level;
    row.querySelector('.check-mark path').setAttribute('d', MARKS[level]);
    setText(row.querySelector('.check-word'), `${WORDS[level]}: `);
    setText(row.querySelector('.check-name'), c.label);
    // How to fix it: shown in place of the detail on a failed row (the raw reason stays in the row's hint).
    // The row's two lines show the short form; a screen reader hears the whole of it (.check-fix) and the hint
    // holds it all.
    const fix = level === 'ok' ? '' : `To fix: ${c.fix || 'run Kafka Doctor'}.`;
    setText(row.querySelector('.check-detail'), level === 'ok' ? shortDetail(c.detail) : shortFix(c.fix));
    setText(row.querySelector('.check-fix'), level === 'ok' ? c.detail : `${c.detail}. ${fix}`);
    row.dataset.tip = level === 'ok' ? `Passed: ${c.detail}` : `Failed: ${c.detail}. ${fix}`;
  });
  setText(el.summary, summary.text);
  el.summary.className = `k-meta health-summary tone-${summary.tone}`;
  setText(el.pipeline, line);
}

/** A detail as the row shows it: a certificate's 40-digit thumbprint as its first and last 8. */
function shortDetail(detail) {
  return detail.replace(/\b([0-9A-F]{8})[0-9A-F]{24}([0-9A-F]{8})\b/g, '$1…$2');
}

/** A fix as the row shows it: its action, without the reason after a colon ("...from the kit again: it signs..."). */
function shortFix(fix) {
  const action = (fix || 'run Kafka Doctor').split(': ')[0];
  return `To fix: ${action}.`;
}

// ---- Tools ----

async function runTool(tool) {
  try {
    await api.call('run_tool', { tool: tool.tool });
    api.notify(tool.done, 'ok');
  } catch (err) {
    api.notify(`${tool.label} did not start: ${errorText(err)}`, 'bad');
  }
}
