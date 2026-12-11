// Answers for every command in a preview (not staged into the exe). The state comes from the page's URL:
// index.html?state=ready|loading|piper|offline&tab=voice|wow|health|models. tools/shot_app.js opens the page
// this way. A command with no answer here throws, so a new command must get its preview answer with it.
// Each cluster adds its commands' answers to ANSWERS (and server routes to ROUTES).

const params = new URLSearchParams(location.search);
export const STATES = ['ready', 'loading', 'piper', 'offline'];
export const state = STATES.includes(params.get('state')) ? params.get('state') : 'ready';

// What the health command answers in each state, checked against the Rust status logic by
// app/core/tests/mock_health.rs.
const healthData = fetch(new URL('./health.json', import.meta.url)).then((r) => r.json());

/** What the page told the host (for tools/shot_app.js to wait on and read). */
export const log = { ready: null, links: [], windowActions: [] };
window.__kafkaMock = log;

const APP_INFO = {
  name: 'True Kafka TTS',
  author: 'TJX',
  github: 'https://github.com/T-J-X/True-Kafka-TTS',
  app_version: '0.1.0',
  kit_tag: 'kit-v0.12.2',
  kit_version: 'Alpha 0.12.2',
  port: 41729,
  data_dir: '%LOCALAPPDATA%\\KafkaTTS',
};

// Server routes: 'METHOD /path' -> (body, query) => body. Missing: the call throws.
const ROUTES = {};

const ANSWERS = {
  app_info: () => APP_INFO,
  async health() {
    const data = await healthData;
    const s = data.states[state];
    return { status: s.status, health: s.health };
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
  async restart_server() {
    return { action: state === 'offline' ? 'Start' : 'Restart', how: 'direct' };
  },
  quit_app({ confirmed }) {
    log.windowActions.push(confirmed ? 'quit-confirmed' : 'quit');
    return { asked: false };
  },
  hide_to_tray() {
    log.windowActions.push('hide-to-tray');
    return null;
  },
  app_visibility: () => 'shown',
  async tray_state() {
    const s = (await healthData).states[state];
    const online = state !== 'offline';
    const items = [
      ['open', 'Open True Kafka TTS'], ['test_voice', 'Test voice'],
      ['server', online ? 'Restart server' : 'Start server'], ['free_vram', 'Free VRAM now'],
      ['check_updates', 'Check for updates'], ['doctor', 'Run Kafka Doctor'], ['logs', 'Open logs folder'],
      ['quit', 'Quit True Kafka TTS'],
    ].map(([id, label]) => ({ id, label, strong: id === 'open', rule_before: id === 'open' || id === 'quit' }));
    return {
      mode: params.get('mode') === 'confirm' ? 'confirm' : 'menu',
      header: `TRUE KAFKA TTS  \u00B7  ${APP_INFO.kit_version.toUpperCase()}`,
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
};

export async function answer(cmd, args) {
  const handler = ANSWERS[cmd];
  if (!handler) throw new Error(`mock: no answer for command ${cmd}`);
  // Commands answer asynchronously in the app too.
  await new Promise((resolve) => setTimeout(resolve, 0));
  return handler(args || {});
}

export function windowAction(action) {
  log.windowActions.push(action);
}

export function listen() {
  return () => {};
}
