// The update card and the top bar's update control (C6): Start-UpdateCheck, Complete-UpdateCheck, the channel
// button and Download update of the WPF app. The host does the work and writes the words (check_updates reads
// GitHub off the UI thread; kafka_app_core::update says what the banner shows); this file decides when to check:
//   at start, then every 30 minutes, but only while the window can be seen (a check that fell due while it was
//   hidden runs when it is shown again);
//   by hand: the update button ('kafka:check-updates' from main.js), the tray menu's Check for updates
//   ('app://check-updates'), and a change of channel.
// Only a check by hand says "up to date" or "failed"; a check on its own shows only an update, and not one whose
// card was closed.
// The card opens in the column above the tab, which moves down for it. The control in the top bar is an icon until
// an update is found; then it is a pill that names it, and fills while it downloads.

import { call, errorText, inApp, listen } from './api.js';

// What to do after a failed check or download start.
const NEXT = 'Check your internet connection, then press the update button (the down arrow) to try again.';

const $ = (id) => document.getElementById(id);

let channel = 'alpha';
let checking = null;     // the banner while a check by hand runs
let every = 30 * 60 * 1000;
let available = null;    // the tag of the update that is ready
let installed = '';      // what is installed, as it reads ("Alpha 0.13.4")
let dismissed = null;    // the tag whose banner was closed
let running = null;      // the check under way (a promise)
let manualAgain = false; // a check by hand asked for while one on its own ran
let lastCheck = 0;
let downloading = false; // Download update was started: its button rests until the update ends or a check by hand
let ended = false;       // the card says how an update stopped: it stays until the player presses something
let timer = 0;
let awake = document.visibilityState === 'visible';

let pendingWrite = 0;    // the frame that writes a just-shown banner's words
let progress = null;     // { words, percent } while a download runs: the pill shows them

const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const SLIDE_MS = 250;
let sliding = null;      // the slide on its way (a Web Animation)
let closing = false;     // it is the card's way out

/** Changes the card, then slides its slot from the height it had to the one it needs (at once with reduced
 *  motion), so the tab below moves and never jumps. `shut`: to nothing, and the card is put away at the end. */
function slide(change, shut = false) {
  const slot = $('update-slot');
  const card = $('update-banner');
  const from = slot.offsetHeight;
  if (sliding) sliding.cancel();
  closing = shut;
  card.inert = shut;   // a card on its way out cannot be pressed any more
  change();
  const to = shut ? 0 : slot.offsetHeight;
  const lift = getComputedStyle(slot).marginTop;
  slot.classList.toggle('is-open', !shut);
  const end = () => {
    if (shut) {
      card.hidden = true;
      card.inert = false;
      closing = false;
    }
    slot.classList.remove('is-sliding');
    if (sliding) sliding.cancel();
    sliding = null;
  };
  if (reducedMotion.matches || from === to) {
    end();
    return;
  }
  slot.classList.add('is-sliding');
  const run = slot.animate([{ height: `${from}px`, marginTop: lift }, { height: `${to}px`, marginTop: shut ? '0px' : '-4px' }],
    { duration: SLIDE_MS, easing: 'cubic-bezier(0.2, 0.7, 0.2, 1)', fill: 'forwards' });
  sliding = run;
  run.onfinish = () => { if (sliding === run) end(); };
}

/** The version a kit's tag names: "0.13.5" of "kit-v0.13.5". */
const versionOf = (tag) => String(tag || '').replace(/^kit-v/i, '').replace(/^Alpha\s+/i, '');

/** The top bar's one update control: an icon, or a pill that says what is ready or how far the download is. */
function showControl() {
  const button = $('btn-update');
  const words = progress ? progress.words : available ? `Update ready: ${versionOf(available)}` : '';
  button.classList.toggle('is-pill', Boolean(words));
  button.classList.toggle('is-downloading', Boolean(progress));
  $('update-word').hidden = !words;
  if ($('update-word').textContent !== words) $('update-word').textContent = words;
  button.setAttribute('aria-label', words || 'Check for updates');
  button.querySelector('.update-fill').style.setProperty('--p', `${progress ? progress.percent.toFixed(1) : 0}%`);
}

/** Shows the card with these words. `change`: what else changes on it at the same moment. */
function showBanner(banner, change = () => {}) {
  const el = $('update-banner');
  if (!banner) return;
  const write = () => {
    change();
    el.dataset.state = banner.state;
    $('update-dismiss').textContent = banner.state === 'ready' ? 'Later' : 'Close';
    $('update-download').textContent = banner.again ? 'Try again' : 'Download update';
    $('update-title').textContent = banner.title;
    $('update-desc').textContent = banner.desc;
    $('update-desc').title = banner.desc;
    $('update-version').textContent = versionOf(available || installed);
  };
  // Only the newest banner's words land: a later banner cancels an earlier one's frame.
  cancelAnimationFrame(pendingWrite);
  pendingWrite = 0;
  if (!el.hidden && !closing) {
    slide(write);
    return;
  }
  // Shown first, written a frame later: a live region that appears with its words already in it is not read.
  slide(() => {
    el.dataset.state = banner.state;
    el.hidden = false;
  });
  pendingWrite = requestAnimationFrame(() => {
    pendingWrite = 0;
    slide(write);
  });
}

function hideBanner() {
  cancelAnimationFrame(pendingWrite);
  pendingWrite = 0;
  if (!$('update-banner').hidden) slide(() => {}, true);
}

function showChannel(info) {
  channel = info.channel;
  checking = info.checking;
  if (info.check_every_ms > 0) every = info.check_every_ms;
  const name = channel === 'stable' ? 'Stable' : 'Alpha';
  $('update-channel').textContent = `${name} channel`;
  $('update-channel').setAttribute('aria-label', `${name} channel. Switch to ${name === 'Stable' ? 'Alpha' : 'Stable'}`);
  if (!available) $('btn-update').title = info.tooltip;
}

/** What a check found. While an update is starting, only a check by hand may show a banner (and so offer Download
 * again): a check on its own seconds later must not, or a second press would start a second installer. Nor may it
 * take away the card that says why an update stopped. */
function apply(view, manual) {
  // A check that could not read GitHub keeps what an earlier one found (the dot and its tooltip), as the WPF app.
  if (!view.failed) {
    available = view.available || null;
    installed = view.installed || installed;
    $('update-ready-dot').hidden = !available;
    showControl();
    $('btn-update').title = view.tooltip;
  }
  if ((downloading || ended) && !manual) return;
  if (view.banner) {
    ended = false;
    // A banner from a new check offers Download again (an update that failed can be started once more).
    showBanner(view.banner, () => { if (downloading) resetDownload(); });
  }
}

/** Download update has started: the banner says so (its title and line, the tooltip with them) and its button
 * rests, so that a second installer cannot race the first, until a check by hand shows the banner again. */
function setDownloading(on) {
  downloading = on;
  const button = $('update-download');
  // A disabled button loses the keyboard to <body>: the channel button next door takes it first.
  if (on && document.activeElement === button) $('update-channel').focus();
  button.disabled = on;
}

/** Back to an offer: no bar, no download in the pill, Download can be pressed again. */
function resetDownload() {
  setDownloading(false);
  stopProgress();
  $('update-progress').hidden = true;
  $('update-banner').classList.remove('is-downloading');
  $('update-step').textContent = '';
  $('update-stage').textContent = '';
}

/** One check. manual: asked for by hand (it shows "checking" at once, and always says how it went). */
export function check(manual = false) {
  if (manual) {
    dismissed = null;
    if (checking) showBanner(checking);
  }
  if (running) {
    // Its answer was asked for without "by hand": ask again when it is in (the host reuses that answer).
    if (manual) manualAgain = true;
    return running;
  }
  lastCheck = Date.now();
  running = call('check_updates', { manual, dismissed })
    .then((view) => apply(view, manual))
    .catch((err) => {
      console.warn('check_updates', err);
      if (manual) showBanner({ state: 'failed', title: 'Update check failed', desc: `${errorText(err)} ${NEXT}` });
    })
    .finally(() => {
      running = null;
      schedule();
      if (manualAgain) {
        manualAgain = false;
        check(true);
      }
    });
  return running;
}

/** The next check on its own, while the window can be seen. */
function schedule() {
  clearTimeout(timer);
  if (!awake) return;
  const wait = Math.max(0, lastCheck + every - Date.now());
  timer = setTimeout(() => check(false), wait);
}

function wake(on) {
  if (on === awake) return;
  awake = on;
  if (on) {
    schedule();
    if (progressFrom) pollProgress();
  } else {
    clearTimeout(timer);
    clearTimeout(progressTimer);
  }
}

// ---- The download's progress: the card's liquid bar and the top bar's pill (docs/REDESIGN.md, section 9) ----
// The host reads the download's own progress file (update_progress). The page asks only after Download update was
// pressed here and only while the window can be seen. Once the kit is ready its installer runs, which closes this
// app: if the app is still here and the file says it was declined or stopped, the card says why and offers it again.
// The same if nothing has moved for half an hour.

const PROGRESS_EVERY = 700;
const INSTALL_EVERY = 2000;
const QUIET_MS = 30 * 60 * 1000;
let progressTimer = 0;
let progressFrom = 0;    // when this download started: a file written before it is from an earlier one
let progressUntil = 0;
let progressSeen = '';   // the last answer, to tell whether anything moves
let installing = false;  // the kit is ready: its installer has the next word
const gb = (bytes) => (bytes / 1e9).toFixed(1);

/** The update has ended (an update that is ready stays so when its download window closes behind it). */
const isOver = (p) => Boolean(p.failed || p.current || (p.closed && !p.done));

function showProgress(p) {
  const box = $('update-progress');
  const bar = $('update-bar');
  const percent = Math.max(0, Math.min(100, Number(p.percent) || 0));
  const whole = `${Math.round(percent)}%`;
  box.hidden = false;
  $('update-banner').classList.add('is-downloading');
  bar.style.setProperty('--p', `${percent.toFixed(1)}%`);
  bar.setAttribute('aria-valuenow', String(Math.round(percent)));
  const parts = [p.label];
  if (p.bytes) parts.push(`${gb(p.bytes[0])} of ${gb(p.bytes[1])} GB`);
  parts.push(whole);
  const over = isOver(p);
  $('update-step').textContent = over ? '' : parts.join(' \u00b7 ');
  // A screen reader hears each stage once, not every percent (those are the bar's and the pill's).
  const stage = over || p.stage === 2 ? '' : p.label;
  if ($('update-stage').textContent !== stage) $('update-stage').textContent = stage;
  // The card's title follows once the download itself runs (a live region: written once).
  const title = `Downloading ${versionOf(available)}`.trim();
  if (!over && !p.done && p.stage >= 2 && $('update-title').textContent !== title) $('update-title').textContent = title;
  box.classList.toggle('is-done', Boolean(p.done || p.current));
  progress = over ? null : { words: p.done ? p.label : `${p.label} ${whole}`, percent };
  showControl();
}

function startProgress() {
  progressFrom = Date.now() - 2000;
  progressUntil = Date.now() + QUIET_MS;
  progressSeen = '';
  installing = false;
  pollProgress();
}

function stopProgress() {
  clearTimeout(progressTimer);
  progressTimer = 0;
  progressFrom = 0;
  progress = null;
  installing = false;
  showControl();
}

async function pollProgress() {
  clearTimeout(progressTimer);
  if (!progressFrom || !awake) return;
  let p = null;
  try {
    p = await call('update_progress');
  } catch (err) {
    console.warn('update_progress', err);
  }
  if (!progressFrom) return;
  if (p && p.updated_ms >= progressFrom) {
    const seen = JSON.stringify([p.stage, p.percent, p.bytes, p.updated_ms]);
    if (seen !== progressSeen) progressUntil = Date.now() + QUIET_MS;
    progressSeen = seen;
    if (isOver(p)) {
      endProgress(p);
      return;
    }
    if (!installing) showProgress(p);
    if (p.done && !installing) {
      installing = true;
      if (cardShown()) showBanner({ state: 'ready', title: 'Update downloaded', desc: 'Its installer opens now. Click Yes when Windows asks; this app closes while it installs.' });
    }
  }
  if (Date.now() > progressUntil) {
    endProgress({ failed: true, reason: installing ? 'The installer did not finish.' : 'Nothing was downloaded for half an hour.' });
    return;
  }
  progressTimer = setTimeout(pollProgress, installing ? INSTALL_EVERY : PROGRESS_EVERY);
}

const cardShown = () => !$('update-banner').hidden && !closing;

/** How an update ended without installing: the card says why, stays until the player presses something, and offers it
 *  again (the first try is over, so a second cannot race it). An update that failed opens a card the player had put
 *  away: they asked for it. */
function endProgress(p) {
  const late = installing;
  if (p.current || !p.failed) {
    if (!cardShown()) {
      resetDownload();
      return;
    }
  }
  const reason = typeof p.reason === 'string' ? p.reason.trim() : '';
  let banner;
  if (p.current) banner = { state: 'current', title: 'Already up to date', desc: 'The newest Koaxia TTS is installed.' };
  else if (late) banner = { state: 'ready', again: true, title: 'Update not installed', desc: reason || 'The installer was closed or Windows was told No. Your voice still works as before.' };
  else if (p.failed) banner = { state: 'ready', again: true, title: 'Download stopped', desc: reason || 'The download window says why. What it has is kept for the next try.' };
  else banner = { state: 'ready', again: true, title: 'Download closed', desc: reason || 'It was closed before it finished. What it has is kept for the next try.' };
  ended = Boolean(banner.again);
  showBanner(banner, resetDownload);
}

/** Wires the buttons and events; resolves once the host's events are heard. */
function wire() {
  window.addEventListener('kafka:check-updates', () => check(true));
  const heard = [listen('app://check-updates', () => check(true))];
  document.addEventListener('visibilitychange', () => wake(document.visibilityState === 'visible'));
  heard.push(listen('app://visibility', (v) => wake(v === 'shown')));

  $('update-channel').addEventListener('click', async () => {
    try {
      showChannel(await call('set_update_channel', { channel: channel === 'alpha' ? 'stable' : 'alpha' }));
    } catch (err) {
      showBanner({ state: 'failed', title: 'Channel not changed', desc: `${errorText(err)} Press the channel again to retry.` });
      return;
    }
    check(true);
  });

  $('update-download').addEventListener('click', async () => {
    if (downloading) return;
    ended = false;
    setDownloading(true);   // at once, before the call: a double click does not start two
    try {
      await call('download_update');
      // Still the ready banner (green, as in the WPF app), saying what happens now; a check by hand brings Download
      // back if the update did not go through.
      showBanner({
        state: 'ready',
        title: 'Update starting',
        desc: 'You can keep playing while it downloads. This app closes when the update installs.',
      }, () => showProgress({ percent: 0, label: 'Starting', bytes: null }));
      startProgress();
    } catch (err) {
      ended = true;
      const why = errorText(err);
      showBanner({ state: 'ready', again: true, title: 'Update did not start', desc: `${why.charAt(0).toUpperCase()}${why.slice(1)}${/[.!?]$/.test(why) ? '' : '.'}` }, resetDownload);
    }
  });

  $('update-dismiss').addEventListener('click', () => {
    ended = false;
    dismissed = available;
    hideBanner();
    $('btn-update').focus();
  });
  return Promise.all(heard);
}

/** Wires the banner, and checks once now if the window can be seen (else when it is first shown). The promise it
 * returns resolves once the page hears app://check-updates: main.js waits for it before ui_ready, when the host hands
 * over a Check for updates asked for in the tray while the window was being made. */
export function init() {
  const listening = wire();
  start().catch((err) => console.error('updates', err));
  return listening;
}

async function start() {
  try {
    showChannel(await call('update_info'));
  } catch (err) {
    console.warn('update_info', err);
  }
  if (awake) check(false);
}

// Previews only (tools/shot_app.js): a check on its own, as the 30-minute timer runs it.
if (!inApp) window.__kafkaUpdateCheck = check;
