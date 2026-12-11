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
