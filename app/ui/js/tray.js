// The tray menu window (tray.html). The host (app/shell/src/tray.rs) makes this window the first time the menu
// or the quit question is wanted (the page then draws itself from tray_state), and after that sends what to
// draw with 'tray://open'. The page tells the host its size (tray_layout), and the host places, shows and
// focuses the window. Choosing an item is tray_action;
// Esc and a click elsewhere hide it (tray_hide; the host hides it on focus loss itself). The quit question
// answers with quit_app({ confirmed: true, dontAskAgain }).

import { call, listen } from './api.js';

const $ = (id) => document.getElementById(id);
let mode = 'menu';

// Each item's icon, access key and group (docs/REDESIGN.md, section 10). The words and the order are the
// host's (core::tray); an id not named here is drawn without an icon or key.
const SVG = 'http://www.w3.org/2000/svg';
const ICONS = {
  window: '<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="M3.5 9.5h17M6.6 7.2h1.6"/>',
  play: '<path d="M7.5 5.2v13.6a.6.6 0 0 0 .9.5l10.8-6.8a.6.6 0 0 0 0-1L8.4 4.7a.6.6 0 0 0-.9.5z"/>',
  restart: '<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.3 4.2v4h-4"/>',
  chip: '<rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9.5" y="9.5" width="5" height="5" rx="1"/>'
    + '<path d="M9.5 3v3M14.5 3v3M9.5 18v3M14.5 18v3M3 9.5h3M3 14.5h3M18 9.5h3M18 14.5h3"/>',
  download: '<path d="M12 4v11M7.5 10.5 12 15l4.5-4.5M4.5 15.5V18a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-2.5"/>',
  doctor: '<path d="M12 19.6s-7.5-4.4-7.5-10A4.2 4.2 0 0 1 12 7.1a4.2 4.2 0 0 1 7.5 2.5c0 5.6-7.5 10-7.5 10z"/>'
    + '<path d="M4.8 12.4h3.6l1.5-2.4 2.4 4.6 1.5-2.2h5.4"/>',
  folder: '<path d="M3.5 17.5V6.5A1.5 1.5 0 0 1 5 5h4.2l2 2.3H19a1.5 1.5 0 0 1 1.5 1.5v1.4"/>'
    + '<path d="M3.5 17.5 6 11.2a1.5 1.5 0 0 1 1.4-1h12.4a.8.8 0 0 1 .7 1.1L18 18a1.5 1.5 0 0 1-1.4 1H5a1.5 1.5 0 0 1-1.5-1.5z"/>',
  power: '<path d="M12 3.5v8"/><path d="M7.1 6.6a7 7 0 1 0 9.8 0"/>',
};
const ROWS = {
  open: { icon: 'window', key: 'Enter' },
  test_voice: { icon: 'play', key: 'T', group: 'Voice' },
  server: { icon: 'restart', key: 'R', group: 'Voice' },
  free_vram: { icon: 'chip', key: 'F', group: 'Voice' },
  check_updates: { icon: 'download', key: 'U', group: 'Support' },
  doctor: { icon: 'doctor', key: 'D', group: 'Support' },
  logs: { icon: 'folder', key: 'L', group: 'Support' },
  quit: { icon: 'power', key: 'Q' },
};
// The server item says Start while no server answers: its key follows the word.
const keyFor = (entry, row) => (entry.id === 'server' && /^start/i.test(entry.label) ? 'S' : row.key);

function icon(name) {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', 'tray-icon');
  svg.setAttribute('aria-hidden', 'true');
  svg.innerHTML = ICONS[name] || '';
  return svg;
}

function item(entry) {
  const row = ROWS[entry.id] || {};
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `tray-item${entry.strong ? ' is-strong' : ''}`;
  button.setAttribute('role', 'menuitem');
  button.tabIndex = -1;
  button.dataset.id = entry.id;
  const label = document.createElement('span');
  label.className = 'tray-label';
  label.textContent = entry.label;
  button.append(icon(row.icon), label);
  const key = keyFor(entry, row);
  if (key) {
    button.dataset.key = key;
    button.setAttribute('aria-keyshortcuts', key);
    const cap = document.createElement('kbd');
    cap.className = 'tray-key';
    cap.setAttribute('aria-hidden', 'true');
    cap.textContent = key;
    button.append(cap);
  }
  return button;
}

function rule() {
  const hr = document.createElement('div');
  hr.className = 'tray-rule';
  hr.setAttribute('role', 'separator');
  return hr;
}

// A group of items under a small heading ("Voice", "Support"); the heading names the group for a screen reader.
function group(name) {
  const box = document.createElement('div');
  box.className = 'tray-group';
  box.setAttribute('role', 'group');
  box.setAttribute('aria-label', name);
  const head = document.createElement('p');
  head.className = 'tray-group-head';
  head.setAttribute('aria-hidden', 'true');
  head.textContent = name;
  box.append(head);
  return box;
}

// The version badge: the host's header is "TRUE KAFKA TTS  ·  ALPHA 0.13.2" (or the name alone); the badge
// shows "0.13.2", as the main window's logo does.
function version(header) {
  const parts = String(header || '').split(SEP);
  const kit = parts.length > 1 ? parts.slice(1).join(' ').replace(/^alpha\s+/i, '').trim() : '';
  const badge = $('tray-version');
  badge.textContent = kit;
  badge.hidden = !/\d/.test(kit);
}

// Nothing moves while the window is hidden (the badge's foil, the logo's orbits): asleep until the host
// shows the window, and again as soon as it hides it.
const sleep = (on) => document.body.classList.toggle('is-asleep', on);

// The state line's parts ("Qwen3-TTS 1.7B Ready", "2.4x realtime", ...) are joined by " · ". A short part is
// kept whole (a long one, such as an error sentence, still wraps) and each "·" is one unbreakable piece, so a
// wrap falls between parts; after layout, a "·" that would end or start a line becomes the line break itself,
// so no line ends or starts with a stray separator.
const SEP = /\s+\u00B7\s+/;
const WHOLE_PART = 24;   // characters: a part this short never breaks inside (the line holds about 27)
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
  version(view.header);
  stateLine(view.state_line);
  const list = $('tray-items');
  list.replaceChildren();
  let box = null;
  for (const entry of view.items) {
    const name = (ROWS[entry.id] || {}).group;
    if (name && box?.getAttribute('aria-label') !== name) {
      // A new group: a hairline, its heading, then its items.
      if (list.childElementCount) list.append(rule());
      box = group(name);
      list.append(box);
    } else if (!name) {
      box = null;
      if (entry.rule_before && list.childElementCount) list.append(rule());
    }
    (box || list).append(item(entry));
  }
  if (mode === 'confirm') $('confirm-again').checked = false;
}

const items = () => [...document.querySelectorAll('.tray-item')];

// The menu itself takes the keyboard (arrows then move to an item), as a native menu opens with nothing
// highlighted. The question takes it on the dialog, so a screen reader reads its title and words; Enter
// there is Quit (its default, as in the WPF one) and Esc is Keep running.
// No scrolling: the window may still be its first size (smaller than the menu) when the focus moves.
function focusFirst() {
  if (mode === 'confirm') $('confirm-card').focus({ preventScroll: true });
  else $('tray-items').focus({ preventScroll: true });
}

/** Draws `view` (or what tray_state says) and hands the host its size (the rounded shell and its 12px margin). */
async function open(view) {
  const next = view || (await call('tray_state'));
  // The state line's breaks are measured, so its font must be in first (it loads with font-display: block).
  await document.fonts.load('400 12.5px Geist').catch(() => {});
  render(next);
  // Awake from here: the host shows the window as soon as it has the size (the logo is drawn by then).
  sleep(false);
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const box = $('tray-shell').getBoundingClientRect();
  await call('tray_layout', { width: Math.ceil(box.width + 24), height: Math.ceil(box.height + 24) });
  focusFirst();
}

const hide = () => {
  sleep(true);
  return call('tray_hide').catch((err) => console.warn('tray_hide', err));
};

function wire() {
  $('tray-items').addEventListener('click', (e) => {
    const button = e.target.closest('.tray-item');
    if (!button) return;
    sleep(true);   // the host hides the menu first
    call('tray_action', { id: button.dataset.id }).catch((err) => console.warn('tray_action', err));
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
      return;
    }
    // The access keys on the keycaps: a letter chooses its item, as in a native menu; Enter with no item
    // current is Open (on an item, Enter is that item, as before).
    if (e.ctrlKey || e.altKey || e.metaKey || e.repeat) return;
    const key = e.key === 'Enter' ? (at < 0 ? 'Enter' : '') : e.key.length === 1 ? e.key.toUpperCase() : '';
    const chosen = key && list.find((button) => button.dataset.key === key);
    if (chosen) {
      e.preventDefault();
      chosen.click();
    }
  });
  // Shown by the host: the menu (or the question) takes the keyboard. Without the focus (Windows can refuse
  // it), the item under the pointer still lights (tray.css, body.is-unfocused).
  window.addEventListener('focus', () => {
    document.body.classList.remove('is-unfocused');
    if (!document.activeElement || document.activeElement === document.body) focusFirst();
  });
  window.addEventListener('blur', () => {
    document.body.classList.add('is-unfocused');
    // The host hides the menu when it loses the focus (the quit question stays).
    if (mode === 'menu') sleep(true);
  });
  if (!document.hasFocus()) document.body.classList.add('is-unfocused');
  document.addEventListener('visibilitychange', () => sleep(document.hidden));
  // The new portrait frame, or her plain portrait if it is missing.
  const portrait = $('tray-portrait');
  const plain = () => {
    portrait.src = 'assets/kafka_avatar.png';
    portrait.classList.add('is-plain');
  };
  if (portrait.complete && !portrait.naturalWidth) plain();
  else portrait.addEventListener('error', plain, { once: true });
}

const show = (view) => open(view).catch((err) => console.error('tray open', err));
sleep(true);   // made hidden: open() wakes it as the host shows it
wire();
listen('tray://open', show);
// Just made by the host, or a preview (tray.html?mode=menu|confirm&state=...): draw at once.
show();
