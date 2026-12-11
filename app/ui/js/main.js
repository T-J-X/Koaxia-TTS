// The frame: tabs (click, arrow keys, Ctrl+1..4), the window buttons, the live status (the health command
// every 3.5 s, as the WPF app polls), and pausing what moves while the window is hidden. Each tab module
// builds its own panel; this file only switches between them and passes the status on as 'kafka:status'.

import { call, listen, windowAction } from './api.js';
import * as hero from './hero.js';
import * as voice from './tabs/voice.js';
import * as wow from './tabs/wow.js';
import * as health from './tabs/health.js';
import * as models from './tabs/models.js';

const POLL_MS = 3500;

// Tab order is the tab bar's; the caption and hero scene follow the WPF app.
const TABS = [
  { module: voice, caption: 'Voice Studio', scene: 'studio' },
  { module: wow, caption: 'WoW Setup', scene: 'studio_wow' },
  { module: health, caption: 'Bridge & Health', scene: 'studio_health' },
  { module: models, caption: 'Voice Model Swapper', scene: 'studio_models' },
];

const $ = (id) => document.getElementById(id);
let current = -1;
let lastStatus = null;
let pollTimer = 0;
let playerName = '';

function tabIndex(id) {
  return TABS.findIndex((t) => t.module.id === id);
}

function selectTab(index, { focus = false } = {}) {
  if (index < 0 || index >= TABS.length || index === current) return;
  const previous = current;
  current = index;
  TABS.forEach((tab, i) => {
    const on = i === index;
    const button = $(`tab-${tab.module.id}`);
    button.setAttribute('aria-selected', String(on));
    button.tabIndex = on ? 0 : -1;
    $(`panel-${tab.module.id}`).hidden = !on;
  });
  const tab = TABS[index];
  document.body.dataset.tab = tab.module.id;
  $('studio-caption').textContent = tab.caption;
  if (previous >= 0) TABS[previous].module.hide();
  tab.module.show();
  hero.setScene(tab.scene);
  if (focus) $(`tab-${tab.module.id}`).focus();
}

function wireTabs() {
  const bar = $('tabbar');
  bar.addEventListener('click', (e) => {
    const button = e.target.closest('[role="tab"]');
    if (button) selectTab(tabIndex(button.dataset.tab));
  });
  // Arrow keys, Home and End move along the tab bar (the ARIA tabs pattern, selection follows focus).
  bar.addEventListener('keydown', (e) => {
    const last = TABS.length - 1;
    const to = { ArrowRight: current + 1, ArrowLeft: current - 1, Home: 0, End: last }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    selectTab(to < 0 ? last : to > last ? 0 : to, { focus: true });
  });
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && !e.altKey && !e.metaKey && e.key >= '1' && e.key <= String(TABS.length)) {
      e.preventDefault();
      selectTab(Number(e.key) - 1, { focus: true });
    } else if (e.key === 'F5') {
      e.preventDefault();
      refresh();
    }
  });
}

function wireWindow() {
  $('btn-minimize').addEventListener('click', () => windowAction('minimize'));
  $('btn-close').addEventListener('click', () => windowAction('close'));
  // A link never moves the window off the app: it opens in the browser.
  document.addEventListener('click', (e) => {
    const link = e.target.closest('a[href]');
    if (!link || !/^https?:/i.test(link.href)) return;
    e.preventDefault();
    call('open_link', { url: link.href }).catch((err) => console.warn('open_link', err));
  });
  // Nothing that moves only for show runs while nobody can see it, and the page stops polling: the page's
  // visibility, or the host saying the window was hidden to the tray or minimised.
  const wake = (awake) => {
    if (awake) {
      hero.resume();
      schedulePoll(0);
    } else {
      hero.pause();
      clearTimeout(pollTimer);
    }
  };
  document.addEventListener('visibilitychange', () => wake(document.visibilityState === 'visible'));
  listen('app://visibility', (visibility) => wake(visibility === 'shown'));
  // Started hidden in the tray (--minimized): the host said so before this page listened.
  call('app_visibility').then((v) => { if (v === 'hidden') wake(false); }).catch(() => {});
}

// Writes only what changed: the status line is a live region, and a screen reader would read it again on
// every poll otherwise.
function setText(id, text) {
  const el = $(id);
  if (el.textContent !== text) el.textContent = text;
  if (id === 'state-line' && el.title !== text) el.title = text;
}

function applyStatus(answer) {
  const { status } = answer;
  lastStatus = status;
  if (document.body.dataset.state !== status.colour) {
    document.body.dataset.state = status.colour;
    hero.setState(status.colour);
  }
  setText('state-line', status.state_line);
  setText('stats-line', status.stats_line);
  window.dispatchEvent(new CustomEvent('kafka:status', { detail: answer }));
}

/** Reads /health once (through the health command) and shows it. */
export async function refresh() {
  try {
    applyStatus(await call('health', { who: playerName }));
  } catch (err) {
    console.error('health', err);
  }
}

function schedulePoll(delay = POLL_MS) {
  clearTimeout(pollTimer);
  pollTimer = setTimeout(async () => {
    await refresh();
    if (!hero.isPaused()) schedulePoll();
  }, delay);
}

/** The player's name as the greeting says it (C3 reads and saves PlayerName). */
export function setPlayerName(name) {
  playerName = String(name || '').trim();
}

async function boot() {
  hero.init($('stage'));
  wireTabs();
  wireWindow();
  for (const tab of TABS) tab.module.mount($(`panel-${tab.module.id}`), { call, refresh });

  const wanted = tabIndex(new URLSearchParams(location.search).get('tab') || 'voice');
  selectTab(wanted < 0 ? 0 : wanted);
  if (document.visibilityState !== 'visible') hero.pause();

  await Promise.all([refresh(), document.fonts.ready, hero.setScene(TABS[current].scene)]);
  schedulePoll();

  document.body.classList.add('is-ready');
  await call('ui_ready', {
    report: {
      tabs: TABS.map((t) => t.module.id),
      panels: document.querySelectorAll('.panel[role="tabpanel"]').length,
      open_tab: TABS[current].module.id,
      state: lastStatus ? lastStatus.state : null,
      fonts: document.fonts.check('900 26px "Exo 2"') && document.fonts.check('13px "JetBrains Mono"'),
      hero: Boolean(document.querySelector('.stage-art.is-on')),
    },
  });
}

boot().catch((err) => console.error('boot', err));
