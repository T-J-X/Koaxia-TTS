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
// An update runs in one of two ways, and download_update says which: get-kafka.ps1 in a window of its own, or the
// exe's own updater (InstallerEngine rust), which has none, so there this card is the only place that says how it goes.

import { call, errorText, inApp, listen } from './api.js';

// What to do after a failed check or download start.
const NEXT = 'Check your internet connection, then press the update button (the down arrow) to try again.';

const $ = (id) => document.getElementById(id);

let channel = 'alpha';
let checking = null;     // the banner while a check by hand runs
let every = 30 * 60 * 1000;
let available = null;    // the tag of the update that is ready
let offer = null;        // what the host calls that offer: Later puts it away by this
let installed = '';      // what is installed, as it reads ("Alpha 0.13.4")
let dismissed = null;    // the offer whose banner was closed
let running = null;      // the check under way (a promise)
let manualAgain = false; // a check by hand asked for while one on its own ran
let lastCheck = 0;
let downloading = false; // an update runs: Download rests until it has ended
let ended = false;       // the card says how an update stopped: it stays until the player presses something
let hushed = false;      // the card was closed while a check by hand ran: its answer opens no card
let timer = 0;
let awake = document.visibilityState === 'visible';

let pendingWrite = 0;    // the frame that writes a just-shown banner's words
let progress = null;     // { words, percent, of } while a download runs: the pill shows them; `of` is what they come from

// What a page made again must still know (the host lets the page go after five minutes in the tray): the update whose
// card was put away, for the rest of the day, and when an update in a window of its own was started.
const NOTES = 'koaxia-update';
const LATER_MS = 20 * 60 * 60 * 1000;
function notes() {
  try {
    return JSON.parse(localStorage.getItem(NOTES)) || {};
  } catch {
    return {};
  }
}
function note(change) {
  try {
    localStorage.setItem(NOTES, JSON.stringify({ ...notes(), ...change }));
  } catch { /* no storage: only this page knows */ }
}
function putAway(what) {
  dismissed = what;
  note({ later: what, laterAt: Date.now() });
}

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

/** The version a kit's tag names: "0.13.5" of "kit-v0.13.5", "Beta 0.1.0" of "kit-v0.100.0" (docs/VERSIONING.md). */
const versionOf = (tag) => String(tag || '').replace(/^kit-v/i, '').replace(/^Alpha\s+/i, '')
  .replace(/^0\.([1-9]\d*)00\.(\d+)/, 'Beta 0.$1.$2');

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

/** The badge on the card: the version it is about, the number alone. */
function showVersion() {
  $('update-version').textContent = versionOf(available || installed).replace(/^Beta\s+/, '');
}

const cardShown = () => !$('update-banner').hidden && !closing;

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
    showVersion();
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

/** What a check found. While an update runs, a check on its own must not offer Download again (a second press would
 * start a second installer), nor take away the card that says why one stopped. */
function apply(view, manual) {
  // A check that could not read GitHub keeps what an earlier one found (the dot and its tooltip), as the WPF app.
  if (!view.failed) {
    available = view.available || null;
    offer = view.offer || null;
    installed = view.installed || installed;
    $('update-ready-dot').hidden = !available;
    showControl();
    showVersion();
    $('btn-update').title = view.tooltip;
  }
  if ((downloading || ended) && !manual) {
    // An update that is followed again may have shown its card before GitHub named its version.
    if (progress) showProgress(progress.of);
    return;
  }
  if (view.banner && !hushed) {
    ended = false;
    // A banner from a new check offers Download again (an update that failed can be started once more).
    showBanner(view.banner, () => { if (downloading) resetDownload(); });
  }
}

/** Whether an update runs. Its button rests meanwhile, so that a second installer cannot race the first. */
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
  // An update on its way goes on, and its card is the answer. (One whose window was closed without a word does not
  // move any more: after a while a check by hand offers it again. Checking and unpacking say nothing for minutes, and the
  // window may be waiting for the game to close, so past the download that while is much longer.)
  if (manual && progressFrom && (!ownWindow || Date.now() - movedAt < (stage > 2 ? QUIET_MS : STALE_MS))) {
    openCard();
    return Promise.resolve();
  }
  if (manual) {
    putAway(null);
    if (checking) showBanner(checking);
  }
  if (running) {
    // Its answer was asked for without "by hand": ask again when it is in (the host reuses that answer).
    if (manual) {
      manualAgain = true;
      hushed = false;
    }
    return running;
  }
  lastCheck = Date.now();
  hushed = false;
  running = call('check_updates', { manual, dismissed })
    .then((view) => apply(view, manual))
    .catch((err) => {
      console.warn('check_updates', err);
      if (manual && !hushed) showBanner({ state: 'failed', title: 'Update check failed', desc: `${errorText(err)} ${NEXT}` });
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
    if (progressFrom) {
      movedAt = Date.now();   // (what it did meanwhile was not seen)
      pollProgress();
    }
  } else {
    clearTimeout(timer);
    clearTimeout(progressTimer);
  }
}

// ---- A running update: the card's liquid bar and the top bar's pill (docs/REDESIGN.md, section 9) ----
// The host reads the progress file of what downloads (update_progress). The page asks only while an update runs and
// the window can be seen. Once the kit is ready its installer runs, which closes this app: if the app is still here
// and the host says it was declined or stopped, or nothing moves any more, the card says why and offers it again.

const PROGRESS_EVERY = 700;
const INSTALL_EVERY = 2000;
const QUIET_MS = 30 * 60 * 1000;   // nothing has moved for this long: its window was closed without a word
const STALE_MS = 90 * 1000;        // no bytes have come for this long: a check by hand may offer it again
const WAITS_MS = 4 * 60 * 1000;    // past the download, nothing for this long: its window may be waiting for the player
const CLOSES_APP_MS = 60 * 1000;   // the exe's own installer closes this app within that
const MEANWHILE = 'Keep playing while it downloads. It installs once World of Warcraft is closed.';
let ownWindow = true;    // it runs in a window of its own (get-kafka.ps1), which also says how it goes
let progressTimer = 0;
let progressFrom = 0;    // when it started, 0 while none runs: what was written before that is about an earlier one
let progressSeen = '';   // the last answer, to tell whether anything moves
let movedAt = 0;         // when it last did
let stage = 0;           // how far it is (1 connecting, 2 downloading; then it checks and unpacks, silent for minutes)
let endedMs = 0;         // the stamp of the answer that ended the last one: only a newer one is about the next
let installingAt = 0;    // when the kit was ready: its installer has the next word

/** "1.4 of 3.3 GB", or "7.2 of 19.4 MB" for an update of the app alone. */
function amount([done, total]) {
  const [unit, name] = total < 1e9 ? [1e6, 'MB'] : [1e9, 'GB'];
  return `${(done / unit).toFixed(1)} of ${(total / unit).toFixed(1)} ${name}`;
}

/** The update has ended without installing (one that is ready stays so when its download window closes behind it). */
const isOver = (p) => Boolean(p.failed || p.current || (p.closed && !p.done));

/** The host's words as a sentence. */
function sentence(text) {
  const t = String(text || '').trim();
  return t && `${t[0].toUpperCase()}${t.slice(1)}${/[.!?]$/.test(t) ? '' : '.'}`;
}

/** New words on the card, when they are new (it is a live region). Shown, the card slides to its new height; put away,
 *  it has them when it opens again. */
function say(title, desc) {
  if (pendingWrite || ($('update-title').textContent === title && $('update-desc').textContent === desc)) return;
  const write = () => {
    $('update-title').textContent = title;
    $('update-desc').textContent = desc;
    $('update-desc').title = desc;
  };
  if (cardShown()) slide(write);
  else write();
}

/** The card again, as it is (it was put away with Later while the update ran). */
function openCard() {
  if (!cardShown()) slide(() => { $('update-banner').hidden = false; });
}

function showProgress(p) {
  const box = $('update-progress');
  const bar = $('update-bar');
  const percent = Math.max(0, Math.min(100, Number(p.percent) || 0));
  const whole = `${Math.round(percent)}%`;
  // The kit is ready but the game still runs: the update waits for it to close.
  const waits = /World of Warcraft/.test(p.label);
  box.hidden = false;
  $('update-banner').classList.add('is-downloading');
  bar.style.setProperty('--p', `${percent.toFixed(1)}%`);
  bar.setAttribute('aria-valuenow', String(Math.round(percent)));
  const step = $('update-step');
  if (waits) step.textContent = '';
  else {
    const numbers = document.createElement('span');
    numbers.textContent = p.bytes ? `${amount(p.bytes)} \u00b7 ${whole}` : whole;
    step.replaceChildren(`${p.label} \u00b7 `, numbers);
  }
  // A screen reader hears each stage once, not every percent (those are the bar's and the pill's).
  const now = p.stage === 2 || waits ? '' : p.label;
  if ($('update-stage').textContent !== now) $('update-stage').textContent = now;
  if (ownWindow && p.stage > 2 && !p.done && Date.now() - movedAt > WAITS_MS) {
    say('Look at the download window', 'It may be waiting for World of Warcraft: close the game, and it goes on by itself.');
  } else if (waits) say('Close World of Warcraft to install', 'The update is ready. It installs by itself once the game is closed.');
  else if (p.done) say('Update downloaded', `Its installer opens now.${ownWindow ? ' Click Yes when Windows asks.' : ''} This app closes while it installs.`);
  else if (p.stage >= 1) say(p.stage >= 2 ? `Downloading ${versionOf(available)}`.trim() : 'Update starting', `${p.label === 'Full kit' ? 'This version needs the full kit. ' : ''}${MEANWHILE}`);
  box.classList.toggle('is-done', Boolean(p.done));
  progress = { words: waits ? 'Ready: close WoW' : p.done ? p.label : `${p.label} ${whole}`, percent, of: p };
  showControl();
}

/** An update runs: started just now, or before this page was made again. `run` is the host's {window, since_ms}; a host
 *  that says nothing runs get-kafka.ps1. `quiet`: its card was put away, so only the pill says it. */
function follow(run, quiet = false) {
  ownWindow = !run || run.window !== false;
  ended = false;
  setDownloading(true);
  const since = (run && run.since_ms) || Date.now();
  progressFrom = ownWindow ? since - 2000 : since;   // (a file's time may be a little coarser than the clock)
  note({ started: ownWindow ? since : 0 });
  movedAt = Date.now();
  progressSeen = '';
  stage = 0;
  installingAt = 0;
  if (quiet) showProgress({ percent: 0, label: 'Starting', bytes: null });
  else showBanner({ state: 'ready', title: 'Update starting', desc: ownWindow ? MEANWHILE : `Click Yes when Windows asks. ${MEANWHILE}` },
    () => showProgress({ percent: 0, label: 'Starting', bytes: null }));
  pollProgress();
}

/** Goes on with an update that ran before this page was made again: the host names one it runs itself; for
 *  get-kafka.ps1 this page's own note says when it was started, and its progress file whether it is still at it. */
async function pickUp(run) {
  const quiet = Boolean(dismissed);
  if (run) {
    follow(run, quiet);
    return;
  }
  const { started } = notes();
  if (!started) return;
  let p = null;
  try {
    p = await call('update_progress');
  } catch (err) {
    console.warn('update_progress', err);
  }
  if (downloading) return;
  if (p && p.updated_ms >= started - 2000 && !p.done && !isOver(p)) follow({ window: true, since_ms: started }, quiet);
  else note({ started: 0 });
}

function stopProgress() {
  clearTimeout(progressTimer);
  note({ started: 0 });
  progressTimer = 0;
  progressFrom = 0;
  installingAt = 0;
  progress = null;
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
  if (p && p.updated_ms >= progressFrom && p.updated_ms > endedMs) {
    const seen = JSON.stringify([p.stage, p.percent, p.bytes, p.updated_ms]);
    if (seen !== progressSeen) movedAt = Date.now();
    progressSeen = seen;
    stage = Number(p.stage) || 0;
    if (isOver(p)) {
      endUpdate(p);
      return;
    }
    if (!installingAt) showProgress(p);
    if (p.done && !installingAt) installingAt = Date.now();
  }
  const waited = installingAt && !ownWindow ? Date.now() - installingAt > CLOSES_APP_MS : false;
  // Silence is an end only for get-kafka.ps1's window, and not past the download, where it may simply be waiting. Of the
  // exe's own updater the host says when it has ended; until then it may be waiting for the game for hours.
  if (waited || (ownWindow && Date.now() - movedAt > QUIET_MS && !(stage > 2 && !installingAt))) {
    endUpdate({ failed: true });
    return;
  }
  progressTimer = setTimeout(pollProgress, installingAt ? INSTALL_EVERY : PROGRESS_EVERY);
}

/** An update ended without installing: the card says why, stays until the player presses something, and offers it again
 *  (the first try is over, so a second cannot race it). One that failed opens a card the player had put away: they
 *  asked for the update. `title`: when it did not even start. */
function endUpdate(p, title = '') {
  const late = Boolean(installingAt);
  const stopped = !p.current;
  if (p.updated_ms) endedMs = p.updated_ms;
  if (p.current) {   // (the newest is installed: nothing is ready any more)
    available = null;
    $('update-ready-dot').hidden = true;
  }
  if (!cardShown() && !p.failed) {   // (closed by the player, or nothing to install)
    resetDownload();
    return;
  }
  const kept = 'What it has is kept for the next try.';
  const why = sentence(p.error);
  let banner = { state: 'current', title: 'Already up to date', desc: 'The newest Koaxia TTS is installed.' };
  if (stopped && late) banner = { state: 'ready', title: 'Update not installed', desc: why || 'The installer was closed or stopped before it changed anything.' };
  else if (stopped && p.failed) banner = { state: 'ready', title: title || 'Update stopped', desc: why || `${ownWindow ? 'The download window says why.' : 'It did not say why.'} ${kept}` };
  else if (stopped) banner = { state: 'ready', title: 'Update stopped', desc: `The download window was closed before it finished. ${kept}` };
  ended = stopped;
  showBanner({ ...banner, again: stopped }, resetDownload);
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
      showBanner({ state: 'failed', title: 'Channel not changed', desc: `Windows did not save it: ${errorText(err)}. Press the channel to try again.` });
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
      endUpdate({ failed: true, error: errorText(err) }, 'Update did not start');
    }
  });

  $('update-dismiss').addEventListener('click', () => {
    ended = false;
    hushed = Boolean(running);
    // (the card of an update that runs is only that update's: an install that it leaves half done is a new offer)
    putAway(downloading ? available : offer);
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
    const { later, laterAt } = notes();
    if (later && Date.now() - laterAt < LATER_MS) dismissed = later;
    const info = await call('update_info');
    showChannel(info);
    if (!downloading) await pickUp(info.updating);
    if (!downloading && info.stopped) endUpdate({ failed: true, error: info.stopped });   // while no page was there to say it
  } catch (err) {
    console.warn('update_info', err);
  }
  if (awake) check(false);
}

// Previews only (tools/shot_app.js): a check on its own, as the 30-minute timer runs it.
if (!inApp) window.__kafkaUpdateCheck = check;
