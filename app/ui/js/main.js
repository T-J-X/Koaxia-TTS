// The frame: tabs (click, arrow keys, Ctrl+1..4), F5, the window buttons, the live status (the health command
// every 3.5 s, as the WPF app polls) with the footer's bridge summary, the name field (PlayerName), Guide and
// Restart, the equaliser and the portrait's glow while she speaks, and pausing what moves while the window
// cannot be seen. Each tab module builds its own panel; this file switches between them and passes on:
//   'kafka:status'  { status, health }   every poll
//   'kafka:name'    { name }             the player's name (at start and when it is saved)
//   'kafka:refresh'                       F5 or the refresh button: tabs re-read what they show
//   'kafka:check-updates'                 the update button (js/update.js answers it)
// and listens to 'kafka:voice' { speaking, level } from the Voice tab. A frame button's outcome (the name
// saved, Guide, Restart) goes to the open tab's notice() when it has one (the Voice tab's feedback line), or
// to a toast over the footer.

import { call, errorText, inApp, listen, windowAction } from './api.js';
import * as hero from './hero.js';
import * as lens from './lens.js';
import * as sysstats from './sysstats.js';
import * as updates from './update.js';
import * as voice from './tabs/voice.js';
import * as wow from './tabs/wow.js';
import * as health from './tabs/health.js';
import * as models from './tabs/models.js';

const POLL_MS = 3500;
// The fields whose own right-click menu (Cut, Copy, Paste) stays.
const TEXT_FIELDS = 'textarea, input[type="text"], input[type="search"], input:not([type])';
const DOT = '·';

// Tab order is the tab bar's; the caption and hero scene follow the WPF app (the caption in sentence case, shown in capitals by .k-label like every top-bar label; headings in sentence case).
const TABS = [
  { module: voice, caption: 'Voice', scene: 'studio' },
  { module: wow, caption: 'WoW setup', scene: 'studio_wow' },
  { module: health, caption: 'Bridge & health', scene: 'studio_health' },
  { module: models, caption: 'Voice model swapper', scene: 'studio_models' },
];

const $ = (id) => document.getElementById(id);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
let current = -1;
let lastStatus = null;
let pollTimer = 0;
let awake = true;
let serverBusy = false;   // between app://server begin and done
let serverOps = 0;        // app://server begins not yet done (the button and the tray can each start one)
let serverClick = false;  // our restart_server call has not answered yet
let playerName = '';
let kitVersion = '';
let savedTimer = 0;
let saving = Promise.resolve();

const fire = (name, detail) => window.dispatchEvent(new CustomEvent(name, { detail }));

let toastTimer = 0;
function notify(text, tone = 'muted') {
  const tab = TABS[current] && TABS[current].module;
  if (tab && typeof tab.notice === 'function') {
    tab.notice(text, tone);
    return;
  }
  const el = $('frame-toast');
  el.textContent = text;
  el.className = `toast k-meta tone-${tone} is-on`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.remove('is-on'), 4500);
}

function tabIndex(id) {
  return TABS.findIndex((t) => t.module.id === id);
}

// via: 'start', 'click' and 'shortcut' hand the keyboard to the tab (the Voice tab's composer, as the WPF app
// does); 'keys' (arrows in the tab bar) keep it on the tab bar, as the ARIA tabs pattern does.
function selectTab(index, via = 'start') {
  if (index < 0 || index >= TABS.length) return;
  const tab = TABS[index];
  if (index !== current) {
    const previous = current;
    current = index;
    TABS.forEach((t, i) => {
      const on = i === index;
      const button = $(`tab-${t.module.id}`);
      button.setAttribute('aria-selected', String(on));
      button.tabIndex = on ? 0 : -1;
      $(`panel-${t.module.id}`).hidden = !on;
    });
    document.body.dataset.tab = tab.module.id;
    showCaption();
    if (previous >= 0) {
      TABS[previous].module.hide();
      enter($(`panel-${tab.module.id}`));
    }
    hero.setScene(tab.scene);
  }
  tab.module.show({ focus: via !== 'keys' });
  const button = $(`tab-${tab.module.id}`);
  const panel = $(`panel-${tab.module.id}`);
  // The keyboard never stays in a panel that just closed: the tab takes it when the panel did not.
  if (via === 'keys' || (via !== 'start' && !panel.contains(document.activeElement))) button.focus();
}

/** Start-ViewEntrance: the opened tab fades in and rises 7px. */
function enter(panel) {
  if (reducedMotion.matches) return;
  panel.classList.remove('is-entering');
  void panel.offsetWidth;
  panel.classList.add('is-entering');
  panel.addEventListener('animationend', () => panel.classList.remove('is-entering'), { once: true });
}

function showCaption() {
  const { caption } = TABS[current];
  $('studio-caption').textContent = kitVersion ? `${caption}  ${DOT}  ${kitVersion}` : caption;
  // The version shows as the logo's holographic badge and in Settings (docs/REDESIGN.md, section 11).
  const version = kitVersion.replace(/^Alpha\s+/i, '');
  $('logo-version').textContent = version;
  $('logo-version').hidden = !version;
  $('settings-version').textContent = kitVersion ? `${DOT} ${kitVersion}` : '';
}

// ---- Settings: a glass popover from the rail's foot (the name, hero art, links) ----

function wireSettings() {
  const button = $('btn-settings');
  const pop = $('settings');
  const open = (on, focus = true) => {
    pop.hidden = !on;
    button.setAttribute('aria-expanded', String(on));
    button.classList.toggle('is-open', on);
    if (on && focus) $('player-name').focus();
    else if (!on && focus && pop.contains(document.activeElement)) button.focus();
  };
  button.addEventListener('click', () => open(pop.hidden));
  pop.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.stopPropagation();
      open(false);
    }
  });
  document.addEventListener('pointerdown', (e) => {
    if (!pop.hidden && !pop.contains(e.target) && !button.contains(e.target)) open(false, false);
  });
  $('settings-health').addEventListener('click', () => {
    open(false, false);
    selectTab(tabIndex('health'), 'click');
  });
}

/** Marks each scrollable panel that has more below (.has-more fades its foot), on scroll and on resize. */
function wirePanelCues() {
  const panels = TABS.map((t) => $(`panel-${t.module.id}`));
  const cue = (panel) => panel.classList.toggle('has-more', panel.scrollHeight - panel.scrollTop - panel.clientHeight > 2);
  const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(() => panels.forEach(cue)) : null;
  for (const panel of panels) {
    panel.addEventListener('scroll', () => cue(panel), { passive: true });
    if (observer) {
      observer.observe(panel);
      for (const child of panel.children) observer.observe(child);
    }
    new MutationObserver(() => {
      cue(panel);
      if (observer) for (const child of panel.children) observer.observe(child);
    }).observe(panel, { childList: true, subtree: true });
  }
}

function wireTabs() {
  const bar = $('tabbar');
  bar.addEventListener('click', (e) => {
    const button = e.target.closest('[role="tab"]');
    if (button) selectTab(tabIndex(button.dataset.tab), 'click');
  });
  // Arrow keys, Home and End move along the tab bar (the ARIA tabs pattern, selection follows focus).
  bar.addEventListener('keydown', (e) => {
    const last = TABS.length - 1;
    // The rail is vertical (Up and Down); Left and Right still work as they did on the old tab bar.
    const to = { ArrowDown: current + 1, ArrowUp: current - 1, ArrowRight: current + 1, ArrowLeft: current - 1, Home: 0, End: last }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    selectTab(to < 0 ? last : to > last ? 0 : to, 'keys');
  });
  document.addEventListener('keydown', (e) => {
    // By the key's place, not its letter: AZERTY's 1 is the & key (WPF's Key.D1 is the same physical key).
    const digit = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
    if (e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && digit && Number(digit[1]) <= TABS.length) {
      e.preventDefault();
      selectTab(Number(digit[1]) - 1, 'shortcut');
    } else if (e.key === 'F5') {
      e.preventDefault();
      refreshAll();
    }
  });
}

function wireWindow() {
  // An app, not a browser: no Back, Reload, Save as or Print menu (the host turns off Ctrl+R, Ctrl+P and the
  // other browser keys); a text field keeps its Cut, Copy and Paste (not a checkbox: its menu is the page's).
  document.addEventListener('contextmenu', (e) => {
    if (!(e.target instanceof Element && e.target.closest(TEXT_FIELDS))) e.preventDefault();
  });
  $('btn-minimize').addEventListener('click', () => windowAction('minimize'));
  // Close hides to the tray (the host keeps running); a line being spoken stops, as in the WPF app.
  $('btn-close').addEventListener('click', async () => {
    call('stop_speaking').catch(() => {});
    try {
      await call('hide_to_tray');
    } catch (err) {
      console.warn('hide_to_tray', err);
      windowAction('close');
    }
  });
  $('btn-refresh').addEventListener('click', refreshAll);
  $('btn-update').addEventListener('click', () => fire('kafka:check-updates'));
  // A link never moves the window off the app: it opens in the browser.
  document.addEventListener('click', (e) => {
    const link = e.target.closest('a[href]');
    if (!link || !/^https?:/i.test(link.href)) return;
    e.preventDefault();
    call('open_link', { url: link.href }).catch((err) => console.warn('open_link', err));
  });
  // Nothing that moves only for show runs while nobody can see it, and the page stops polling: the page's
  // visibility, or the host saying the window was hidden to the tray or minimised.
  document.addEventListener('visibilitychange', () => wake(document.visibilityState === 'visible'));
  listen('app://server', onServerEvent);
  // The host knows whether the window is shown; WebView2 fires no visibilitychange when the host shows it,
  // and the page may start before the window is shown (--minimized, then the tray) or after an
  // app://visibility it could not hear yet. So: listen first, then ask, and go by the answer either way.
  return listen('app://visibility', (v) => wake(v === 'shown'))
    .then(() => call('app_visibility'))
    .then((v) => wake(v === 'shown'))
    .catch((err) => console.warn('app_visibility', err));
}

function wake(on) {
  if (on === awake) return;
  awake = on;
  document.body.classList.toggle('is-asleep', !on);
  if (on) {
    hero.resume();
    schedulePoll(0);
    startPulses();
  } else {
    hero.pause();
    clearTimeout(pollTimer);
    stopPulses();
  }
}

// ---- Pulses: the kit's sheen (0.9 s every 14 s) and the logo's glitch (0.26 s every 3.77 s) ----
// Each is a one-shot CSS animation a timer starts, so nothing runs between them, nor while the window cannot
// be seen, nor with reduced motion.
const PULSES = [
  { selector: '.sheen', every: 14000, first: 1200 },
  { selector: '.tjx-logo', every: 3770, first: 3300 },
];

function startPulses() {
  stopPulses();
  if (reducedMotion.matches) return;
  for (const pulse of PULSES) {
    const el = document.querySelector(pulse.selector);
    const run = () => {
      el.classList.remove('is-pulsing');
      void el.offsetWidth;
      el.classList.add('is-pulsing');
      pulse.timer = setTimeout(run, pulse.every);
    };
    pulse.timer = setTimeout(run, pulse.first);
  }
}

function stopPulses() {
  for (const pulse of PULSES) {
    clearTimeout(pulse.timer);
    document.querySelector(pulse.selector).classList.remove('is-pulsing');
  }
}

// ---- Status ----

// Writes only what changed: the status line is a live region, and a screen reader would read it again on
// every poll otherwise.
function setText(id, text) {
  const el = $(id);
  if (el.textContent !== text) el.textContent = text;
  if (id === 'state-line' && el.title !== text) el.title = text;
}

function setState(colour) {
  if (document.body.dataset.state !== colour) {
    document.body.dataset.state = colour;
    hero.setState(colour);
  }
}

function applyStatus(answer) {
  const { status } = answer;
  lastStatus = status;
  if (!serverBusy) document.body.classList.remove('is-starting-server');
  // While the host starts the server (app://server, begin to done) the state line says so; the next answer
  // after it takes over.
  if (serverBusy) {
    setState(status.colour);
    setText('stats-line', status.stats_line);
    fire('kafka:status', answer);
    return;
  }
  setState(status.colour);
  setText('state-line', status.state_line);
  setText('stats-line', status.stats_line);
  const server = $('btn-server');
  setText('btn-server', status.server_button);
  server.classList.toggle('is-start', !status.online);
  fire('kafka:status', answer);
}

/** Reads /health once (through the health command) with the footer's bridge summary, and shows them. */
export async function refresh() {
  const [answer, bridge] = await Promise.allSettled([call('health', { who: playerName }), call('bridge_summary')]);
  if (answer.status === 'fulfilled') applyStatus(answer.value);
  else console.error('health', answer.reason);
  if (bridge.status === 'fulfilled') {
    setText('meta-wow', bridge.value.wow);
    setText('meta-last', bridge.value.last);
  }
}

function refreshAll() {
  fire('kafka:refresh');
  return refresh();
}

function schedulePoll(delay = POLL_MS) {
  clearTimeout(pollTimer);
  pollTimer = setTimeout(async () => {
    await refresh();
    if (awake) schedulePoll();
  }, delay);
}

// ---- Name, Guide, Restart ----

/** Saves the name in the box when it changed (Enter, leaving the box, Play greeting). */
function savePlayerName() {
  saving = saving.then(async () => {
    const box = $('player-name');
    if (box.value === playerName) return;
    try {
      const { name } = await call('set_player_name', { name: box.value });
      box.value = name;
      if (name === playerName) return;
      playerName = name;
      fire('kafka:name', { name });
      notify(name ? `Greeting name saved as '${name}'` : 'Greeting name cleared', 'ok');
      const badge = $('name-saved');
      badge.classList.add('is-on');
      clearTimeout(savedTimer);
      savedTimer = setTimeout(() => badge.classList.remove('is-on'), 2000);
      await refresh();
    } catch (err) {
      notify(`The name was not saved: ${errorText(err)}`, 'bad');
    }
  });
  return saving;
}

function wireUtilities() {
  const box = $('player-name');
  box.addEventListener('keydown', async (e) => {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    await savePlayerName();
    TABS[current].module.show({ focus: true });
  });
  box.addEventListener('blur', savePlayerName);

  $('btn-guide').addEventListener('click', () => {
    call('open_guide').catch((err) => notify(errorText(err), 'warn'));
  });

  // Start or Restart (here or in the tray menu): the host sends app://server, which onServerEvent shows. The
  // button stays off from the click until the host is done, so a second click can't restart the server the
  // first one is starting.
  $('btn-server').addEventListener('click', async () => {
    if (serverClick || serverOps > 0) return;
    const action = lastStatus && lastStatus.online ? 'Restart' : 'Start';
    serverClick = true;
    syncServerButton();
    try {
      await call('restart_server');
    } catch (err) {
      // The host may have ended without its done event: nothing is starting the server any more.
      serverOps = 0;
      endServerBusy();
      notify(`The TTS server did not ${action.toLowerCase()}: ${errorText(err)}`, 'bad');
    } finally {
      serverClick = false;
      syncServerButton();
    }
  });
}

/** Off while a Start or Restart runs (ours or the tray's). A button that had the focus gets it back after, if
 *  nothing else took it meanwhile (a disabled button drops it to the page). */
let serverRefocus = false;
function syncServerButton() {
  const button = $('btn-server');
  const off = serverClick || serverOps > 0;
  if (off === button.disabled) return;
  if (off) {
    serverRefocus = document.activeElement === button;
    button.disabled = true;
    return;
  }
  button.disabled = false;
  const now = document.activeElement;
  if (serverRefocus && (!now || now === document.body)) button.focus();
  serverRefocus = false;
}

function endServerBusy() {
  serverBusy = false;
  document.body.classList.remove('is-starting-server');
  if (lastStatus) setText('state-line', lastStatus.state_line);
}

/** app://server: Start or Restart began ("Restarting TTS server..." in the state's words and dot only, as the
 *  WPF Restart button did; the rings and the stage keep the last state) or ended (`how` empty: nothing could
 *  start it), from the Restart button or the tray menu. Begins and dones are counted, so the words stay until
 *  the last one is done. */
function onServerEvent({ action, phase, how }) {
  if (phase === 'begin') {
    serverOps += 1;
    serverBusy = true;
    syncServerButton();
    document.body.classList.add('is-starting-server');
    setText('state-line', `${action}ing TTS server...`);
    return;
  }
  serverOps = Math.max(0, serverOps - 1);
  syncServerButton();
  if (how === '') {
    notify(`Nothing could ${action.toLowerCase()} the TTS server: neither its start command nor its scheduled task is there. Kafka Doctor (Health tab) can find out why.`, 'bad');
  }
  if (serverOps > 0) return;
  serverBusy = false;
  schedulePoll(1500);
}

// ---- Her voice: the equaliser, the portrait's glow and the hero ----

const REST_BARS = [6, 11, 8, 15, 10, 16, 11, 14, 8, 11, 6];   // the bars' heights in the XAML, for still motion

function wireVoiceMeter() {
  const bars = [...document.querySelectorAll('#eq span')];
  const glow = document.querySelector('.spin-glow');
  window.addEventListener('kafka:voice', (e) => {
    const { speaking, level } = e.detail;
    document.body.classList.toggle('is-speaking', speaking);
    if (!speaking) {
      for (const bar of bars) bar.style.transform = '';
      glow.style.opacity = '';
      hero.setVoice(0);
      return;
    }
    if (!awake) return;
    hero.setVoice(level);
    glow.style.opacity = String(0.8 + 0.2 * level);
    bars.forEach((bar, i) => {
      const height = reducedMotion.matches ? REST_BARS[i] : 3 + (3 + 15 * level) * (0.5 + 0.5 * Math.random());
      bar.style.transform = `scaleY(${(Math.min(18, height) / 18).toFixed(3)})`;
    });
  });
}

// ---- Tooltips: the kit's glass (a hint never pops up as a pale system box) ----

const TIP_DELAY_MS = 500;

function wireTooltips() {
  const tip = document.createElement('div');
  tip.className = 'tip';
  tip.setAttribute('role', 'tooltip');
  tip.hidden = true;
  $('window').append(tip);
  let owner = null;
  let timer = 0;
  const hide = () => {
    clearTimeout(timer);
    owner = null;
    tip.hidden = true;
  };
  const show = (target, delay) => {
    const el = target.closest('[title], [data-tip]');
    if (el === owner) return;
    hide();
    if (!el) return;
    // The title moves to data-tip so the system tooltip does not show as well (a newer title wins); it stays
    // the control's description for a screen reader.
    if (el.hasAttribute('title')) {
      el.dataset.tip = el.getAttribute('title');
      el.removeAttribute('title');
      if (!el.hasAttribute('aria-describedby')) el.setAttribute('aria-description', el.dataset.tip);
    }
    if (!el.dataset.tip) return;
    owner = el;
    timer = setTimeout(() => {
      if (owner !== el || !el.isConnected) return;
      tip.textContent = el.dataset.tip;
      tip.hidden = false;
      const box = el.getBoundingClientRect();
      const room = $('window').getBoundingClientRect();
      const w = tip.offsetWidth;
      const h = tip.offsetHeight;
      // In the shell's own coordinates (it sits in the window's transparent margin).
      const x = box.left - room.left;
      const y = box.top - room.top;
      const left = Math.min(Math.max(8, x + box.width / 2 - w / 2), room.width - w - 8);
      const below = y + box.height + 8 + h <= room.height - 8;
      tip.style.left = `${left}px`;
      tip.style.top = `${below ? y + box.height + 8 : y - h - 8}px`;
    }, delay);
  };
  // The pointer may move onto the hint without closing it (it can be read and hovered).
  document.addEventListener('pointerover', (e) => { if (!tip.contains(e.target)) show(e.target, TIP_DELAY_MS); });
  // Keyboard focus shows a control's hint too.
  document.addEventListener('focusin', (e) => {
    if (e.target.matches && e.target.matches(':focus-visible')) show(e.target, TIP_DELAY_MS);
    else hide();
  });
  window.addEventListener('pointerdown', hide, true);
  window.addEventListener('wheel', hide, true);
  window.addEventListener('keydown', (e) => { if (e.key !== 'Shift' && e.key !== 'Tab') hide(); }, true);
  document.addEventListener('pointerleave', hide);
}

// ---- Start ----

async function boot() {
  hero.init($('stage'));
  sysstats.init();
  wireTabs();
  wireSettings();
  lens.start();
  const visibility = wireWindow();
  wireUtilities();
  wireVoiceMeter();
  wireTooltips();
  reducedMotion.addEventListener('change', () => (awake ? startPulses() : stopPulses()));
  // The update banner listens for the tray's Check for updates before ui_ready: the host keeps one asked for while
  // the window was being made and sends it then (C2, PR #40).
  const updatesHeard = updates.init().catch((err) => console.error('updates', err));

  const voiceInfo = call('voice_info').catch((err) => {
    console.warn('voice_info', err);
    return { player_name: '', voice_name: '', token_key: '' };
  });
  const frameApi = { call, refresh, savePlayerName, voiceInfo, notify };
  for (const tab of TABS) tab.module.mount($(`panel-${tab.module.id}`), frameApi);
  wirePanelCues();

  const wanted = tabIndex(new URLSearchParams(location.search).get('tab') || 'voice');
  selectTab(wanted < 0 ? 0 : wanted);
  // In a preview the page's own visibility decides; in the app the host's answer does (wireWindow).
  if (!inApp && document.visibilityState !== 'visible') wake(false);
  else startPulses();
  if (inApp) await visibility;

  const info = await voiceInfo;
  playerName = info.player_name || '';
  $('player-name').value = playerName;
  fire('kafka:name', { name: playerName });

  call('app_info').then((app) => {
    kitVersion = app.kit_version || '';
    showCaption();
  }).catch((err) => console.warn('app_info', err));

  await Promise.all([refresh(), document.fonts.ready, hero.setScene(TABS[current].scene)]);
  if (awake) schedulePoll();

  document.body.classList.add('is-ready');
  await updatesHeard;
  await call('ui_ready', {
    report: {
      tabs: TABS.map((t) => t.module.id),
      panels: document.querySelectorAll('.panel[role="tabpanel"]').length,
      open_tab: TABS[current].module.id,
      state: lastStatus ? lastStatus.state : null,
      fonts: document.fonts.check('600 34px "Sora"') && document.fonts.check('14px "Geist"') && document.fonts.check('12.5px "Geist Mono"'),
      hero: Boolean(document.querySelector('.stage-art.is-on')),
    },
  });
}

boot().catch((err) => {
  console.error('boot', err);
  // The host keeps the tray's Check for updates until ui_ready: a page that failed part way still says it is up
  // (with the error, which a smoke test reports as a failure) so nothing waits for it for good.
  call('ui_ready', { report: { error: String((err && err.message) || err) } }).catch(() => {});
});
