// The tray menu window (tray.html). The host (app/shell/src/tray.rs) makes this window the first time the menu
// or the quit question is wanted (the page then draws itself from tray_state), and after that sends what to
// draw with 'tray://open'. The page tells the host its size (tray_layout), and the host places, shows and
// focuses the window. Choosing an item is tray_action;
// Esc and a click elsewhere hide it (tray_hide; the host hides it on focus loss itself). The quit question
// answers with quit_app({ confirmed: true, dontAskAgain }).

import { call, listen } from './api.js';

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

// The state line's parts ("Qwen3-TTS 1.7B Ready", "2.4x realtime", ...) are joined by " · ". A short part is
// kept whole (a long one, such as an error sentence, still wraps) and each "·" is one unbreakable piece, so a
// wrap falls between parts; after layout, a "·" that would end or start a line becomes the line break itself,
// so no line ends or starts with a stray separator.
const SEP = /\s+\u00B7\s+/;
const WHOLE_PART = 28;   // characters: a part this short never breaks inside (the line holds about 30)
const top = (node, end) => {
  const range = document.createRange();
  range.setStart(node, end ? node.length - 1 : 0);
  range.setEnd(node, end ? node.length : 1);
  return range.getClientRects()[0]?.top ?? 0;
};
function stateLine(text) {
  const line = $('tray-line');
  line.title = text;
  const parts = String(text || '').split(SEP).filter(Boolean);
  line.replaceChildren();
  parts.forEach((part, i) => {
    if (i) {
      const sep = document.createElement('span');
      sep.className = 'tray-sep';
      sep.textContent = '\u00B7';
      line.append(sep);
    }
    const piece = document.createElement('span');
    piece.className = part.length <= WHOLE_PART ? 'tray-part is-whole' : 'tray-part';
    piece.textContent = part;
    line.append(piece);
  });
  for (const sep of [...line.querySelectorAll('.tray-sep')]) {
    const before = sep.previousSibling.firstChild;
    const after = sep.nextSibling.firstChild;
    const y = sep.getBoundingClientRect().top;
    if (Math.abs(top(before, true) - y) > 2 || Math.abs(top(after, false) - y) > 2) sep.replaceWith(document.createElement('br'));
  }
}

function render(view) {
  mode = view.mode === 'confirm' ? 'confirm' : 'menu';
  document.body.dataset.mode = mode;
  document.body.dataset.state = view.colour;
  $('confirm-card').hidden = mode !== 'confirm';
  $('tray-head').textContent = view.header;
  $('tray-head').title = view.header;
  stateLine(view.state_line);
  const list = $('tray-items');
  list.replaceChildren();
  for (const entry of view.items) {
    if (entry.rule_before) list.append(rule());
    list.append(item(entry));
  }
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

/** Draws `view` (or what tray_state says) and hands the host its size (the rounded shell and its 12px margin). */
async function open(view) {
  const next = view || (await call('tray_state'));
  // The state line's breaks are measured, so the mono font must be in first (it loads with font-display: block).
  await document.fonts.load('11px "JetBrains Mono"').catch(() => {});
  render(next);
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const box = $('tray-shell').getBoundingClientRect();
  await call('tray_layout', { width: Math.ceil(box.width + 24), height: Math.ceil(box.height + 24) });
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
  // No browser menu on the tray menu (the host turns off the browser keys too).
  document.addEventListener('contextmenu', (e) => e.preventDefault());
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
  // Shown by the host: the menu (or the question) takes the keyboard. Without the focus (Windows can refuse
  // it), the item under the pointer still lights (tray.css, body.is-unfocused).
  window.addEventListener('focus', () => {
    document.body.classList.remove('is-unfocused');
    if (!document.activeElement || document.activeElement === document.body) focusFirst();
  });
  window.addEventListener('blur', () => document.body.classList.add('is-unfocused'));
  if (!document.hasFocus()) document.body.classList.add('is-unfocused');
}

const show = (view) => open(view).catch((err) => console.error('tray open', err));
wire();
listen('tray://open', show);
// Just made by the host, or a preview (tray.html?mode=menu|confirm&state=...): draw at once.
show();
