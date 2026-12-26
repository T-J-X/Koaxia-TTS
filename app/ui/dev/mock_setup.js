// Preview answers for the installer's window (installer.html?screen=...), for tools/shot_installer.js. What each screen
// says comes from setup.json, which core's own code writes and checks (app/core/tests/mock_setup.rs).
//
//   screen=first|again|no-space|no-card   the Setup screen
//   screen=<a view of setup.json>         an install as it is then
// window.__setupMock: calls (what the page asked for), and view, which a test sets to another view's name to move on.

const params = new URLSearchParams(location.search);
const data = () => fetch(new URL('./setup.json', import.meta.url)).then((r) => r.json());
const ASKS = ['first', 'again', 'no-space', 'no-card', 'native-first', 'native-again', 'native-no-space'];

const screen = params.get('screen') || 'first';
const native = screen.startsWith('native-');
const mock = { calls: [], view: ASKS.includes(screen) ? null : screen, ready: null };
window.__setupMock = mock;

const LOG = [
  '[1/7] Checking the kit and this PC',
  'kit complete',
  'disk: 200 GB free on C:\\',
  'GPU: NVIDIA GeForce RTX 3070 Ti, driver 610.47, 8 GB',
  '[2/7] Files',
  'bridge: C:\\Program Files\\Koaxia TTS\\kafka_sapi.dll',
  'signed on this PC, and Windows trusts it',
  '[3/7] Python and PyTorch (from the kit, no download)',
  "copying the kit's Python to C:\\Program Files\\Koaxia TTS\\python",
  'Installing collected packages: numpy, torch, torchaudio, transformers, faster-qwen3-tts',
];

const NATIVE_LOG = [
  '[1/7] Checking the kit and free disk space',
  'disk: 8 GB free on C:\\',
  '[2/7] Copying files',
  '[3/7] Setting up the runtime and signing the voice',
];

const said = (name) => (args) => mock.calls.push([name, args]);

export const setupAnswers = {
  setup_info: async () => {
    const { info } = await data();
    const update = native ? info['native-update'] : info.update;
    return ASKS.includes(screen) ? info[screen] : { ...update, asks: params.has('asks') };
  },
  setup_view: async () => (mock.view ? (await data()).views[mock.view] : null),
  setup_pick_folder: async (args) => {
    said('pick')(args);
    return { folder: (await data()).info.picked, drives: [] };
  },
  setup_use_folder: async (args) => {
    said('use')(args);
    const { info } = await data();
    const folder = { ...info.picked, path: args.path };
    const drive = info[screen]?.drives?.find((item) => item.path === args.path);
    if (native && drive) folder.free = `${drive.free_gb} GB free on ${drive.name}`;
    return { folder, drives: [] };
  },
  setup_install: (args) => {
    said('install')(args);
    mock.view = 'permission';
    return null;
  },
  setup_retry: (args) => {
    said('retry')(args);
    mock.view = 'permission';
    return null;
  },
  setup_cancel: async (args) => {
    said('cancel')(args);
    return null;
  },
  setup_log: () => native ? NATIVE_LOG : LOG,
  setup_open: (args) => {
    said('open')(args);
    if (args.what === 'app' && mock.openApp) return mock.openApp();
    return null;
  },
  setup_close: (args) => {
    said('close')(args);
    return null;
  },
  setup_ready: ({ report }) => {
    mock.ready = report;
    return null;
  },
};
