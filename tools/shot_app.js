#!/usr/bin/env node
'use strict';
/*
 * Screenshots of the app's window (app/ui) with the preview answers of app/ui/dev/mock.js, for looking at the
 * UI without Windows, WebView2 or a running server.
 *
 *   node tools/shot_app.js [--state ready|loading|piper|offline|all] [--tab voice|wow|health|models|all]
 *                          [--out DIR] [--scale N]
 *
 * Defaults: every state and every tab, 1224x700 (the window), scale 1, DIR .ui-shots/app under the repo root
 * (git-ignored). Each picture is DIR/<state>-<tab>.png.
 *
 * The page is served the way the exe serves it: from http://tauri.localhost/, with app/ui at the root and the
 * art listed in app/shell/ui-assets.txt from install/assets under assets/ (as app/shell/build.rs stages it).
 * Nothing is copied: every request is answered from disk, the page under the exe's content security policy.
 * Prints every console error, page error, failed or
 * missing file and any request that would leave the page, and exits 1 if there were any. A screenshot run
 * sets window.__kafkaShot, so the hero stage draws one still frame; the stage must be drawn on the GPU and
 * not be blank (window.__kafkaHero.probe()).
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
    '[--tab voice|wow|health|models|all] [--out DIR] [--scale N]';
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

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  fs.mkdirSync(opts.out, { recursive: true });
  const patterns = assetPatterns();
  const policy = contentPolicy();
  const problems = [];
  const saved = [];
  const browser = await chromium.launch();

  async function shoot(state, tab) {
    const label = `${state}-${tab}`;
    const context = await browser.newContext({
      viewport: { width: WIDTH, height: HEIGHT },
      deviceScaleFactor: opts.scale,
    });
    await context.addInitScript(() => { window.__kafkaShot = true; });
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
      await page.goto(`${ORIGIN}/index.html?state=${state}&tab=${tab}`, { waitUntil: 'load' });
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
      const file = path.join(opts.out, `${label}.png`);
      await page.screenshot({ path: file, animations: 'disabled' });
      saved.push(file);
    } catch (error) {
      problems.push(`[${label}] ${error.message.split('\n')[0]}`);
    } finally {
      await context.close();
    }
  }

  try {
    for (const state of opts.states) {
      for (const tab of opts.tabs) await shoot(state, tab);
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
