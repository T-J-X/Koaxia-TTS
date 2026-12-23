#!/usr/bin/env node
'use strict';
/*
 * Screenshots of the Setup Guide (install/tutorial.html), for looking at the page without a
 * Windows machine or a running TTS server.
 *
 *   node tools/shot_tutorial.js [--out DIR]
 *
 * DIR defaults to .ui-shots/tutorial under the repo root (git-ignored). The page is opened over
 * file:// exactly as the installer and the tray open it. Its one request, GET /health on
 * 127.0.0.1:41729, is answered here, so every state of the status block can be shown.
 *
 * Prints every console error and page error other than the expected failed /health fetch of the
 * offline shot, plus any request that would leave the machine, and exits 1 if there were any.
 * Needs only the playwright package (and its Chromium).
 */

const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '..');
const PAGE_URL = pathToFileURL(path.join(ROOT, 'install', 'tutorial.html')).href;
const HEALTH_URL = 'http://127.0.0.1:41729/health';

// What the supervisor answers in each state (the fields tutorial.html reads).
const HEALTH = {
  ready: {
    state: 'ready', error: null, backend: 'qwen3-tts', sample_rate: 24000, loading_s: null, last_load_s: 96,
    speed: 2.41, lines: 37, voice: 'qwen', lines_by_voice: { qwen: 37, piper: 4 },
  },
  loading: {
    state: 'loading', error: null, backend: 'qwen3-tts', sample_rate: 24000, loading_s: 31, last_load_s: 96,
    speed: 0, lines: 0, voice: 'piper', lines_by_voice: { qwen: 0, piper: 3 },
  },
  'error-piper': {
    state: 'error', error: 'CUDA out of memory while loading Qwen3-TTS; starting it again in 40 s',
    sample_rate: 24000, voice: 'piper', lines_by_voice: { qwen: 0, piper: 9 },
  },
  offline: null,   // the request is aborted: nothing is listening
};

const SECTIONS = [
  { id: 'wow', name: '01-wow', hero: 'studio_wow' },
  { id: 'bridge', name: '02-bridge', hero: 'install' },
  { id: 'certs', name: '03-certs', hero: 'studio' },
  { id: 'tools', name: '04-tools', hero: 'studio_health' },
  { id: 'models', name: '05-models', hero: 'studio_models' },
];

function parseArgs(argv) {
  let out = path.join(ROOT, '.ui-shots', 'tutorial');
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--out' && argv[i + 1]) out = path.resolve(argv[++i]);
    else if (arg.startsWith('--out=')) out = path.resolve(arg.slice('--out='.length));
    else if (arg === '-h' || arg === '--help') {
      console.log('usage: node tools/shot_tutorial.js [--out DIR]   (default: .ui-shots/tutorial)');
      process.exit(0);
    } else {
      console.error(`unknown argument: ${arg}\nusage: node tools/shot_tutorial.js [--out DIR]`);
      process.exit(2);
    }
  }
  return { out };
}

async function main() {
  const { out } = parseArgs(process.argv.slice(2));
  fs.mkdirSync(out, { recursive: true });

  const problems = [];
  const saved = [];
  const browser = await chromium.launch();

  // One page in its own context: a viewport, a /health answer, optionally reduced motion.
  async function open({ width, height, health = 'ready', reducedMotion = 'no-preference', label }) {
    const context = await browser.newContext({
      viewport: { width, height },
      deviceScaleFactor: 1,
      reducedMotion,
    });
    const page = await context.newPage();
    const offline = HEALTH[health] === null;

    await page.route(HEALTH_URL, (route) => {
      if (offline) return route.abort('connectionrefused');
      return route.fulfill({
        status: 200,
        contentType: 'application/json',
        headers: { 'Access-Control-Allow-Origin': '*' },
        body: JSON.stringify(HEALTH[health]),
      });
    });
    page.on('request', (request) => {
      const url = request.url();
      if (url.startsWith('file:') || url.startsWith('data:') || url.startsWith('blob:') || url === HEALTH_URL) return;
      problems.push(`[${label}] request leaves the page: ${request.method()} ${url}`);
    });
    page.on('console', (message) => {
      if (message.type() !== 'error') return;
      const where = message.location().url || '';
      if (offline && (where.startsWith(HEALTH_URL) || message.text().includes('127.0.0.1:41729'))) return;
      problems.push(`[${label}] console error: ${message.text()}${where ? ` (${where})` : ''}`);
    });
    page.on('pageerror', (error) => problems.push(`[${label}] page error: ${error.message}`));

    await page.goto(PAGE_URL, { waitUntil: 'load' });
    await page.evaluate(() => document.fonts.ready);
    await page.waitForFunction(() => document.getElementById('statusPill').textContent !== 'Scanning');
    await settle(page);
    return { context, page };
  }

  // Wait for the scene that was asked for to be drawn, alone (its crossfade over).
  async function settle(page) {
    await page.waitForFunction(() => {
      const scenes = document.querySelectorAll('.scene');
      const dot = document.querySelector('.scene-dot[aria-pressed="true"]');
      return scenes.length === 1 && dot && scenes[0].classList.contains('is-active') &&
        scenes[0].getAttribute('data-scene') === dot.getAttribute('data-scene');
    });
    await page.waitForTimeout(500);
  }

  // Kafka is in the picture: her art goes through a mask, which a browser may refuse for a page opened from disk.
  // Her cheek (the scene's focus in the app's own layout) is bright; the scene behind it is dark.
  async function kafkaShows(page, section) {
    const layout = JSON.parse(fs.readFileSync(path.join(ROOT, 'app', 'ui', 'heroes', `${section.hero}.json`), 'utf8'));
    const box = await page.locator('#heroArt').boundingBox();
    const scale = Math.max(box.width / layout.size[0], box.height / layout.size[1]);
    const x = box.x + box.width - (1 - layout.focus[0]) * layout.size[0] * scale;
    const y = box.y + layout.focus[1] * layout.size[1] * scale;
    const png = await page.screenshot({ clip: { x: x - 20, y: y - 20, width: 40, height: 40 }, animations: 'disabled' });
    const light = await page.evaluate(async (data) => {
      const img = new Image();
      img.src = `data:image/png;base64,${data}`;
      await img.decode();
      const canvas = document.createElement('canvas');
      canvas.width = img.width; canvas.height = img.height;
      const c = canvas.getContext('2d');
      c.drawImage(img, 0, 0);
      const px = c.getImageData(0, 0, img.width, img.height).data;
      let sum = 0;
      for (let i = 0; i < px.length; i += 4) sum += 0.2126 * px[i] + 0.7152 * px[i + 1] + 0.0722 * px[i + 2];
      return (4 * sum) / px.length;
    }, png.toString('base64'));
    if (light < 70) problems.push(`[${section.name}] Kafka is not in the picture (her face is at ${Math.round(light)} of 255)`);
    return light;
  }

  // What moves (the logo, the light on her threads, the packets in the drawing) is held at its first frame, so two
  // runs give the same picture.
  async function shot(target, name) {
    const file = path.join(out, `${name}.png`);
    await target.screenshot({ path: file, animations: 'disabled' });
    saved.push(file);
  }

  // The whole page in one picture. The viewport is grown to the page height instead of using
  // fullPage, which would paint the fixed backdrop behind the first screen only.
  async function fullShot(page, name) {
    const { width, height } = page.viewportSize();
    const total = await page.evaluate(() => document.documentElement.scrollHeight);
    await page.setViewportSize({ width, height: total });
    await page.waitForTimeout(400);
    await shot(page, name);
    await page.setViewportSize({ width, height });
  }

  try {
    // Desktop 1440x900: each section from the top of the page, then everything expanded.
    {
      const { context, page } = await open({ width: 1440, height: 900, label: 'desktop' });
      for (const section of SECTIONS) {
        await page.click(`#tab-${section.id}`);
        await settle(page);
        await page.evaluate(() => window.scrollTo(0, 0));
        console.log(`${section.name}: her face at ${Math.round(await kafkaShows(page, section))} of 255`);
        await shot(page, `desktop-${section.name}`);
      }
      await page.click('#tab-wow');
      await page.click('#allBtn');
      await settle(page);
      await page.evaluate(() => window.scrollTo(0, 0));
      await fullShot(page, 'desktop-expand-all');
      await context.close();
    }

    // Narrower windows: the first section.
    for (const [width, height, name] of [[1024, 768, 'tablet-1024-01-wow'], [390, 844, 'mobile-390-01-wow']]) {
      const { context, page } = await open({ width, height, label: name });
      await shot(page, name);
      if (width < 600) await fullShot(page, `${name}-full`);
      await context.close();
    }

    // The status block in each state.
    for (const health of Object.keys(HEALTH)) {
      const { context, page } = await open({ width: 1440, height: 900, health, label: `status-${health}` });
      await shot(page.locator('#statusCard'), `status-${health}`);
      await context.close();
    }

    // Motion switched off by hand.
    {
      const { context, page } = await open({ width: 1440, height: 900, label: 'fx-off' });
      await page.click('#fxBtn');
      await page.waitForFunction(() => !document.body.classList.contains('fx-on'));
      await page.waitForTimeout(300);
      await shot(page, 'desktop-fx-off');
      await context.close();
    }

    // prefers-reduced-motion: the page starts with motion off.
    {
      const { context, page } = await open({ width: 1440, height: 900, reducedMotion: 'reduce', label: 'reduced-motion' });
      await shot(page, 'desktop-reduced-motion');
      await context.close();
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

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
