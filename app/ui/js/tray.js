// The tray menu window (tray.html). The host (app/shell/src/tray.rs) says when to open and in which mode
// ('tray://open': { mode: 'menu' | 'confirm' }); this page draws itself from tray_state, tells the host its
// size (tray_layout), and the host places, shows and focuses the window. Choosing an item is tray_action;
// Esc and a click elsewhere hide it (tray_hide; the host hides it on focus loss itself). The quit question
// answers with quit_app({ confirmed: true, dontAskAgain }).

import { call, listen, inApp } from './api.js';

const $ = (id) => document.getElementById(id);
let mode = 'menu';

function item(entry) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `btn btn-quiet tray-item${entry.strong ? ' is-strong' : ''}`;
  button.setAttribute('role', 'menuitem');
  button.tabIndex = -1;
  button.dataset.id = entry.id;
  button.textContent = entry.label;
  return button;
}

function rule() {
  const hr = document.createElement('div');
  hr.className = 'tray-rule';
  hr.setAttribute('role', 'separator');
  return hr;
}

function render(view) {
  mode = view.mode === 'confirm' ? 'confirm' : 'menu';
  document.body.dataset.mode = mode;
  document.body.dataset.state = view.colour;
  $('confirm-card').hidden = mode !== 'confirm';
  $('tray-head').textContent = view.header;
  $('tray-head').title = view.header;
  $('tray-line').textContent = view.state_line;
  $('tray-line').title = view.state_line;
  const list = $('tray-items');
  list.replaceChildren();
  // The hairline over the first item is drawn above the menu (tray.html): a menu starts with an item.
  view.items.forEach((entry, i) => {
    if (entry.rule_before && i > 0) list.append(rule());
    list.append(item(entry));
  });
  if (mode === 'confirm') $('confirm-again').checked = false;
}

const items = () => [...document.querySelectorAll('.tray-item')];

// The menu itself takes the keyboard (arrows then move to an item), as a native menu opens with nothing
// highlighted. The question takes it on the dialog, so a screen reader reads its title and words; Enter
// there is Quit (its default, as in the WPF one) and Esc is Keep running.
function focusFirst() {
  if (mode === 'confirm') $('confirm-card').focus();
  else $('tray-items').focus();
}

/** Draws the mode asked for and hands the host its size (the card and its 10px clear margin). */
async function open(asked) {
  const view = await call('tray_state');
  if (asked) view.mode = asked;
  render(view);
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const card = mode === 'confirm' ? $('confirm-card') : $('menu-card');
  const box = card.getBoundingClientRect();
  await call('tray_layout', { width: Math.ceil(box.width + 20), height: Math.ceil(box.height + 20) });
  focusFirst();
}

const hide = () => call('tray_hide').catch((err) => console.warn('tray_hide', err));

function wire() {
  $('tray-items').addEventListener('click', (e) => {
    const button = e.target.closest('.tray-item');
    if (button) call('tray_action', { id: button.dataset.id }).catch((err) => console.warn('tray_action', err));
  });
  // The item under the pointer is the keyboard's too, as in a native menu.
  $('tray-items').addEventListener('mousemove', (e) => {
    const button = e.target.closest('.tray-item');
    if (button && document.activeElement !== button) button.focus({ focusVisible: false });
  });
  $('tray-items').addEventListener('mouseleave', () => $('tray-items').focus({ focusVisible: false }));
  $('confirm-keep').addEventListener('click', hide);
  $('confirm-quit').addEventListener('click', () => {
    call('quit_app', { confirmed: true, dontAskAgain: $('confirm-again').checked })
      .catch((err) => console.warn('quit_app', err));
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      hide();
      return;
    }
    if (mode === 'confirm') {
      // Enter anywhere but on a button is the default, Quit.
      if (e.key === 'Enter' && !(e.target instanceof HTMLButtonElement)) {
        e.preventDefault();
        $('confirm-quit').click();
      } else if (e.key === 'Tab') {
        // Tab stays in the question.
        const ring = [$('confirm-again'), $('confirm-keep'), $('confirm-quit')];
        const at = ring.indexOf(document.activeElement);
        e.preventDefault();
        const next = at < 0 ? (e.shiftKey ? ring.length - 1 : 0) : (at + (e.shiftKey ? -1 : 1) + ring.length) % ring.length;
        ring[next].focus();
      }
      return;
    }
    // A menu has no Tab stops: arrows move in it.
    if (e.key === 'Tab') {
      e.preventDefault();
      return;
    }
    const list = items();
    const at = list.indexOf(document.activeElement);
    const last = list.length - 1;
    const to = { ArrowDown: at < 0 || at === last ? 0 : at + 1, ArrowUp: at <= 0 ? last : at - 1, Home: 0, End: last }[e.key];
    if (to !== undefined) {
      e.preventDefault();
      list[to].focus();
    }
  });
  // Shown by the host: the first item (or Quit in the question) takes the keyboard.
  window.addEventListener('focus', () => {
    if (!document.activeElement || document.activeElement === document.body) focusFirst();
  });
}

wire();
listen('tray://open', (payload) => open(payload && payload.mode).catch((err) => console.error('tray open', err)));
// A preview draws itself at once (tray.html?mode=menu|confirm&state=...).
if (!inApp) open(new URLSearchParams(location.search).get('mode') || 'menu').catch((err) => console.error('tray open', err));
