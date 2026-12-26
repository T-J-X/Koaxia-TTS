#!/usr/bin/env node
'use strict';
/*
 * Text contrast of the app's window, measured on its real picture (docs/REDESIGN.md, section 14):
 *
 *   node tools/ui_contrast.js [--state ready|loading|piper|offline|all] [--tab voice|wow|health|models|all]
 *                             [--voice 0..1] [--update] [--picture] [--scale N] [--list]
 *   node tools/ui_contrast.js --guide [--scale N] [--list]
 *   node tools/ui_contrast.js --installer [--picture] [--scale N] [--list]
 *
 * Defaults: every state and tab at scale 1. Text over the hero stage has no one background colour, so each visible
 * line is measured against the pixels behind it: the page is pictured with its text hidden (the dark halo round it
 * stays: it is part of what is behind the letters), and light text is held against the brightest 2% of that patch, dark
 * text against the darkest 2%. WCAG 2.2 AA: 4.5:1, or 3:1 from 24 px (18.66 px bold). A disabled control's
 * words are reported, not failed.
 *
 * --guide measures the Setup Guide instead (install/tutorial.html, opened from disk): the whole page, every question open,
 * with each scene of its first screen, at a desktop, a tablet and a phone width. --installer measures every screen of the installer's window (installer.html). --voice draws the threads as while she speaks that loudly, --update opens the page with an update ready, --picture takes WebGL2 away (the still
 * picture that stands in for the stage), --list prints every
 * line instead of the lowest ones. Exits 1 when a line is under its limit. The page is served from disk with the preview
 * answers of app/ui/dev/mock.js, as in tools/shot_app.js. Needs only the playwright package (and its Chromium).
 */

const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '..');
const UI = path.join(ROOT, 'app', 'ui');
const ASSETS = path.join(ROOT, 'install', 'assets');
const GUIDE = path.join(ROOT, 'install', 'tutorial.html');
const STATES = ['ready', 'loading', 'piper', 'offline'];
const TABS = ['voice', 'wow', 'health', 'models'];
const TYPES = {
  '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.png': 'image/png',
  '.jpg': 'image/jpeg', '.svg': 'image/svg+xml', '.ttf': 'font/ttf', '.woff2': 'font/woff2', '.ico': 'image/x-icon',
};

function parseArgs(argv) {
  const opts = { states: STATES, tabs: TABS, voice: 0, update: false, guide: false, installer: false, scale: 1, list: false };
  const pick = (value, all) => {
    if (value === 'all') return all;
    if (!all.includes(value)) usage();
    return [value];
  };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--state') opts.states = pick(argv[++i], STATES);
    else if (argv[i] === '--tab') opts.tabs = pick(argv[++i], TABS);
    else if (argv[i] === '--voice') opts.voice = Number(argv[++i]);
    else if (argv[i] === '--scale') opts.scale = Number(argv[++i]);
    else if (argv[i] === '--update') opts.update = true;
    else if (argv[i] === '--picture') opts.picture = true;
    else if (argv[i] === '--guide') opts.guide = true;
    else if (argv[i] === '--installer') opts.installer = true;
    else if (argv[i] === '--list') opts.list = true;
    else usage();
  }
  if (!(opts.voice >= 0 && opts.voice <= 1) || !(opts.scale >= 1 && opts.scale <= 3)) usage();
  return opts;
}

function usage() {
  console.error('usage: node tools/ui_contrast.js [--state S|all] [--tab T|all] [--voice 0..1] [--update] [--picture] [--scale N] [--list], --guide or --installer');
  process.exit(2);
}

/** In the page: every visible line of text with its colour, its size and the part of it on screen. */
function textLines() {
  const out = [];
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const node = walk.currentNode;
    const el = node.parentElement;
    if (!node.textContent.trim() || el.closest('[hidden], .sr-only, script, style')) continue;
    const style = getComputedStyle(el);
    if (style.visibility === 'hidden' || style.display === 'none') continue;
    let opacity = 1;
    for (let e = el; e; e = e.parentElement) opacity *= Number(getComputedStyle(e).opacity);
    const range = document.createRange();
    range.selectNodeContents(node);
    for (const r of range.getClientRects()) {
      // What scroll boxes leave of it, and nothing that lies under something else
      let [left, top, right, bottom] = [r.left, r.top, r.right, r.bottom];
      for (let e = el.parentElement; e; e = e.parentElement) {
        const c = getComputedStyle(e);
        if (c.overflowX === 'visible' && c.overflowY === 'visible') continue;
        const b = e.getBoundingClientRect();
        [left, top, right, bottom] = [Math.max(left, b.left), Math.max(top, b.top), Math.min(right, b.right), Math.min(bottom, b.bottom)];
      }
      if (right - left < 2 || bottom - top < 4) continue;
      const over = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
      if (over && over !== el && !el.contains(over) && !over.contains(el)) continue;
      out.push({
        text: node.textContent.trim().slice(0, 60),
        at: `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ''}${el.classList.length ? `.${[...el.classList].join('.')}` : ''}`,
        color: style.color.match(/[\d.]+/g).map(Number), opacity, px: parseFloat(style.fontSize), weight: Number(style.fontWeight) || 400,
        off: Boolean(el.closest(':disabled, [aria-disabled="true"]')), left, top, right, bottom,
      });
    }
  }
  return out;
}

/** In the page: each line's contrast against the picture without text. */
async function measure({ png, lines, scale }) {
  const img = new Image();
  img.src = `data:image/png;base64,${png}`;
  await img.decode();
  const canvas = document.createElement('canvas');
  canvas.width = img.width;
  canvas.height = img.height;
  const x = canvas.getContext('2d', { willReadFrequently: true });
  x.drawImage(img, 0, 0);
  const linear = (v) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4);
  const light = (r, g, b) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
  return lines.map((l) => {
    const w = Math.max(1, Math.round((l.right - l.left) * scale));
    const h = Math.max(1, Math.round((l.bottom - l.top) * scale));
    const d = x.getImageData(Math.round(l.left * scale), Math.round(l.top * scale), w, h).data;
    const behind = [];
    for (let i = 0; i < d.length; i += 4) behind.push([light(d[i], d[i + 1], d[i + 2]), d[i], d[i + 1], d[i + 2]]);
    behind.sort((a, b) => a[0] - b[0]);
    const [r, g, b, alpha = 1] = l.color;
    const a = alpha * l.opacity;
    const isLight = light(r, g, b) > behind[behind.length >> 1][0];
    const worst = behind[Math.min(behind.length - 1, Math.floor(behind.length * (isLight ? 0.98 : 0.02)))];
    const ink = light(r * a + worst[1] * (1 - a), g * a + worst[2] * (1 - a), b * a + worst[3] * (1 - a));
    const ratio = (Math.max(ink, worst[0]) + 0.05) / (Math.min(ink, worst[0]) + 0.05);
    return { ...l, ratio, need: l.px >= 24 || (l.px >= 18.66 && l.weight >= 700) ? 3 : 4.5, behind: worst.slice(1).join(',') };
  });
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const browser = await chromium.launch({ ignoreDefaultArgs: ['--hide-scrollbars'] });
  // (the exe's content policy would refuse the one style this adds; tools/shot_app.js tests the page under it)
  const context = await browser.newContext({ viewport: { width: 1224, height: 700 }, deviceScaleFactor: opts.scale, bypassCSP: true });
  await context.route('**/*', (route) => {
    const rel = decodeURIComponent(new URL(route.request().url()).pathname).replace(/^\/+/, '') || 'index.html';
    const file = rel.startsWith('assets/') ? path.join(ASSETS, rel.slice(7)) : path.join(UI, rel);
    if (!fs.existsSync(file) || !fs.statSync(file).isFile()) return route.fulfill({ status: 404, body: '' });
    return route.fulfill({ status: 200, contentType: TYPES[path.extname(file)] || 'application/octet-stream', body: fs.readFileSync(file) });
  });
  let failed = 0;
  /** Measures the page as it is now, says how it went, and closes it. */
  async function report(page, label) {
    const lines = await page.evaluate(textLines);
    await page.addStyleTag({ content: '*, *::placeholder { color: transparent !important; -webkit-text-fill-color: transparent !important; caret-color: transparent !important; } svg text, svg tspan { fill: transparent !important; }' });
    await page.waitForTimeout(150);
    const png = (await page.screenshot({ animations: 'disabled' })).toString('base64');
    const rows = (await page.evaluate(measure, { png, lines, scale: opts.scale })).sort((a, b) => a.ratio / a.need - b.ratio / b.need);
    await page.close();
    const low = rows.filter((r) => r.ratio < r.need && !r.off);
    failed += low.length;
    const lowest = rows.find((r) => !r.off);
    console.log(`${label}: ${rows.length} lines of text, ${low.length} under the limit, lowest ${lowest ? lowest.ratio.toFixed(2) : '-'}`);
    for (const r of opts.list ? rows : low) {
      console.log(`  ${r.ratio < r.need ? (r.off ? 'off ' : 'LOW ') : 'ok  '}${r.ratio.toFixed(2)} of ${r.need}  ${r.px}px ${r.weight}  at ${Math.round(r.left)},${Math.round(r.top)} over ${r.behind}  "${r.text}"  ${r.at}`);
    }
  }

  if (opts.guide) {
    const guide = await browser.newContext({ deviceScaleFactor: opts.scale });
    const scenes = ['penthouse', 'chair', 'walk', 'runway'];
    const pictures = ['voice', 'wow', 'health', 'models'];
    for (const width of [1440, 1024, 390]) {
      for (const [n, scene] of scenes.entries()) {
        const page = await guide.newPage();
        await page.setViewportSize({ width, height: 900 });
        await page.goto(pathToFileURL(GUIDE).href, { waitUntil: 'load' });
        await page.evaluate(() => document.fonts.ready);
        await page.click(`.scene-dot[data-scene="${scene}"]`);
        await page.waitForFunction((id) => document.querySelectorAll('#heroArt .scene').length === 1 && document.querySelector(`#heroArt .scene.is-active[data-scene="${id}"]`), scene, { timeout: 15000 });
        // (every line is read: each question open, and one of the app's four pictures with its notes per scene)
        await page.evaluate((picture) => {
          for (const d of document.querySelectorAll('details')) d.open = true;
          document.querySelector(`.pick[data-shot="${picture}"]`).click();
        }, pictures[n % pictures.length]);
        // (as high as the page, so every line is on the picture, every chapter's band has its scene and every block has eased in)
        for (let pass = 0; pass < 3; pass++) {
          await page.setViewportSize({ width, height: await page.evaluate(() => document.documentElement.scrollHeight) });
          await page.waitForTimeout(300);
        }
        await page.waitForFunction(() => !document.querySelector('.reveal:not(.is-in)') &&
          document.querySelectorAll('.band .scene.is-active').length === document.querySelectorAll('.band').length, null, { timeout: 15000 });
        // (and what plays once has played: the deadlines' playhead, the memory bars)
        await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect && a.effect.getComputedTiming().iterations !== Infinity).map((a) => a.finished.catch(() => null))));
        await page.waitForTimeout(900);
        await report(page, `guide-${width}-${scene}`);
      }
    }
    await browser.close();
    process.exit(failed ? 1 : 0);
  }

  /** Opens a page of the window as the still picture a screenshot run draws, and measures it. */
  async function look(query, label, scene, then) {
    const page = await context.newPage();
    if (scene) await page.addInitScript((id) => localStorage.setItem('koaxia-scene', JSON.stringify({ id, since: Date.now() })), scene);
    if (opts.picture) {
      await page.addInitScript(() => {
        const get = HTMLCanvasElement.prototype.getContext;
        HTMLCanvasElement.prototype.getContext = function getContext(kind, options) { return kind === 'webgl2' ? null : get.call(this, kind, options); };
      });
    }
    await page.goto(`http://tauri.localhost/${query}&shot=1`, { waitUntil: 'load' });
    await page.waitForFunction(() => (window.__kafkaMock && window.__kafkaMock.ready) || (window.__setupMock && window.__setupMock.ready), null, { timeout: 15000 });
    await page.evaluate(() => document.fonts.ready);
    await page.waitForTimeout(900);   // the panel's entrance and the first readings
    if (then) await then(page);
    await report(page, label);
  }

  if (opts.installer) {
    const { info, views } = JSON.parse(fs.readFileSync(path.join(UI, 'dev', 'setup.json'), 'utf8'));
    const work = [...Object.keys(info).filter((name) => info[name].asks), ...Object.keys(views)].map((screen) => [screen, screen]);
    work.push(['python', 'log', (page) => page.click('#show-log')], ['python', 'close', (page) => page.click('#btn-close')]);
    const worker = async () => {
      for (let next = work.shift(); next; next = work.shift()) await look(`installer.html?screen=${next[0]}`, `installer-${next[1]}`, '', next[2]);
    };
    await Promise.all([worker(), worker(), worker()]);
    await browser.close();
    process.exit(failed ? 1 : 0);
  }

  // (the Voice tab has two hero scenes, which take turns in the app: both are measured, by the note js/hero/turns.js keeps)
  const views = opts.tabs.flatMap((tab) => (tab === 'voice' ? [[tab, 'studio', ''], [tab, 'studio_penthouse', '-penthouse']] : [[tab, 'studio', '']]));
  for (const state of opts.states) {
    for (const [tab, scene, name] of views) {
      const query = `index.html?state=${state}&tab=${tab}${opts.update ? '&update=ready' : ''}`;
      const speak = opts.voice ? (page) => page.evaluate((level) => window.__kafkaHero.voice(level), opts.voice) : null;
      await look(query, `${state}-${tab}${name}`, scene, speak);
      if (tab === 'models' && state === 'ready') {
        // The four-model layout with SoVITS selected, its reset button on and the speed announcement in view.
        await look(`${query}&own=card`, 'ready-models-tuning', scene, async (page) => {
          if (speak) await speak(page);
          await page.click('[data-tune="faster"]');
          await page.waitForFunction(() => document.getElementById('tuning-speed').textContent === '1.00×', null, { timeout: 5000 });
          await page.mouse.move(700, 660);
        });
      }
    }
  }
  await browser.close();
  process.exit(failed ? 1 : 0);
}

main().catch((error) => {
  console.error(error);
  process.exit(2);
});
