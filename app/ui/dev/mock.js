// Answers for every command in a preview (not staged into the exe). The state comes from the page's URL:
// index.html?state=ready|loading|piper|offline&tab=voice|wow|health|models. tools/shot_app.js opens the page
// this way. A command with no answer here throws, so a new command must get its preview answer with it.
// Each cluster adds its commands' answers to ANSWERS (and server routes to ROUTES).
//
// Events the host emits (voice://level, voice://done, app://visibility) go through emit(); listen() hears them.
// How a spoken line plays is set on window.__kafkaMock.speech (tools/shot_app.js sets it):
//   'auto'    she speaks for about 1.5 s, then it is spoken (the default)
//   'instant' spoken at once
//   'hold'    she keeps speaking until Stop (for a screenshot while she speaks)

import { setupAnswers } from './mock_setup.js';

const params = new URLSearchParams(location.search);
export const STATES = ['ready', 'loading', 'piper', 'offline'];
export const state = STATES.includes(params.get('state')) ? params.get('state') : 'ready';

// What the health command answers in each state, checked against the Rust status logic by
// app/core/tests/mock_health.rs (with the greeting's name as "there").
const healthData = fetch(new URL('./health.json', import.meta.url)).then((r) => r.json());

/** What the page told the host (for tools/shot_app.js to wait on and read). */
export const log = { ready: null, links: [], windowActions: [], calls: [], speech: 'auto', spoken: [], tools: [] };
window.__kafkaMock = log;

// host::restart_server, from the page's button or the tray menu (window.__kafkaMock.trayRestart()):
// app://server begin, then done after window.__kafkaMock.serverMs (50 ms unless set) with how it started
// ('' when nothing could, from window.__kafkaMock.startHow).
async function hostRestart() {
  const action = state === 'offline' ? 'Start' : 'Restart';
  const how = log.startHow === undefined ? 'direct' : log.startHow;
  emit('app://server', { action, phase: 'begin' });
  await new Promise((resolve) => setTimeout(resolve, log.serverMs === undefined ? 50 : log.serverMs));
  emit('app://server', { action, phase: 'done', how });
  return { action, how };
}
log.trayRestart = hostRestart;

const native = params.get('own')?.startsWith('native-') || false;
const APP_INFO = {
  native,
  name: 'Koaxia TTS',
  author: 'TJX',
  github: 'https://github.com/T-J-X/Koaxia-TTS',
  app_version: '0.1.0',
  kit_tag: native ? 'kit-v0.100.0' : 'kit-v0.13.4',
  kit_version: native ? 'Beta 0.1.0' : 'Alpha 0.13.4',
  port: 41729,
  data_dir: '%LOCALAPPDATA%\\KafkaTTS',
};

// The registry as the preview has it.
const registry = { playerName: '', voiceName: 'Spoken Players Kafka', tokenKey: 'SpokenPlayers_kafka' };

// What the footer says in each state (what core's BridgeLog makes of bridge.log).
const BRIDGE = {
  ready: { wow: 'WoW: voice loaded', last: 'Last: Kafka (21:47)' },
  loading: { wow: 'WoW: voice loaded', last: 'Last: Kafka (21:12)' },
  piper: { wow: 'WoW: voice loaded', last: 'Last: Backup (20:58)' },
  offline: { wow: 'WoW: waiting', last: 'Last: none yet' },
};

// The update channel as the preview has it (HKCU UpdateChannel).
let updateChannel = 'alpha';
let downloadStarted = 0;   // when the preview's Download update was pressed (update_progress)
// index.html?engine=rust: the update runs in the exe itself (InstallerEngine rust), without a window of its own;
// ?updating=1: one runs already when the page is made; ?stopped=1: one stopped while there was no page
const rustUpdate = params.get('engine') === 'rust';
// ?downloading=35: get-kafka.ps1 is at 35% (for a page made again while it runs)
const downloadingAt = Number(params.get('downloading')) || 0;
function updateInfo() {
  const title = updateChannel === 'stable' ? 'Stable' : 'Alpha';
  return {
    channel: updateChannel,
    checking: { state: 'checking', title: `Checking for updates  ·  ${title} channel`, desc: 'Asking GitHub Releases for the newest kit...' },
    tooltip: `Check for updates (${updateChannel} channel)`,
    check_every_ms: 30 * 60 * 1000,
    updating: params.get('updating') === '1' ? { window: false, since_ms: Date.now() - 60000 } : null,
    stopped: params.get('stopped') === '1' ? 'could not reach GitHub: check the internet connection and try again' : null,
  };
}

// The WoW tab (C4): what wow_setup finds on the PC in each state (core's addon_step words for each).
const ADDON = {
  installed: {
    badge: 'INSTALLED', tone: 'ok', title: 'Addon ready', button: 'ADDON PAGE',
    text: 'Spoken Players is installed (retail, classic). Restart WoW, then pick Kafka in /sp. If you install or update the Voicepack, install Koaxia TTS again afterwards.',
  },
  wow: {
    badge: 'ADDON MISSING', tone: 'warn', title: 'Install the addon', button: 'INSTALL ADDON',
    text: 'WoW (retail) is here, but Spoken Players is not in Interface\\AddOns yet. Install it from CurseForge, then restart WoW. If you install or update the Voicepack, install Koaxia TTS again afterwards.',
  },
  none: {
    badge: 'ADDON NEEDED', tone: 'muted', title: 'Install the addon', button: 'CURSEFORGE',
    text: 'Install Spoken Players - Chat TTS from CurseForge. Already have it? Go to step 2. If you install or update the Voicepack, install Koaxia TTS again afterwards.',
  },
};
const WOW_FOUND = {
  ready: { addon: ADDON.installed, found: { wow_flavours: ['retail', 'classic'], addon_flavours: ['retail', 'classic'] } },
  loading: { addon: ADDON.wow, found: { wow_flavours: ['retail'], addon_flavours: [] } },
  piper: { addon: ADDON.installed, found: { wow_flavours: ['retail', 'classic'], addon_flavours: ['retail', 'classic'] } },
  offline: { addon: ADDON.none, found: { wow_flavours: [], addon_flavours: [] } },
};

// The Health tab (C4): the six checks as core's evaluate() words them, passing on a healthy PC; each state
// breaks some, so every look of a row is in the shots.
const AGAIN = 'install Koaxia TTS again (copy the line in Guide, paste it into PowerShell): it signs and registers the voice again';
const THUMB = '3F9A1C27B04E58D6A2C19E7F40B35D8C6E21A09B';
function voiceChecks(broken) {
  const name = registry.voiceName;
  const rows = [
    ['64-bit SAPI registered (WoW)', `'${name}' (${registry.tokenKey})`],
    ['Rust COM engine (kafka_sapi.dll)', 'C:\\Program Files\\Koaxia TTS\\kafka_sapi.dll'],
    ['Authenticode signature valid', 'Valid, CN=Kafka TTS voice (signed on this PC only)'],
    ['Per-PC signing cert trusted', `certificate ${THUMB} in Trusted Root and Trusted Publishers`],
    [`Windows lists '${name}'`, `as '${name}', one of 4 voices`],
    ['WoW allowed to list voices', 'no Wine key'],
  ];
  const checks = rows.map(([label, detail], i) => (broken[i]
    ? { label, level: 'problem', detail: broken[i][0], fix: broken[i][1] }
    : { label, level: 'ok', detail, fix: '' }));
  const passed = checks.filter((c) => c.level === 'ok').length;
  const summary = passed === 6
    ? { text: 'All 6 checks passed', tone: 'ok', passed }
    : { text: `${passed} of 6 checks passed. Run Kafka Doctor.`, tone: 'warn', passed };
  const arrow = '→';
  const pipeline = `Spoken Players ${arrow} 64-bit SAPI 5 ${arrow} signed kafka_sapi.dll ${arrow} 127.0.0.1:${APP_INFO.port} (Qwen / Piper)`;
  return { checks, summary, pipeline };
}
const CHECKS = {
  ready: {},
  loading: {},
  piper: {
    5: ["the registry key HKEY_CURRENT_USER\\Software\\Wine exists (some game tools add it): WoW then shows only 'enUS Male/Female'",
      'delete that key (Kafka Doctor offers to), then restart WoW'],
  },
  offline: {
    2: ['UnknownError: The certificate chain ends in a root certificate this PC does not trust. WoW keeps the voice silent', AGAIN],
    3: [`not in LocalMachine\\Root or LocalMachine\\TrustedPublisher: certificate ${THUMB}`, AGAIN],
  },
};

// The Models tab's and the live readout's answers in each state, made by the app's own code from what the server
// would say (checked by app/core/tests/mock_models.rs). Answers for one model or repo fall back to the first.
const modelsData = fetch(new URL('./models.json', import.meta.url)).then((r) => r.json());
const models = async () => (await modelsData).answers[state];
const pick = (map, key) => (key in map ? map[key] : Object.values(map)[0]);
// The host's refusals while only the kit's voices are allowed: the panel says so (hf_locked), and a card outside
// the kit is locked. window.__kafkaMock.hfOpen shows the tab as it is once the host allows Hugging Face again.
const opened = (panel) => (log.hfOpen ? { ...panel, hf_locked: null } : panel);
async function refuseHf() {
  const tip = opened((await models()).models_panel).hf_locked;
  if (tip) throw new Error(tip);
}
async function refuseOutsideKit(id) {
  const panel = opened((await models()).models_panel);
  const card = panel.cards.find((c) => c.id === id);
  if (panel.hf_locked && card && card.locked) throw new Error(panel.hf_locked);
}

// ?own=offered|incomplete: a voice of the player's own among the cards; ?own=card|processor: it is picked, and where it
// runs; ?own=loading|resting|backup|offline: it is picked and another voice speaks (the last with ?state=offline);
// ?own=python: there is one, and the server that runs cannot speak with it
// ?own=native-card|native-processor|native-personal and the other native-* scenes start with the included voice.
let ownVoice = params.get('own');
const own = async (which = ownVoice) => (which ? (await modelsData).own_voice[which] : null);

// server/tuning.rs in hundredths of the pace and tenths of a second. This file survives a model switch.
let speed = 95;
let pause = 3;
function voiceTuning({ change }) {
  if (log.tuningError) throw new Error(log.tuningError);
  switch (change) {
    case null: case undefined: break;
    case 'slower': speed = Math.max(70, speed - 5); break;
    case 'faster': speed = Math.min(130, speed + 5); break;
    case 'shorter': pause = Math.max(0, pause - 1); break;
    case 'longer': pause = Math.min(10, pause + 1); break;
    case 'recipe': speed = 95; pause = 3; break;
    default: throw new Error('Unknown voice adjustment');
  }
  return { speed: speed / 100, pause: pause / 10, speed_range: [0.7, 1.3], pause_range: [0, 1], recipe: speed === 95 && pause === 3 };
}

const hfMock = { repo: null, cancelled: false, reads: 0, panel: null };   // what a preview's clicks changed

// Server routes: 'METHOD /path' -> (body, query) => body. Missing: the call throws.
const ROUTES = {};

// ---- Events ----

const listeners = new Map();

/** Sends an event to the page as the host would. */
export function emit(event, payload) {
  for (const handler of listeners.get(event) || []) handler(payload);
}

export function listen(event, handler) {
  if (!listeners.has(event)) listeners.set(event, new Set());
  listeners.get(event).add(handler);
  return () => listeners.get(event).delete(handler);
}

// ---- The speak mode ----

let nextSpeakId = 1;
let speaking = null;   // { id, timer, ticks, started }

function endSpeech(outcome) {
  if (!speaking) return;
  const { id, timer, started } = speaking;
  clearInterval(timer);
  speaking = null;
  emit('voice://done', { id, secs: Math.round((performance.now() - started) / 100) / 10, outcome });
}

function startSpeech(text) {
  endSpeech('stopped');
  const id = nextSpeakId++;
  log.spoken.push(text);
  const mode = log.speech;
  const me = { id, ticks: 0, started: performance.now(), timer: 0 };
  speaking = me;
  // After 'speak' has answered, as the host's thread does.
  setTimeout(() => {
    if (speaking !== me) return;
    if (mode === 'instant') {
      endSpeech('spoken');
      return;
    }
    me.timer = setInterval(() => {
      me.ticks += 1;
      const level = mode === 'hold' ? 0.62 : 0.3 + 0.6 * Math.abs(Math.sin(me.ticks * 0.7));
      emit('voice://level', { id, level });
      if (mode !== 'hold' && me.ticks >= 23) endSpeech('spoken');
    }, 65);
  }, 10);
  return { id };
}

// The name as core's clean_player_name leaves it, near enough for a preview.
function cleanName(raw) {
  return String(raw).replace(/[‘’‚‛´`]/g, "'")
    .replace(/\{[^}]*\}|\[[^\]]*\]|<[^>]*>/g, ' ')
    .replace(/[\x00-\x1F\x7F{}[\]<>"]/g, '') // eslint-disable-line no-control-regex
    .replace(/\s+/g, ' ').trim().slice(0, 24).trim();
}

const ANSWERS = {
  ...setupAnswers,   // the installer's window (installer.html)
  app_info: () => ({ ...APP_INFO }),
  async health({ who }) {
    const data = await healthData;
    const s = (await own()) || data.states[state];
    const name = String(who || '').trim() || data.who;
    const status = { ...s.status, greeting: s.status.greeting.replace(`Hi ${data.who},`, `Hi ${name},`) };
    return { status, health: s.health };
  },
  ui_ready({ report }) {
    log.ready = report;
    return null;
  },
  open_link({ url }) {
    log.links.push(url);
    return null;
  },
  // The host's life (C2): Restart, Quit, the tray, and the tray menu window (tray.html?mode=menu|confirm).
  // As host::restart_server: app://server begin, then done with how it started ('' when nothing could).
  restart_server: () => hostRestart(),
  quit_app({ confirmed }) {
    log.windowActions.push(confirmed ? 'quit-confirmed' : 'quit');
    return { asked: false };
  },
  hide_to_tray() {
    log.windowActions.push('hide-to-tray');
    return null;
  },
  // ?visible=hidden: as the exe started with --minimized, before the tray shows the window.
  app_visibility: () => (params.get('visible') === 'hidden' ? 'hidden' : 'shown'),
  async tray_state() {
    const s = (await own()) || (await healthData).states[state];
    const online = state !== 'offline';
    const items = [
      ['open', 'Open Koaxia TTS'], ['test_voice', 'Test voice'],
      ['server', online ? 'Restart TTS server' : 'Start TTS server'], ['free_vram', s.status.sovits ? 'Unload the voice now' : 'Free VRAM now'],
      ['check_updates', 'Check for updates'], ['doctor', 'Run Kafka Doctor'], ['logs', 'Open logs folder'],
      ['quit', 'Quit Koaxia TTS'],
    ].map(([id, label]) => ({ id, label, strong: id === 'open', rule_before: id === 'quit' }));
    return {
      mode: params.get('mode') === 'confirm' ? 'confirm' : 'menu',
      header: `KOAXIA TTS  \u00B7  ${APP_INFO.kit_version.toUpperCase()}`,
      colour: s.status.colour,
      state_line: s.status.state_line,
      items,
    };
  },
  tray_layout({ width, height }) {
    log.tray = { width, height };
    return null;
  },
  tray_action({ id }) {
    log.windowActions.push(`tray:${id}`);
    return null;
  },
  tray_hide() {
    log.windowActions.push('tray-hide');
    return null;
  },
  server_call({ method, path, body }) {
    if (state === 'offline') throw new Error('the server is not reachable: connection refused');
    const [route, query = ''] = String(path).split('?');
    const handler = ROUTES[`${String(method).toUpperCase()} ${route}`];
    if (!handler) throw new Error(`mock: no answer for server_call ${method} ${path}`);
    return { status: 200, body: handler(body, new URLSearchParams(query)) };
  },

  // The Voice tab and the frame (C3).
  voice_info: () => ({ player_name: registry.playerName, voice_name: registry.voiceName, token_key: registry.tokenKey }),
  set_player_name({ name }) {
    registry.playerName = cleanName(name);
    return { name: registry.playerName };
  },
  speak({ text }) {
    const line = String(text || '').trim();
    if (!line) throw new Error('there is nothing to say');
    return startSpeech(line);
  },
  stop_speaking() {
    const was = Boolean(speaking);
    endSpeech('stopped');
    return was;
  },
  bridge_summary: () => BRIDGE[state],

  // The update check (C6). index.html?update=ready shows an update on the check at start; a check by hand
  // says "up to date" (or ready / failed with ?update=ready|failed). Words as kafka_app_core::update has them.
  update_info: () => updateInfo(),
  set_update_channel({ channel }) {
    updateChannel = channel === 'stable' ? 'stable' : 'alpha';
    return updateInfo();
  },
  // &check=held: the first check answers once window.__kafkaMock.letCheck() is called (tools/shot_app.js), as GitHub may be slow.
  async check_updates({ manual, dismissed }) {
    if (params.get('check') === 'held' && !log.letCheck) await new Promise((resolve) => { log.letCheck = resolve; });
    const mode = params.get('update') || 'current';
    const ch = updateChannel;
    const tooltip = `Check for updates (${ch} channel)`;
    if (mode === 'failed') {
      const banner = { state: 'failed', title: 'Update check failed', desc: 'Could not read GitHub Releases just now. Try again in a moment.' };
      return { channel: ch, banner: manual ? banner : null, available: null, tooltip, installed: APP_INFO.kit_version, failed: true };
    }
    if (mode === 'ready' || mode === 'unfinished') {   // unfinished: the exe's installer stopped part way
      const tag = native ? 'kit-v0.100.1' : 'kit-v0.13.5';
      const next = native ? 'Beta 0.1.1' : 'Alpha 0.13.5';
      const half = mode === 'unfinished';
      const offer = half ? `unfinished ${tag}` : tag;
      const show = manual || dismissed !== offer;
      const banner = {
        state: 'ready',
        title: `${half ? 'Install not finished' : 'Update ready'}  ·  ${next}`,
        desc: half ? 'The last install stopped part way. Download update finishes it.'
          : `You have ${APP_INFO.kit_version}. A fast update from the ${ch} channel keeps your voice model and settings.`,
      };
      return { channel: ch, banner: show ? banner : null, available: tag, offer, tooltip: `Update ready: ${next} (click to see it)`, installed: half ? '' : APP_INFO.kit_version, failed: false };
    }
    const banner = { state: 'current', title: `Up to date  ·  ${APP_INFO.kit_version}`, desc: `Nothing newer is ready on the ${ch} channel.` };
    return { channel: ch, banner: manual ? banner : null, available: null, tooltip, installed: APP_INFO.kit_version, failed: false };
  },
  download_update() {
    log.windowActions.push('download_update');
    downloadStarted = Date.now();
    return { window: !rustUpdate, since_ms: downloadStarted };
  },
  // get-kafka.ps1's progress file as kafka_app_core::kit_progress reads it: none until Download update, then
  // a kit download that runs through its stages over about 30 seconds (the same in every server state: the
  // download does not need the TTS server).
  // window.__kafkaMock.progress set: that answer, as written now, or null: nothing is written yet
  // (tools/shot_app.js holds one for a picture).
  update_progress() {
    if (log.progress !== undefined) return log.progress && { bytes: null, done: false, failed: false, closed: false, current: false, error: null, updated_ms: Date.now(), ...log.progress };
    if (!downloadStarted && downloadingAt) return { percent: downloadingAt, stage: 2, label: 'Downloading', bytes: [1_420_000_000, 3_330_000_000], done: false, failed: false, closed: false, current: false, error: null, updated_ms: Date.now() };
    if (!downloadStarted) return null;
    const t = (Date.now() - downloadStarted) / 1000;
    const total = 3_330_000_000;
    const at = (stage, label, percent, extra = {}) => ({
      percent, stage, label, bytes: null, done: false, failed: false, closed: false, current: false, error: null, updated_ms: Date.now(), ...extra,
    });
    if (t < 2) return at(1, 'Connecting', 2);
    if (t < 22) {
      const done = Math.round(total * Math.min(1, (t - 2) / 20));
      return at(2, 'Downloading', 5 + 70 * (done / total), { bytes: [done, total] });
    }
    if (t < 25) return at(3, 'Joining the parts', 76);
    if (t < 28) return at(4, 'Verifying', 86);
    if (t < 30) return at(5, 'Unpacking', 92);
    return at(5, 'Ready to install', 100, { done: true });
  },
  open_guide: () => null,

  // The WoW and Health tabs (C4).
  wow_setup: () => ({
    ...WOW_FOUND[state],
    voice_name: registry.voiceName,
    pick_text: `Type /sp in WoW chat and select '${registry.voiceName}'. It is also under Esc > Options > Accessibility > Text to Speech.`,
  }),
  edit_lexicon() {
    log.tools.push('lexicon');
    return null;
  },
  voice_checks: () => voiceChecks(CHECKS[state]),
  run_tool({ tool }) {
    if (!['doctor', 'console', 'logs', 'simulate'].includes(tool)) throw new Error(`unknown tool ${tool}`);
    log.tools.push(tool);
    return null;
  },

  // The Models tab and the live readout (C5).
  // The cards stay as a Use or a Remove left them (the server's list after it), as the server's would.
  models_panel: async () => opened(hfMock.panel || ((await own()) || (await models())).models_panel),
  async model_use({ id }) {
    if (ownVoice?.startsWith('native-')) {
      const card = (await own()).models_panel.cards.find((c) => c.id === id);
      if (!card?.enabled) throw new Error('This voice is unavailable');
      ownVoice = id === 'sovits-v2pro' ? 'native-card' : 'native-personal';
      return { ok: true, panel: (await own()).models_panel, note: null };
    }
    await refuseOutsideKit(id);
    const mine = id.startsWith('sovits-v2pro:') && await own('card');
    const answer = mine ? { ok: true, panel: mine.models_panel, note: null } : pick((await models()).model_use, id);
    if (!answer.panel) return answer;
    hfMock.panel = answer.panel;
    return { ...answer, panel: opened(answer.panel) };
  },
  async model_remove({ id }) {
    const answer = pick((await models()).model_remove, id);
    if (!answer.panel) return answer;
    hfMock.panel = answer.panel;
    return { ...answer, panel: opened(answer.panel) };
  },
  voice_settings: async () => ((await own()) || (await models())).voice_settings,
  voice_tuning: voiceTuning,
  set_stability: async ({ preset }) => pick((await models()).set_stability, preset),
  set_idle_unload: async ({ minutes }) => pick((await models()).set_idle_unload, String(minutes)),
  free_vram: async () => ((await own()) || (await models())).free_vram,
  hardware_line: async () => (await models()).hardware_line,
  // Only the kit's voices (0.13.1): as the host, these refuse with the hint the cards and the search show.
  async hf_search() {
    await refuseHf();
    return (await models()).hf_search;
  },
  hf_view: async () => (await models()).hf_search.view,
  async hf_download({ repo }) {
    await refuseHf();
    const a = await models();
    const answer = pick(a.hf_download, repo);
    if (answer.downloading) Object.assign(hfMock, { repo: Object.keys(a.hf_done)[0], cancelled: false, reads: 0 });
    return answer;
  },
  // A download a preview started runs for three reads (Cancel can be pressed), then finishes or is cancelled.
  async hf_status() {
    const a = await models();
    if (!hfMock.repo) return a.hf_status;
    if (!hfMock.cancelled && hfMock.reads++ < 3) return pick(a.hf_running, hfMock.repo);
    const ended = pick(hfMock.cancelled ? a.hf_cancelled : a.hf_done, hfMock.repo);
    hfMock.repo = null;
    return ended;
  },
  hf_cancel() {
    hfMock.cancelled = Boolean(hfMock.repo);
    return { cancelled: hfMock.cancelled };
  },
  async hf_use({ id }) {
    await refuseOutsideKit(id);
    return pick((await models()).hf_use, id);
  },
  system_stats: async () => ((await own()) || (await models())).system_stats,
  system_stats_pause: () => null,
};

export async function answer(cmd, args) {
  const handler = ANSWERS[cmd];
  if (!handler) throw new Error(`mock: no answer for command ${cmd}`);
  log.calls.push(cmd);
  // Commands answer asynchronously in the app too.
  await new Promise((resolve) => setTimeout(resolve, 0));
  return handler(args || {});
}

export function windowAction(action) {
  log.windowActions.push(action);
}
