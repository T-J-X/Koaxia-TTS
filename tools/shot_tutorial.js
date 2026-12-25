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
 * 127.0.0.1:41729, is answered here, so every state of the status can be shown.
 *
 * It pictures the first screen with each scene, every chapter, the app's four pictures, phone and tablet widths, a
 * 200% zoom, reduced motion, a contrast theme and the page without JavaScript, and it checks as it goes: Kafka is in
 * the picture, the page never scrolls sideways, old links (#wow, #certs ...) land on their content, nothing is hidden
 * without JavaScript or with motion off, and the skip link, the picker and the questions answer to the keyboard.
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
  idle: {
    state: 'idle', error: null, backend: 'qwen3-tts', sample_rate: 24000, loading_s: null, last_load_s: 96,
    speed: 2.41, lines: 37, voice: 'piper', lines_by_voice: { qwen: 37, piper: 4 },
  },
  offline: null,   // the request is aborted: nothing is listening
};

// The scenes of the first screen, with the app's own layout of each (where her face is). The chapters' bands show
// two more (the studio and the clinic).
const SCENES = [
  { id: 'penthouse', hero: 'studio_penthouse' },
  { id: 'chair', hero: 'studio_wow' },
  { id: 'walk', hero: 'install' },
  { id: 'runway', hero: 'studio_models' },
];
const CHAPTERS = ['game', 'app', 'help', 'hood'];
const APP_TABS = ['voice', 'wow', 'health', 'models'];
// Links into the page as it was before the chapters: each still lands on what it pointed at.
const OLD_LINKS = { wow: 'game', bridge: 'hood', certs: 'hood', tools: 'help', models: 'hood' };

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

  // One page in its own context: a viewport, a /health answer, and how the browser is set.
  async function open({ width, height, health = 'ready', reducedMotion = 'no-preference', forcedColors = 'none', script = true, hash = '', label }) {
    const context = await browser.newContext({
      viewport: { width, height },
      deviceScaleFactor: 1,
      reducedMotion,
      forcedColors,
      javaScriptEnabled: script,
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

    await page.goto(PAGE_URL + (hash ? `#${hash}` : ''), { waitUntil: 'load' });
    await page.evaluate(() => document.fonts.ready);
    if (script) {
      await page.waitForFunction(() => document.getElementById('statusPill').textContent !== 'Scanning');
      await settle(page);
    }
    return { context, page };
  }

  // Wait for the scene that was asked for to be drawn on the first screen, alone (its crossfade over).
  async function settle(page) {
    await page.waitForFunction(() => {
      const scenes = document.querySelectorAll('#heroArt .scene');
      const dot = document.querySelector('.scene-dot[aria-pressed="true"]');
      return scenes.length === 1 && dot && scenes[0].classList.contains('is-active') &&
        scenes[0].getAttribute('data-scene') === dot.getAttribute('data-scene');
    });
    await page.waitForTimeout(500);
  }

  // The page never scrolls sideways, and no words are under 12 px (the logo's TTS is the one exception): a
  // drawing's words count at the size the drawing is shown.
  async function fits(page, label) {
    const over = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    if (over > 0) problems.push(`[${label}] the page is ${over} px wider than its window`);
    const small = await page.evaluate(() => {
      const found = [];
      const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      while (walk.nextNode()) {
        const el = walk.currentNode.parentElement;
        if (!walk.currentNode.textContent.trim() || el.closest('script, style, .sr-only, .logo-tts') || !el.getClientRects().length) continue;
        let px = parseFloat(getComputedStyle(el).fontSize);
        const svg = el.closest('svg');
        if (svg && svg.viewBox.baseVal.width) px *= svg.getBoundingClientRect().width / svg.viewBox.baseVal.width;
        if (px < 11.95) found.push(`"${walk.currentNode.textContent.trim().slice(0, 30)}" at ${px.toFixed(1)} px`);
      }
      return found;
    });
    if (small.length) problems.push(`[${label}] words under 12 px: ${small.slice(0, 4).join(', ')}${small.length > 4 ? ` and ${small.length - 4} more` : ''}`);
  }

  // Kafka is in the picture: her art goes through a mask, which a browser may refuse for a page opened from disk.
  // Her cheek (the scene's focus in the app's own layout) is bright; the scene behind it is dark.
  async function kafkaShows(page, scene) {
    const layout = JSON.parse(fs.readFileSync(path.join(ROOT, 'app', 'ui', 'heroes', `${scene.hero}.json`), 'utf8'));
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
    if (light < 70) problems.push(`[scene ${scene.id}] Kafka is not in the picture (her face is at ${Math.round(light)} of 255)`);
    return light;
  }

  // What moves (the logo, the light on her threads, the packets in the drawing) is held at its first frame, so two
  // runs give the same picture.
  async function shot(target, name) {
    const file = path.join(out, `${name}.png`);
    await target.screenshot({ path: file, animations: 'disabled' });
    saved.push(file);
  }

  // The whole page at once: the viewport is grown to the page height (fullPage would paint the fixed backdrop
  // behind the first screen only), so every chapter's band builds its scene and every block has eased in.
  async function whole(page, then) {
    const { width, height } = page.viewportSize();
    const scripted = await page.evaluate(() => document.documentElement.className === 'js');
    for (let pass = 0; pass < 3; pass++) {
      await page.setViewportSize({ width, height: await page.evaluate(() => document.documentElement.scrollHeight) });
      await page.waitForTimeout(300);
    }
    if (scripted) {
      await page.waitForFunction(() => !document.querySelector('.reveal:not(.is-in)') &&
        document.querySelectorAll('.band .scene.is-active').length === document.querySelectorAll('.band').length);
    }
    await page.waitForTimeout(700);
    await then();
    await page.setViewportSize({ width, height });
  }
  async function fullShot(page, name) {
    await whole(page, () => shot(page, name));
  }

  try {
    // Desktop 1440x900: the first screen with each scene, then every chapter, the app's four pictures, and the
    // page with every question open.
    {
      const { context, page } = await open({ width: 1440, height: 900, label: 'desktop' });
      for (const scene of SCENES) {
        await page.click(`.scene-dot[data-scene="${scene.id}"]`);
        await settle(page);
        console.log(`scene ${scene.id}: her face at ${Math.round(await kafkaShows(page, scene))} of 255`);
        await shot(page, `desktop-first-screen-${scene.id}`);
      }
      await page.click('.scene-dot[data-scene="penthouse"]');
      await settle(page);
      await fits(page, 'desktop');
      await whole(page, async () => {
        await shot(page, 'desktop-full');
        for (const [n, id] of CHAPTERS.entries()) await shot(page.locator(`#${id}`), `desktop-chapter-${n + 1}-${id}`);
        for (const tab of APP_TABS) {
          await page.click(`.pick[data-shot="${tab}"]`);
          const shown = await page.evaluate(() => [...document.querySelectorAll('.shot')].filter((f) => f.offsetParent).map((f) => f.id).join(','));
          if (shown !== `shot-${tab}`) problems.push(`[desktop] the app picker shows "${shown}" for ${tab}`);
          await page.waitForFunction((id) => { const img = document.querySelector(`#${id} img`); return img.complete && img.naturalWidth > 0; }, `shot-${tab}`);
          await shot(page.locator('#app .block'), `desktop-app-${tab}`);
        }
        await page.click('.pick[data-shot="voice"]');
      });
      await page.evaluate(() => { for (const d of document.querySelectorAll('details')) d.open = true; });
      await fullShot(page, 'desktop-full-all-open');
      await context.close();
    }

    // A chapter as it is read: scrolled to, the bar on top with the chapter marked.
    for (const [n, id] of CHAPTERS.entries()) {
      const { context, page } = await open({ width: 1440, height: 900, hash: id, label: `read-${id}` });
      await page.waitForFunction((chapter) => document.querySelector(`#${chapter} .band .scene.is-active`), id);
      await page.waitForTimeout(600);
      const marked = await page.evaluate(() => { const a = document.querySelector('.chap-link[aria-current]'); return a ? a.getAttribute('data-chap') : ''; });
      if (marked !== id) problems.push(`[read-${id}] the chapter bar marks "${marked}"`);
      await shot(page, `desktop-read-${n + 1}-${id}`);
      await context.close();
    }

    // Old links still land on their content.
    for (const [hash, chapter] of Object.entries(OLD_LINKS)) {
      const { context, page } = await open({ width: 1440, height: 900, hash, label: `link-${hash}` });
      await page.waitForTimeout(400);
      const state = await page.evaluate((id) => {
        const el = document.getElementById(id);
        const top = el ? el.getBoundingClientRect().top : NaN;
        const opens = el && el.getAttribute('data-open');
        return { top, inside: el ? (el.closest('section.chapter') || {}).id : '', open: !opens || document.getElementById(opens).open };
      }, hash);
      if (!(state.top >= 0 && state.top < 400) || state.inside !== chapter || !state.open) {
        problems.push(`[link-${hash}] #${hash} lands at ${Math.round(state.top)} px in "${state.inside}", open: ${state.open}`);
      }
      await context.close();
    }

    // Narrower windows, down to the narrowest phone and a 1440 window at 200% zoom (720 px).
    for (const [width, height, name] of [[1024, 768, 'tablet-1024'], [720, 450, 'zoom-200'], [390, 844, 'mobile-390'], [320, 640, 'mobile-320']]) {
      const { context, page } = await open({ width, height, label: name });
      await fits(page, name);
      await shot(page, `${name}-first-screen`);
      await page.evaluate(() => { for (const d of document.querySelectorAll('details')) d.open = true; });
      await whole(page, async () => { await fits(page, `${name} whole`); await shot(page, `${name}-full`); });
      await context.close();
    }

    // The status in each state: the chip on the first screen, and the icon's three states with the live one marked.
    for (const health of Object.keys(HEALTH)) {
      const { context, page } = await open({ width: 1440, height: 900, health, label: `status-${health}` });
      await shot(page.locator('.stage-top'), `status-${health}-chip`);
      await whole(page, async () => {
        await shot(page.locator('#status'), `status-${health}`);
        await shot(page.locator('#hood .block >> nth=0'), `status-${health}-path`);
      });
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

    // prefers-reduced-motion: the page starts with motion off, and nothing is waiting to ease in.
    {
      const { context, page } = await open({ width: 1440, height: 900, reducedMotion: 'reduce', label: 'reduced-motion' });
      const still = await page.evaluate(() => !document.body.classList.contains('fx-on') &&
        [...document.querySelectorAll('.reveal, .lane-mark, .mem-fill')].every((el) => getComputedStyle(el).opacity === '1' && el.getBoundingClientRect().width > 0 || el.classList.contains('mem-fill')));
      if (!still) problems.push('[reduced-motion] something is hidden until it moves');
      await shot(page, 'desktop-reduced-motion');
      await fullShot(page, 'desktop-reduced-motion-full');
      await context.close();
    }

    // A contrast theme (Windows high contrast): shapes keep their borders.
    {
      const { context, page } = await open({ width: 1440, height: 900, forcedColors: 'active', label: 'forced-colors' });
      await shot(page, 'desktop-forced-colors');
      await fullShot(page, 'desktop-forced-colors-full');
      await context.close();
    }

    // Without JavaScript: every chapter and all four pictures are there to read.
    {
      const { context, page } = await open({ width: 1440, height: 900, script: false, label: 'no-script' });
      const seen = await page.evaluate(() => ({
        chapters: [...document.querySelectorAll('section.chapter')].filter((c) => c.getBoundingClientRect().height > 200).length,
        pictures: [...document.querySelectorAll('.shot')].filter((f) => f.getBoundingClientRect().height > 100).length,
        hidden: [...document.querySelectorAll('.reveal')].filter((el) => getComputedStyle(el).opacity !== '1').length,
      }));
      if (seen.chapters !== CHAPTERS.length || seen.pictures !== APP_TABS.length || seen.hidden) {
        problems.push(`[no-script] ${seen.chapters} chapters, ${seen.pictures} pictures, ${seen.hidden} blocks hidden`);
      }
      await shot(page, 'desktop-no-script');
      await fullShot(page, 'desktop-no-script-full');
      await context.close();
    }

    // By keyboard: the skip link comes first and leads to the guide; the picker and a question answer to keys.
    {
      const { context, page } = await open({ width: 1440, height: 900, label: 'keyboard' });
      const focus = () => page.evaluate(() => { const el = document.activeElement; return el ? `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ''}${el.className && el.className.baseVal === undefined ? `.${String(el.className).split(' ')[0]}` : ''}` : ''; });
      await page.keyboard.press('Tab');
      if (await focus() !== 'a.skip') problems.push(`[keyboard] the first Tab lands on ${await focus()}, not the skip link`);
      await shot(page, 'keyboard-1-skip-link');
      const order = [];
      for (let i = 0; i < 14; i++) { await page.keyboard.press('Tab'); order.push(await focus()); }
      console.log(`tab order: ${order.join(' > ')}`);
      const install = order.findIndex((name) => name === 'button.btn');
      if (install < 0 || install > 3) problems.push(`[keyboard] the install line's Copy button is stop ${install + 2} of the page`);
      await page.focus('.install .btn-primary');
      await shot(page, 'keyboard-2-copy-button');
      await page.focus('.skip');
      await page.keyboard.press('Enter');
      if (await focus() !== 'main#guide') problems.push(`[keyboard] the skip link leaves focus on ${await focus()}`);

      await page.focus('.pick[data-shot="health"]');
      await page.keyboard.press('Space');
      await page.waitForTimeout(400);
      if (!(await page.evaluate(() => document.querySelector('.pick[data-shot="health"]').getAttribute('aria-pressed') === 'true' && !!document.getElementById('shot-health').offsetParent))) {
        problems.push('[keyboard] Space on the picker does not show the Health picture');
      }
      await shot(page, 'keyboard-3-picker');
      await page.focus('.pick[data-shot="models"]');
      await page.keyboard.press('Enter');
      if (!(await page.evaluate(() => !!document.getElementById('shot-models').offsetParent))) problems.push('[keyboard] Enter on the picker does not show the Models picture');

      const question = page.locator('#help details.q >> nth=1');
      await question.locator('summary').focus();
      await page.keyboard.press('Enter');
      if (!(await question.evaluate((d) => d.open))) problems.push('[keyboard] Enter does not open a question');
      await page.waitForTimeout(300);
      await shot(page, 'keyboard-4-question');
      await page.keyboard.press('Space');
      if (await question.evaluate((d) => d.open)) problems.push('[keyboard] Space does not close a question');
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
