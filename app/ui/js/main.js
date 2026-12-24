// The frame: tabs (click, arrow keys, Ctrl+1..4), F5, the window buttons, the live status (the health command
// every 3.5 s, as the WPF app polls) with the footer's bridge summary, the rail's popovers (Settings with the
// PlayerName field, the voice picker), Guide and Restart, passing her voice to the hero, and pausing what moves
// while the window cannot be seen. Each tab module builds its own panel; this file switches between them and
// passes on:
//   'kafka:status'  { status, health }   every poll
//   'kafka:name'    { name }             the player's name (at start and when it is saved)
//   'kafka:refresh'                       F5 or the refresh button: tabs re-read what they show
//   'kafka:check-updates'                 the update button, Settings' Check for updates (js/update.js answers)
// and listens to 'kafka:voice' { speaking, level } from the Voice tab. A frame button's outcome (the name
// saved, Guide, Restart) goes to the open tab's notice() when it has one (the Voice tab's feedback line), or
// to a toast over the footer.

import { call, errorText, inApp, listen, windowAction } from './api.js';
import * as hero from './hero.js';
import { voiceScene } from './hero/turns.js';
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
  { module: voice, caption: 'Voice', scene: () => voiceScene({ speaking: document.body.classList.contains('is-speaking') }) },
  { module: wow, caption: 'World of Warcraft setup', scene: 'studio_wow' },
  { module: health, caption: 'Bridge and health', scene: 'studio_health' },
  { module: models, caption: 'Voice model swapper', scene: 'studio_models' },
];

const sceneOf = ({ scene }) => (typeof scene === 'function' ? scene() : scene);   // (the Voice tab has two)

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
  toastTimer = setTimeout(() => el.classList.remove('is-on'), Math.max(4500, 75 * text.length));   // (time to read it)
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
      for (const p of popovers) p.open(false, false);   // (Ctrl+2 with Settings open: it would cover the new tab)
      enter($(`panel-${tab.module.id}`));
    }
    hero.setScene(sceneOf(tab));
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

// ---- The rail's popovers: Settings (the name, hero art, links) and the voice picker ----

const popovers = [];   // each { pop, button, open }

/** A glass popover its rail button opens and closes: the keyboard goes to `first` as it opens and, as it closes, back
 *  to what opened it (the button, or "Your name" on the Voice tab). Esc, a press outside it and tabbing out of it
 *  close it; one is open at a time. */
function popover(button, pop, first) {
  let from = button;
  const open = (on, focus = true) => {
    if (on === !pop.hidden) return;
    const had = document.activeElement;
    if (on) from = had && had !== document.body && !had.closest('.pop') ? had : button;
    if (on) for (const other of popovers) other.open(false, false);
    const inside = pop.contains(document.activeElement);
    pop.hidden = !on;
    button.setAttribute('aria-expanded', String(on));
    button.classList.toggle('is-open', on);
    if (on && focus) first.focus();
    else if (!on && focus && (inside || document.activeElement === document.body)) (from.isConnected && from.offsetParent ? from : button).focus();
  };
  button.addEventListener('click', () => open(pop.hidden));
  pop.addEventListener('focusout', (e) => {
    // Tabbed on to something else: it does not stay open over what has the keyboard now.
    if (e.relatedTarget && !pop.contains(e.relatedTarget) && e.relatedTarget !== button && tabbing) open(false, false);
  });
  popovers.push({ pop, button, open });
  return open;
}

let tabbing = false;   // the key going down is Tab: the focus moves because of it

function wirePopovers() {
  window.addEventListener('keydown', (e) => {
    tabbing = e.key === 'Tab';
    const up = e.key === 'Escape' && popovers.find((p) => !p.pop.hidden);
    if (!up) return;
    // Esc closes the popover first, and only that: she goes on speaking.
    e.preventDefault();
    e.stopPropagation();
    up.open(false);
  }, true);
  window.addEventListener('keyup', () => { tabbing = false; }, true);
  document.addEventListener('pointerdown', (e) => {
    tabbing = false;
    for (const p of popovers) if (!p.pop.contains(e.target) && !p.button.contains(e.target)) p.open(false, false);
  });
}

let openSettings = () => {};   // (on, focus) as popover() returns it

function wireSettings() {
  const open = openSettings = popover($('btn-settings'), $('settings'), $('player-name'));
  $('settings-health').addEventListener('click', () => {
    open(false, false);
    selectTab(tabIndex('health'), 'click');
  });
  $('settings-update').addEventListener('click', () => {
    open(false, false);
    $('btn-update').focus();
    fire('kafka:check-updates');
  });
}

/** The voice picker: Kafka with the model that speaks for her and her Windows voice, from what the page already
 *  knows. She is the only voice, so choosing her closes it. */
function wireVoices(voiceInfo) {
  const open = popover($('btn-voices'), $('voices'), $('voice-kafka'));
  $('voice-kafka').addEventListener('click', () => open(false));
  window.addEventListener('kafka:status', (e) => {
    const { health: h } = e.detail;
    setText('voice-model', (h && h.model_name) || '');
  });
  voiceInfo.then((info) => { if (info.voice_name) setText('voice-token', info.voice_name); });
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
    startBurst();
  } else {
    hero.pause();
    clearTimeout(pollTimer);
    stopBurst();
  }
}

// ---- The BY TJX burst: 0.26 s every 3.77 s ----
// A one-shot CSS animation a timer starts, so nothing runs between them, nor while the window cannot be seen,
// nor with reduced motion.
const BURST_EVERY = 3770;
const BURST_FIRST = 3300;
let burstTimer = 0;

function startBurst() {
  stopBurst();
  if (reducedMotion.matches) return;
  const logo = document.querySelector('.tjx-logo');
  const run = () => {
    logo.classList.remove('is-pulsing');
    void logo.offsetWidth;
    logo.classList.add('is-pulsing');
    burstTimer = setTimeout(run, BURST_EVERY);
  };
  burstTimer = setTimeout(run, BURST_FIRST);
}

function stopBurst() {
  clearTimeout(burstTimer);
  document.querySelector('.tjx-logo').classList.remove('is-pulsing');
}

// ---- Status ----

// Writes only what changed: a live region written again would be read again on every poll.
function setText(id, text) {
  const el = $(id);
  if (el.textContent !== text) el.textContent = text;
}

/** The state's words: what it is, then (after the first dot) the rest, quieter. Two spans for looks only: the
 *  text is one sentence. A screen reader is told from a line of its own (#state-said), once per sentence: not again for
 *  each second of a countdown or percent of a download in it. */
let saidState = '';
let saidTimer = 0;
function setStateLine(text) {
  const el = $('state-line');
  if (el.textContent === text) return;
  const gist = text.replace(/\d[\d.,]*/g, '#');
  if (gist !== saidState) {
    saidState = gist;
    $('state-said').textContent = text;
    clearTimeout(saidTimer);
    saidTimer = setTimeout(() => { $('state-said').textContent = ''; }, 5000);   // (the visible line stays to be read)
  }
  const cut = text.indexOf(DOT);
  const parts = cut < 0 ? [text] : [text.slice(0, cut), text.slice(cut)];
  el.replaceChildren(...parts.map((words, i) => {
    const span = document.createElement('span');
    span.className = i ? 'state-more' : 'state-main';
    span.setAttribute('data-tauri-drag-region', '');   // the bar still moves the window
    span.textContent = words;
    return span;
  }));
  el.title = text;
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
    $('btn-start').hidden = status.online;   // (offline her greeting names it; it stays off until the host is done)
    fire('kafka:status', answer);
    return;
  }
  setState(status.colour);
  setStateLine(status.state_line);
  setText('stats-line', status.stats_line);
  const server = $('btn-server');
  setText('btn-server', status.server_button);
  server.classList.toggle('is-start', !status.online);
  // Offline the chip offers the same Start. When it goes, the keyboard goes to the rail's button, not to the page.
  const start = $('btn-start');
  if (status.online && document.activeElement === start) server.focus();
  start.hidden = status.online;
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
    $('footer-dot').classList.toggle('is-on', /loaded/i.test(bridge.value.wow));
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
    openSettings(false);   // done here: what the tab has to say, and its message box, are under it
    TABS[current].module.show({ focus: true });
  });
  box.addEventListener('blur', savePlayerName);

  $('btn-guide').addEventListener('click', () => {
    call('open_guide').catch((err) => notify(errorText(err), 'warn'));
  });

  for (const id of SERVER_BUTTONS) $(id).addEventListener('click', restartServer);
}

/** Start or Restart (here or in the tray menu): the host sends app://server, which onServerEvent shows. The
 *  buttons stay off from the click until the host is done, so a second click can't restart the server the first
 *  one is starting. */
async function restartServer() {
  if (serverClick || serverOps > 0) return;
  const action = lastStatus && lastStatus.online ? 'Restart' : 'Start';
  serverClick = true;
  syncServerButtons();
  try {
    await call('restart_server');
  } catch (err) {
    // The host may have ended without its done event: nothing is starting the server any more.
    serverOps = 0;
    endServerBusy();
    notify(`The TTS server did not ${action.toLowerCase()}. Run Kafka Doctor (Health tab). ${errorText(err)}`, 'bad');
  } finally {
    serverClick = false;
    syncServerButtons();
  }
}

// The rail's Start or Restart, and the chip's Start server (offline only).
const SERVER_BUTTONS = ['btn-server', 'btn-start'];

/** Off while a Start or Restart runs (ours or the tray's). A button that had the focus gets it back after, if
 *  nothing else took it meanwhile (a disabled button drops it to the page). */
let serverRefocus = null;
function syncServerButtons() {
  const buttons = SERVER_BUTTONS.map($);
  const off = serverClick || serverOps > 0;
  if (off === buttons[0].disabled) return;
  if (off) serverRefocus = buttons.find((b) => b === document.activeElement) || null;
  for (const button of buttons) button.disabled = off;
  if (off) return;
  const now = document.activeElement;
  if (serverRefocus && (!now || now === document.body)) (serverRefocus.hidden ? buttons[0] : serverRefocus).focus();
  serverRefocus = null;
}

function endServerBusy() {
  serverBusy = false;
  document.body.classList.remove('is-starting-server');
  if (lastStatus) setStateLine(lastStatus.state_line);
}

/** app://server: Start or Restart began ("Restarting TTS server..." in the state's words and dot only, as the
 *  WPF Restart button did; the stage keeps the last state) or ended (`how` empty: nothing could
 *  start it), from the Restart button or the tray menu. Begins and dones are counted, so the words stay until
 *  the last one is done. */
function onServerEvent({ action, phase, how }) {
  if (phase === 'begin') {
    serverOps += 1;
    serverBusy = true;
    syncServerButtons();
    document.body.classList.add('is-starting-server');
    setStateLine(`${action}ing TTS server...`);
    return;
  }
  serverOps = Math.max(0, serverOps - 1);
  syncServerButtons();
  if (how === '') {
    notify(`Nothing could ${action.toLowerCase()} the TTS server. Run Kafka Doctor (Health tab). Neither its start command nor its scheduled task is there.`, 'bad');
  }
  if (serverOps > 0) return;
  serverBusy = false;
  schedulePoll(1500);
}

// ---- Her voice ----

/** What the Voice tab says of her voice goes to the hero, which brightens her threads with it. */
function wireVoiceLevel() {
  window.addEventListener('kafka:voice', (e) => {
    const { speaking, level } = e.detail;
    document.body.classList.toggle('is-speaking', speaking);
    if (!speaking) hero.setVoice(0);
    else if (awake) hero.setVoice(level);
  });
}

// ---- Tooltips: the kit's glass (a hint never pops up as a pale system box) ----

const TIP_DELAY_MS = 500;
const TIP_GAP = 8;

/** A rail item's hint: its name, what it does and its shortcut as a keycap. */
function railHint(el) {
  const node = (tag, text) => Object.assign(document.createElement(tag), { textContent: text });
  const parts = [node('b', el.dataset.name || el.textContent.trim()), node('span', el.dataset.what)];
  if (el.dataset.keys) parts.push(node('kbd', el.dataset.keys));
  return parts;
}

function wireTooltips() {
  const tip = document.createElement('div');
  tip.className = 'tip';
  tip.setAttribute('role', 'tooltip');
  tip.hidden = true;
  $('window').append(tip);
  // What a rail item does is its description for a screen reader too.
  for (const el of document.querySelectorAll('[data-what]')) el.setAttribute('aria-description', el.dataset.what);
  let owner = null;
  let timer = 0;
  const hide = () => {
    clearTimeout(timer);
    owner = null;
    tip.hidden = true;
  };
  const show = (target, delay) => {
    const el = target.closest('[title], [data-tip], [data-what]');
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
    const rail = Boolean(el.dataset.what);
    // Not over the popover the item has just opened.
    if ((!rail && !el.dataset.tip) || el.getAttribute('aria-expanded') === 'true') return;
    owner = el;
    timer = setTimeout(() => {
      if (owner !== el || !el.isConnected) return;
      if (el.getAttribute('aria-expanded') === 'true') return;
      tip.classList.toggle('is-rail', rail);
      tip.replaceChildren(...(rail ? railHint(el) : [el.dataset.tip]));
      tip.hidden = false;
      const box = el.getBoundingClientRect();
      const room = $('window').getBoundingClientRect();
      const w = tip.offsetWidth;
      const h = tip.offsetHeight;
      // In the shell's own coordinates (it sits in the window's transparent margin).
      const x = box.left - room.left;
      const y = box.top - room.top;
      if (rail) {
        // To the right of the rail, level with the item, so it never covers the next one.
        tip.style.left = `${$('rail').getBoundingClientRect().right - room.left + TIP_GAP}px`;
        tip.style.top = `${Math.min(Math.max(8, y + box.height / 2 - h / 2), room.height - h - 8)}px`;
        return;
      }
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
  wirePopovers();
  wireSettings();
  lens.start();
  const visibility = wireWindow();
  wireUtilities();
  wireVoiceLevel();
  wireTooltips();
  reducedMotion.addEventListener('change', () => (awake ? startBurst() : stopBurst()));
  // The update banner listens for the tray's Check for updates before ui_ready: the host keeps one asked for while
  // the window was being made and sends it then (C2, PR #40).
  const updatesHeard = updates.init().catch((err) => console.error('updates', err));

  const voiceInfo = call('voice_info').catch((err) => {
    console.warn('voice_info', err);
    return { player_name: '', voice_name: '', token_key: '' };
  });
  wireVoices(voiceInfo);
  const frameApi = { call, refresh, savePlayerName, voiceInfo, notify };
  for (const tab of TABS) tab.module.mount($(`panel-${tab.module.id}`), frameApi);
  wirePanelCues();

  const wanted = tabIndex(new URLSearchParams(location.search).get('tab') || 'voice');
  selectTab(wanted < 0 ? 0 : wanted);
  // In a preview the page's own visibility decides; in the app the host's answer does (wireWindow).
  if (!inApp && document.visibilityState !== 'visible') wake(false);
  else startBurst();
  if (inApp) await visibility;

  const info = await voiceInfo;
  playerName = info.player_name || '';
  $('player-name').value = playerName;
  fire('kafka:name', { name: playerName });

  call('app_info').then((app) => {
    kitVersion = app.kit_version || '';
    showCaption();
  }).catch((err) => console.warn('app_info', err));

  await Promise.all([refresh(), document.fonts.ready, hero.setScene(sceneOf(TABS[current]))]);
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
