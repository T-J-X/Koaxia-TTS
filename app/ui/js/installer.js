// The installer's window: the Setup screen, then what the host says of the install (setup_view), until it is over.
// The host (app/shell/src/setup.rs) starts the installer and reads where it is; the words of every screen are core's
// (app/core/src/setup/session.rs). Everything from there goes in as text, never as HTML.

import { call, errorText, inApp, listen, windowAction } from './api.js';
import { startBurst, stopBurst } from './burst.js';
import * as hero from './hero.js';
import * as lens from './lens.js';

const POLL_MS = 400;
const LOG_MS = 1000;
const STEPS = ['Check', 'Files', 'Python', 'Server', 'Voice', 'App', 'Test'];
const NATIVE_STEPS = ['Kit', 'Files', 'Runtime', 'Server', 'Voice', 'Checks', 'Test'];
const OVER = ['declined', 'stopped', 'cancelled', 'done'];
const SETUP = 'setup';

const $ = (id) => document.getElementById(id);

let info = null;
let folder = null;
let screen = '';
let view = null;
let awake = true;
let pollTimer = 0;
let logTimer = 0;

// Writes only what changed: a live region written again would be read out again.
function text(id, words) {
  const el = $(id);
  if (el.textContent !== words) el.textContent = words;
}

function show(id, on) {
  $(id).hidden = !on;
}

function node(tag, className, words) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (words !== undefined) el.textContent = words;
  return el;
}

const clock = (seconds) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;

// ---- The Setup screen ----

function probe({ ok, text: words }) {
  const li = node('li', ok ? 'probe' : 'probe is-look');
  const mark = node('span', 'probe-mark');
  mark.setAttribute('aria-hidden', 'true');
  li.append(mark, node('span', '', words));
  if (!ok) li.append(node('span', 'sr-only', ' (needs a look)'));
  return li;
}

function showSetup() {
  screen = SETUP;
  document.body.dataset.screen = SETUP;
  const again = info.installed;
  text('title', again ? 'Update Koaxia TTS' : 'Install Koaxia TTS');
  text('line', info.native ? 'Kafka works without a graphics card.' : "Starts with Kafka's voice. More voices come later.");
  text('more', '');
  $('notes').replaceChildren();
  $('install').firstElementChild.textContent = again ? 'Update' : 'Install';
  show('form', true);
  show('run', false);
  show('actions', false);
  showFolder(info);
}

/** The folder line, its room, and what to do when it has none. */
function showFolder({ folder: now, drives }) {
  folder = now;
  $('probes').replaceChildren(...[info.gpu, info.wow].map(probe));
  text('folder-path', now.path);
  $('folder-path').title = now.path;
  text('folder-free', now.free);
  show('folder-free', now.ok && Boolean(now.free));   // (with no room there, the line below says how much there is)
  text('folder-why', now.why);
  $('folder').classList.toggle('is-full', !now.ok);
  $('install').disabled = !now.ok;
  // With no room there, another drive is the way on: Change is the main button then
  const change = $('change');
  change.className = now.ok ? 'btn btn-sm btn-ghost' : 'btn btn-sm btn-primary';
  $('drives').replaceChildren(...(drives || []).map((drive) => {
    const room = `${drive.free_gb} GB free`;
    const label = info.native && drives.length === 3 ? `${drive.name} ${room}` : `Use ${drive.name} (${room})`;
    const b = node('button', 'btn btn-chip', label);
    b.type = 'button';
    b.addEventListener('click', () => folderFrom('setup_use_folder', { path: drive.path }, $('install')));
    return b;
  }));
}

async function folderFrom(cmd, args, then) {
  const change = $('change');
  if (change.disabled) return;
  change.disabled = true;
  try {
    const answer = await call(cmd, args);
    if (answer) showFolder(answer);   // (nothing: the player closed the picker)
  } catch (err) {
    text('folder-why', errorText(err));
  }
  change.disabled = false;
  (then && !then.disabled ? then : change).focus();
}

async function install(e) {
  e.preventDefault();
  if ($('install').disabled) return;
  $('install').disabled = true;
  try {
    await call('setup_install', { dir: folder.path, name: $('name').value, startWithWindows: $('start').checked });
    await poll();
  } catch (err) {
    text('folder-why', errorText(err));
  }
  $('install').disabled = !folder.ok;
}

// ---- The install ----

function showSteps(bar, held) {
  [...$('steps').children].forEach((li, i) => {
    const n = i + 1;
    const state = n < bar.step ? 'is-done' : n > bar.step ? '' : held ? 'is-held' : 'is-now';
    if (li.className !== state) li.className = state;
    if (n === bar.step) li.setAttribute('aria-current', 'step');
    else li.removeAttribute('aria-current');
  });
}

function showBar(bar, held) {
  const el = $('bar');
  const percent = Math.floor(bar.percent);
  el.style.setProperty('--p', `${bar.percent}%`);
  el.classList.toggle('is-held', held);
  el.setAttribute('aria-valuenow', String(percent));
  el.setAttribute('aria-valuetext', `${percent}%, ${bar.doing}`);
  text('bar-word', bar.doing);
  text('bar-percent', `${percent}%`);
  text('run-step', `Step ${bar.step} of ${STEPS.length}`);
  text('run-time', bar.seconds === null || held ? '' : clock(bar.seconds));
  text('step-said', held ? '' : `Step ${bar.step} of ${STEPS.length}: ${bar.doing}`);
  showSteps(bar, held);
}

function showView(next) {
  view = next;
  const fresh = next.screen !== screen;
  screen = next.screen;
  document.body.dataset.screen = screen;
  const over = OVER.includes(screen);
  text('title', next.title);
  text('line', next.line);
  text('more', next.more);
  if (fresh) $('notes').replaceChildren(...next.notes.map((n) => node('li', 'note', n)));
  show('form', false);
  show('run', Boolean(next.bar));
  if (next.bar) showBar(next.bar, over);
  const done = screen === 'done';
  show('open-app', done);
  show('retry', next.can_retry);
  show('cancel', next.can_cancel);
  show('finish', over);
  $('finish').firstElementChild.textContent = done ? 'Finish' : 'Close';
  show('show-log', next.has_log);
  show('actions', over || next.can_cancel || next.has_log);
  if (!next.has_log) openLog(false);
  // It is over: nothing is left to ask about
  if (over && $('ask').open) $('ask').close();
  // The keyboard goes where the screen begins: what it was on may be gone
  if (fresh) $('title').focus({ preventScroll: true });
}

async function poll() {
  clearTimeout(pollTimer);
  try {
    const next = await call('setup_view');
    if (next) showView(next);
  } catch (err) {
    console.warn('setup_view', err);
  }
  // Asked for again while it can be seen and there is more to come
  if (awake && screen !== SETUP && !OVER.includes(screen)) pollTimer = setTimeout(poll, POLL_MS);
}

async function retry() {
  $('retry').disabled = true;
  openLog(false);
  try {
    await call('setup_retry');
    await poll();
  } catch (err) {
    text('more', errorText(err));
  }
  $('retry').disabled = false;
}

// ---- The log: its last lines, as text ----

async function readLog() {
  clearTimeout(logTimer);
  const el = $('log');
  if ($('log-box').hidden) return;
  try {
    const lines = await call('setup_log');
    const words = lines.length ? lines.join('\n') : 'Nothing in the log yet.';
    if (el.textContent !== words) {
      const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
      el.textContent = words;
      if (atEnd) el.scrollTop = el.scrollHeight;
    }
  } catch (err) {
    el.textContent = errorText(err);
  }
  if (awake && !OVER.includes(screen)) logTimer = setTimeout(readLog, LOG_MS);
}

function openLog(on) {
  if (on === !$('log-box').hidden) return;
  show('log-box', on);
  $('show-log').setAttribute('aria-expanded', String(on));
  text('log-word', on ? 'Hide log' : 'Show log');
  document.body.classList.toggle('has-log', on);
  $('log').textContent = '';
  readLog();
}

// ---- The window ----

/** Close: at once, unless it installs. Then the player is asked first (Alt+F4 too: the host sends it here). */
function close() {
  if (screen === SETUP || OVER.includes(screen) || !view) {
    call('setup_close').catch((err) => console.warn('setup_close', err));
  } else if (!$('ask').open) {
    $('ask').showModal();
  }
}

function wake(on) {
  if (on === awake) return;
  awake = on;
  if (on) {
    hero.resume();
    startBurst();
    poll();
    readLog();
  } else {
    hero.pause();
    stopBurst();
    clearTimeout(pollTimer);
    clearTimeout(logTimer);
  }
}

async function open(what) {
  try {
    await call('setup_open', { what });
    return true;
  } catch (err) {
    text('more', errorText(err));
    return false;
  }
}

function wire() {
  document.addEventListener('contextmenu', (e) => {
    if (!(e.target instanceof Element && e.target.closest('input[type="text"], .log'))) e.preventDefault();
  });
  document.addEventListener('click', (e) => {
    const link = e.target.closest('a');
    if (!link) return;
    e.preventDefault();   // (a link never moves the window off its page)
    if (link.dataset.open) open(link.dataset.open);
  });
  $('form').addEventListener('submit', install);
  $('change').addEventListener('click', () => folderFrom('setup_pick_folder', { from: folder.path }));
  $('retry').addEventListener('click', retry);
  $('cancel').addEventListener('click', () => {
    call('setup_cancel').then(poll).catch((err) => console.warn('setup_cancel', err));
  });
  $('show-log').addEventListener('click', () => openLog($('log-box').hidden));
  $('open-log').addEventListener('click', () => open('log'));
  $('open-app').addEventListener('click', async () => {
    // The host opens the app in front and then ends this window; a second press while it waits for that starts nothing
    const button = $('open-app');
    button.disabled = true;
    if (await open('app')) close();
    else {
      button.disabled = false;
      button.focus();
    }
  });
  $('finish').addEventListener('click', close);
  $('btn-close').addEventListener('click', close);
  $('btn-minimize').addEventListener('click', () => windowAction('minimize'));
  $('ask-stay').addEventListener('click', () => $('ask').close());
  $('ask-close').addEventListener('click', () => {
    $('ask').close();
    call('setup_close').catch((err) => console.warn('setup_close', err));
  });
  document.addEventListener('visibilitychange', () => wake(document.visibilityState === 'visible'));
  return Promise.all([
    listen('setup://close', close),
    listen('setup://visible', (on) => wake(on === true)),
  ]);
}

async function boot() {
  hero.init($('stage'));
  lens.start();
  await wire();
  info = await call('setup_info');
  const steps = info.native ? NATIVE_STEPS : STEPS;
  $('steps').replaceChildren(...steps.map((word) => {
    const li = node('li');
    li.append(node('span', 'step-dot'), node('span', 'step-word', word));
    return li;
  }));
  text('version', info.version);
  $('name').value = info.name;
  $('start').checked = info.start_with_windows;
  if (info.asks) showSetup();
  else await poll();
  if (!inApp && document.visibilityState !== 'visible') wake(false);
  else startBurst();
  // (the log's font too: no word on the first screen may use it yet)
  await Promise.all([document.fonts.load('12.5px "Geist Mono"'), document.fonts.ready, hero.setScene('install')]);
  document.body.classList.add('is-ready');
  await call('setup_ready', {
    report: {
      screen,
      fonts: document.fonts.check('600 34px "Sora"') && document.fonts.check('14px "Geist"') && document.fonts.check('12.5px "Geist Mono"'),
      steps: $('steps').children.length,
    },
  });
}

boot().catch((err) => {
  console.error('boot', err);
  call('setup_ready', { report: { error: errorText(err) } }).catch(() => {});
});
