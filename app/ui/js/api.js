// The page's one way out: call(cmd, args) runs a Tauri command in the app (window.__TAURI__, withGlobalTauri)
// and answers from dev/mock.js in previews (tools/shot_app.js). The page never calls the server itself: the
// server's guard refuses a browser on every route but /health, so every server call is a command.

const tauri = window.__TAURI__;

/** True inside the exe, false in a preview. */
export const inApp = Boolean(tauri && tauri.core && typeof tauri.core.invoke === 'function');

let mockModule = null;
function mock() {
  // dev/ is not staged into the exe, so this import only ever runs in a preview.
  if (!mockModule) mockModule = import('../dev/mock.js');
  return mockModule;
}

/** Runs a command and returns its answer (a rejected promise carries the command's error text). */
export async function call(cmd, args = {}) {
  if (inApp) return tauri.core.invoke(cmd, args);
  return (await mock()).answer(cmd, args);
}

/** A server route through the server_call command: { status, body }. */
export function server(method, path, body, timeoutMs) {
  const args = { method, path };
  if (body !== undefined) args.body = body;
  if (timeoutMs !== undefined) args.timeoutMs = timeoutMs;
  return call('server_call', args);
}

/** The window buttons: 'minimize', 'close' (the host decides what close does), 'hide', 'show'. */
export async function windowAction(action) {
  if (!inApp) return (await mock()).windowAction(action);
  const win = tauri.window.getCurrentWindow();
  switch (action) {
    case 'minimize': return win.minimize();
    case 'close': return win.close();
    case 'hide': return win.hide();
    case 'show': return win.show();
    default: throw new Error(`unknown window action ${action}`);
  }
}

/** A command's error as a sentence for the page. */
export function errorText(err) {
  return String((err && err.message) || err || 'unknown error');
}

/** Listens to an event the host emits; returns a function that stops listening. */
export async function listen(event, handler) {
  if (!inApp) return (await mock()).listen(event, handler);
  return tauri.event.listen(event, (e) => handler(e.payload));
}
