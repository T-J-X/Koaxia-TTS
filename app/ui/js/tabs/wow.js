// The WoW tab: the three steps to hear Kafka in Spoken Players, then the lexicon. Step 01 says what was found on
// this PC (wow_setup: WoW and the addon in each flavour's Interface\AddOns), as a word in a colour; step 03 names
// the voice to pick in /sp, exactly as the registry has it, on a pill that copies it. Copy /sp puts the command on
// the clipboard, CurseForge opens the addon's page (open_link), Edit lexicon opens server\lexicon.txt in Notepad
// (edit_lexicon).
//
// The search reads the disk, so it runs when the tab opens and on F5 ('kafka:refresh'), never on a timer and
// never while the tab or the window is hidden. The words are the WPF app's (helper-ui.ps1, PanelWow).

import { errorText } from '../api.js';
import { hint } from './hint.js';

export const id = 'wow';
export const title = 'WoW';

const CURSEFORGE = 'https://www.curseforge.com/wow/addons/spoken-players-chat-tts';
const COPY_LABEL = 'Copy /sp';
const COPIED_LABEL = 'Copied';   // (shorter than either button's own words, so neither grows)
// Phosphor icons (regular, MIT): copy, an arrow out of a box, a pencil; and the done step's tick.
const ICON_COPY = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M216,32H88a8,8,0,0,0-8,8V80H40a8,8,0,0,0-8,8V216a8,8,0,0,0,8,8H168a8,8,0,0,0,8-8V176h40a8,8,0,0,0,8-8V40A8,8,0,0,0,216,32ZM160,208H48V96H160Zm48-48H176V88a8,8,0,0,0-8-8H96V48H208Z"/></svg>';
const ICON_OUT = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M224,104a8,8,0,0,1-16,0V59.32l-66.33,66.34a8,8,0,0,1-11.32-11.32L196.68,48H152a8,8,0,0,1,0-16h64a8,8,0,0,1,8,8Zm-40,24a8,8,0,0,0-8,8v72H48V80h72a8,8,0,0,0,0-16H48A16,16,0,0,0,32,80V208a16,16,0,0,0,16,16H176a16,16,0,0,0,16-16V136A8,8,0,0,0,184,128Z"/></svg>';
const ICON_PENCIL = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M227.31,73.37,182.63,28.68a16,16,0,0,0-22.63,0L36.69,152A15.86,15.86,0,0,0,32,163.31V208a16,16,0,0,0,16,16H92.69A15.86,15.86,0,0,0,104,219.31L227.31,96a16,16,0,0,0,0-22.63ZM92.69,208H48V163.31l88-88L180.69,120ZM192,108.68,147.31,64l24-24L216,84.68Z"/></svg>';
const TICK = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5,8.5 L6.5,11.5 L12.5,4.5"/></svg>';
// The host's words in capitals ("ADDON PAGE", "INSTALLED") as the design sets them: sentence case.
const NAMES = { CURSEFORGE: 'CurseForge', WOW: 'WoW' };
const COPIED_MS = 1800;

let api = null;
let el = {};
let open = false;
let looking = null;      // the wow_setup call in flight
let again = false;       // F5 came while it was in flight
let voiceName = 'Spoken Players Kafka';
const copiedTimers = new Map();   // button -> the timer that puts its own words back

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'class') node.className = value;
    else if (key === 'text') node.textContent = value;
    else if (key === 'html') node.innerHTML = value;
    else if (key.startsWith('aria') || key.startsWith('data') || key === 'role') node.setAttribute(key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), value);
    else node[key] = value;
  }
  node.append(...children);
  return node;
}

/** Words in capitals as a sentence ("ADDON PAGE" -> "Addon page"); anything already in mixed case is kept. */
function sentence(text) {
  const s = String(text || '');
  if (/[a-z]/.test(s)) return s;
  const words = s.split(' ').map((w) => NAMES[w] || (/\d/.test(w) ? w : w.toLowerCase()));
  const out = words.join(' ');
  return out.charAt(0).toUpperCase() + out.slice(1);
}

/** A step: its round marker (a number, or a tick once done), its heading (and step 1's badge), then its body. */
function step(number, heading, badge, ...body) {
  const marker = make('span', { class: 'wow-marker', ariaHidden: 'true', html: TICK },
    make('span', { class: 'wow-marker-num', text: String(number) }));
  const top = make('div', { class: 'wow-step-top' }, heading);
  if (badge) top.append(badge);
  return make('li', { class: 'wow-step', ariaLabelledby: heading.id }, marker, top, ...body);
}

export function mount(panel, frameApi) {
  api = frameApi;
  el.copy = make('button', { type: 'button', class: 'btn btn-ghost wow-copy', id: 'btn-copy-sp', title: 'Copy /sp, then paste it into WoW chat', html: ICON_COPY },
    make('span', { id: 'copy-sp-label', text: COPY_LABEL }));
  el.badge = make('span', { class: 'chip wow-badge tone-muted', id: 'addon-badge', text: sentence('CHECKING') });
  el.addonTitle = make('h3', { class: 'wow-step-title', id: 'wow-step-1-title', text: 'Install the addon' });
  el.addonText = make('p', { class: 'wow-step-text', id: 'addon-text', text: 'Install Spoken Players - Chat TTS from CurseForge. If you install or update the Voicepack, install Koaxia TTS again afterwards.' });
  el.curseLabel = make('span', { text: sentence('CURSEFORGE') });
  el.curse = make('button', { type: 'button', class: 'btn btn-sm btn-ghost wow-curse', id: 'btn-curse', title: 'Open the Spoken Players page on CurseForge', html: ICON_OUT }, el.curseLabel);
  el.pickText = make('p', { class: 'wow-step-text', id: 'pick-text', text: "Type /sp in WoW chat and select 'Spoken Players Kafka'. It is also under Esc > Options > Accessibility > Text to Speech." });
  // The exact voice to look for in WoW's list: pressing it copies the name.
  el.voiceLabel = make('span', { class: 'wow-voice-name', text: voiceName });
  el.voice = make('button', { type: 'button', class: 'btn btn-chip wow-voice', id: 'wow-voice', title: 'Copy the voice to pick in WoW' }, el.voiceLabel);
  el.voice.insertAdjacentHTML('beforeend', ICON_COPY + TICK);
  el.lexicon = make('button', { type: 'button', class: 'btn btn-ghost', id: 'btn-lexicon', title: 'Open lexicon.txt in Notepad', html: ICON_PENCIL },
    make('span', { text: 'Edit lexicon' }));
  // What was found and what Copy /sp did, for a screen reader: said once, politely.
  el.found = make('p', { class: 'sr-only', id: 'wow-status', role: 'status' });

  panel.append(
    make('div', { class: 'wow-head' },
      make('h2', { class: 'k-title wow-heading', text: 'World of Warcraft setup' }),
      make('div', { class: 'wow-sub' },
        make('p', { class: 'wow-sub-text', text: 'Three steps to hear Kafka inside Spoken Players.' }),
        el.copy)),
    make('ol', { class: 'wow-steps', ariaLabel: 'Three steps' },
      step(1, el.addonTitle, el.badge, el.addonText, make('div', { class: 'wow-step-action' }, el.curse)),
      step(2, make('h3', { class: 'wow-step-title', id: 'wow-step-2-title', text: 'Restart WoW' }), null,
        make('p', { class: 'wow-step-text', text: 'Close World of Warcraft completely, then start it again. WoW only reads the list of Windows voices when it starts.' })),
      step(3, make('h3', { class: 'wow-step-title', id: 'wow-step-3-title', text: 'Pick Kafka' }), null,
        el.pickText, make('div', { class: 'wow-step-action' }, el.voice))),
    make('section', { class: 'wow-lexicon', ariaLabelledby: 'lexicon-title' },
      make('div', { class: 'wow-lexicon-top' },
        make('h3', { class: 'wow-step-title', id: 'lexicon-title', text: 'Custom pronunciations' }), el.lexicon),
      make('p', { class: 'wow-step-text', text: 'Teach Kafka how to say guild, raid and player names in lexicon.txt, one line each: YourName = how it sounds. It applies from the next spoken line.' })),
    el.found,
  );

  el.copy.addEventListener('click', () => copy('/sp', el.copy, document.getElementById('copy-sp-label'), 'paste it into WoW chat'));
  el.voice.addEventListener('click', () => copy(voiceName, el.voice, el.voiceLabel, "find it in WoW's list of voices"));
  el.curse.addEventListener('click', () => {
    api.call('open_link', { url: CURSEFORGE }).catch((err) => {
      console.warn('open_link', err);
      api.notify('The browser did not open. Search CurseForge for "Spoken Players - Chat TTS".', 'bad');
    });
  });
  el.lexicon.addEventListener('click', () => {
    api.call('edit_lexicon').catch((err) => api.notify(`The lexicon did not open: ${errorText(err)}`, 'warn'));
  });
  window.addEventListener('kafka:refresh', () => { if (open) look(); });
  api.voiceInfo.then((info) => { if (info.voice_name) showVoice(info.voice_name); });
}

/** The tab opens: look for WoW and the addon again (it may have been installed since). */
export function show() {
  if (!open) {
    open = true;
    look();
  }
}

export function hide() {
  open = false;
}

/** wow_setup once at a time; an F5 during a search runs one more after it. */
async function look() {
  if (looking) {
    again = true;
    return looking;
  }
  looking = (async () => {
    try {
      const setup = await api.call('wow_setup');
      showAddon(setup.addon);
      showVoice(setup.voice_name, setup.pick_text);
    } catch (err) {
      console.warn('wow_setup', err);
      // The search did not run: say so rather than "checking" for ever.
      showAddon({ badge: 'NOT CHECKED', tone: 'muted', title: 'Install the addon', button: 'CURSEFORGE',
        text: `Install Spoken Players - Chat TTS from CurseForge. This PC was not searched (${errorText(err)}).` });
    } finally {
      looking = null;
    }
    // An F5 that came during the run is used up here, open or not: a hidden tab never queues a second run for
    // when it opens again (opening runs one anyway).
    const more = again && open;
    again = false;
    if (more) look();
  })();
  return looking;
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function showAddon(addon) {
  setText(el.badge, sentence(addon.badge));
  el.badge.className = `chip wow-badge tone-${addon.tone}`;
  el.addonTitle.closest('.wow-step').classList.toggle('is-done', addon.tone === 'ok');
  setText(el.addonTitle, addon.title);
  setText(el.addonText, addon.text);
  hint(el.addonText);
  setText(el.curseLabel, sentence(addon.button));
  // The addon's page is a quiet link once the addon is there; until then it is what the player does next.
  el.curse.classList.toggle('btn-quiet', addon.tone === 'ok');
  el.curse.classList.toggle('btn-ghost', addon.tone !== 'ok');
  setText(el.found, `Step 1, ${addon.badge.toLowerCase()}: ${addon.text}`);
}

function showVoice(name, sentence) {
  if (name !== voiceName || !el.voice.hasAttribute('aria-label')) {
    voiceName = name;
    if (!copiedTimers.has(el.voice)) setText(el.voiceLabel, name);
    el.voice.setAttribute('aria-label', `Copy ${name}`);
  }
  setText(el.pickText, sentence || `Type /sp in WoW chat and select '${name}'. It is also under Esc > Options > Accessibility > Text to Speech.`);
}

// ---- Copy ----

/** Puts `text` on the clipboard, and the button says so for a moment (its width stays) and to a screen reader. */
async function copy(text, button, label, next) {
  let copied = false;
  try {
    await navigator.clipboard.writeText(text);
    copied = true;
  } catch {
    copied = copyByCommand(text);
  }
  if (!copied) {
    api.notify(`The clipboard did not take ${text}: type it in WoW instead.`, 'warn');
    return;
  }
  if (copiedTimers.has(button)) clearTimeout(copiedTimers.get(button).timer);
  else {
    copiedTimers.set(button, { words: label.textContent });
    button.style.minWidth = `${button.offsetWidth}px`;
  }
  label.textContent = COPIED_LABEL;
  button.classList.add('is-done');
  // Emptied first, so copying the same thing again is said again.
  el.found.textContent = '';
  setTimeout(() => { el.found.textContent = `${text} copied: ${next}.`; }, 60);
  copiedTimers.get(button).timer = setTimeout(() => {
    label.textContent = button === el.voice ? voiceName : copiedTimers.get(button).words;
    button.classList.remove('is-done');
    button.style.minWidth = '';
    copiedTimers.delete(button);
  }, COPIED_MS);
}

/** The older way, where the clipboard API is refused: copy from a hidden text box. */
function copyByCommand(text) {
  const box = make('textarea', { value: text, readOnly: true, ariaHidden: 'true', tabIndex: -1, class: 'sr-only' });
  const back = document.activeElement;
  document.body.append(box);
  box.select();
  let done = false;
  try {
    done = document.execCommand('copy');
  } catch {
    done = false;
  }
  box.remove();
  if (back && typeof back.focus === 'function') back.focus();
  return done;
}
