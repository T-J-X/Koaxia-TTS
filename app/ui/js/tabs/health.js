// The Health tab: the three ways a line gets spoken (the live one a clear glass card with its Active word, from the status the
// frame polls), the six checks of this PC's Windows voice (voice_checks: each a tick or an exclamation mark, a word
// for a screen reader, and what was found), the path a chat line takes with the server's real port, and the four
// tools (run_tool: Kafka Doctor, the voice console, the logs folder, Simulate WoW).
//
// The checks read the registry, the engine's signature and SAPI's voice list, so they run when the tab opens and
// on F5 ('kafka:refresh'), on the host's blocking thread, never on a timer and never while the tab is hidden. The
// words are the WPF app's (helper-ui.ps1, PanelTools, Update-PcHealthChecks).

import { errorText } from '../api.js';
import { hint } from './hint.js';

export const id = 'health';
export const title = 'Health';

// The voices, each keyed to the state colour that means it speaks (Update-LiveStatus).
const TIERS = [
  // Kafka's own card names the model the server has (engines are data: docs/PHASE2_DECISIONS.md, 14 Dec) and where it
  // runs. The host writes both (core's voice_card); these words stand until its first readout.
  { key: 'qwen', colour: 'green', title: 'Kafka', text: "Kafka's neural voice.", model: true },
  { key: 'piper', colour: 'amber', title: 'Piper (CPU)', text: 'Speaks while Kafka warms up.' },
  { key: 'wake', colour: 'red', title: 'Auto-wake', text: 'The backup voice speaks while the TTS server wakes.' },
];

// The rows before the first answer (the WPF window's first words).
const ROWS = [
  '64-bit SAPI registered (WoW)',
  'Rust COM engine (kafka_sapi.dll)',
  'Authenticode signature valid',
  'Per-PC signing cert trusted',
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
let port = 41729;
let sovits = false;      // the voice in use is SoVITS
let voice = null;        // Kafka's own card, { title, text }, from the frame's readout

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

  el.tiers = TIERS.map((tier) => make('li', { class: 'tier', dataTier: tier.key, ariaLabelledby: `tier-${tier.key}-title` },
    make('div', { class: 'tier-top' },
      make('span', { class: 'tier-dot', ariaHidden: 'true' }),
      make('h4', { class: 'tier-title', id: `tier-${tier.key}-title`, text: tier.title }),
      make('span', { class: 'tier-tag', text: 'Active', hidden: true })),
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
  // The tick beside "All 6 checks passed" (the words carry the result; it shows only then).
  el.allOk = mark();
  el.allOk.querySelector('path').setAttribute('d', MARKS.ok);
  el.allOk.classList.add('summary-mark');
  el.pipeline = make('p', { class: 'k-meta pipeline', id: 'pipeline', text: pipeline() });

  el.tools = TOOLS.map((t) => make('button', { type: 'button', class: `btn ${t.kind} tool-btn`, dataTool: t.tool, title: t.tip, text: t.label }));

  panel.append(
    make('h2', { class: 'k-title health-title', text: 'Bridge and health' }),
    make('section', { class: 'health-voices', ariaLabelledby: 'health-voices-title' },
      make('h3', { class: 'health-sub', id: 'health-voices-title', text: 'Which voice is speaking' }),
      make('ul', { class: 'tiers', ariaLabelledby: 'health-voices-title' }, ...el.tiers)),
    make('section', { class: 'health-card', ariaLabelledby: 'health-title' },
      make('div', { class: 'health-head' },
        make('h3', { class: 'health-sub', id: 'health-title', text: 'Windows voice health' }),
        el.allOk, el.summary),
      el.list,
      el.pipeline),
    make('div', { class: 'tools', role: 'group', ariaLabel: 'Tools' }, ...el.tools),
  );

  panel.querySelector('.tools').addEventListener('click', (e) => {
    const button = e.target.closest('[data-tool]');
    if (button) runTool(TOOLS.find((t) => t.tool === button.dataset.tool));
  });
  window.addEventListener('kafka:catalog', (e) => {
    sovits = e.detail.native || e.detail.sovits;
    setText(el.pipeline, pipeline());
  });
  window.addEventListener('kafka:status', (e) => {
    showTier(e.detail.status.colour);
    if (e.detail.health) sovits = e.detail.status.sovits;   // (with no server: as last heard)
    setText(el.pipeline, pipeline());
  });
  // Nothing more is polled for it than the frame's live readout.
  window.addEventListener('kafka:sysstats', (e) => {
    const stats = e.detail && e.detail.stats;
    if (!stats || !stats.voice) return;
    // With no server the host can only guess the graphics card: a voice last heard on the processor stays there.
    if (stats.model.state === 'offline' && (!e.detail.known || sovits || voice?.title === 'Kafka (CPU)')) return;
    voice = stats.voice;
    showModel();
  });
  window.addEventListener('kafka:refresh', () => { if (open) check(); });
  // The real port before the checks answer (the server's may not be the default).
  api.call('app_info').then((app) => { if (app.port) port = app.port; setText(el.pipeline, pipeline()); }).catch(() => {});
}

/** The tab opens: run the checks again (the voice may have been installed or removed since). */
export function show() {
  if (!open) {
    open = true;
    showModel();   // (its text is measured while the tab is open)
    check();
  }
}

export function hide() {
  open = false;
}

/** Who can answer: with SoVITS the main voice is Kafka's, whatever the server's own word for it. */
function pipeline() {
  return `Spoken Players ${ARROW} 64-bit SAPI 5 ${ARROW} signed kafka_sapi.dll ${ARROW} 127.0.0.1:${port} (${sovits ? 'Kafka' : 'Qwen'} / Piper)`;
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

/** Kafka's own card: "Qwen3-TTS 1.7B on NVIDIA GeForce RTX 3070 Ti", or that she runs on the processor and why. */
function showModel() {
  if (!voice) return;
  TIERS.forEach((tier, i) => {
    if (!tier.model) return;
    setText(el.tiers[i].querySelector('.tier-title'), voice.title);
    const text = el.tiers[i].querySelector('.tier-text');
    setText(text, voice.text);
    if (open) hint(text);   // a very long GPU name is cut after three lines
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
      hint(el.summary);
      // Nothing of the last run stays: no tick, no detail, no hint.
      for (const row of el.rows) {
        row.dataset.level = 'none';
        row.querySelector('.check-mark path').setAttribute('d', MARKS.pending);
        setText(row.querySelector('.check-word'), `${WORDS.none}: `);
        setText(row.querySelector('.check-detail'), '');
        setText(row.querySelector('.check-fix'), '');
        delete row.dataset.tip;
        row.removeAttribute('tabindex');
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
    // The row says less than its hint (a failed one's reason, a short form, a cut line): the keyboard reaches it.
    const shown = row.querySelector('.check-detail');
    if (shown.textContent.toLowerCase() !== c.detail.toLowerCase() || shown.scrollHeight > shown.clientHeight + 1) row.tabIndex = 0;
    else row.removeAttribute('tabindex');
  });
  setText(el.summary, summary.text);
  el.summary.className = `k-meta health-summary tone-${summary.tone}`;
  hint(el.summary);
  setText(el.pipeline, line);
}

/** A detail as the row shows it, one line where it can be: the voice without its registry key, the certificate's
 *  stores without its thumbprint, the voice list without the name its label already says. The hint has it all. */
function shortDetail(detail) {
  const short = detail
    .replace(/^('.*') \([^()]*\)$/, '$1')
    .replace(/^certificate [0-9A-F]{40} in /i, 'in ')
    .replace(/^as '.*', (one of )/, '$1')
    .replace(/\b([0-9A-F]{8})[0-9A-F]{24}([0-9A-F]{8})\b/g, '$1…$2');
  return short.charAt(0).toUpperCase() + short.slice(1);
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
    api.notify(errorText(err), 'bad');   // (it names the tool)
  }
}
