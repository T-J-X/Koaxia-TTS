// The update banner and the top bar's update button (C6): Start-UpdateCheck, Complete-UpdateCheck, the channel
// button and Download update of the WPF app. The host does the work and writes the words (check_updates reads
// GitHub off the UI thread; kafka_app_core::update says what the banner shows); this file decides when to check:
//   at start, then every 30 minutes, but only while the window can be seen (a check that fell due while it was
//   hidden runs when it is shown again);
//   by hand: the update button ('kafka:check-updates' from main.js), the tray menu's Check for updates
//   ('app://check-updates'), and a change of channel.
// Only a check by hand says "up to date" or "failed"; a check on its own shows only an update, and not one whose
// banner was dismissed.

import { call, errorText, inApp, listen } from './api.js';

// What to do after a failed check.
const NEXT = 'Check your internet connection, then press the update button (the down arrow) to try again.';

const $ = (id) => document.getElementById(id);

let channel = 'alpha';
let checking = null;     // the banner while a check by hand runs
let every = 30 * 60 * 1000;
let available = null;    // the tag of the update that is ready
let dismissed = null;    // the tag whose banner was closed
let running = null;      // the check under way (a promise)
let manualAgain = false; // a check by hand asked for while one on its own ran
let lastCheck = 0;
let downloading = false; // Download update was started: its button rests until it stopped, or a check by hand says again
let unread = false;      // the banner says why an update stopped: a check on its own does not take that away
let ownWindow = true;    // it runs in a window of its own (get-kafka.ps1), which says how it goes; else only the banner does
let timer = 0;
let awake = document.visibilityState === 'visible';

let pendingWrite = 0;    // the frame that writes a just-shown banner's words

function showBanner(banner) {
  const el = $('update-banner');
  if (!banner) return;
  el.dataset.state = banner.state;
  el.toggleAttribute('data-retry', Boolean(banner.retry));   // an update that stopped: Download again
  // Shown first, written a frame later: a live region that appears with its words already in it is not read.
  const wasHidden = el.hidden;
  el.hidden = false;
  const write = () => {
    $('update-title').textContent = banner.title;
    $('update-desc').textContent = banner.desc;
    $('update-desc').title = banner.desc;
  };
  // Only the newest banner's words land: a later banner cancels an earlier one's frame.
  cancelAnimationFrame(pendingWrite);
  pendingWrite = 0;
  if (wasHidden) pendingWrite = requestAnimationFrame(() => { pendingWrite = 0; write(); });
  else write();
}

function hideBanner() {
  $('update-banner').hidden = true;
}

function showChannel(info) {
  channel = info.channel;
  checking = info.checking;
  if (info.check_every_ms > 0) every = info.check_every_ms;
  const name = channel === 'stable' ? 'Stable' : 'Alpha';
  $('update-channel').textContent = `Channel: ${name}`;
  $('update-channel').setAttribute('aria-label', `Update channel: ${name}. Switch to ${name === 'Stable' ? 'Alpha' : 'Stable'}`);
  if (!available) $('btn-update').title = info.tooltip;
}

/** What a check found. While an update is starting, only a check by hand may show a banner (and so offer Download
 * again): a check on its own seconds later must not, or a second press would start a second installer. */
function apply(view, manual) {
  // A check that could not read GitHub keeps what an earlier one found (the dot and its tooltip), as the WPF app.
  if (!view.failed) {
    available = view.available || null;
    $('update-ready-dot').hidden = !available;
    $('btn-update').title = view.tooltip;
  }
  if ((downloading || unread) && !manual) return;
  if (view.banner) {
    showBanner(view.banner);
    // A banner from a new check offers Download again (an update that failed can be started once more).
    if (downloading) {
      setDownloading(false);
      stopProgress();
      $('update-progress').hidden = true;
    }
  }
}

/** Download update has started: the banner says so (its title and line, the tooltip with them) and its button
 * rests, so that a second installer cannot race the first, until a check by hand shows the banner again. */
function setDownloading(on) {
  downloading = on;
  const button = $('update-download');
  // A disabled button loses the keyboard to <body>: the update button next door takes it first.
  if (on && document.activeElement === button) $('update-channel').focus();
  button.disabled = on;
}

/** One check. manual: asked for by hand (it shows "checking" at once, and always says how it went). */
export function check(manual = false) {
  // An update that shows here goes on, and its banner is the answer (dismissed or not)
  if (manual && downloading && !ownWindow) {
    $('update-banner').hidden = false;
    return Promise.resolve();
  }
  if (manual) {
    unread = false;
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

// ---- The download's progress: the banner's liquid bar (docs/REDESIGN.md, section 9) ----
// The host reads the progress file of what downloads (update_progress): get-kafka.ps1 in a window of its own, or the
// exe's own updater (InstallerEngine rust), which has none, so there the banner also says why it stopped. The page asks
// only while an update runs and the window can be seen, and stops when it has ended (get-kafka.ps1's window may have
// been closed without a word: after 30 minutes in which nothing moved).

const PROGRESS_EVERY = 700;
const QUIET = 30 * 60 * 1000;
const CLOSES_APP = 60 * 1000;   // the installer closes this app within that; if not, it stopped
let progressTimer = 0;
let progressFrom = 0;    // when this download started: a file written before it is from an earlier one
let progressUntil = 0;
let lastPercent = -1;
let said = '';           // what the banner says of the exe's own update: 'yes' (click it), 'download' or 'installer'
let readyAt = 0;         // when the installer was started
const gb = (bytes) => (bytes / 1e9).toFixed(1);

function showProgress(p) {
  const box = $('update-progress');
  const bar = $('update-bar');
  box.hidden = false;
  const percent = Math.max(0, Math.min(100, Number(p.percent) || 0));
  bar.style.setProperty('--p', `${percent.toFixed(1)}%`);
  bar.setAttribute('aria-valuenow', String(Math.round(percent)));
  const parts = [p.label];
  if (p.bytes) parts.push(`${gb(p.bytes[0])} of ${gb(p.bytes[1])} GB`);
  if (!p.failed) parts.push(`${Math.round(percent)}%`);
  $('update-step').textContent = parts.join('  \u00b7  ');
  box.classList.toggle('is-failed', Boolean(p.failed));
  box.classList.toggle('is-done', Boolean(p.done || p.current));
  box.classList.toggle('is-closed', Boolean(p.closed));
}

/** An update runs: started just now, or before this page was made again (update_info). run: its window (or not), and
 * when it started. */
function follow(run) {
  ownWindow = !run || run.window !== false;
  unread = false;
  setDownloading(true);
  showBanner(ownWindow ? {
    // Still the ready banner (green, as in the WPF app), saying what happens now; a check by hand brings Download back
    // if the update did not go through.
    state: 'ready',
    title: 'Update starting',
    desc: 'The update runs in its own window, and closes this app when it installs.',
  } : {
    state: 'ready',
    title: 'Updating',
    desc: 'Click Yes when Windows asks to allow changes. The download shows here, then the installer opens and closes this app.',
  });
  progressFrom = ownWindow ? Date.now() - 2000 : run.since_ms;
  progressUntil = Date.now() + QUIET;
  lastPercent = -1;
  said = 'yes';
  readyAt = 0;
  showProgress({ percent: 0, label: 'Starting', bytes: null });
  pollProgress();
}

function stopProgress() {
  clearTimeout(progressTimer);
  progressTimer = 0;
  progressFrom = 0;
}

/** The update is not going on: Download is offered again. */
function endUpdate(title, desc) {
  unread = true;
  setDownloading(false);
  stopProgress();
  $('update-progress').hidden = true;
  showBanner({ state: 'failed', retry: true, title, desc });
}

/** The exe's own update stopped: why is only said here. */
function stopped(why) {
  endUpdate('Update stopped', sentence(why) || 'It did not say why. Press Download update to try again.');
}

/** The host's words as a sentence of the banner. */
function sentence(text) {
  const t = String(text || '').trim();
  return t && `${t[0].toUpperCase()}${t.slice(1)}${/[.!?]$/.test(t) ? '' : '.'}`;
}

/** What get-kafka.ps1's download has come to; true when there is nothing more to follow. */
function endedInItsWindow(p) {
  if (!(p.done || p.failed || p.closed || p.current)) return false;
  if (p.failed) $('update-step').textContent = 'The download stopped: its own window says why. Press the update button to try again.';
  else if (p.current) $('update-step').textContent = 'Already up to date: the newest kit is installed.';
  else if (p.closed && !p.done) $('update-step').textContent = 'The download window was closed. Press the update button to try again.';
  stopProgress();
  return true;
}

/** What the exe's own update has come to; true when there is nothing more to follow. */
function endedHere(p) {
  if (p.failed || (p.closed && !p.done)) {
    stopped(p.error);
    return true;
  }
  const now = p.done ? 'installer' : 'download';
  if (said !== now) {
    said = now;
    readyAt = Date.now();
    showBanner({
      state: 'ready',
      title: 'Updating',
      desc: p.done ? 'The installer opens in its own window and closes this app.'
        : 'Kafka keeps talking meanwhile. When the download is done, the installer opens and closes this app.',
    });
  }
  if (!p.done || Date.now() - readyAt < CLOSES_APP) return false;
  endUpdate('The installer did not finish', 'Its window says why. Press Download update to try again: nothing is downloaded twice.');
  return true;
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
    if (p.percent !== lastPercent) {
      lastPercent = p.percent;
      progressUntil = Date.now() + QUIET;
    }
    showProgress(p);
    if (ownWindow ? endedInItsWindow(p) : endedHere(p)) return;
  }
  if (ownWindow && Date.now() > progressUntil) {
    stopProgress();
    return;
  }
  progressTimer = setTimeout(pollProgress, PROGRESS_EVERY);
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
    setDownloading(true);   // at once, before the call: a double click does not start two
    try {
      follow(await call('download_update'));
    } catch (err) {
      endUpdate('Update did not start', sentence(errorText(err)));
    }
  });

  $('update-dismiss').addEventListener('click', () => {
    dismissed = available;
    unread = false;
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
    const info = await call('update_info');
    showChannel(info);
    if (info.updating && !downloading) follow(info.updating);
    else if (info.stopped) stopped(info.stopped);
  } catch (err) {
    console.warn('update_info', err);
  }
  if (awake) check(false);
}

// Previews only (tools/shot_app.js): a check on its own, as the 30-minute timer runs it.
if (!inApp) window.__kafkaUpdateCheck = check;
