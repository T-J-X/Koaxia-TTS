#!/usr/bin/env node
'use strict';
/*
 * Screenshots of the app's window (app/ui) with the preview answers of app/ui/dev/mock.js, for looking at the
 * UI without Windows, WebView2 or a running server.
 *
 *   node tools/shot_app.js [--state ready|loading|piper|offline|all] [--tab voice|wow|health|models|all]
 *                          [--out DIR] [--scale N] [--native]
 *
 * Defaults: every state and every tab, 1224x700 (the window), scale 1, DIR .ui-shots/app under the repo root
 * (git-ignored). Each picture is DIR/<state>-<tab>.png. The Voice tab also gets DIR/<state>-voice-chat.png (a
 * conversation, typed and clicked through the real composer) and, when ready, DIR/ready-voice-speaking.png
 * (while she speaks); each scene checks what the tab did (the bubbles, the voice they name, Stop and Esc). Its two
 * hero scenes take turns in the app: here it shows the microphone, and the penthouse in DIR/<state>-voice-penthouse.png.
 * The window is transparent round its rounded shell, so every PNG keeps its alpha; DIR/corners@2x.png shows
 * the shell's four corners at 2x over a dark and a light desktop, and the run checks that the margin is clear,
 * the corners are cut round and the edge light is there at that scale too.
 * The tray menu window (tray.html) is shot too, at the size it asks the host for: DIR/tray-<state>.png,
 * and the quit question as DIR/tray-confirm.png.
 * The WoW and Health tabs must fit the window with nothing cut short; WoW's two copy buttons are pressed
 * (DIR/<state>-wow-copied.png).
 * The Models tab also gets DIR/<state>-models-search.png (the search as it is once the host allows Hugging Face,
 * all rows), and its buttons are pressed: DIR/ready-models-actions.png, DIR/piper-models-refused.png.
 * --native runs just the included voice scenes, with and without a personal voice, on a graphics card,
 * on the processor, loading, resting, on backup, needing repair and offline before or after reading the catalog.
 * With SoVITS selected, DIR/ready-models-tuning.png shows a changed speed and pause before reset.
 * The frame's own scenes run on the Voice tab: DIR/<state>-frame-voices.png (the voice picker, with a rail hint)
 * and DIR/<state>-frame-settings.png; the update card gets a picture ready, starting, downloading and declined. In every
 * picture the shell's corners must not look like the magenta desktop tools/app_window_check.ps1 tests with.
 *
 * The page is served the way the exe serves it: from http://tauri.localhost/, with app/ui at the root and the
 * art listed in app/shell/ui-assets.txt from install/assets under assets/ (as app/shell/build.rs stages it).
 * Nothing is copied: every request is answered from disk, the page under the exe's content security policy.
 * Prints every console error, page error, failed or
 * missing file and any request that would leave the page, and exits 1 if there were any. A screenshot run
 * opens the page with ?shot=1, so the hero stage draws one still frame; the stage must be drawn on the GPU and
 * not be blank (window.__kafkaHero.probe()), and in the ready state every thread round her body must show for at
 * least half its length at rest (window.__kafkaHero.threads()), the threads drawn under her must be partly
 * hidden by her and the ones over her not at all (depth()), and on the Voice tab her voice must brighten the
 * threads and the frame pacing must hold (light(), pacing()). Last, the page as the app runs it, on
 * headless Chromium's software WebGL: the hero stage must stand still with the main thread idle.
 * Needs only the playwright package (and its Chromium).
 */

const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '..');
const UI = path.join(ROOT, 'app', 'ui');
const ASSETS = path.join(ROOT, 'install', 'assets');
const ASSET_LIST = path.join(ROOT, 'app', 'shell', 'ui-assets.txt');
const TAURI_CONF = path.join(ROOT, 'app', 'shell', 'tauri.conf.json');
const ORIGIN = 'http://tauri.localhost';
const STATES = ['ready', 'loading', 'piper', 'offline'];
const TABS = ['voice', 'wow', 'health', 'models'];
const WIDTH = 1224;
const HEIGHT = 700;

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.ico': 'image/x-icon',
  '.svg': 'image/svg+xml',
  '.ttf': 'font/ttf',
  '.wav': 'audio/wav',
};

function usage(code) {
  const text = 'usage: node tools/shot_app.js [--state ready|loading|piper|offline|all] ' +
    '[--tab voice|wow|health|models|all] [--out DIR] [--scale N] [--native]';
  (code ? console.error : console.log)(text);
  process.exit(code);
}

function parseArgs(argv) {
  const opts = { states: STATES, tabs: TABS, out: path.join(ROOT, '.ui-shots', 'app'), scale: 1 };
  for (let i = 0; i < argv.length; i++) {
    let [arg, value] = argv[i].split(/=(.*)/s);
    const next = () => (value !== undefined ? value : argv[++i]);
    if (arg === '--state') {
      const v = next();
      if (v !== 'all' && !STATES.includes(v)) usage(2);
      opts.states = v === 'all' ? STATES : [v];
    } else if (arg === '--tab') {
      const v = next();
      if (v !== 'all' && !TABS.includes(v)) usage(2);
      opts.tabs = v === 'all' ? TABS : [v];
    } else if (arg === '--native') {
      opts.native = true;
    } else if (arg === '--out') {
      const v = next();
      if (!v) usage(2);
      opts.out = path.resolve(v);
    } else if (arg === '--scale') {
      opts.scale = Number(next());
      if (!(opts.scale >= 1 && opts.scale <= 3)) usage(2);
    } else if (arg === '-h' || arg === '--help') {
      usage(0);
    } else {
      console.error(`unknown argument: ${argv[i]}`);
      usage(2);
    }
  }
  return opts;
}

// The patterns of app/shell/ui-assets.txt as regular expressions over paths relative to install/assets.
function assetPatterns() {
  return fs.readFileSync(ASSET_LIST, 'utf8').split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith('#'))
    .map((glob) => new RegExp(`^${glob.split('*').map((s) => s.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('[^/]*')}$`));
}

// The exe's content security policy (tauri.conf.json), so a page that would break in the app breaks here too.
function contentPolicy() {
  const csp = JSON.parse(fs.readFileSync(TAURI_CONF, 'utf8')).app.security.csp;
  return Object.entries(csp).map(([key, value]) => `${key} ${value}`).join('; ');
}

// The file a request maps to, or null: app/ui for the page, install/assets for listed art.
function fileFor(url, patterns) {
  let rel = decodeURIComponent(new URL(url).pathname).replace(/^\/+/, '');
  if (rel === '') rel = 'index.html';
  if (rel.split('/').some((part) => part === '..' || part === '')) return null;
  if (rel.startsWith('assets/')) {
    const art = rel.slice('assets/'.length);
    return patterns.some((re) => re.test(art)) ? path.join(ASSETS, art) : null;
  }
  return path.join(UI, rel);
}

// Which of the Voice tab's two hero scenes a page starts with: a note as js/hero/turns.js keeps it, unless there is one.
const VOICE_SCENES = { microphone: 'studio', penthouse: 'studio_penthouse' };
const startWithScene = (context, id) => context.addInitScript((scene) => {
  if (location.protocol !== 'about:' && !localStorage.getItem('koaxia-scene')) localStorage.setItem('koaxia-scene', JSON.stringify({ id: scene, since: Date.now() }));
}, id);

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  fs.mkdirSync(opts.out, { recursive: true });
  const patterns = assetPatterns();
  const policy = contentPolicy();
  const problems = [];
  const saved = [];
  // Scrollbars show, as in the app (Playwright hides them by default): a panel's bar and the room it takes are
  // part of the look.
  const browser = await chromium.launch({ ignoreDefaultArgs: ['--hide-scrollbars'] });

  // mode: 'menu' or 'confirm' (the tray menu window), 'update' (the window with an update ready, then the update
  // card driven through its buttons; 'update-rust': with the installer in the exe, which has no window of its own
  // while it downloads), 'penthouse' (the Voice tab with its other scene, looked at and not driven), or 'own-...' (the
  // tab with a voice of the player's own; the names are in app/ui/dev/mock.js).
  async function shoot(state, tab, mode) {
    const update = mode === 'update' || mode === 'update-rust';
    const penthouse = mode === 'penthouse';
    const native = mode?.startsWith('native-');
    const own = native ? mode : mode?.startsWith('own-') ? mode.slice(4) : '';
    const tray = mode === 'menu' || mode === 'confirm';
    const label = tray ? (mode === 'confirm' ? 'tray-confirm' : `tray-${state}`) : update ? `${state}-${mode}` : penthouse || own ? `${state}-${tab}-${mode}` : `${state}-${tab}`;
    const context = await browser.newContext({
      viewport: tray ? { width: 460, height: 640 } : { width: WIDTH, height: HEIGHT },
      deviceScaleFactor: opts.scale,
    });
    await startWithScene(context, penthouse ? VOICE_SCENES.penthouse : VOICE_SCENES.microphone);
    const page = await context.newPage();
    await page.route('**/*', async (route) => {
      const url = route.request().url();
      if (!url.startsWith(`${ORIGIN}/`)) {
        problems.push(`[${label}] request leaves the page: ${route.request().method()} ${url}`);
        return route.abort('blockedbyclient');
      }
      const file = fileFor(url, patterns);
      if (!file || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
        problems.push(`[${label}] no such file: ${url}`);
        return route.fulfill({ status: 404, body: 'not found' });
      }
      const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
      return route.fulfill({
        status: 200,
        headers: type.startsWith('text/html') ? { 'Content-Security-Policy': policy } : {},
        contentType: type,
        body: fs.readFileSync(file),
      });
    });
    page.on('console', (message) => {
      if (message.type() === 'error') problems.push(`[${label}] console error: ${message.text()}`);
    });
    page.on('pageerror', (error) => problems.push(`[${label}] page error: ${error.message}`));
    page.on('requestfailed', (request) => {
      const why = request.failure() ? request.failure().errorText : '';
      if (why !== 'net::ERR_BLOCKED_BY_CLIENT') problems.push(`[${label}] request failed: ${request.url()} ${why}`);
    });

    try {
      if (tray) {
        // The window is transparent round its card: so is the picture (the exe's CSP allows no added style).
        await page.goto(`${ORIGIN}/tray.html?state=${state}&mode=${mode}`, { waitUntil: 'load' });
        await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.tray, null, { timeout: 15000 });
        await page.evaluate(() => document.fonts.ready);
        const size = await page.evaluate(() => window.__kafkaMock.tray);
        const file = path.join(opts.out, `${label}.png`);
        await page.screenshot({ path: file, animations: 'disabled', omitBackground: true, clip: { x: 0, y: 0, width: size.width, height: size.height } });
        saved.push(file);
        return;
      }
      await page.goto(`${ORIGIN}/index.html?state=${state}&tab=${tab}&shot=1${update ? '&update=ready' : ''}${mode === 'update-rust' ? '&engine=rust' : ''}${own ? `&own=${own}` : ''}`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      await page.evaluate(() => document.fonts.ready);
      const report = await page.evaluate(() => window.__kafkaMock.ready);
      if (report.open_tab !== tab) problems.push(`[${label}] opened tab ${report.open_tab}, not ${tab}`);
      if (!report.fonts) problems.push(`[${label}] the fonts did not load`);
      if (!report.hero) problems.push(`[${label}] the hero art did not load`);
      if (report.panels !== TABS.length) problems.push(`[${label}] ${report.panels} panels, not ${TABS.length}`);
      await page.waitForTimeout(800);   // the hero's crossfade
      const stage = await page.evaluate(() => (window.__kafkaHero ? window.__kafkaHero.probe() : null));
      if (!stage) problems.push(`[${label}] no hero stage`);
      else if (stage.mode !== 'webgl') problems.push(`[${label}] the hero stage is a still picture, not drawn on the GPU`);
      else if (!(stage.lit > 0.3 && stage.spread > 0.03)) {
        problems.push(`[${label}] the hero canvas is blank (lit ${stage.lit}, spread ${stage.spread})`);
      } else if (stage.motion) problems.push(`[${label}] the hero stage moves in a screenshot run`);
      const scene = tab === 'voice' ? (penthouse ? VOICE_SCENES.penthouse : VOICE_SCENES.microphone) : `studio_${tab}`;
      if (stage && stage.scene !== scene) problems.push(`[${label}] the stage shows ${stage.scene}, not ${scene}`);
      // Native variants use the same scene. Check its geometry and pacing once per tab.
      const measureHero = state === 'ready' && (!native || mode === 'native-card');
      // The threads round her must show at rest (owner: they visibly intertwine with her): each lights at least
      // half the pixels it would light drawn over her for its whole length (what she and her props hide, it
      // does not light). A layout with both WoW rings behind the chair back scored 36%; now every ring is 63%
      // or more. Measured once per scene, in the ready state.
      if (measureHero) {
        const threads = await page.evaluate(() => window.__kafkaHero.threads());
        for (const t of threads) {
          if (t.body && t.visible < 0.5) {
            problems.push(`[${label}] thread ${t.id} shows for only ${Math.round(t.visible * 100)}% at rest`);
          }
        }
        console.log(`${label}: ${threads.map((t) => `${t.id} ${Math.round(t.visible * 100)}%`).join(', ')}`);
      }

      // The depth order: the stretches of the threads round her drawn under her are partly hidden by her, the
      // ones drawn over her not at all (each against the same stretches drawn over everything)
      if (measureHero) {
        const depth = await page.evaluate(() => window.__kafkaHero.depth());
        if (!depth || depth.near === null || depth.far === null) problems.push(`[${label}] no thread round her to measure the depth order on`);
        else if (!(depth.near >= 0.9)) problems.push(`[${label}] threads drawn over her are hidden (${JSON.stringify(depth)})`);
        else if (!(depth.far <= 0.5)) problems.push(`[${label}] threads drawn under her are not hidden by her (${JSON.stringify(depth)})`);
        else console.log(`${label}: depth: under her ${Math.round(depth.far * 100)}% shows, over her ${Math.round(depth.near * 100)}%`);
      }

      // Calm at rest, following her voice (the Voice tab, ready): speaking at 0.8 the threads light clearly
      // more of the stage than at rest. The frame pacing (the real scheduler against made-up refreshes,
      // owner 2026-12-14): one frame per refresh at 60, 75, 120 and 144 Hz, at rest and speaking, never
      // capped; 30 a second once capped; a renderer that cannot keep up (frames 35 or 40 ms apart) caps.
      if (measureHero && tab === 'voice' && !penthouse) {
        const rest = await page.evaluate(() => window.__kafkaHero.light(0));
        const loud = await page.evaluate(() => window.__kafkaHero.light(0.8));
        if (!(rest > 0)) problems.push(`[${label}] the threads light nothing to measure`);
        else if (!(loud >= rest * 1.15)) problems.push(`[${label}] her voice does not brighten the threads (${rest} -> ${loud} px)`);
        const pace = (o) => page.evaluate((opts) => window.__kafkaHero.pacing(opts), o);
        const cases = [
          ['rest, 60 Hz', { hz: 60, seconds: 4 }, (r) => Math.abs(r.perSecond - 60) <= 1 && !r.capped],
          ['speaking, 60 Hz', { hz: 60, seconds: 4, voice: 0.8 }, (r) => Math.abs(r.perSecond - 60) <= 1 && !r.capped],
          ['rest, 75 Hz', { hz: 75, seconds: 4 }, (r) => Math.abs(r.perSecond - 75) <= 1 && !r.capped],
          ['speaking, 75 Hz', { hz: 75, seconds: 4, voice: 0.8 }, (r) => Math.abs(r.perSecond - 75) <= 1 && !r.capped],
          ['rest, 120 Hz', { hz: 120, seconds: 4 }, (r) => Math.abs(r.perSecond - 120) <= 1 && !r.capped],
          ['speaking, 120 Hz', { hz: 120, seconds: 4, voice: 0.8 }, (r) => Math.abs(r.perSecond - 120) <= 1 && !r.capped],
          ['rest, 144 Hz', { hz: 144, seconds: 4 }, (r) => Math.abs(r.perSecond - 144) <= 1 && !r.capped],
          ['speaking, 144 Hz', { hz: 144, seconds: 4, voice: 0.8 }, (r) => Math.abs(r.perSecond - 144) <= 1 && !r.capped],
          // one stall (a scene's upload) does not cap a healthy renderer
          ['speaking, 60 Hz, one stall', { hz: 60, seconds: 4, voice: 0.8, stallMs: 400 }, (r) => !r.capped],
          ['speaking, 144 Hz, capped', { hz: 144, seconds: 4, voice: 0.8, capped: true }, (r) => Math.abs(r.perSecond - 30) <= 1 && r.capped],
          ['rest, 60 Hz, capped', { hz: 60, seconds: 4, capped: true }, (r) => Math.abs(r.perSecond - 30) <= 1 && r.capped],
          // the watchdog sets the cap itself: starts uncapped, ends capped, drawing every refresh (about 29/s)
          ['speaking, refreshes 35 ms apart', { hz: 1000 / 35, seconds: 4, voice: 0.8 }, (r) => r.capped && !r.slow && Math.abs(r.perSecond - 1000 / 35) <= 1.5],
          ['rest, refreshes 35 ms apart', { hz: 1000 / 35, seconds: 4 }, (r) => r.capped && !r.slow],
          ['speaking, refreshes 40 ms apart', { hz: 25, seconds: 4, voice: 0.8 }, (r) => r.capped && !r.slow],
        ];
        const seen = [];
        for (const [name, options, ok] of cases) {
          const r = await pace(options);
          seen.push(`${name} ${r ? r.perSecond.toFixed(1) : '?'}/s${r && r.capped ? ' capped' : ''}`);
          if (!r || !ok(r)) problems.push(`[${label}] frame pacing, ${name}: ${JSON.stringify(r)}`);
        }
        console.log(`${label}: threads light ${rest} px at rest, ${loud} px speaking; ${seen.join('; ')}`);
      }
      if (own && tab === 'health' && own !== 'native-cold' && (native || own === 'processor')) {
        await page.waitForFunction(() => document.querySelector('[data-tier="qwen"] .tier-text').textContent.includes('SoVITS'), null, { timeout: 10000 });
      }
      if (own && tab === 'models') {   // the readout comes round again once the page knows the server's state
        await page.waitForFunction(() => /Model |not running/.test(document.getElementById('live-model').textContent), null, { timeout: 5000 });
      }
      const file = path.join(opts.out, `${label}.png`);
      const picture = await page.screenshot({ path: file, animations: 'disabled', omitBackground: true });
      saved.push(file);
      await cornerColours(context, picture, label);
      await wholeRings(page, label);
      if (penthouse) return;   // (the tab's own work is checked with the microphone scene)
      if (own) {
        const cards = await page.locator('.model-card').allTextContents();
        if (cards.some((text) => /\b0 GB/.test(text))) problems.push(`[${label}] a card says 0 GB: ${cards.join(' | ')}`);
        const fit = await fitOf(page, tab);
        if (fit.over > 0 || fit.cut.length) problems.push(`[${label}] the tab does not fit: ${JSON.stringify(fit)}`);
        if (own === 'processor' || own === 'native-processor') {
          if (tab === 'health') {
            const title = await page.textContent('#tier-qwen-title');
            const detail = await page.textContent('[data-tier="qwen"] .tier-text');
            if (title !== 'Kafka (CPU)' || !detail.includes('on the processor')) problems.push(`[${label}] ${title}: ${detail}`);
          }
          // No page names the graphics card then, its hints included.
          const names = await page.evaluate(() => [...document.querySelectorAll('body, body *')].filter((n) => n.checkVisibility()).flatMap((n) =>
            [...n.childNodes].filter((c) => c.nodeType === 3).map((c) => c.textContent)
              .concat(['title', 'data-tip', 'aria-label', 'aria-description'].map((a) => n.getAttribute(a) || ''))).filter((t) => /RTX|NVIDIA/.test(t)));
          if (names.length) problems.push(`[${label}] it names the card: ${names.join(' | ')}`);
        }
        if (native) await nativeScene(page, label, tab, own);
        const picked = !['offered', 'incomplete', 'python'].includes(own);
        if (tab === 'models') {
          const row = await page.evaluate(() => ({ off: [...document.querySelectorAll('[data-kind="stability"]')].every((b) => b.disabled),
            on: Boolean(document.querySelector('[data-kind="stability"][aria-pressed="true"]')), free: document.getElementById('btn-free-vram').textContent }));
          const want = picked ? { off: true, on: false, free: 'Unload now' } : { off: false, on: true, free: 'Free VRAM now' };
          if (JSON.stringify(row) !== JSON.stringify(want)) problems.push(`[${label}] Voice stability and Unload: ${JSON.stringify(row)}`);
          if (await page.isVisible('.tuning-line') !== picked) problems.push(`[${label}] speed and pause must follow the selected model`);
          if (own === 'card' || own === 'offline') await tuningScenes(page, label, own === 'card');
        }
        if (own === 'offered') {
          await page.locator('.model-card').last().getByRole('button', { name: 'Use model' }).click();
          await page.waitForFunction(() => document.querySelector('.model-card:last-child').dataset.state === 'active', null, { timeout: 5000 });
          await page.waitForFunction(() => document.getElementById('tuning-speed').textContent === '0.95×', null, { timeout: 5000 });
          if (!await page.isVisible('.tuning-line')) problems.push(`[${label}] speed and pause missing after switching to SoVITS`);
        }
        return;
      }
      if (mode === 'update-rust') await rustUpdateScenes(page, label);
      else if (update) await updateScenes(page, label);
      else {
        if (tab === 'voice') await voiceScenes(page, state, label);
        if (tab === 'voice') await frameScenes(page, state, label);
        if (tab === 'voice' && state === 'ready') await cornerSheet(label);
        if (tab === 'voice' && state === 'ready') await hiddenStart(label);
        if (tab === 'wow') await wowScenes(page, state, label);
        if (tab === 'health') await healthScenes(page, label);
        if (tab === 'models') {
          await modelsScenes(page, state, label);
          await modelsActions(page, state, label);
        }
      }
    } catch (error) {
      problems.push(`[${label}] ${error.message.split('\n')[0]}`);
    } finally {
      await context.close();
    }
  }

  // The shell just inside each corner, at (32, 32) from the window's: tools/app_window_check.ps1 puts a magenta
  // desktop behind the real window and fails when that pixel looks like it (R > 70, B > 70, G < 60). Here it must
  // stay clear of that by a margin, so an edge light too strong fails now and not on Windows CI.
  async function cornerColours(context, png, label) {
    const sheet = await context.newPage();
    try {
      const pixels = await sheet.evaluate(async ({ data, w, h }) => {
        const img = new Image();
        img.src = `data:image/png;base64,${data}`;
        await img.decode();
        const canvas = document.createElement('canvas');
        canvas.width = img.width; canvas.height = img.height;
        const x = canvas.getContext('2d');
        x.drawImage(img, 0, 0);
        const k = img.width / w;
        return [['top left', 32, 32], ['top right', w - 33, 32], ['bottom left', 32, h - 33], ['bottom right', w - 33, h - 33]]
          .map(([name, px, py]) => [name, ...x.getImageData(Math.round(px * k), Math.round(py * k), 1, 1).data.slice(0, 3)]);
      }, { data: png.toString('base64'), w: WIDTH, h: HEIGHT });
      for (const [name, r, g, b] of pixels) {
        if (!(r <= 62 || b <= 62 || g >= 68)) {
          problems.push(`[${label}] the ${name} corner at (32, 32) is ${r},${g},${b}: too close to the magenta desktop of tools/app_window_check.ps1`);
        }
      }
    } finally {
      await sheet.close();
    }
  }

  // The update card and the top bar's update control (C6). An update found by the check at start shows the card
  // ready with Download update, in the column above the tab (nothing under it), and a pill that names the version.
  // Later puts it away and leaves the pill; the pill asks again by hand and the card is back; the channel button
  // switches to Stable. Download update fills the pill and the card's bar; every way it can end says so.
  async function updateScenes(page, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const text = (id) => page.evaluate((i) => document.getElementById(i).textContent, id);
    const banner = () => page.evaluate(() => {
      const el = document.getElementById('update-banner');
      const control = document.getElementById('btn-update');
      return { hidden: el.hidden, state: el.dataset.state, title: document.getElementById('update-title').textContent,
        dot: !document.getElementById('update-ready-dot').hidden,
        download: getComputedStyle(document.getElementById('update-download')).display !== 'none',
        later: document.getElementById('update-dismiss').textContent, version: document.getElementById('update-version').textContent,
        pill: document.getElementById('update-word').hidden ? '' : document.getElementById('update-word').textContent,
        name: control.getAttribute('aria-label') };
    });
    const still = () => page.waitForFunction(() => !document.querySelector('.update-slot.is-sliding'), null, { timeout: 5000 });
    const gone = () => page.waitForFunction(() => document.getElementById('update-banner').hidden, null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] Later does not close the card`));
    const offered = 'Update ready: 0.13.5';
    let b = await banner();
    if (b.hidden || b.state !== 'ready' || !b.download || !b.dot) {
      problems.push(`[${label}] an update at start did not show ready with Download update: ${JSON.stringify(b)}`);
    }
    check(b.pill === offered && b.name === offered, `the update control does not say "${offered}": ${JSON.stringify(b)}`);
    check(b.version === '0.13.5' && b.later === 'Later', `the card's badge or its Later: ${JSON.stringify(b)}`);
    // In the flow: the card is the column's width and the tab starts below it.
    const place = await page.evaluate(() => {
      const box = (s) => document.querySelector(s).getBoundingClientRect();
      const [card, panels, column, dock] = ['.update-banner', '#panels', '#column', '.dock'].map(box);
      const gap = [...document.querySelectorAll('.update-actions button')].filter((e) => e.offsetWidth).map((e) => e.getBoundingClientRect());
      return { width: card.width - column.width, below: panels.top - card.bottom, dock: column.bottom - dock.bottom,
        gaps: gap.slice(1).map((r, i) => Math.round(r.left - gap[i].right)) };
    });
    check(Math.abs(place.width) < 1 && place.below >= 8 && place.dock >= -1, `the card does not sit above the tab: ${JSON.stringify(place)}`);
    check(place.gaps.length === 2 && place.gaps.every((g) => g >= 12), `the card's buttons are ${place.gaps} px apart (want 12 or more)`);
    const maps = () => page.evaluate(() => document.querySelectorAll('.lens-defs filter').length);

    await page.click('#update-dismiss');
    await gone();
    b = await banner();
    if (!b.hidden || !b.dot) problems.push(`[${label}] Later left the card, or took the top bar's dot: ${JSON.stringify(b)}`);
    check(b.pill === offered, 'the pill went with the card');
    check(await page.evaluate(() => document.activeElement.id) === 'btn-update', 'Later does not hand the keyboard to the update control');
    // Typing goes on while the card opens over the tab (a check on its own finds the update again).
    const before = await maps();
    await page.focus('#speak-input');
    await page.keyboard.type('For the');
    await page.click('#btn-update');
    await page.waitForFunction(() => !document.getElementById('update-banner').hidden);
    await page.focus('#speak-input');
    await page.keyboard.type(' Horde!', { delay: 25 });
    await still();
    check(await page.evaluate(() => document.activeElement.id === 'speak-input' && document.activeElement.value === 'For the Horde!'),
      'the card opening disturbed typing in the message box');
    await page.fill('#speak-input', '');
    check(await maps() === before, `opening the card and typing built ${await maps() - before} button lens map(s) again`);

    await page.click('#update-channel');
    await page.waitForFunction(() => /Stable/i.test(document.getElementById('update-channel').textContent));
    await page.waitForFunction(() => window.__kafkaMock.calls.filter((c) => c === 'check_updates').length >= 3);
    await page.waitForFunction(() => /ready/i.test(document.getElementById('update-title').textContent));
    b = await banner();
    if (b.state !== 'ready') problems.push(`[${label}] a check by hand on the stable channel: ${JSON.stringify(b)}`);
    await still();
    // Keep the preview at Connecting through the screenshot and the automatic check. On a busy runner the
    // screenshot alone can take longer than the preview's two seconds before it moves on to Downloading.
    const at = (progress) => page.evaluate((p) => { window.__kafkaMock.progress = p; }, progress);
    await at({ percent: 2, stage: 1, label: 'Connecting' });
    // By keyboard: the button rests, and the keyboard stays on the card (not on <body>)
    await page.focus('#update-download');
    await page.keyboard.press('Enter');
    const started = await page.waitForFunction(() => window.__kafkaMock.windowActions.includes('download_update') &&
      document.getElementById('update-download').disabled, null, { timeout: 5000 }).then(() => true, () => false);
    if (!started) problems.push(`[${label}] Download update did not call download_update and rest its button`);
    await page.waitForFunction(() => document.getElementById('update-title').textContent === 'Update starting', null, { timeout: 5000 }).catch(() => {});
    const focused = await page.evaluate(() => document.activeElement && document.activeElement.id);
    if (focused !== 'update-channel') problems.push(`[${label}] after Download update the keyboard went to ${focused || 'the page'}`);
    b = await banner();
    const said = await page.evaluate(() => ({ title: document.getElementById('update-title').textContent,
      desc: document.getElementById('update-desc').textContent, bar: !document.getElementById('update-progress').hidden,
      tip: document.getElementById('update-desc').title || document.getElementById('update-desc').dataset.tip || '' }));
    // The bar stands where Download was (approved): the button is not there to press, and stays disabled too.
    if (b.state !== 'ready' || b.download || !said.bar || said.title !== 'Update starting' || said.tip !== said.desc) {
      problems.push(`[${label}] after Download update: the card titled 'Update starting' with its bar, its tooltip the new line: ${JSON.stringify({ ...b, ...said })}`);
    }
    await still();
    const file = path.join(opts.out, `${label}-started.png`);
    await page.screenshot({ path: file, animations: 'disabled', omitBackground: true });
    saved.push(file);
    // The button rests (no second installer) until a check by hand shows the banner again
    await page.waitForTimeout(300);
    if (!(await page.evaluate(() => document.getElementById('update-download').disabled))) {
      problems.push(`[${label}] Download update can start a second installer`);
    }
    // A check on its own (the 30-minute timer) does not offer Download again while the update starts
    await page.evaluate(() => window.__kafkaUpdateCheck(false));
    await page.waitForTimeout(200);
    const same = await page.evaluate(() => ({ disabled: document.getElementById('update-download').disabled,
      title: document.getElementById('update-title').textContent }));
    if (!same.disabled || same.title !== 'Update starting') {
      problems.push(`[${label}] a check on its own offered Download again while the update starts: ${JSON.stringify(same)}`);
    }
    // While it downloads the pill says how far it is, and so does its name.
    await at({ percent: 35, stage: 2, label: 'Downloading', bytes: [1_420_000_000, 3_330_000_000] });
    await page.waitForFunction(() => /35%/.test(document.getElementById('update-word').textContent), null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] the pill does not follow the download`));
    b = await banner();
    check(b.pill === 'Downloading 35%' && b.name === 'Downloading 35%', `the pill while downloading: ${JSON.stringify(b)}`);
    check(b.title === 'Downloading 0.13.5' && /1\.4 of 3\.3 GB/.test(await text('update-step')), `the card while downloading: ${JSON.stringify(b)}`);
    await page.waitForTimeout(700);   // the bar's own move
    await page.mouse.move(700, 660);
    const loading = path.join(opts.out, `${label}-downloading.png`);
    await page.screenshot({ path: loading, animations: 'disabled', omitBackground: true });
    saved.push(loading);

    // The update runs: put away, its card comes back from the pill as it was, and nothing starts again.
    const starts = () => page.evaluate(() => window.__kafkaMock.windowActions.filter((c) => c === 'download_update').length);
    const running = await starts();
    await page.click('#update-dismiss');
    await gone();
    check((await banner()).pill === 'Downloading 35%', 'Later took the running download from the pill');
    await page.click('#btn-update');
    await still();
    b = await banner();
    check(!b.hidden && !b.download && b.title === 'Downloading 0.13.5' && b.pill === 'Downloading 35%' && await starts() === running &&
      await page.evaluate(() => !document.getElementById('update-progress').hidden), `the pill of a running update: ${JSON.stringify(b)}`);
    // The game still runs when the kit is ready: the card says what to do, in words that fit the pill too.
    await at({ percent: 97, stage: 5, label: 'Ready: close World of Warcraft to install it' });
    await page.waitForFunction(() => document.getElementById('update-title').textContent === 'Close World of Warcraft to install', null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] an update that waits for the game does not say so`));
    check((await banner()).pill === 'Ready: close WoW', `the pill while it waits for the game: ${JSON.stringify(await banner())}`);

    const saysNow = (title, what) => page.waitForFunction((t) => document.getElementById('update-title').textContent === t, title, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] an update that ${what} does not say "${title}"`));
    // Once it has ended (or not moved for a while: its window closed without a word), a check by hand offers it as new.
    const again = async (what) => {
      await page.click('#btn-update');
      const back = await page.waitForFunction(() => document.getElementById('update-download').textContent === 'Download update' &&
        !document.getElementById('update-download').disabled && /ready/i.test(document.getElementById('update-title').textContent),
      null, { timeout: 5000 }).then(() => true, () => false);
      if (!back) problems.push(`[${label}] a check by hand did not offer Download update again (${what})`);
      await still();
      b = await banner();
      check(b.download && b.pill === offered && await page.evaluate(() => document.getElementById('update-progress').hidden),
        `after a check by hand (${what}): ${JSON.stringify(b)}`);
    };
    // get-kafka.ps1 says nothing for minutes while it checks and unpacks, or waits for the game to close: that is not an
    // end. After a few minutes the card points at its window; a press on the pill still starts nothing.
    const freeze = (progress) => page.evaluate((p) => {
      window.__later = 0;
      window.__kafkaMock.progress = { ...p, updated_ms: Date.now() };   // (written now, and never again)
    }, progress);
    await page.evaluate(() => {
      window.__later = 0;
      const now = Date.now.bind(Date);
      Date.now = () => now() + window.__later;
    });
    const later = (minutes) => page.evaluate((m) => { window.__later = m * 60 * 1000; }, minutes);
    await freeze({ percent: 92, stage: 5, label: 'Unpacking' });
    await page.waitForTimeout(900);
    await later(5);
    await saysNow('Look at the download window', 'waits in its window');
    const waiting = await starts();
    await page.click('#btn-update');
    await page.waitForTimeout(200);
    b = await banner();
    check(!b.download && b.pill === 'Unpacking 92%' && await starts() === waiting, `the pill while the download window waits: ${JSON.stringify(b)}`);
    await freeze({ percent: 36, stage: 2, label: 'Downloading', bytes: [1_500_000_000, 3_330_000_000] });
    await page.waitForTimeout(900);
    await later(2);
    await again('no bytes have come for two minutes');

    // Each way it can stop: the card says why and stays (a check on its own does not take it away) with Try again,
    // which starts it once more. Once the kit is ready its installer has the next word: Windows told No is one of them.
    const ready = { percent: 100, stage: 5, label: 'Ready to install', done: true };
    const no = 'the installer needs administrator rights, and Windows did not give them (No was clicked?)';
    for (const [what, first, end, title, why] of [
      ['failed', null, { percent: 40, stage: 2, label: 'Download stopped', failed: true }, 'Update stopped', /download window says why/],
      ['was closed', null, { percent: 40, stage: 2, label: 'Closed', closed: true }, 'Update stopped', /window was closed before it finished/],
      ['was declined', ready, { percent: 100, stage: 5, label: 'Download stopped', failed: true, error: no }, 'Update not installed', /^The installer needs administrator rights.*\.$/],
    ]) {
      await at(first || end);
      await page.click('#update-download');
      if (first) {
        await saysNow('Update downloaded', 'is ready to install');
        b = await banner();
        check(b.pill === 'Ready to install' && b.name === 'Ready to install', `the pill of an update that is ready to install: ${JSON.stringify(b)}`);
        // Put away meanwhile, the card comes back when the update stops: the player asked for it.
        await page.click('#update-dismiss');
        await gone();
        await at(end);
      }
      await saysNow(title, what);
      await still();
      await page.evaluate(() => window.__kafkaUpdateCheck(false));
      await page.waitForTimeout(150);
      const now = await page.evaluate(() => ({ word: document.getElementById('update-download').textContent, off: document.getElementById('update-download').disabled,
        why: document.getElementById('update-desc').textContent, bar: !document.getElementById('update-progress').hidden,
        pill: document.getElementById('update-word').textContent, card: !document.getElementById('update-banner').hidden }));
      check(now.card && now.word === 'Try again' && !now.off && !now.bar && why.test(now.why) && now.pill === offered,
        `an update that ${what}: ${JSON.stringify(now)}`);
      if (first) {
        const declined = path.join(opts.out, `${label}-declined.png`);
        await page.screenshot({ path: declined, animations: 'disabled', omitBackground: true });
        saved.push(declined);
      }
      const before = await starts();
      await at({ percent: 41, stage: 2, label: 'Downloading' });
      await page.focus('#update-download');
      await page.keyboard.press('Enter');
      await saysNow('Downloading 0.13.5', `${what} and is tried again`);
      check(await starts() === before + 1, `Try again after an update that ${what} started ${await starts() - before} download(s)`);
      await at({ percent: 41, stage: 2, label: 'Closed', closed: true });
      await saysNow('Update stopped', 'was tried again and closed');
      await again(what);
    }
    // The page is made again (five minutes in the tray let it go). The card that was put away stays away, and an update
    // that runs in its own window is still followed.
    await page.click('#update-dismiss');
    await gone();
    await page.evaluate(() => localStorage.setItem('koaxia-update', JSON.stringify({ ...JSON.parse(localStorage.getItem('koaxia-update')), started: performance.timeOrigin + performance.now() })));   // (the clock itself: Date.now is moved on above)
    await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1&update=ready&downloading=35&check=held`, { waitUntil: 'load' });
    await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
    await page.waitForFunction(() => document.getElementById('update-word').textContent === 'Downloading 35%', null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] a page made again forgets the update that runs`));
    b = await banner();
    check(b.hidden && b.pill === 'Downloading 35%', `a page made again brings the card back, or loses the download: ${JSON.stringify(b)}`);
    await page.click('#btn-update');
    await still();
    b = await banner();
    check(!b.hidden && !b.download && b.title === 'Downloading', `the pill of an update followed again: ${JSON.stringify(b)}`);
    // GitHub names the newest version after that: the card has it at once, not with the next news of the download.
    await page.evaluate(() => { window.__kafkaMock.progress = null; window.__kafkaMock.letCheck(); });
    await page.waitForFunction(() => document.getElementById('update-version').textContent === '0.13.5', null, { timeout: 5000 });
    await still();
    b = await banner();
    check(!b.hidden && !b.download && b.title === 'Downloading 0.13.5' && b.pill === 'Downloading 35%', `the version of an update followed again: ${JSON.stringify(b)}`);
    await page.evaluate(() => { delete window.__kafkaMock.progress; });

    // With reduced motion the card goes at once, with no slide.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const atOnce = await page.evaluate(() => {
      document.getElementById('update-dismiss').click();
      return document.getElementById('update-banner').hidden && !document.querySelector('.update-slot.is-sliding');
    });
    check(atOnce, 'with reduced motion the card still slides');
  }

  // Download update with the installer in the exe (InstallerEngine rust): it has no download window, so the card is the
  // only place that says how it goes. window.__kafkaMock.progress is what the host answers to update_progress.
  async function rustUpdateScenes(page, label) {
    const card = () => page.evaluate(() => {
      const button = document.getElementById('update-download');
      return { hidden: document.getElementById('update-banner').hidden, title: document.getElementById('update-title').textContent,
        desc: document.getElementById('update-desc').textContent, step: document.getElementById('update-step').textContent,
        pill: document.getElementById('update-word').textContent, bar: !document.getElementById('update-progress').hidden, word: button.textContent,
        offered: getComputedStyle(button).display !== 'none' && !button.disabled };
    });
    const until = (what, test) => page.waitForFunction(test, null, { timeout: 5000 })
      .catch(async () => problems.push(`[${label}] ${what}: ${JSON.stringify(await card())}`));
    const host = (progress) => page.evaluate((p) => { window.__kafkaMock.progress = p && { percent: 0, stage: 2, label: 'Downloading', ...p }; }, progress);
    const asked = () => page.evaluate(() => window.__kafkaMock.calls.filter((c) => c === 'update_progress').length);
    const later = (minutes) => page.evaluate((m) => {
      const now = Date.now.bind(Date);
      Date.now = () => now() + m * 60 * 1000;
    }, minutes);

    await host(null);   // nothing is written yet: Windows asks
    await page.click('#update-download');
    await until('Download update does not say to click Yes when Windows asks', () => document.getElementById('update-title').textContent === 'Update starting' &&
      /Click Yes when Windows asks/.test(document.getElementById('update-desc').textContent));
    let c = await card();
    if (/window/i.test(c.desc.replace('Windows', '')) || !c.bar || c.offered) problems.push(`[${label}] a started update: ${JSON.stringify(c)}`);
    await host({ percent: 40, bytes: [3.1e9, 7.3e9] });
    await until('the download is not followed', () => /3\.1 of 7\.3 GB/.test(document.getElementById('update-step').textContent) &&
      !/Click Yes/.test(document.getElementById('update-desc').textContent));
    // A full kit takes longer than half an hour on many connections.
    await later(45);
    const before = await asked();
    await page.waitForTimeout(2500);
    if ((await asked()) < before + 2) problems.push(`[${label}] the card stops following a download after half an hour`);
    // It is ready and the game still runs: written once, and then nothing for as long as the player plays.
    await page.evaluate(() => { window.__kafkaMock.progress = { percent: 97, stage: 5, label: 'Ready: close World of Warcraft to install it', updated_ms: Date.now() }; });
    const ready = () => document.getElementById('update-title').textContent === 'Close World of Warcraft to install';
    await until('an update that is ready does not ask to close the game', ready);
    await later(31);
    const waits = await asked();
    await page.waitForTimeout(2500);
    c = await card();
    if ((await asked()) < waits + 2 || c.title !== 'Close World of Warcraft to install' || c.offered) problems.push(`[${label}] an update that waits for the game for half an hour: ${JSON.stringify(c)}`);
    // The full kit after all, and a connection that is gone: the amount is still there to read.
    for (const [words, size, amount] of [
      ['Full kit', 7.3e9, '7.3 of 7.3 GB'], ['Reconnecting', 7.3e9, '7.3 of 7.3 GB'],
      ['Reconnecting', 999.9e6, '999.9 of 999.9 MB'],
    ]) {
      await host({ percent: 100, bytes: [size, size], label: words });
      // The amount can stay the same through a reconnect. Wait for the new stage before measuring its text.
      await page.waitForFunction(([stage, count]) => {
        const line = document.getElementById('update-step').textContent;
        return line.startsWith(stage) && line.includes(count);
      }, [words, amount], { timeout: 5000 }).catch(() => problems.push(`[${label}] "${words}" with ${amount} is not shown`));
      const cut = await page.evaluate(() => { const el = document.getElementById('update-step'); return el.scrollWidth > el.clientWidth; });
      if (cut) problems.push(`[${label}] the line of the download is cut after "${words}"`);
    }
    // The pill never offers a second one while this one runs, however long ago it last moved.
    await page.click('#btn-update');
    c = await card();
    if (c.offered || c.hidden || !/^Downloading/.test(c.title)) problems.push(`[${label}] the pill of a running update: ${JSON.stringify(c)}`);

    // It stops: why, and Try again.
    const why = 'not enough room on C: the update needs about 16 GB free and there is 9 GB. Empty the Recycle Bin or delete what you do not need, then try again: it carries on where it stopped';
    await host({ failed: true, label: 'Download stopped', error: why });
    await until('a stopped update does not say why', () => /^Not enough room on C:.*stopped\.$/.test(document.getElementById('update-desc').textContent));
    c = await card();
    if (c.title !== 'Update stopped' || !c.offered || c.word !== 'Try again' || c.bar || /internet|own window/i.test(`${c.desc} ${c.step}`)) {
      problems.push(`[${label}] a stopped update must say only why, and offer Try again: ${JSON.stringify(c)}`);
    }
    await page.waitForFunction(() => !document.querySelector('.update-slot.is-sliding'));
    const file = path.join(opts.out, `${label}-stopped.png`);
    await page.screenshot({ path: file, animations: 'disabled', omitBackground: true });
    saved.push(file);
    await host(null);
    await page.click('#update-download');
    await until('Try again does not start it again', () => document.getElementById('update-title').textContent === 'Update starting' &&
      window.__kafkaMock.windowActions.filter((a) => a === 'download_update').length === 2);

    // Its installer has started. It closes this app; if it stops before that, the update is offered again.
    await host({ percent: 100, stage: 5, label: 'Ready to install', done: true });
    await until('the finished download does not say the installer opens', () => document.getElementById('update-title').textContent === 'Update downloaded');
    c = await card();
    if (c.offered || /Click Yes/.test(c.desc)) problems.push(`[${label}] while its installer opens: ${JSON.stringify(c)}`);
    await later(2);
    await until('Try again does not come when the installer did not close the app', () => !document.getElementById('update-download').disabled &&
      document.getElementById('update-title').textContent === 'Update not installed');

    // The page is made again (five minutes in the tray let it go) while the update runs: it is followed at once.
    await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1&update=ready&engine=rust&updating=1`, { waitUntil: 'load' });
    await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
    await host({ percent: 60, bytes: [5.5e9, 7.3e9] });
    await until('a page made again forgets the running update', () => /5\.5 of 7\.3 GB/.test(document.getElementById('update-step').textContent) &&
      document.getElementById('update-title').textContent === 'Downloading 0.13.5');
    c = await card();
    if (c.offered || c.hidden || c.pill !== 'Downloading 60%') problems.push(`[${label}] a running update on a page made again: ${JSON.stringify(c)}`);
    // It stopped while there was no page to say so.
    await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1&update=ready&engine=rust&stopped=1`, { waitUntil: 'load' });
    await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
    await until('a page made again does not say why the update stopped', () => document.getElementById('update-title').textContent === 'Update stopped' &&
      /^Could not reach GitHub/.test(document.getElementById('update-desc').textContent));
    c = await card();
    if (!c.offered || c.word !== 'Try again' || c.bar) problems.push(`[${label}] a page made again after a stop: ${JSON.stringify(c)}`);

    // Its card is put away while it runs, and then its installer stops part way: the app that is opened next says so. Later
    // on that puts it away in turn.
    const again = async (query) => {
      await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1&engine=rust&${query}`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      await page.waitForFunction(() => document.getElementById('update-word').textContent, null, { timeout: 5000 });
      await page.waitForTimeout(400);
    };
    await again('update=ready&updating=1&downloading=35');
    await page.click('#btn-update');   // (by hand: the card that was put away above is here again)
    await until('the running update has no card', () => !document.getElementById('update-banner').hidden && document.getElementById('update-download').disabled);
    await page.click('#update-dismiss');
    await again('update=unfinished');
    c = await card();
    if (c.hidden || !/^Install not finished/.test(c.title) || !c.offered) problems.push(`[${label}] an install that stopped part way after its card was put away: ${JSON.stringify(c)}`);
    await page.click('#update-dismiss');
    await again('update=unfinished');
    c = await card();
    if (!c.hidden || c.pill !== 'Update ready: 0.13.5') problems.push(`[${label}] Later on an install that is not finished: ${JSON.stringify(c)}`);
  }

  // No focus ring is cut: each control on the page is given the keyboard's focus, and its ring (its outline or the outer
  // shadows that draw one) must fit inside every box round it that clips. (A box that scrolls brings a control into view
  // up and down by itself.)
  async function wholeRings(page, label) {
    await page.keyboard.press('Shift');   // (the focus is the keyboard's from here)
    const cut = await page.evaluate(() => {
      const had = document.activeElement;
      const found = [];
      for (const el of document.querySelectorAll('button, input, a[href], [tabindex="0"]')) {
        if (!el.offsetWidth || el.disabled || el.closest('[hidden], [inert], .sr-only')) continue;
        el.focus({ preventScroll: true });
        const style = getComputedStyle(el);
        let reach = style.outlineStyle === 'none' ? 0 : parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
        for (const shadow of style.boxShadow.split(/,(?![^(]*\))/)) {
          const [x, y, blur, spread] = (shadow.match(/-?[\d.]+px/g) || []).map(parseFloat);
          if (!/inset/.test(shadow) && x === 0 && y === 0 && blur === 0) reach = Math.max(reach, spread);
        }
        const r = el.getBoundingClientRect();
        for (let box = el.parentElement; box && reach > 0 && box !== document.body; box = box.parentElement) {
          const c = getComputedStyle(box);
          if (c.overflowX === 'visible' && c.overflowY === 'visible') continue;
          const b = box.getBoundingClientRect();
          const room = c.overflowX === 'clip' ? parseFloat(c.overflowClipMargin) || 0 : 0;
          const scrolls = c.overflowY !== 'clip' && box.scrollHeight > box.clientHeight + 1;
          const over = [b.left - room - (r.left - reach), r.right + reach - (b.right + room),
            scrolls ? 0 : b.top - room - (r.top - reach), scrolls ? 0 : r.bottom + reach - (b.bottom + room)].map((n) => Math.round(n * 10) / 10);
          if (over.some((n) => n > 0.5)) {
            found.push(`${el.id || el.textContent.trim().slice(0, 24) || el.className} by ${box.id || box.className}: left ${over[0]}, right ${over[1]}, top ${over[2]}, bottom ${over[3]}`);
            break;
          }
        }
      }
      if (had && had.focus) had.focus({ preventScroll: true });
      return found;
    });
    for (const what of cut) problems.push(`[${label}] a focus ring is cut: ${what}`);
  }

  // The frame round the tabs, on the Voice tab: the status chip, the footer's one line, the rail's popovers and
  // hints, and offline the chip's Start server.
  async function frameScenes(page, state, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const active = () => page.evaluate(() => (document.activeElement ? document.activeElement.id : ''));
    const chip = await page.evaluate(() => {
      const line = document.getElementById('state-line');
      const live = document.getElementById('state-said');
      return { text: line.textContent, main: line.querySelector('.state-main').textContent, inside: live.querySelectorAll('button').length,
        refresh: document.getElementById('status-chip').contains(document.getElementById('btn-refresh')),
        start: !document.getElementById('btn-start').hidden, clipped: line.scrollWidth > line.clientWidth };
    });
    check(chip.inside === 0 && chip.refresh, `the chip's buttons: ${JSON.stringify(chip)}`);
    check(chip.text.startsWith(chip.main) && !chip.main.includes('\u00b7') && !chip.clipped, `the chip's words: ${JSON.stringify(chip)}`);
    check(chip.start === (state === 'offline'), `Start server in the chip, ${state}: ${chip.start}`);

    // The footer: one line, no model in it (the hint and the description name it), VRAM labelled, clear of her leg.
    const foot = await page.evaluate(() => {
      const stats = document.getElementById('sys-stats');
      return { text: stats.textContent, about: stats.getAttribute('aria-description') || '', hint: stats.title || stats.dataset.tip || '',
        right: document.getElementById('footer').getBoundingClientRect().right, height: document.getElementById('footer').offsetHeight,
        on: document.getElementById('footer-dot').classList.contains('is-on'), wow: document.getElementById('meta-wow').textContent };
    });
    check(/CPU \d+%/.test(foot.text) && /GPU \d+%/.test(foot.text) && /VRAM [\d.]+ \/ [\d.]+ GB/.test(foot.text) && !/Qwen|model/i.test(foot.text),
      `the footer's readout says ${JSON.stringify(foot.text)}`);
    check(/Voice model:/.test(foot.about) && foot.about === foot.hint, `the readout's hint and description do not name the model: ${JSON.stringify(foot)}`);
    check(foot.right <= 640 && foot.height <= 20, `the footer is not one line left of 640: ${JSON.stringify(foot)}`);
    check(foot.on === /loaded/.test(foot.wow), `the footer's dot does not follow "${foot.wow}"`);

    // The voice picker: her portrait opens it, Esc gives the keyboard back, one popover at a time.
    const open = () => page.evaluate(() => ['voices', 'settings'].filter((id) => !document.getElementById(id).hidden).join());
    await page.focus('#btn-voices');
    await page.keyboard.press('Enter');
    check(await open() === 'voices' && await active() === 'voice-kafka', `the portrait opens ${await open() || 'nothing'}, the keyboard on ${await active()}`);
    check(await page.getAttribute('#btn-voices', 'aria-expanded') === 'true', 'the portrait does not say it is expanded');
    const words = await page.textContent('#voices');
    check(/Kafka/.test(words) && /Spoken Players Kafka/.test(words) && /In use/.test(words) && /Coming soon/.test(words) && /Locked slot/.test(words),
      `the voice picker says ${JSON.stringify(words)}`);
    // A rail hint opens beside the rail, level with its item.
    await page.hover('#tab-models');
    await page.waitForFunction(() => !document.querySelector('.tip').hidden, null, { timeout: 3000 })
      .catch(() => problems.push(`[${label}] a rail item shows no hint`));
    const hint = await page.evaluate(() => {
      const [tip, item, rail] = ['.tip', '#tab-models', '#rail'].map((s) => document.querySelector(s).getBoundingClientRect());
      return { text: document.querySelector('.tip').textContent, right: tip.left >= rail.right, off: Math.abs((tip.top + tip.bottom) - (item.top + item.bottom)) / 2 };
    });
    check(hint.right && hint.off <= 2 && /^Models.*Ctrl 4$/.test(hint.text), `the rail's hint: ${JSON.stringify(hint)}`);
    const voices = path.join(opts.out, `${state}-frame-voices.png`);
    await page.screenshot({ path: voices, animations: 'disabled', omitBackground: true });
    saved.push(voices);
    await page.mouse.move(700, 660);
    await page.keyboard.press('Escape');
    check(await open() === '' && await active() === 'btn-voices', `Esc leaves ${await open() || 'nothing'} open, the keyboard on ${await active()}`);
    await page.click('#btn-voices');
    await page.click('#voice-kafka');
    check(await open() === '', 'choosing Kafka does not close the voice picker');
    await page.click('#btn-settings');
    await page.keyboard.press('Control+Digit3');
    check(await open() === '', 'Settings stays open over the tab Ctrl+3 opened');
    await page.keyboard.press('Control+Digit1');
    await page.click('#btn-voices');
    await page.click('#btn-settings');
    check(await open() === 'settings' && await active() === 'player-name', `with the picker open, Settings opens ${await open()}, the keyboard on ${await active()}`);
    const settings = path.join(opts.out, `${state}-frame-settings.png`);
    await page.screenshot({ path: settings, animations: 'disabled', omitBackground: true });
    saved.push(settings);
    await page.mouse.click(700, 660);
    check(await open() === '', 'a press outside Settings does not close it');
    // "Your name" on the Voice tab opens it too: Esc gives the keyboard back to that, and Enter in the field saves the
    // name, closes Settings and goes on to the message bar, which it would cover.
    await page.focus('#btn-name');
    await page.keyboard.press('Enter');
    check(await open() === 'settings' && await active() === 'player-name', `Your name opens ${await open() || 'nothing'}, the keyboard on ${await active()}`);
    await page.keyboard.press('Escape');
    check(await open() === '' && await active() === 'btn-name', `Esc after Your name leaves the keyboard on ${await active()}`);
    for (const name of ['Bo', '']) {   // (and back to no name, which the next checks count on)
      await page.click('#btn-name');
      await page.fill('#player-name', name);
      await page.keyboard.press('Enter');
      await page.waitForFunction((n) => document.querySelector('#btn-name .name-text').textContent === (n || 'Your name')
        && document.getElementById('settings').hidden && document.activeElement.id === 'speak-input', name, { timeout: 3000 })
        .catch(async () => problems.push(`[${label}] Enter in the name field ("${name}") leaves ${await open() || 'nothing'} open, the keyboard on ${await active()}`));
    }

    // Settings' Check for updates is the top bar's: the card says what it found.
    await page.click('#btn-settings');
    await page.click('#settings-update');
    await page.waitForFunction(() => /^Up to date/.test(document.getElementById('update-title').textContent), null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] Check for updates in Settings finds nothing out`));
    check(await open() === '' && await page.textContent('#update-dismiss') === 'Close', 'after Check for updates, Settings stays open or the card has no Close');
    await page.click('#update-dismiss');
    await page.waitForFunction(() => document.getElementById('update-banner').hidden, null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] Close does not close the card`));

    // The open tab and the lenses: going through the tabs again builds no map a second time.
    const maps = () => page.evaluate(() => document.querySelectorAll('.lens-defs filter').length);
    const tour = async () => {
      for (const key of ['Digit2', 'Digit3', 'Digit4', 'Digit1']) await page.keyboard.press(`Control+${key}`);
      await page.waitForTimeout(200);
    };
    await tour();
    const built = await maps();
    await tour();
    check(await maps() === built, `going through the tabs again built ${await maps() - built} button lens map(s)`);

    if (state !== 'offline') return;
    // Start server does what the rail's Start does, once, and both rest until the host is done.
    await page.evaluate(() => { window.__kafkaMock.serverMs = 500; });
    const starts = () => page.evaluate(() => window.__kafkaMock.calls.filter((c) => c === 'restart_server').length);
    const was = await starts();
    await page.focus('#btn-start');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => /^Starting TTS server/.test(document.getElementById('state-line').textContent));
    check(await page.isDisabled('#btn-start') && await page.isDisabled('#btn-server'), 'a Start button is on while a start runs');
    await page.waitForFunction(() => !document.getElementById('btn-start').disabled, null, { timeout: 5000 })
      .catch(() => problems.push(`[${label}] Start server never came back`));
    check(await starts() === was + 1 && await active() === 'btn-start', `Start server called restart_server ${await starts() - was} time(s), the keyboard on ${await active()}`);
    await page.evaluate(() => { delete window.__kafkaMock.serverMs; });
  }

  // The rounded shell at 2x: its four corners over a dark and a light desktop, and checks on the alpha.
  async function cornerSheet(label) {
    const context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT }, deviceScaleFactor: 2 });
    await startWithScene(context, VOICE_SCENES.microphone);
    try {
      const page = await context.newPage();
      await page.route('**/*', (route) => {
        const file = fileFor(route.request().url(), patterns);
        if (!file || !fs.existsSync(file)) return route.fulfill({ status: 404, body: '' });
        const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
        return route.fulfill({ status: 200, contentType: type, body: fs.readFileSync(file) });
      });
      await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      await page.waitForTimeout(800);
      const png = (await page.screenshot({ animations: 'disabled', omitBackground: true })).toString('base64');
      const sheet = await context.newPage();
      const result = await sheet.evaluate(async ({ png, w, h }) => {
        const img = new Image();
        img.src = `data:image/png;base64,${png}`;
        await img.decode();
        const full = document.createElement('canvas');
        full.width = img.width; full.height = img.height;
        const fx = full.getContext('2d');
        fx.drawImage(img, 0, 0);
        const scale = img.width / w;
        const alpha = (x, y) => fx.getImageData(Math.round(x * scale), Math.round(y * scale), 1, 1).data[3];
        const checks = {
          // The window's corners: past the shell and its shadow.
          margin: [alpha(1, 1), alpha(w - 2, 1), alpha(1, h - 2), alpha(w - 2, h - 2)],
          // Just inside the shell's box but outside its curve: only the soft shadow, never the shell.
          // (16, 16) is outside a 20px curve but inside one under about 13px: the radius is the kit's.
          cut: [alpha(14, 14), alpha(w - 15, 14), alpha(14, h - 15), alpha(w - 15, h - 15), alpha(16, 16), alpha(w - 17, 16)],
          inside: [alpha(40, 40), alpha(w - 41, h - 41), alpha(w / 2, h / 2)],
          // The neon edge light in the middle of the left side, at this scale (200%): red and blue of it.
          edge: [...fx.getImageData(Math.round(18 * scale), Math.round((h / 2) * scale), 1, 1).data],
        };
        // The sheet: each corner (64px square) over a dark and a light desktop, drawn twice as large again.
        const tile = 64 * scale;
        const corners = [[0, 0], [img.width - tile, 0], [0, img.height - tile], [img.width - tile, img.height - tile]];
        // Columns: top left, top right, bottom left, bottom right; rows: a dark and a light desktop.
        const size = tile * 2;
        const gap = 16;
        const out = document.createElement('canvas');
        out.width = size * 4 + gap * 5; out.height = size * 2 + gap * 3;
        const ox = out.getContext('2d');
        ox.imageSmoothingEnabled = false;
        ox.fillStyle = '#7A7F8C';
        ox.fillRect(0, 0, out.width, out.height);
        ['#1E2230', '#E9EBEF'].forEach((desk, row) => corners.forEach(([cx, cy], col) => {
          const x = gap + col * (size + gap);
          const y = gap + row * (size + gap);
          ox.fillStyle = desk;
          ox.fillRect(x, y, size, size);
          ox.drawImage(full, cx, cy, tile, tile, x, y, size, size);
        }));
        return { checks, sheet: out.toDataURL('image/png').split(',')[1] };
      }, { png, w: WIDTH, h: HEIGHT });
      const file = path.join(opts.out, 'corners@2x.png');
      fs.writeFileSync(file, Buffer.from(result.sheet, 'base64'));
      saved.push(file);
      const { margin, cut, inside, edge } = result.checks;
      if (edge[0] + edge[2] < 110) problems.push(`[${label}] the edge light is gone at 200% display scaling: ${edge.slice(0, 3)} on the left side`);
      if (margin.some((a) => a > 2)) problems.push(`[${label}] the window's corners are not clear: alpha ${margin}`);
      if (cut.some((a) => a > 96)) problems.push(`[${label}] the shell's corners are not cut round: alpha ${cut}`);
      if (inside.some((a) => a !== 255)) problems.push(`[${label}] the shell is not opaque inside: alpha ${inside}`);
    } finally {
      await context.close();
    }
  }

  // Started hidden (--minimized): the page sleeps by the host's answer, and wakes when the host shows it,
  // whatever the page's own visibility says (WebView2 fires no visibilitychange for that).
  async function hiddenStart(label) {
    const context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
    try {
      const page = await context.newPage();
      await page.route('**/*', (route) => {
        const file = fileFor(route.request().url(), patterns);
        if (!file || !fs.existsSync(file)) return route.fulfill({ status: 404, body: '' });
        const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
        return route.fulfill({ status: 200, contentType: type, body: fs.readFileSync(file) });
      });
      await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice&shot=1&visible=hidden`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      if (!(await page.evaluate(() => document.body.classList.contains('is-asleep')))) {
        problems.push(`[${label}] started hidden, the page is awake`);
      }
      await page.evaluate(async () => (await import('/dev/mock.js')).emit('app://visibility', 'shown'));
      if (await page.evaluate(() => document.body.classList.contains('is-asleep'))) {
        problems.push(`[${label}] shown by the host, the page stays asleep`);
      }
    } finally {
      await context.close();
    }
  }

  // The Voice tab driven through its own controls: a conversation, then (ready) a line while she speaks.
  async function voiceScenes(page, state, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const name = await page.inputValue('#player-name');
    // No name saved (no built-in or example name, owner 15 Dec): the field is empty and shows its placeholder.
    check(name === '', `the name field shows "${name}" with no name saved`);
    check((await page.getAttribute('#player-name', 'placeholder')) === 'Your name', 'the empty name field has no "Your name" placeholder');
    check((await page.textContent('#greeting-text')).startsWith('Hi there,'), 'the greeting does not say "Hi there" with no name saved');
    const resting = await page.textContent('#speak-feedback');
    check(resting === (state === 'offline' ? 'TTS server offline' : "Ready through 'Spoken Players Kafka'"), `before anything is said, the line above the chat says: "${resting}"`);
    // The chat opens with Kafka's first line, as the WPF app does.
    check((await page.$$('.bubble.is-intro')).length === 1, 'the chat does not open with Kafka\'s first line');
    check(!(await page.isVisible('#chat-empty')), 'the empty hint shows over Kafka\'s first line');

    await page.evaluate(() => { window.__kafkaMock.speech = 'instant'; });
    const input = page.locator('#speak-input');
    for (const line of ['For the Horde!', 'Is the raid ready?']) {
      await input.fill(line);
      await input.press('Enter');
      await page.waitForFunction(() => !document.querySelector('.bubble.is-live'));
    }
    await page.click('.quick-row [data-quick="1"]');
    await page.waitForFunction(() => document.querySelectorAll('.bubble').length === 7 && !document.querySelector('.bubble.is-live'));
    const spoken = await page.evaluate(() => window.__kafkaMock.spoken);
    check(spoken[2] === 'Did someone say [Thunderfury, Blessed Blade of the Windseeker]?', `the Thunderfury test said ${JSON.stringify(spoken[2])}`);
    const voiceWord = { ready: 'Qwen3-TTS 1.7B', loading: 'Piper CPU', piper: 'Piper CPU', offline: 'Backup voice' }[state];
    const heads = await page.$$eval('.bubble.is-kafka:not(.is-intro) .bubble-head', (els) => els.map((e) => e.textContent));
    check(heads.every((h) => h.includes(voiceWord) && /spoken in \d/.test(h)), `Kafka's bubbles say ${JSON.stringify(heads)}`);
    await input.press('ArrowUp');
    check(await input.inputValue() === 'Did someone say [Thunderfury, Blessed Blade of the Windseeker]?', 'Up does not bring back the last line');
    await input.press('ArrowDown');
    check(await input.inputValue() === '', 'Down past the newest line does not clear the box');
    await page.waitForTimeout(300);   // the bubbles' entrance
    const chat = path.join(opts.out, `${state}-voice-chat.png`);
    await page.screenshot({ path: chat, animations: 'disabled', omitBackground: true });
    saved.push(chat);

    if (state !== 'ready') return;
    await page.evaluate(() => { window.__kafkaMock.speech = 'hold'; });
    await input.fill('Stay a while and listen.');
    await page.click('#btn-speak');
    await page.waitForFunction(() => document.body.classList.contains('is-speaking'));
    check(!(await page.isDisabled('#btn-stop')), 'Stop is not enabled while she speaks');
    await page.waitForTimeout(400);
    const speakingShot = path.join(opts.out, 'ready-voice-speaking.png');
    await page.screenshot({ path: speakingShot, animations: 'disabled', omitBackground: true });
    saved.push(speakingShot);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.body.classList.contains('is-speaking'));
    const last = await page.$$eval('.bubble.is-kafka .bubble-head', (els) => els[els.length - 1].textContent);
    check(last.endsWith('stopped'), `Esc left the reply saying ${JSON.stringify(last)}`);
    check(await page.isDisabled('#btn-stop'), 'Stop is still enabled after Esc');
    await page.click('#btn-clear');
    check(await page.isVisible('#chat-empty'), 'Clear does not bring the empty hint back');
    // Clear while she speaks: the line can still be stopped, and the tab leaves the speaking state after.
    await input.fill('One more thing.');
    await input.press('Enter');
    await page.waitForFunction(() => document.body.classList.contains('is-speaking'));
    await page.click('#btn-clear');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.body.classList.contains('is-speaking'));
    check(await page.isDisabled('#btn-stop'), 'Stop is still enabled after Clear and Esc');
    check((await page.textContent('#speak-feedback')) === 'Speech stopped', 'the feedback does not say the speech stopped');
    // Esc at once after Enter, before 'speak' has answered: the line is still stopped.
    await input.fill('Stop me straight away.');
    await input.press('Enter');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.body.classList.contains('is-speaking'), null, { timeout: 5000 });
    const quick = await page.$$eval('.bubble.is-kafka .bubble-head', (els) => els[els.length - 1].textContent);
    check(quick.endsWith('stopped'), `Esc straight after Enter left the reply saying ${JSON.stringify(quick)}`);

    // Ctrl+2 and Ctrl+1 by the keys' places (e.code), so AZERTY's & and é keys work too.
    await page.keyboard.press('Control+Digit2');
    check(await page.getAttribute('#tab-wow', 'aria-selected') === 'true', 'Ctrl+2 does not open the WoW tab');
    await page.keyboard.press('Control+Digit1');
    check(await page.getAttribute('#tab-voice', 'aria-selected') === 'true', 'Ctrl+1 does not open the Voice tab');

    // Restart: the words and dot say so (the stage keeps the state), and a start nothing could make is told.
    await page.evaluate(() => { window.__kafkaMock.startHow = ''; });
    const rings = await page.evaluate(() => document.body.dataset.state);
    await page.click('#btn-server');
    await page.waitForFunction(() => /TTS server\.\.\.$/.test(document.getElementById('state-line').textContent));
    check(await page.evaluate(() => document.body.dataset.state) === rings, 'Restart changed the state\'s colour');
    await page.waitForFunction(() => /^Nothing could restart/.test(document.getElementById('speak-feedback').textContent));
    await page.evaluate(() => { delete window.__kafkaMock.startHow; });

    // One restart at a time (C8 review): a double click calls restart_server once, the button stays off until
    // the host is done, and with the tray's restart overlapping, the words stay until the last one is done.
    await page.waitForFunction(() => !document.getElementById('btn-server').disabled);
    const restarts = async () => (await page.evaluate(() => window.__kafkaMock.calls.slice()))
      .filter((c) => c === 'restart_server').length;
    const before = await restarts();
    await page.evaluate(() => { window.__kafkaMock.serverMs = 800; });
    await page.focus('#btn-server');
    await page.evaluate(() => { const b = document.getElementById('btn-server'); b.click(); b.click(); });
    check(await restarts() === before + 1, `a double click called restart_server ${await restarts() - before} times`);
    check(await page.isDisabled('#btn-server'), 'the server button is on while a restart runs');
    await page.waitForTimeout(300);
    await page.evaluate(() => { window.__kafkaMock.trayRestart(); });
    await page.waitForTimeout(650);   // ours is done, the tray's is not
    check(await page.isDisabled('#btn-server'), 'the server button came back while the tray\'s restart runs');
    check(/TTS server\.\.\.$/.test(await page.textContent('#state-line')),
      'the restart words went while the tray\'s restart runs');
    await page.waitForFunction(() => !document.getElementById('btn-server').disabled, null, { timeout: 3000 })
      .catch(() => problems.push(`[${label}] the server button never came back`));
    await page.waitForFunction(() => !/TTS server\.\.\.$/.test(document.getElementById('state-line').textContent),
      null, { timeout: 5000 }).catch(() => problems.push(`[${label}] the restart words never went`));
    check(await page.evaluate(() => document.activeElement && document.activeElement.id) === 'btn-server',
      'the server button lost its focus to the restart');
    await page.evaluate(() => { delete window.__kafkaMock.serverMs; });
  }

  /** What a tab that must fit the window leaves outside it: how far it scrolls, and the texts cut short. */
  const fitOf = (page, id) => page.evaluate((tab) => {
    const panel = document.getElementById(`panel-${tab}`);
    return {
      over: panel.scrollHeight - panel.clientHeight,
      cut: [...panel.querySelectorAll('*')].filter((el) => el.clientWidth && getComputedStyle(el).overflowX === 'hidden'
        && !el.closest('.sr-only') && !el.querySelector('.progress-fill, .meter-fill')
        && (el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1)).map((el) => el.textContent.slice(0, 60)),
    };
  }, id);

  // The WoW tab fits, and its two copies: Copy /sp and the pill with the voice's name put exactly that on the
  // clipboard, say so on the button (which keeps its width) and to a screen reader, and go back to their words.
  async function wowScenes(page, state, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const fit = await fitOf(page, 'wow');
    check(fit.over <= 0 && fit.cut.length === 0, `the tab does not fit: ${JSON.stringify(fit)}`);
    await page.evaluate(() => {
      window.__copied = [];
      document.addEventListener('copy', () => window.__copied.push(String(document.activeElement.value)));
      if (navigator.clipboard) navigator.clipboard.writeText = async (text) => { window.__copied.push(text); };
    });
    const name = 'Spoken Players Kafka';
    for (const [id, text] of [['btn-copy-sp', '/sp'], ['wow-voice', name]]) {
      const word = 'Copied';
      const button = page.locator(`#${id}`);
      const before = await button.evaluate((el) => ({ width: el.offsetWidth, words: el.textContent.trim() }));
      await button.focus();
      await page.keyboard.press('Enter');
      await page.waitForFunction((el) => el[1] === document.getElementById(el[0]).textContent.trim(), [id, word]);
      check((await page.evaluate(() => window.__copied.at(-1))) === text, `#${id} copied ${JSON.stringify(await page.evaluate(() => window.__copied))}`);
      check(Math.abs(await button.evaluate((el) => el.offsetWidth) - before.width) <= 1, `#${id} changes its width as it says ${word}`);
      await page.waitForFunction((t) => document.getElementById('wow-status').textContent.startsWith(`${t} copied`), text, { timeout: 2000 })
        .catch(() => problems.push(`[${label}] #${id} does not tell a screen reader it copied`));
      if (id === 'wow-voice') {
        const shot = path.join(opts.out, `${state}-wow-copied.png`);
        await page.screenshot({ path: shot, animations: 'disabled', omitBackground: true });
        saved.push(shot);
      }
      await page.waitForFunction((el) => el[1] === document.getElementById(el[0]).textContent.trim(), [id, before.words], { timeout: 4000 })
        .catch(() => problems.push(`[${label}] #${id} never went back to ${before.words}`));
    }
    check(await page.getByRole('button', { name: `Copy ${name}` }).count() === 1, 'the voice pill is not a button named with what it copies');
  }

  // The Health tab fits in every state (some have failed checks), its three cards are one height with their titles
  // on one line, and a row that says less than its hint takes the keyboard.
  async function healthScenes(page, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const fit = await fitOf(page, 'health');
    check(fit.over <= 0 && fit.cut.length === 0, `the tab does not fit: ${JSON.stringify(fit)}`);
    const cards = await page.$$eval('.tier', (els) => els.map((el) => ({ height: Math.round(el.getBoundingClientRect().height),
      title: Math.round(el.querySelector('.tier-title').getBoundingClientRect().height), active: !el.querySelector('.tier-tag').hidden, text: el.textContent })));
    check(new Set(cards.map((c) => c.height)).size === 1 && cards.every((c) => c.title < 24), `the voice cards are uneven: ${JSON.stringify(cards)}`);
    check(cards.filter((c) => c.active).length === 1, 'not exactly one voice says Active');
    const failed = await page.$$eval('.check[data-level="problem"]', (els) => els.map((el) => el.tabIndex));
    check(failed.every((t) => t === 0), 'the reason a check failed cannot be reached by keyboard');
  }

  async function nativeScene(page, label, tab, scene) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const text = await page.locator('body').innerText();
    check(await page.textContent('#logo-version') === '0.1.0', 'wrong kit badge in the Beta preview');
    check(!/Qwen|LuxTTS|ServerEngine|Python|Hugging Face|Voice stability/i.test(text), 'controls or names from the Alpha are visible');
    if (tab === 'voice') check(/^Kafka \d+/.test(await page.textContent('#stats-line')), 'the count does not name Kafka');
    if (tab === 'health') check((await page.textContent('#pipeline')).includes('(Kafka / Piper)'), 'wrong voice path');
    if (scene === 'native-cold' && tab === 'health') {
      check(await page.textContent('#tier-qwen-title') === 'Kafka', 'offline the app claims a device before it is known');
    }
    if (tab !== 'models') return;
    const rows = page.locator('.model-card');
    if (scene === 'native-cold') {
      check(await rows.count() === 0, 'claims to know the voice list before the first read');
      check(await page.locator('[data-kind="idle"]:enabled, #btn-free-vram:enabled').count() === 0, 'can change unloading offline');
      await tuningScenes(page, label, false);
      return;
    }
    const first = rows.first();
    check(await rows.count() === (scene === 'native-only' ? 1 : 2), 'wrong number of voices');
    check(await first.getAttribute('data-id') === 'sovits-v2pro', 'the included voice is not first');
    check(await first.locator('.model-badge').textContent() === 'Included', 'no Included badge');
    check(await page.locator('.model-remove:visible, .model-act.has-icon:visible, .hf-card:visible, #hf-locked:visible').count() === 0,
      'a local voice offers search, removal or download');
    check(await page.isVisible('[data-kind="idle"]'), 'idle unloading disappeared');
    if (scene === 'native-repair') check(/Reinstall Koaxia TTS/.test(await first.innerText()), 'missing repair advice');
    if (scene === 'native-offline') {
      check(await page.locator('.model-act:enabled, [data-kind="idle"]:enabled, #btn-free-vram:enabled').count() === 0,
        'a server control is enabled offline');
      await tuningScenes(page, label, false);
      check((await page.textContent('#pipeline')).includes('(Kafka / Piper)'), 'the cached catalog lost the voice path');
      check(/^Kafka \d+/.test(await page.textContent('#stats-line')), 'the cached catalog lost the count label');
    }
    if (scene === 'native-card') {
      await tuningScenes(page, label, false);
      for (const row of [rows.last(), first]) {
        await row.getByRole('button', { name: 'Use model' }).press('Enter');
        await row.locator('.model-act:disabled').waitFor({ timeout: 5000 });
        check(await row.getAttribute('data-state') === 'active', 'the selected voice did not take over');
        check(await page.isVisible('.tuning-line'), 'switching hid the speed and pause controls');
      }
    }
    const calls = await page.evaluate(() => window.__kafkaMock.calls);
    check(!calls.some((name) => name.startsWith('hf_') || name === 'model_remove'), 'the tab used a legacy model action');
  }

  // SoVITS keeps speed and pause in a separate local file. Test the two together, through the keyboard too.
  async function tuningScenes(page, label, card) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const button = (change) => page.locator(`[data-tune="${change}"]`);
    const disabled = async (change) => (await button(change).getAttribute('aria-disabled')) === 'true';
    const values = (speed, pause) => page.waitForFunction(([s, p]) =>
      document.getElementById('tuning-speed').textContent === s && document.getElementById('tuning-pause').textContent === p,
    [speed, pause], { timeout: 5000 });
    await values('0.95×', '0.3 s');
    check(await disabled('recipe'), 'reset is on before any change');
    await button('faster').press('Enter');
    await values('1.00×', '0.3 s');
    await button('longer').click();
    await values('1.00×', '0.4 s');
    check(!await disabled('recipe'), 'reset stayed off after a change');
    const fit = await fitOf(page, 'models');
    check(fit.over <= 0 && !fit.cut.length, `a change does not fit: ${JSON.stringify(fit)}`);
    if (card) {
      const shot = path.join(opts.out, 'ready-models-tuning.png');
      await page.mouse.move(700, 660);
      await page.screenshot({ path: shot, animations: 'disabled', omitBackground: true });
      saved.push(shot);
      await page.evaluate(() => { window.__kafkaMock.tuningError = 'Could not save speed and pause.'; });
      await button('shorter').click();
      await page.waitForFunction(() => /Could not save/.test(document.getElementById('settings-status').textContent), null, { timeout: 5000 });
      await values('1.00×', '0.4 s');
      await page.evaluate(() => { window.__kafkaMock.tuningError = 'Could not read speed and pause.'; });
      await page.keyboard.press('F5');
      await page.waitForFunction(() => /Could not read/.test(document.getElementById('settings-status').textContent), null, { timeout: 5000 });
      await page.evaluate(() => { delete window.__kafkaMock.tuningError; });
      await page.keyboard.press('F5');
      await page.waitForFunction(() => document.getElementById('settings-status').hidden, null, { timeout: 5000 });
      await values('1.00×', '0.4 s');
      // Fast presses must all count. The final press reaches a limit without dropping the keyboard.
      await button('shorter').focus();
      await page.evaluate(() => {
        for (const key of ['slower', 'slower', 'shorter', 'shorter', 'shorter', 'shorter']) {
          document.querySelector(`[data-tune="${key}"]`).click();
        }
      });
      await values('0.90×', '0.0 s');
      check(await disabled('shorter') && await button('shorter').evaluate((b) => b === document.activeElement),
        'the zero pause is not a keyboard-safe limit');
    }
    await button('recipe').press('Space');
    await values('0.95×', '0.3 s');
    check(await disabled('recipe'), 'reset stayed on at the recipe');
    const forbidden = await page.evaluate(() => window.__kafkaMock.calls.filter((c) =>
      ['restart_server', 'set_stability', 'set_idle_unload', 'free_vram'].includes(c)));
    check(!forbidden.length, `tuning changed other settings: ${forbidden}`);
  }

  // The Models tab: with the kit's models it fits the window (no scrolling, nothing cut short), and Find more
  // voices, which only the kit's voices leave greyed out for now (owner, 2026-12-15), is one line in the tab
  // order with its hint, which sends nothing. Then the search as it is once the host allows Hugging Face.
  async function modelsScenes(page, state, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const strip = await page.textContent('#sys-stats');
    check(/CPU/.test(strip) && /GPU/.test(strip), `the live strip says ${JSON.stringify(strip)}`);
    // The cards are read when the frame's status says something changed, not on every status (the server
    // answers each GET /models with a fresh GPU check): the same status twice reads nothing, another model
    // in use reads them once.
    if (state === 'ready') {
      const reads = await page.evaluate(async () => {
        const detail = await new Promise((done) => addEventListener('kafka:status', (e) => done(e.detail), { once: true }));
        const settle = () => new Promise((done) => setTimeout(done, 100));
        const count = () => window.__kafkaMock.calls.filter((c) => c === 'models_panel').length;
        const fire = (health) => dispatchEvent(new CustomEvent('kafka:status', { detail: { ...detail, health } }));
        await settle();
        const start = count();
        fire(detail.health);
        fire(detail.health);
        await settle();
        const same = count() - start;
        fire({ ...detail.health, model_id: 'another-model' });
        await settle();
        const changed = count() - start - same;
        fire(detail.health);
        await settle();
        return { same, changed };
      });
      check(reads.same === 0 && reads.changed === 1,
        `the cards are read ${reads.same} time(s) on an unchanged status and ${reads.changed} on a new model (want 0 and 1)`);
    }
    const fit = { ...await fitOf(page, 'models'), ...await page.evaluate(() => {
      const panel = document.getElementById('panel-models');
      const lines = (el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight));
      return {
        heading: lines(document.querySelector('.models-heading')),
        tile: [...panel.querySelectorAll('.model-card')].every((el) => {
          const [t, p] = [el.getBoundingClientRect(), panel.getBoundingClientRect()];
          return t.left >= p.left && t.right <= p.right;
        }),
      };
    }) };
    check(fit.over <= 0, `the tab scrolls by ${fit.over} px with the kit's models`);
    check(fit.heading === 1, `the heading takes ${fit.heading} lines`);
    check(fit.cut.length === 0, `cut short: ${JSON.stringify(fit.cut)}`);
    check(fit.tile, 'a model row is cut by the panel');

    const tip = 'Coming later: only the voices in the kit for now';
    const lock = await page.evaluate(() => {
      const line = document.querySelector('#hf-locked');
      return { shown: line.offsetHeight > 0, off: line.getAttribute('aria-disabled'), tab: line.tabIndex,
        tip: line.title || line.dataset.tip, search: document.querySelector('.hf-card').hidden };
    });
    check(lock.shown && lock.off === 'true' && lock.tab === 0 && lock.search, `Find more voices is not one greyed line: ${JSON.stringify(lock)}`);
    check(lock.tip === tip, `its hint says ${JSON.stringify(lock.tip)}`);
    await page.focus('#hf-locked');
    await page.keyboard.press('Enter');
    await page.click('#hf-locked', { force: true });   // Playwright will not click an aria-disabled one: a player can
    await page.waitForTimeout(700);   // (its hint shows after half a second)
    const sent = await page.evaluate(() => window.__kafkaMock.calls.filter((c) => /^hf_(search|download|use)$/.test(c)).length);
    check(sent === 0, `the greyed line still sent ${sent} call(s)`);

    // The search once the host allows it (modelsActions uses it, then locks it again).
    await page.evaluate(() => { window.__kafkaMock.hfOpen = true; dispatchEvent(new CustomEvent('kafka:refresh')); });
    await page.waitForFunction(() => !document.querySelector('.hf-card').hidden && document.querySelector('#hf-locked').hidden);
    await page.fill('#hf-query', 'qwen');
    await page.press('#hf-query', 'Enter');
    await page.waitForFunction(() => !document.querySelector('#btn-hf-search').hasAttribute('aria-disabled')
      && !/Searching/.test(document.querySelector('#hf-status').textContent));
    const rows = await page.$$eval('.hf-row', (els) => els.length);
    check(state === 'offline' ? rows === 0 : rows > 0, `the search shows ${rows} rows`);
    if (state !== 'offline') {
      await page.check('#hf-show-all');
      const all = await page.$$eval('.hf-row', (els) => els.length);
      check(all > rows, 'ticking the box shows no more rows');
    }
    await page.evaluate(() => document.querySelector('.hf-card').scrollIntoView({ block: 'start' }));
    await page.waitForTimeout(200);
    const found = path.join(opts.out, `${state}-models-search.png`);
    await page.screenshot({ path: found, animations: 'disabled', omitBackground: true });
    saved.push(found);
  }

  // The Models tab's buttons pressed through the page, as a player would: on the open search (see modelsScenes) a
  // download that is cancelled, one that finishes and Use; then, locked again as it ships, the chips, Free VRAM (by
  // keyboard), Remove (its two-step confirm, and no delete when the time runs out), and the Download of the voices
  // the kit names (owner, 0.13.1). 'piper' has a server that refuses downloads: the reason must stay on the
  // search's status line (C8 audit).
  async function modelsActions(page, state, label) {
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    const calls = () => page.evaluate(() => window.__kafkaMock.calls.slice());
    const text = (sel) => page.textContent(sel);
    const waitText = (sel, re, what) => page.waitForFunction(([s, r]) => new RegExp(r).test(document.querySelector(s).textContent),
      [sel, re.source], { timeout: 8000 }).catch(() => problems.push(`[${label}] ${what}: ${sel} never matched ${re}`));
    const focusedId = () => page.evaluate(() => document.activeElement && (document.activeElement.id || document.activeElement.dataset.id));

    if (state === 'piper') {
      await page.click('#hf-results button[data-kind="download"]');
      await waitText('#hf-status', /Another download is running/, 'a refused download');
      // The rows are drawn again without the player doing anything: the model in use changes (a frame status
      // naming another one redraws them through hf_view). The reason must survive that redraw.
      const views = (await calls()).filter((c) => c === 'hf_view').length;
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('kafka:status', {
        detail: { status: {}, health: { state: 'ready', model_id: 'luxtts', model_name: 'LuxTTS Turbo' } } })));
      await page.waitForFunction((n) => window.__kafkaMock.calls.filter((c) => c === 'hf_view').length > n, views,
        { timeout: 8000 }).catch(() => problems.push(`[${label}] the rows were not drawn again`));
      await page.waitForTimeout(300);
      check(/Another download is running/.test(await text('#hf-status')), 'the refused download\'s reason was replaced by a redraw');
      const refused = path.join(opts.out, 'piper-models-refused.png');
      await page.screenshot({ path: refused, animations: 'disabled', omitBackground: true });
      saved.push(refused);
    }
    if (state !== 'ready') return;

    // The open search: Search by keyboard keeps the keyboard; a download, cancelled; again, to the end; then Use.
    await page.focus('#btn-hf-search');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('#btn-hf-search').hasAttribute('aria-disabled')
      && !/Searching/.test(document.querySelector('#hf-status').textContent));
    check(await focusedId() === 'btn-hf-search', `Search dropped the keyboard to ${await focusedId()}`);
    const download = '#hf-results button[data-kind="download"]';
    await page.click(download);
    await page.waitForSelector('#btn-hf-cancel:not([hidden])');
    await page.click('#btn-hf-cancel');
    await waitText('#hf-progress-text', /Download cancelled/, 'Cancel');
    await page.click(download);
    await waitText('#hf-progress-text', /Download finished/, 'a finished download');
    const use = '#hf-results button[data-kind="use"]';
    check(await page.$(use) !== null, 'no row says USE after the download');
    await page.click(use);
    await waitText('#hf-status', /Switching models/, 'Use on a row');
    await page.evaluate(() => { window.__kafkaMock.hfOpen = false; dispatchEvent(new CustomEvent('kafka:refresh')); });
    await page.waitForFunction(() => document.querySelector('.hf-card').hidden && !document.querySelector('#hf-locked').hidden);

    // The chips and Free VRAM: the one status line under them says what each did.
    check(await page.isVisible('#settings-hint'), 'the standing hint does not show before a change');
    await page.click('#panel-models button[data-kind="stability"][data-value="deterministic"]');
    await waitText('#settings-status', /Reloading the voice as Steady/, 'Steady');
    check(await page.getAttribute('button[data-value="deterministic"]', 'aria-pressed') === 'true', 'Steady is not pressed');
    await page.click('#panel-models button[data-kind="idle"][data-value="30"]');
    await waitText('#settings-status', /Unloads after 30 idle min/, 'the 30 min chip');
    await page.focus('#btn-free-vram');
    await page.keyboard.press('Enter');
    await waitText('#settings-status', /VRAM freed/, 'Free VRAM');
    check(!(await page.isVisible('#settings-hint')), 'the standing hint shows under what a change did');
    check(await focusedId() === 'btn-free-vram', `Free VRAM dropped the keyboard to ${await focusedId()}`);

    // The voices Koaxia TTS ships are all usable (owner, 2026-12-15): none of their cards is greyed out, and
    // Qwen3-TTS 0.6B's Download works. (A model from another repo would be greyed out: the core tests cover it,
    // as the server lists none.)
    for (const id of ['qwen-1.7b', 'qwen-0.6b', 'luxtts']) {
      const greyed = await page.evaluate((i) => document.querySelector(`.model-card[data-id="${i}"] .model-act`).getAttribute('aria-disabled'), id);
      check(greyed === null, `${id}, a voice Koaxia TTS ships, is greyed out`);
    }
    const half = '.model-card[data-id="qwen-0.6b"] .model-act';
    // The download's size is on its button, for a screen reader too, and gone from the spec.
    check(await page.getByRole('button', { name: /^download 2\.4 GB$/i }).count() === 1, 'the Download button is not named with its size');
    check(!/HF/.test(await text('.model-card[data-id="qwen-0.6b"] .model-spec')), 'the spec still carries the download size');
    await page.focus(half);
    await page.keyboard.press('Enter');
    await waitText(half, /ACTIVE/, 'Qwen3-TTS 0.6B\'s Download');

    // Remove on LuxTTS (it frees disk), then its Download, which is allowed.
    const remove = '.model-card[data-id="luxtts"] .model-remove';
    await page.focus(remove);
    await page.keyboard.press('Enter');
    check((await text(remove)) === 'Delete files?', 'Remove does not ask first');
    check(/Press again to delete/.test(await text('#models-note')), 'the confirm is not on the status note');
    await page.waitForTimeout(4600);
    check((await text(remove)) === 'Remove', 'the confirm did not go back to Remove');
    check(!(await calls()).includes('model_remove'), 'the time running out deleted the model');
    await page.click(remove);
    await page.click(remove);
    await page.waitForFunction(() => window.__kafkaMock.calls.includes('model_remove'));
    await page.waitForFunction((s) => document.querySelector(s).hidden, remove).catch(() => problems.push(`[${label}] Remove still shows after deleting`));
    const lux = '.model-card[data-id="luxtts"] .model-act';
    await waitText(lux, /DOWNLOAD/, 'LuxTTS after Remove');
    await page.click(lux);
    await waitText(lux, /ACTIVE/, 'LuxTTS\'s Download');
    check((await calls()).includes('model_use'), 'LuxTTS\'s Download sent nothing');
    await page.evaluate(() => document.querySelector('.model-cards').scrollIntoView({ block: 'start' }));
    await page.waitForTimeout(200);
    const shot = path.join(opts.out, 'ready-models-actions.png');
    await page.screenshot({ path: shot, animations: 'disabled', omitBackground: true });
    saved.push(shot);
  }

  // The page as the app runs it (not a screenshot run) where WebGL is really the CPU (headless Chromium's
  // SwiftShader): the hero stage must stand still, the page's glass must drop its lenses and blur (html.fg-lite),
  // and the main thread must be idle (no task over 50 ms, no frame drawn for 2 s once the page is up).
  async function stillWithoutGpu() {
    const label = 'no-gpu';
    const context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
    const page = await context.newPage();
    await page.route('**/*', async (route) => {
      const file = fileFor(route.request().url(), patterns);
      if (!file || !fs.existsSync(file)) return route.fulfill({ status: 404, body: 'not found' });
      const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
      return route.fulfill({ status: 200, contentType: type, body: fs.readFileSync(file),
        headers: type.startsWith('text/html') ? { 'Content-Security-Policy': policy } : {} });
    });
    page.on('pageerror', (error) => problems.push(`[${label}] page error: ${error.message}`));
    try {
      await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      await page.waitForTimeout(1500);
      const r = await page.evaluate(() => new Promise((resolve) => {
        const canvas = document.querySelector('canvas.hero-canvas');
        if (!canvas) { resolve(null); return; }
        let longTasks = 0;
        const watch = new PerformanceObserver((list) => { longTasks += list.getEntries().length; });
        watch.observe({ type: 'longtask' });
        const seen = canvas.dataset.motion;
        setTimeout(() => {
          watch.disconnect();
          resolve({ motion: seen, plain: document.documentElement.classList.contains('fg-lite'), longTasks });
        }, 2000);
      }));
      if (!r) problems.push(`[${label}] no hero canvas`);
      else {
        if (r.motion !== 'still') problems.push(`[${label}] the hero stage moves on a software renderer`);
        if (!r.plain) problems.push(`[${label}] the glass keeps its lenses and blur on a software renderer (no html.fg-lite)`);
        if (r.longTasks) problems.push(`[${label}] ${r.longTasks} long task(s) on the main thread in 2 s`);
        console.log(`${label}: stage ${r.motion}, glass ${r.plain ? 'plain' : 'full'}, ${r.longTasks} long tasks in 2 s`);
      }
    } catch (error) {
      problems.push(`[${label}] ${error.message.split('\n')[0]}`);
    } finally {
      await context.close();
    }
  }

  /** Answers a page's requests from disk, as the exe does; `hold` keeps those whose address has one of hold.match
   *  waiting on hold.gate. */
  const serve = (page, hold) => page.route('**/*', async (route) => {
    const url = route.request().url();
    if (hold && hold.match.some((name) => url.includes(name))) {
      hold.seen += 1;
      await hold.gate;
    }
    const file = fileFor(url, patterns);
    if (!file || !fs.existsSync(file)) return route.fulfill({ status: 404, body: 'not found' });
    const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
    return route.fulfill({ status: 200, contentType: type, body: fs.readFileSync(file),
      headers: type.startsWith('text/html') ? { 'Content-Security-Policy': policy } : {} });
  });

  // The Voice tab's two scenes take turns (js/hero/turns.js): the penthouse first; the same scene on every visit for
  // half an hour; the other one on the first visit after that, never by itself and never while she speaks; the same
  // again when the page is made again, and a turn then too once it is time. Only the art of the scene shown is loaded.
  async function scenesTakeTurns() {
    const label = 'scenes-take-turns';
    const context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
    const check = (ok, what) => { if (!ok) problems.push(`[${label}] ${what}`); };
    try {
      const page = await context.newPage();
      page.on('pageerror', (error) => problems.push(`[${label}] page error: ${error.message}`));
      const loaded = new Set();
      page.on('request', (request) => {
        const art = /kafka_hero_(\w+?)(?:_clean|_mask)?\.(?:jpg|png)$/.exec(request.url());
        if (art) loaded.add(art[1]);
      });
      await page.addInitScript(() => {   // the clock, which the test moves on (a reload keeps it)
        const now = Date.now.bind(Date);
        Date.now = () => now() + Number(sessionStorage.getItem('later') || 0) * 60 * 1000;
      });
      await serve(page);
      const open = async (tab = 'voice') => {
        await page.goto(`${ORIGIN}/index.html?state=ready&tab=${tab}&shot=1`, { waitUntil: 'load' });
        await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
      };
      const later = (minutes) => page.evaluate((m) => sessionStorage.setItem('later', Number(sessionStorage.getItem('later') || 0) + m), minutes);
      const scene = () => page.evaluate(() => window.__kafkaHero.probe().scene);
      const shows = (id) => page.waitForFunction((want) => window.__kafkaHero.probe().scene === want, id, { timeout: 5000 }).then(() => id, scene);
      const visit = async () => {   // away to WoW and back
        await page.keyboard.press('Control+Digit2');
        await shows('studio_wow');
        await page.keyboard.press('Control+Digit1');
        await page.waitForFunction(() => window.__kafkaHero.probe().scene !== 'studio_wow', null, { timeout: 5000 });
        return scene();
      };
      const { microphone, penthouse } = VOICE_SCENES;
      await open();
      check(await scene() === penthouse, `the first time the Voice tab shows ${await scene()}`);
      check([...loaded].join() === 'penthouse', `it loads the art of ${[...loaded].join(', ')}`);
      check(await visit() === penthouse, `a visit straight after shows ${await scene()}`);
      await later(29);
      check(await visit() === penthouse, `a visit after 29 minutes shows ${await scene()}`);
      await later(2);
      await page.waitForTimeout(400);
      check(await scene() === penthouse, `it changes by itself, to ${await scene()}`);
      await page.keyboard.press('Control+Digit2');
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('kafka:voice', { detail: { speaking: true, level: 0.5 } })));
      await shows('studio_wow');
      await page.keyboard.press('Control+Digit1');
      check(await shows(penthouse) === penthouse, `while she speaks a visit shows ${await scene()}`);
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('kafka:voice', { detail: { speaking: false, level: 0 } })));
      check(await visit() === microphone, `the first visit after half an hour shows ${await scene()}`);
      check(await visit() === microphone, `and the next one ${await scene()}`);
      await open();
      check(await scene() === microphone, `the page made again shows ${await scene()}`);
      await later(31);
      await open();
      check(await scene() === penthouse, `the page made again after half an hour shows ${await scene()}`);
      await later(-600);   // the clock set back ten hours
      check(await visit() === microphone, `a clock set back holds the scene: ${await scene()}`);
      // A note that cannot be read counts as none (each of these would show another scene, or nothing, if it were used)
      for (const note of ['{', 'null', '{"id":"studio_gone","since":NOW}', '{"id":"studio_penthouse","since":"x"}']) {
        await page.evaluate((text) => localStorage.setItem('koaxia-scene', text.replace('NOW', Date.now())), note);
        await open();
        check(await scene() === penthouse, `with the note ${note} it shows ${await scene()}`);
      }
      loaded.clear();
      await open('models');
      check([...loaded].join() === 'lace_runway', `the window opened on Models loads the art of ${[...loaded].join(', ')}`);
      console.log(`${label}: penthouse, microphone, penthouse; art loaded only when shown`);
    } catch (error) {
      problems.push(`[${label}] ${error.message.split('\n')[0]}`);
    } finally {
      await context.close();
    }
  }

  // The hero stage recovers (C8's final pass):
  // - the GPU context lost while a scene loads (its images held until then) and given back: the GPU stage
  //   draws that scene again, not a still picture for good;
  // - tabs opened for the first time in quick succession: the last one's scene is not dropped as the others load;
  // - picture mode (no WebGL2), pictures slow to decode, scenes changed three times at once: the newest
  //   picture is on the stage, alone, with Kafka out of it over the scrim.
  async function heroRecovers() {
    const label = 'hero-recovers';
    const up = async (page, query) => {
      page.on('pageerror', (error) => problems.push(`[${label}] page error: ${error.message}`));
      await page.goto(`${ORIGIN}/index.html?state=ready&tab=voice${query}`, { waitUntil: 'load' });
      await page.waitForFunction(() => window.__kafkaMock && window.__kafkaMock.ready, null, { timeout: 15000 });
    };
    let context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
    try {
      let page = await context.newPage();
      const hold = { match: ['kafka_hero_lace_finger'], seen: 0 };
      hold.gate = new Promise((release) => { hold.release = release; });
      await serve(page, hold);
      await up(page, '&shot=1');
      await page.evaluate(() => { import('/js/hero.js').then((hero) => hero.setScene('studio_wow')); });
      for (let i = 0; i < 50 && hold.seen < 3; i++) await page.waitForTimeout(50);
      await page.evaluate(() => {
        window.__lose = document.querySelector('canvas.hero-canvas').getContext('webgl2').getExtension('WEBGL_lose_context');
        window.__lose.loseContext();
      });
      await page.waitForTimeout(100);
      hold.release();
      await page.waitForTimeout(300);
      await page.evaluate(() => window.__lose.restoreContext());
      await page.waitForTimeout(1500);
      const lost = await page.evaluate(() => ({ canvas: Boolean(document.querySelector('canvas.hero-canvas')),
        probe: window.__kafkaHero && window.__kafkaHero.probe() }));
      if (hold.seen < 3) problems.push(`[${label}] the WoW scene's images were never asked for`);
      else if (!lost.canvas || !lost.probe || lost.probe.mode !== 'webgl' || lost.probe.scene !== 'studio_wow') {
        problems.push(`[${label}] the GPU context lost while a scene loaded leaves no GPU stage (${JSON.stringify(lost)})`);
      }
      await context.close();

      // Three tabs opened for the first time in quick succession, the last one's scene in first: it stays the one on
      // the stage when the others come in, and the next change draws too.
      context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
      page = await context.newPage();
      const late = { match: ['kafka_hero_lace_finger', 'kafka_hero_lace_exam'], seen: 0 };
      late.gate = new Promise((release) => { late.release = release; });
      await serve(page, late);
      await up(page, '&shot=1');
      await page.evaluate(() => import('/js/hero.js').then((hero) => {
        window.__hero = hero;
        for (const id of ['studio_wow', 'studio_health', 'studio_models']) hero.setScene(id);
      }));
      const onStage = (id) => page.waitForFunction((want) => { const p = window.__kafkaHero.probe(); return p.mode === 'webgl' && p.scene === want; }, id, { timeout: 8000 })
        .then(() => true, () => false);
      const first = await onStage('studio_models');
      late.release();
      await page.waitForTimeout(700);
      const stays = await onStage('studio_models');
      await page.evaluate(() => window.__hero.setScene('studio_wow'));
      const next = await onStage('studio_wow');
      if (!first || !stays || !next) problems.push(`[${label}] tabs opened quickly for the first time: Models on the stage ${first}, still there ${stays}, WoW after it ${next}`);
      await context.close();

      context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT } });
      page = await context.newPage();
      await page.addInitScript(() => {
        const get = HTMLCanvasElement.prototype.getContext;
        HTMLCanvasElement.prototype.getContext = function getContext(kind, options) {
          return kind === 'webgl2' ? null : get.call(this, kind, options);
        };
        const decode = HTMLImageElement.prototype.decode;
        HTMLImageElement.prototype.decode = function slowDecode() {
          return decode.call(this).then(() => new Promise((done) => setTimeout(done, 150)));
        };
      });
      await serve(page, null);
      await up(page, '');
      await page.evaluate(() => import('/js/hero.js').then((hero) => {
        hero.setScene('studio_wow');
        hero.setScene('studio');
        hero.setScene('studio_wow');
      }));
      await page.waitForTimeout(1500);
      const pictures = await page.evaluate(() => [...document.querySelectorAll('.stage img')].map((img) => {
        const her = img.matches('.stage-her');
        const cut = her && getComputedStyle(img).maskImage.includes('kafka_hero_lace_finger_mask.png');
        return `${her ? `her${cut ? ' cut out' : ''} from ` : ''}${img.dataset.scene}${img.classList.contains('is-on') ? ' (on)' : ''}`;
      }));
      if (pictures.join() !== 'studio_wow (on),her cut out from studio_wow (on)') {
        problems.push(`[${label}] fast scene changes in picture mode leave ${JSON.stringify(pictures)}`);
      }
      console.log(`${label}: context lost while loading -> ${lost.probe ? `${lost.probe.mode} ${lost.probe.scene}` : 'none'}; picture mode after three fast changes -> ${pictures.join(', ') || 'blank'}`);
    } catch (error) {
      problems.push(`[${label}] ${error.message.split('\n')[0]}`);
    } finally {
      await context.close();
    }
  }

  async function alphaScenes() {
    for (const state of opts.states) {
      for (const tab of opts.tabs) await shoot(state, tab);
      if (opts.tabs.includes('voice')) await shoot(state, 'voice', 'penthouse');
      await shoot(state, null, 'menu');
    }
    // A voice of the player's own: offered and not (Models only), and picked, in every state she can be in.
    if (opts.states.includes('ready')) {
      const picked = ['card', 'processor', 'loading', 'resting', 'backup', 'offline'];
      const scenes = { voice: picked, wow: ['processor'], health: picked, models: ['offered', 'incomplete', 'python', ...picked] };
      for (const tab of opts.tabs) {
        for (const own of scenes[tab] || []) await shoot(own === 'offline' ? 'offline' : 'ready', tab, `own-${own}`);
      }
    }
    await shoot(opts.states[0], 'voice', 'update');
    await shoot(opts.states[0], 'voice', 'update-rust');
    await shoot(opts.states[0], null, 'confirm');
    await stillWithoutGpu();
    await scenesTakeTurns();
    await heroRecovers();
  }

  try {
    if (!opts.native) await alphaScenes();
    const together = ['models', 'health', 'voice'];
    for (const [state, scene, tabs] of [
      ['ready', 'only', ['models']],
      ['ready', 'card', together],
      ['ready', 'processor', together],
      ['ready', 'personal', ['models']],
      ['ready', 'resting', ['models']],
      ['loading', 'loading', together],
      ['piper', 'backup', together],
      ['piper', 'repair', ['models']],
      ['offline', 'offline', ['models']],
      ['offline', 'cold', together],
    ]) {
      if (opts.states.includes(state)) {
        for (const tab of tabs) {
          if (opts.tabs.includes(tab)) await shoot(state, tab, `native-${scene}`);
        }
      }
    }
  } finally {
    await browser.close();
  }

  for (const file of saved) console.log(path.relative(process.cwd(), file));
  if (problems.length) {
    console.error(`\n${problems.length} problem(s):`);
    for (const problem of problems) console.error(`  ${problem}`);
    process.exit(1);
  }
  console.log(`\n${saved.length} screenshots, no console or page errors.`);
}

// (tools/shot_installer.js serves its page the same way)
if (require.main === module) {
  main().catch((error) => {
    console.error(error);
    process.exit(1);
  });
} else {
  module.exports = { ORIGIN, WIDTH, HEIGHT, TYPES, assetPatterns, contentPolicy, fileFor };
}
