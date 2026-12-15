// The WoW tab: the three steps to hear Kafka in Spoken Players, then the lexicon. Step 01 says what was found on
// this PC (wow_setup: WoW and the addon in each flavour's Interface\AddOns), as a word in a colour; step 03 names
// the voice to pick in /sp, exactly as the registry has it. Copy /sp puts the command on the clipboard, CurseForge
// opens the addon's page (open_link), Edit lexicon opens server\lexicon.txt in Notepad (edit_lexicon).
//
// The search reads the disk, so it runs when the tab opens and on F5 ('kafka:refresh'), never on a timer and
// never while the tab or the window is hidden. The words are the WPF app's (helper-ui.ps1, PanelWow).

import { errorText } from '../api.js';

export const id = 'wow';
export const title = 'WoW';

const CURSEFORGE = 'https://www.curseforge.com/wow/addons/spoken-players-chat-tts';
const COPY_LABEL = 'COPY /sp';
const COPIED_LABEL = 'COPIED /sp';
const COPIED_MS = 1800;

let api = null;
let el = {};
let open = false;
let looking = null;      // the wow_setup call in flight
let again = false;       // F5 came while it was in flight
let copiedTimer = 0;

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'class') node.className = value;
    else if (key === 'text') node.textContent = value;
    else if (key.startsWith('aria') || key.startsWith('data') || key === 'role') node.setAttribute(key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), value);
    else node[key] = value;
  }
  node.append(...children);
  return node;
}

/** A step card: its number (and step 01's badge) on top, then its heading and body. */
function step(number, heading, badge, ...body) {
  const top = make('div', { class: 'wow-step-top' }, make('span', { class: 'wow-step-num', ariaHidden: 'true', text: `0${number}` }));
  if (badge) top.append(badge);
  return make('li', { class: 'card wow-step', ariaLabelledby: heading.id }, top, heading, ...body);
}

export function mount(panel, frameApi) {
  api = frameApi;
  el.copy = make('button', { type: 'button', class: 'btn btn-ghost wow-copy', id: 'btn-copy-sp', title: 'Copy /sp, then paste it into WoW chat' },
    make('span', { id: 'copy-sp-label', text: COPY_LABEL }));
  el.badge = make('span', { class: 'k-label wow-badge tone-muted', id: 'addon-badge', text: 'CHECKING' });
  el.addonTitle = make('h3', { class: 'wow-step-title', id: 'wow-step-1-title', text: 'Install the addon' });
  el.addonText = make('p', { class: 'wow-step-text', id: 'addon-text', text: 'Install Spoken Players - Chat TTS from CurseForge. If you use the Voicepack, install that first.' });
  el.curse = make('button', { type: 'button', class: 'btn btn-primary btn-caps', id: 'btn-curse', title: 'Open the Spoken Players page on CurseForge', text: 'CURSEFORGE' });
  el.pickText = make('p', { class: 'wow-step-text', id: 'pick-text', text: "Type /sp in WoW chat and select 'Spoken Players Kafka'. It is also under Esc > Options > Accessibility > Text to Speech." });
  el.voice = make('span', { class: 'wow-voice', id: 'wow-voice', title: 'The voice to pick in WoW', text: 'Spoken Players Kafka' });
  el.lexicon = make('button', { type: 'button', class: 'btn btn-ghost btn-caps', id: 'btn-lexicon', title: 'Open lexicon.txt in Notepad', text: 'Edit lexicon' });
  // What was found and what Copy /sp did, for a screen reader: said once, politely.
  el.found = make('p', { class: 'sr-only', id: 'wow-status', role: 'status' });

  panel.append(
    make('div', { class: 'wow-head' },
      make('div', { class: 'wow-head-text' },
        make('h2', { class: 'wow-heading', text: 'World of Warcraft setup' }),
        make('p', { class: 'k-meta', text: 'Three steps to hear Kafka inside Spoken Players.' })),
      el.copy),
    make('ol', { class: 'wow-steps', ariaLabel: 'Three steps' },
      step(1, el.addonTitle, el.badge, el.addonText, make('div', { class: 'wow-step-action' }, el.curse)),
      step(2, make('h3', { class: 'wow-step-title', id: 'wow-step-2-title', text: 'Restart WoW' }), null,
        make('p', { class: 'wow-step-text', text: 'Close World of Warcraft completely, then start it again. WoW only reads the list of Windows voices when it starts.' })),
      step(3, make('h3', { class: 'wow-step-title', id: 'wow-step-3-title', text: 'Pick Kafka' }), null,
        el.pickText, make('div', { class: 'wow-step-action' }, el.voice))),
    make('section', { class: 'card wow-lexicon', ariaLabelledby: 'lexicon-title' },
      make('div', { class: 'wow-lexicon-text' },
        make('h3', { class: 'wow-step-title', id: 'lexicon-title', text: 'Custom pronunciations' }),
        make('p', { class: 'wow-step-text', text: 'Teach Kafka how to say guild, raid and player names (<YourName> = <how it sounds>) in lexicon.txt. It applies from the next spoken line.' })),
      el.lexicon),
    el.found,
  );

  el.copy.addEventListener('click', copySp);
  el.curse.addEventListener('click', () => {
    api.call('open_link', { url: CURSEFORGE }).catch((err) => api.notify(`CurseForge did not open: ${errorText(err)}`, 'bad'));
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
  setText(el.badge, addon.badge);
  el.badge.className = `k-label wow-badge tone-${addon.tone}`;
  setText(el.addonTitle, addon.title);
  setText(el.addonText, addon.text);
  el.addonText.title = addon.text;
  setText(el.curse, addon.button);
  setText(el.found, `Step 1, ${addon.badge.toLowerCase()}: ${addon.text}`);
}

function showVoice(name, sentence) {
  setText(el.voice, name);
  el.voice.title = `The voice to pick in WoW: ${name}`;
  setText(el.pickText, sentence || `Type /sp in WoW chat and select '${name}'. It is also under Esc > Options > Accessibility > Text to Speech.`);
}

// ---- Copy /sp ----

async function copySp() {
  let copied = false;
  try {
    await navigator.clipboard.writeText('/sp');
    copied = true;
  } catch {
    copied = copyByCommand('/sp');
  }
  if (!copied) {
    api.notify('The clipboard did not take /sp: type it in WoW chat instead.', 'warn');
    return;
  }
  const label = document.getElementById('copy-sp-label');
  label.textContent = COPIED_LABEL;
  el.copy.classList.add('is-done');
  el.found.textContent = '/sp copied: paste it into WoW chat.';
  clearTimeout(copiedTimer);
  copiedTimer = setTimeout(() => {
    label.textContent = COPY_LABEL;
    el.copy.classList.remove('is-done');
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
