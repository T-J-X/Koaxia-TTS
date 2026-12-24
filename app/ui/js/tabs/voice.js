// The Voice tab: the heading, the greeting and Play greeting, the chat (each line typed and Kafka's answer, naming
// the voice that said it in that voice's state colour) under a header line that also holds the frame's line counts,
// the quick tests, and the dock (Enter speaks, Up and Down walk the history, Esc stops). A line is spoken by the exe's speak mode through SAPI with the Kafka
// voice, the way WoW speaks: the 'speak' command starts it and returns its id, then the host sends
// 'voice://level' while she speaks and 'voice://done' once she has finished or was stopped.
//
// The frame (js/main.js) passes the status as the 'kafka:status' event and the player's name as 'kafka:name',
// and shows its own buttons' outcomes here through notice(). This module tells the frame how loud she is with
// 'kafka:voice' ({ speaking, level }), for the equaliser, the portrait's glow and the hero.

import { errorText, listen } from '../api.js';

export const id = 'voice';
export const title = 'Voice';

// The quick tests: the WPF app's lines, word for word. With no name saved, the line leaves it out.
const QUICK_TESTS = [
  { label: 'Raid callout', line: (n) => `Kill {skull} first, then {cross}. ${n ? `${n}, you` : 'You'} tank the adds.` },
  { label: 'Thunderfury', line: () => 'Did someone say [Thunderfury, Blessed Blade of the Windseeker]?' },
  { label: 'Pull timer', line: () => 'Pulling in three, two, one. Pop lust on pull!' },
  { label: 'Guild whisper', line: (n) => `Hey${n ? ` ${n}` : ''}, ready check is up. Drop a feast when you zone in.` },
];

const DOT = '·';
// Phosphor's play (regular, MIT): an outline, as the design draws it.
const PLAY_ICON = '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M232.4,114.49,88.32,26.35a16,16,0,0,0-16.2-.3A15.86,15.86,0,0,0,64,39.87V216.13A15.94,15.94,0,0,0,80,232a16.07,16.07,0,0,0,8.36-2.35L232.4,141.51a15.81,15.81,0,0,0,0-27ZM80,215.94V40l143.83,88Z"/></svg>';

let api = null;
let el = {};
let status = null;          // the last 'kafka:status' status
let playerName = '';
let voiceName = 'Spoken Players Kafka';
let resting = true;         // the line above the chat says what it says before anything happened (showReady)
const history = [];
let historyAt = 0;
let pinned = true;          // the chat shows its newest line (the player has not scrolled up)
let following = false;      // a smooth scroll to the newest line is on its way
let sizes = null;           // watches the chat and each line for a change of height
let keptTop = -1;           // where keepEnd last put the chat's scroll
let shape = '';             // the chat's height and its lines' at the last change of either
let current = null;         // { id, reply } while a line is spoken; id is null until 'speak' answers
const replies = new Map();  // speak id -> the reply bubble it updates
const early = new Map();    // 'voice://done' that came before 'speak' answered, by id

function make(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'class') node.className = value;
    else if (key === 'text') node.textContent = value;
    else if (key === 'html') node.innerHTML = value;
    else if (key.startsWith('aria') || key.startsWith('data') || key === 'role' || key === 'for') node.setAttribute(key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), value);
    else node[key] = value;
  }
  node.append(...children);
  return node;
}

export function mount(panel, frameApi) {
  api = frameApi;
  el.greeting = make('p', { class: 'greeting', id: 'greeting-text', text: 'Checking the TTS server...' });
  el.greet = make('button', { type: 'button', class: 'btn btn-ghost', id: 'btn-greet', title: "Hear this greeting in Kafka's voice", html: `${PLAY_ICON}<span>Play greeting</span>` });
  // Beside Play greeting: the name she greets, which opens Settings at the name box (the frame's #btn-settings).
  el.nameLink = make('button', {
    type: 'button', class: 'btn btn-quiet name-link', id: 'btn-name', title: 'How Kafka greets you: opens Settings at your name',
    html: '<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="currentColor" d="M227.31,73.37,182.63,28.68a16,16,0,0,0-22.63,0L36.69,152A15.86,15.86,0,0,0,32,163.31V208a16,16,0,0,0,16,16H92.69A15.86,15.86,0,0,0,104,219.31L227.31,96a16,16,0,0,0,0-22.63ZM92.69,208H48V163.31l88-88L180.69,120ZM192,108.68,147.31,64l24-24L216,84.68Z"/></svg><span class="name-text">Your name</span>',
  });
  el.feedback = make('p', { class: 'k-meta feedback', id: 'speak-feedback', role: 'status', text: 'Ready' });
  el.clear = make('button', { type: 'button', class: 'btn btn-sm btn-quiet', id: 'btn-clear', title: 'Clear the chat', text: 'Clear', disabled: true });
  el.empty = make('p', { class: 'k-meta chat-empty', id: 'chat-empty', text: 'Nothing said yet. Type a line below and press Enter.' });
  el.list = make('ol', { class: 'chat-list', id: 'chat-list', ariaLabel: 'Voice chat', tabIndex: 0 });
  // The newest line stays in view when the list gets shorter (the update banner comes in above it) or a line
  // grows (the fonts arrive, a reply's state words wrap), unless the player scrolled up to read an older one.
  el.list.addEventListener('scroll', () => {
    // Only the player's scrolling decides: not this page's own, nor the browser's as the chat changes height (both
    // may be told a frame later, when it is another height again).
    if (following || el.list.scrollTop === keptTop) return;
    if (shapeOf() !== shape) {
      keepEnd();
      return;
    }
    pinned = el.list.scrollTop + el.list.clientHeight >= el.list.scrollHeight - 8;
  }, { passive: true });
  // A smooth scroll to a new line aims where the end was when it started: when it ends, the end is caught up.
  // The player's own wheel, click or key takes over from it.
  el.list.addEventListener('scrollend', () => {
    if (!following) return;
    following = false;
    keepEnd();
  });
  for (const type of ['wheel', 'pointerdown', 'keydown']) {
    el.list.addEventListener(type, () => { following = false; }, { passive: true });
  }
  sizes = new ResizeObserver(keepEnd);
  sizes.observe(el.list);
  el.input = make('input', {
    class: 'composer-input', id: 'speak-input', type: 'text', maxLength: 2000, autocomplete: 'off', spellcheck: false,
    placeholder: 'Type a line for Kafka to say, then press Enter', ariaKeyshortcuts: 'Enter ArrowUp ArrowDown Escape',
  });
  // Stop takes Speak's place while she talks (one action at a time in the bar): a pill with her live level in it.
  el.stop = make('button', {
    type: 'button', class: 'btn btn-ghost stop-btn', id: 'btn-stop', disabled: true, ariaLabel: 'Stop speaking',
    ariaKeyshortcuts: 'Escape', title: 'Stop speaking (Esc)',
    html: '<span class="level" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span><span>Stop</span>',
  });
  el.speak = make('button', { type: 'button', class: 'btn btn-primary speak-btn', id: 'btn-speak', title: 'Speak this line (Enter)', html: `${PLAY_ICON}<span>Speak</span>` });

  const quick = make('div', { class: 'quick-row', role: 'group', ariaLabelledby: 'quick-label' },
    make('span', { class: 'quick-label', id: 'quick-label', text: 'Quick test' }),
    ...QUICK_TESTS.map((test, i) => make('button', { type: 'button', class: 'btn btn-chip', text: test.label, dataQuick: String(i) })));

  // The line counts: the frame's own #stats-line (js/main.js keeps writing to it by id), moved into the chat
  // log's header line beside Clear. Made here only if the frame has none.
  el.counts = document.getElementById('stats-line') || make('p', { id: 'stats-line' });
  el.counts.className = 'stats-line chat-counts';
  // The key hints, inside the dock at the input's right end (CSS shows them while it is focused and empty).
  const keys = make('span', { class: 'dock-keys', ariaHidden: 'true' },
    make('span', {}, make('kbd', { text: '\u2191' }), 'History'),
    make('span', {}, make('kbd', { text: 'Esc' }), 'Stop'));

  panel.append(
    make('h2', { class: 'k-title voice-title', text: title }),
    el.greeting,
    make('div', { class: 'greet-row' }, el.greet, el.nameLink),
    make('section', { class: 'chat', ariaLabelledby: 'chat-label' },
      make('div', { class: 'chat-head' },
        make('h3', { class: 'sr-only', id: 'chat-label', text: 'Voice chat' }), el.feedback, el.counts, el.clear),
      el.empty, el.list),
    quick,
    el.dock = make('div', { class: 'dock' },
      make('label', { class: 'sr-only', for: 'speak-input', text: 'A line for Kafka to say' }),
      make('div', { class: 'dock-field' }, el.input, keys), el.stop, el.speak),
  );
  // While she speaks, Speak hands its place to Stop; the keyboard follows if it was on Speak.
  el.levelBars = [...el.stop.querySelectorAll('.level i')];

  el.greet.addEventListener('click', playGreeting);
  el.speak.addEventListener('click', sendInput);
  el.stop.addEventListener('click', stop);
  el.clear.addEventListener('click', clearChat);
  quick.addEventListener('click', (e) => {
    const button = e.target.closest('[data-quick]');
    if (button) speakLine(QUICK_TESTS[Number(button.dataset.quick)].line(playerName));
  });
  el.input.addEventListener('keydown', onComposerKey);
  // The key hints show once the box has been used (a line typed): until then its whole placeholder says what it
  // is for, and the box has the keyboard as the tab opens.
  el.input.addEventListener('input', () => el.dock.classList.add('is-used'), { once: true });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && current) {
      e.preventDefault();
      stop();
    }
  });

  window.addEventListener('kafka:status', (e) => applyStatus(e.detail.status));
  window.addEventListener('kafka:name', (e) => {
    playerName = e.detail.name;
    el.nameLink.querySelector('.name-text').textContent = playerName || 'Your name';
  });
  el.nameLink.addEventListener('click', () => {
    const settings = document.getElementById('btn-settings');
    if (settings) settings.click();
  });
  window.addEventListener('kafka:voice', (e) => showLevel(e.detail));
  listen('voice://level', onLevel);
  listen('voice://done', onDone);
  // Kafka's first line, as the WPF app opens (helper-ui.ps1, after the window's start).
  const intro = addBubble({ player: false, sender: 'Kafka', text: 'Type a line below and press Enter to hear it in my voice, as WoW would, or click Play greeting above.' });
  intro.classList.add('is-intro');
  api.voiceInfo.then((info) => {
    voiceName = info.voice_name || voiceName;
    if (resting) showReady();
  });
  syncEmpty();
}

/** The tab opens: `focus` (a click, Ctrl+1) puts the keyboard in the composer, as the WPF app does. */
export function show({ focus = false } = {}) {
  if (focus) el.input.focus();
}

export function hide() {}

function applyStatus(next) {
  status = next;
  if (el.greeting.textContent !== next.greeting) el.greeting.textContent = next.greeting;
  if (resting) showReady();
}

/** A frame button's outcome (the name saved, Guide, Restart), in the feedback line. */
export function notice(text, tone) {
  setFeedback(text, tone);
}

// ---- Speaking ----

/** Says a line: the player's bubble, Kafka's answer naming her voice, and the speak mode. */
export async function speakLine(line) {
  const text = String(line || '').trim();
  if (!text) return;
  if (history[history.length - 1] !== text) history.push(text);
  historyAt = history.length;

  const speaker = (status && status.speaker) || { engine: '', colour: 'grey' };
  addBubble({ player: true, sender: playerName || 'You', text });
  const reply = addBubble({ player: false, sender: 'Kafka', text, speaker });
  setReplyState(reply, 'speaking...');
  setFeedback(speaker.engine ? `Speaking with ${speaker.engine}...` : 'Speaking...', toneOf(speaker.colour));

  const mine = { id: null, reply };
  current = mine;
  const hadSpeak = document.activeElement === el.speak;
  el.stop.disabled = false;
  if (hadSpeak) el.stop.focus();
  tellFrame(true, 0.1);
  try {
    const { id } = await api.call('speak', { text });
    mine.id = id;
    replies.set(id, reply);
    // Stop (or Esc) came before 'speak' answered: it may have found nothing to stop yet, so stop it now.
    if (mine.stopWanted && current === mine) stop();
    if (early.has(id)) {
      const done = early.get(id);
      early.delete(id);
      onDone(done);
    }
  } catch (err) {
    setReplyState(reply, 'not spoken');
    if (current === mine) finish();
    setFeedback(`Kafka could not speak: ${errorText(err)}. Run Kafka Doctor (Health tab).`, 'bad');
  }
}

function onLevel({ id, level }) {
  if (current && current.id === id) tellFrame(true, level);
}

function onDone(done) {
  const reply = replies.get(done.id);
  if (!reply) {
    // 'speak' has not answered yet: keep it for when it does (a few at most).
    early.set(done.id, done);
    if (early.size > 8) early.delete(early.keys().next().value);
    return;
  }
  replies.delete(done.id);
  const secs = Number(done.secs).toFixed(1);
  const words = {
    spoken: [`spoken in ${secs}s`, `Spoken in ${secs}s`, 'ok'],
    default_voice: [`spoken in ${secs}s, Windows voice`, "Kafka's voice is not installed: Windows' own voice spoke. The Health tab has the fix.", 'warn'],
    stopped: ['stopped', 'Speech stopped', 'muted'],
    failed: ['not spoken', 'Kafka could not speak. Run Kafka Doctor (Health tab).', 'bad'],
  }[done.outcome] || ['not spoken', 'Kafka could not speak. Run Kafka Doctor (Health tab).', 'bad'];
  // Its bubble may be gone (Clear while she spoke); the tab still leaves the speaking state.
  if (reply.isConnected) setReplyState(reply, words[0]);
  if (current && current.id === done.id) {
    finish();
    setFeedback(words[1], words[2]);
    if (done.outcome !== 'stopped') api.refresh();
  }
}

function finish() {
  current = null;
  // A disabled button drops the keyboard: it goes back to the composer instead.
  if (document.activeElement === el.stop) el.input.focus();
  el.stop.disabled = true;
  tellFrame(false, 0);
}

function stop() {
  if (!current) return;
  if (current.id === null) current.stopWanted = true;
  api.call('stop_speaking').catch((err) => console.warn('stop_speaking', err));
}

// Her live level in the Stop pill: five bars, each scaled by the level (about 15 updates a second while she
// speaks, from 'kafka:voice'); still at rest.
const BAR_SHAPE = [0.55, 0.85, 1, 0.8, 0.6];
function showLevel({ speaking, level }) {
  const k = speaking ? Math.max(0, Math.min(1, Number(level) || 0)) : 0;
  el.levelBars.forEach((bar, i) => {
    bar.style.transform = `scaleY(${(0.22 + 0.78 * k * BAR_SHAPE[i] * (0.75 + 0.25 * Math.random())).toFixed(3)})`;
  });
}

function tellFrame(speaking, level) {
  window.dispatchEvent(new CustomEvent('kafka:voice', { detail: { speaking, level } }));
}

async function playGreeting() {
  // A name still being typed is saved first, so the greeting always says the name in the box.
  await api.savePlayerName();
  speakLine(status ? status.greeting : '');
}

function sendInput() {
  const text = el.input.value.trim();
  if (!text) {
    el.input.focus();
    return;
  }
  el.input.value = '';
  speakLine(text);
  el.input.focus();
}

function onComposerKey(e) {
  if (e.isComposing) return;
  if (e.key === 'Enter') {
    e.preventDefault();
    sendInput();
  } else if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && history.length) {
    e.preventDefault();
    if (e.key === 'ArrowUp') {
      historyAt = Math.max(0, historyAt - 1);
      el.input.value = history[historyAt];
    } else if (historyAt < history.length - 1) {
      historyAt += 1;
      el.input.value = history[historyAt];
    } else {
      historyAt = history.length;
      el.input.value = '';
    }
    const end = el.input.value.length;
    el.input.setSelectionRange(end, end);
  }
}

// ---- The chat ----

function addBubble({ player, sender, text, speaker }) {
  const time = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
  const head = make('p', { class: 'bubble-head' }, make('span', { class: 'bubble-who', text: `${sender}  ${time}` }));
  if (speaker && speaker.engine) {
    head.append(make('span', { class: `bubble-voice tone-${toneOf(speaker.colour)}` },
      make('span', { class: 'sep', text: `  ${DOT}  ` }),
      make('span', { class: 'voice-dot', ariaHidden: 'true' }),
      speaker.engine));
  }
  const bubble = make('li', { class: `bubble ${player ? 'is-player' : 'is-kafka'}` }, head, make('p', { class: 'bubble-text', text }));
  el.list.append(bubble);
  syncEmpty();
  sizes.observe(bubble);
  // A new line always comes into view (the list's own scroll: the tab round it never moves); smoothly, when
  // there is a way to go, motion is welcome and the end of it is told (scrollend).
  pinned = true;
  const way = el.list.scrollHeight - el.list.clientHeight - el.list.scrollTop;
  following = way > 1 && 'onscrollend' in el.list && !matchMedia('(prefers-reduced-motion: reduce)').matches;
  el.list.scrollTo({ top: el.list.scrollHeight, behavior: following ? 'smooth' : 'instant' });
  return bubble;
}

const shapeOf = () => `${el.list.clientHeight} ${el.list.scrollHeight}`;

function keepEnd() {
  shape = shapeOf();
  if (!pinned || following) return;
  el.list.scrollTop = el.list.scrollHeight;
  keptTop = el.list.scrollTop;
}

function setReplyState(bubble, words) {
  let state = bubble.querySelector('.bubble-state');
  if (!state) {
    state = make('span', { class: 'bubble-state' });
    bubble.querySelector('.bubble-head').append(state);
  }
  state.textContent = `  ${DOT}  ${words}`;
  bubble.classList.toggle('is-live', words === 'speaking...');
}

function clearChat() {
  el.list.replaceChildren();
  sizes.disconnect();
  sizes.observe(el.list);
  pinned = true;
  syncEmpty();
  el.input.focus();
}

function syncEmpty() {
  const empty = el.list.children.length === 0;
  el.empty.hidden = !empty;
  el.list.hidden = empty;
  el.clear.disabled = empty;
}

/** The line above the chat before anything is said: the voice a line goes through, or that there is no server. */
function showReady() {
  const text = status && !status.online ? 'TTS server offline' : `Ready through '${voiceName}'`;
  if (el.feedback.textContent !== text) setFeedback(text);
  resting = true;
}

function setFeedback(text, tone = 'muted') {
  resting = false;
  el.feedback.textContent = text;
  el.feedback.className = `k-meta feedback tone-${tone}`;
  el.feedback.title = text;
}

/** A state colour as the text tone the kit names it. */
function toneOf(colour) {
  return { green: 'accent', amber: 'warn', red: 'bad', grey: 'muted' }[colour] || 'muted';
}

