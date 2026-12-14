// The update banner and the top bar's update button (C6): Start-UpdateCheck, Complete-UpdateCheck, the channel
// button and Download update of the WPF app. The host does the work and writes the words (check_updates reads
// GitHub off the UI thread; kafka_app_core::update says what the banner shows); this file decides when to check:
//   at start, then every 30 minutes, but only while the window can be seen (a check that fell due while it was
//   hidden runs when it is shown again);
//   by hand: the update button ('kafka:check-updates' from main.js), the tray menu's Check for updates
//   ('app://check-updates'), and a change of channel.
// Only a check by hand says "up to date" or "failed"; a check on its own shows only an update, and not one whose
// banner was dismissed.

import { call, errorText, listen } from './api.js';

const $ = (id) => document.getElementById(id);
const DOWNLOAD_REST_MS = 30 * 1000;

let channel = 'alpha';
let checking = null;     // the banner while a check by hand runs
let every = 30 * 60 * 1000;
let available = null;    // the tag of the update that is ready
let dismissed = null;    // the tag whose banner was closed
let running = null;      // the check under way (a promise)
let manualAgain = false; // a check by hand asked for while one on its own ran
let lastCheck = 0;
let timer = 0;
let awake = document.visibilityState === 'visible';

function showBanner(banner) {
  const el = $('update-banner');
  if (!banner) return;
  el.dataset.state = banner.state;
  $('update-title').textContent = banner.title;
  $('update-desc').textContent = banner.desc;
  $('update-desc').title = banner.desc;
  el.hidden = false;
}

function hideBanner() {
  $('update-banner').hidden = true;
}

function showChannel(info) {
  channel = info.channel;
  checking = info.checking;
  if (info.check_every_ms > 0) every = info.check_every_ms;
  $('update-channel').textContent = channel === 'stable' ? 'Stable' : 'Alpha';
  if (!available) $('btn-update').title = info.tooltip;
}

function apply(view) {
  // A check that could not read GitHub keeps what an earlier one found (the dot and its tooltip), as the WPF app.
  if (!view.failed) {
    available = view.available || null;
    $('update-ready-dot').hidden = !available;
    $('btn-update').title = view.tooltip;
  }
  if (view.banner) showBanner(view.banner);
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
    .then(apply)
    .catch((err) => {
      console.warn('check_updates', err);
      if (manual) showBanner({ state: 'failed', title: 'Update check failed', desc: errorText(err) });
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
  if (on) schedule();
  else clearTimeout(timer);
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
      showBanner({ state: 'failed', title: 'Channel not changed', desc: errorText(err) });
      return;
    }
    check(true);
  });

  $('update-download').addEventListener('click', async () => {
    const button = $('update-download');
    if (button.disabled) return;
    // The banner stays ready, as in the WPF app, so a failed update can be started again; the button rests at once
    // (before the call) and for a moment after, so that a double click does not start two.
    button.disabled = true;
    try {
      await call('download_update');
      $('update-desc').textContent = 'The update runs in its own window, and closes this app when it installs.';
      setTimeout(() => { button.disabled = false; }, DOWNLOAD_REST_MS);
    } catch (err) {
      button.disabled = false;
      showBanner({ state: 'failed', title: 'Update did not start', desc: errorText(err) });
    }
  });

  $('update-dismiss').addEventListener('click', () => {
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
