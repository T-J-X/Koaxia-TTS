#!/usr/bin/env node
'use strict';
/*
 * Screenshots and checks of the installer's window (app/ui/installer.html, docs/REDESIGN.md, section 12), with the
 * preview answers of app/ui/dev/mock_setup.js:
 *
 *   node tools/shot_installer.js [--screen NAME|all] [--out DIR] [--scale N] [--checks]
 *
 * Defaults: every screen, scale 1, DIR .ui-shots/installer under the repo root (git-ignored), each DIR/<name>.png.
 * What a screen says is app/ui/dev/setup.json, which core's own code writes (app/core/tests/mock_setup.rs), so a
 * picture shows the words players get. Every screen must fit its card, show its title and have a way on; the checks
 * press every button and go round the keyboard. The page is served as tools/shot_app.js serves the app's, under the
 * exe's content security policy. Exits 1 on any problem, console error or missing file. --checks takes no pictures.
 */

const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');
const { ORIGIN, WIDTH, HEIGHT, TYPES, assetPatterns, contentPolicy, fileFor } = require('./shot_app.js');

const ROOT = path.resolve(__dirname, '..');

// name: [the preview's screen, what is done on it before the picture, the buttons it must offer]
const click = (id) => (page) => page.click(id);
const SCREENS = {
  'native-first': ['native-first', null, ['Install', 'Change']],
  'native-again': ['native-again', null, ['Update', 'Change']],
  'native-no-space': ['native-no-space', null, ['Change', 'D: 340 GB free', 'E: 52 GB free', 'F: 3 GB free']],
  'native-check': ['native-check', null, ['Cancel', 'Show log']],
  'native-files': ['native-files', null, ['Show log']],
  'native-runtime': ['native-runtime', null, ['Show log']],
  'native-log': ['native-runtime', click('#show-log'), ['Hide log', 'Open the log file']],
  'native-server': ['native-server', null, ['Show log']],
  'native-voice': ['native-voice', null, ['Show log']],
  'native-checks': ['native-checks', null, ['Show log']],
  'native-test': ['native-test', null, ['Show log']],
  'native-stopped': ['native-stopped', null, ['Try again', 'Close', 'Show log']],
  'native-full-kit': ['native-full-kit', null, ['Close', 'Show log']],
  'native-done': ['native-done', null, ['Open Koaxia TTS', 'Finish', 'Show log']],
  setup: ['first', null, ['Install', 'Change']],
  'setup-again': ['again', null, ['Update', 'Change']],
  'setup-no-space': ['no-space', null, ['Change', 'Use D: (340 GB free)', 'Use E: (52 GB free)']],
  'setup-no-card': ['no-card', null, ['Change']],
  permission: ['permission', null, []],
  declined: ['declined', null, ['Try again', 'Close']],
  game: ['game', null, ['Cancel', 'Show log']],
  'installing-check': ['check', null, ['Cancel', 'Show log']],
  'installing-files': ['files', null, ['Show log']],
  installing: ['python', null, ['Show log']],
  'installing-app': ['app', null, ['Show log']],
  'installing-test': ['test', null, ['Show log']],
  'installing-log': ['python', click('#show-log'), ['Hide log', 'Open the log file']],
  'installing-close': ['python', click('#btn-close'), ['Keep it open', 'Close the window']],
  cancelled: ['cancelled', null, ['Try again', 'Close', 'Show log']],
  'stopped-busy': ['busy', null, ['Try again', 'Close']],
  'stopped-unknown': ['lost', null, ['Try again', 'Close']],
  'stopped-no-room': ['no-room', null, ['Try again', 'Close', 'Show log']],
  stopped: ['stopped', null, ['Try again', 'Close', 'Show log']],
  'stopped-long': ['stopped-long', null, ['Try again', 'Close', 'Show log']],
  'stopped-log': ['stopped-long', click('#show-log'), ['Try again', 'Close', 'Hide log', 'Open the log file']],
  'stopped-full-kit': ['full-kit', null, ['Close', 'Show log']],
  done: ['done', null, ['Open Koaxia TTS', 'Finish', 'Show log']],
  'done-notes': ['done-notes', null, ['Open Koaxia TTS', 'Finish', 'Show log']],
};

function parseArgs(argv) {
  const opts = { screens: Object.keys(SCREENS), out: path.join(ROOT, '.ui-shots', 'installer'), scale: 1, forced: false, checks: false };
  const usage = () => {
    console.error(`usage: node tools/shot_installer.js [--screen all|${Object.keys(SCREENS).join('|')}] [--out DIR] [--scale N] [--contrast-theme] [--checks]`);
    process.exit(2);
  };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--checks') opts.checks = true;
    else if (argv[i] === '--contrast-theme') opts.forced = true;   // (Windows' own contrast themes)
    else if (argv[i] === '--out' && argv[i + 1]) opts.out = path.resolve(argv[++i]);
    else if (argv[i] === '--scale') opts.scale = Number(argv[++i]);
    else if (argv[i] === '--screen') {
      const name = argv[++i];
      if (name !== 'all' && !SCREENS[name]) usage();
      if (name !== 'all') opts.screens = [name];
    } else usage();
  }
  if (!(opts.scale >= 1 && opts.scale <= 3)) usage();
  return opts;
}

/** In the page: the buttons that can be seen and pressed, and what does not fit. */
function look() {
  const seen = (el) => el.checkVisibility() && el.getBoundingClientRect().width > 0;
  const box = document.querySelector('.ask[open]') || document.querySelector('.setup');
  const name = (el) => `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ''}.${[...el.classList].join('.')}`;
  const column = document.querySelector('.setup').getBoundingClientRect();
  const foot = document.querySelector('.setup-tagline').getBoundingClientRect();
  const out = [];
  for (const el of document.querySelectorAll('.setup *')) {
    if (!seen(el) || el.closest('.log, .liquid, .sr-only')) continue;
    const r = el.getBoundingClientRect();
    // (the first and last step and Show log hang a little past the column, so that their words end with it)
    const scrolls = el.closest('.setup-line');   // (a long reason scrolls in its place)
    if (!scrolls && (r.bottom > foot.top - 6 || r.right > column.right + 16)) out.push(name(el));
    if (el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== 'visible' && !el.matches('.setup-line, input')) out.push(`${name(el)} is cut short`);
  }
  return {
    screen: document.body.dataset.screen,
    title: document.getElementById('title').textContent,
    buttons: [...box.querySelectorAll('button')].filter((b) => seen(b) && !b.disabled).map((b) => b.textContent.trim()),
    unnamed: [...document.querySelectorAll('button, a, input')].filter((b) => seen(b) && !(b.textContent.trim() || b.getAttribute('aria-label') || (b.labels && b.labels.length))).map(name),
    out,
  };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!opts.checks) fs.mkdirSync(opts.out, { recursive: true });
  const patterns = assetPatterns();
  const policy = contentPolicy();
  const problems = [];
  let pictures = 0;
  const browser = await chromium.launch({ ignoreDefaultArgs: ['--hide-scrollbars'] });

  async function open(label, screen, { query = '', still = true, ...options } = {}) {
    const context = await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT }, deviceScaleFactor: opts.scale, forcedColors: opts.forced ? 'active' : 'none', ...options });
    const page = await context.newPage();
    await page.route('**/*', (route) => {
      const url = route.request().url();
      const file = url.startsWith(`${ORIGIN}/`) ? fileFor(url, patterns) : null;
      if (!file || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
        problems.push(`[${label}] no such file: ${url}`);
        return route.fulfill({ status: 404, body: 'not found' });
      }
      const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
      return route.fulfill({
        status: 200, contentType: type, body: fs.readFileSync(file),
        headers: type.startsWith('text/html') ? { 'Content-Security-Policy': policy } : {},
      });
    });
    page.on('console', (m) => { if (m.type() === 'error') problems.push(`[${label}] console error: ${m.text()}`); });
    page.on('pageerror', (e) => problems.push(`[${label}] page error: ${e.message}`));
    await page.goto(`${ORIGIN}/installer.html?screen=${screen}${still ? '&shot=1' : ''}${query}`, { waitUntil: 'load' });
    await page.waitForFunction(() => window.__setupMock && window.__setupMock.ready, null, { timeout: 15000 });
    const ready = await page.evaluate(() => window.__setupMock.ready);
    if (ready.error) problems.push(`[${label}] did not start: ${ready.error}`);
    if (!ready.fonts) problems.push(`[${label}] the fonts did not load`);
    return page;
  }

  async function shoot(label) {
    const [screen, act, buttons] = SCREENS[label];
    const page = await open(label, screen);
    if (act) await act(page);
    await page.waitForTimeout(700);
    const stage = await page.evaluate(() => window.__kafkaHero.probe());
    if (stage.mode !== 'webgl' || !(stage.lit > 0.3 && stage.spread > 0.03)) problems.push(`[${label}] the hero stage is not drawn (${JSON.stringify(stage)})`);
    const now = await page.evaluate(look);
    if (screen.startsWith('native-')) {
      const words = await page.locator('body').innerText();
      expect(label, 'legacy instructions in Beta', !/Python|PyTorch|Qwen|RTX 20-series|1 to 8 minutes/i.test(words));
      if (now.screen === 'setup') {
        expect(label, 'missing device guidance', ['without a graphics card', 'NVIDIA RTX', 'AMD', 'Intel', 'processor'].every((part) => words.includes(part)));
      }
      if (screen === 'native-no-space') expect(label, 'wrong kit size', words.includes('3 GB') && !(await page.isEnabled('#install')));
      if (screen === 'native-test') expect(label, 'no explanation of a silent test', words.includes('silently'));
      if (screen === 'native-done') expect(label, 'no way to hear the voice', words.includes('Test Kafka Voice'));
      const steps = await page.locator('.step-word').allTextContents();
      expect(label, 'wrong progress markers', steps.join() === 'Kit,Files,Runtime,Server,Voice,Checks,Test', steps);
    }
    if (!now.title) problems.push(`[${label}] has no title`);
    for (const b of buttons) if (!now.buttons.includes(b)) problems.push(`[${label}] has no "${b}" button (${now.buttons.join(', ')})`);
    for (const b of now.buttons) if (!buttons.includes(b)) problems.push(`[${label}] shows a "${b}" button it should not`);
    for (const el of now.unnamed) problems.push(`[${label}] ${el} has no name`);
    for (const el of now.out) problems.push(`[${label}] does not fit: ${el}`);
    if (!opts.checks) {
      await page.screenshot({ path: path.join(opts.out, `${label}.png`), animations: 'disabled', omitBackground: true });
      pictures++;
    }
    await page.context().close();
  }

  // ---- What the buttons do ----

  const calls = (page) => page.evaluate(() => window.__setupMock.calls);
  /** Waits until the page has asked the host for this (it does so a tick after the click). */
  const asked = (page, name, times = 1) => page.waitForFunction(([n, t]) => window.__setupMock.calls.filter(([c]) => c === n).length >= t, [name, times], { timeout: 3000 });
  const turnTo = (page, view, screen) => page.evaluate((v) => { window.__setupMock.view = v; }, view)
    .then(() => page.waitForFunction((s) => document.body.dataset.screen === s, screen, { timeout: 5000 }));
  function expect(label, what, ok, got) {
    if (!ok) problems.push(`[${label}] ${what}${got === undefined ? '' : ` (${JSON.stringify(got)})`}`);
  }

  /** Setup, the choices sent on, each screen as the install goes, and the way out. */
  async function wholeWay() {
    const label = 'whole way';
    const page = await open(label, 'first');
    await page.fill('#name', 'Sylvanas');
    await page.uncheck('#start');
    await page.click('#change');
    await page.waitForFunction(() => document.getElementById('folder-path').textContent.startsWith('D:'));
    expect(label, 'the keyboard is not back on Change', await page.evaluate(() => document.activeElement.id === 'change'));
    await page.press('#name', 'Enter');   // (Enter in the name installs, as in any form)
    await page.waitForFunction(() => document.body.dataset.screen === 'permission');
    const sent = (await calls(page)).find(([name]) => name === 'install');
    expect(label, 'the choices were not sent as made', sent && sent[1].dir === 'D:\\Koaxia TTS' && sent[1].name === 'Sylvanas' && sent[1].startWithWindows === false, sent);
    expect(label, 'the keyboard is not on the title of the new screen', await page.evaluate(() => document.activeElement.id === 'title'));
    await turnTo(page, 'game', 'game');
    await page.click('#cancel');
    await asked(page, 'cancel');
    await turnTo(page, 'python', 'installing');
    expect(label, 'Cancel is still there once it changes things', !(await page.isVisible('#cancel')));
    const bar = await page.evaluate(() => {
      const el = document.getElementById('bar');
      return { now: el.getAttribute('aria-valuenow'), text: el.getAttribute('aria-valuetext'), at: document.querySelector('.steps [aria-current="step"]').textContent, width: el.querySelector('i').getBoundingClientRect().width / el.getBoundingClientRect().width };
    });
    expect(label, 'the bar does not say where it is', bar.now === '34' && bar.text.includes('Python') && bar.at === 'Python' && Math.abs(bar.width - 0.345) < 0.03, bar);
    await turnTo(page, 'stopped', 'stopped');
    await page.click('#retry');
    await page.waitForFunction(() => document.body.dataset.screen === 'permission');
    await turnTo(page, 'done-notes', 'done');
    await page.click('#open-app');
    await asked(page, 'close');
    const opened = (await calls(page)).filter(([name]) => name === 'open').map(([, args]) => args.what);
    expect(label, 'Open Koaxia TTS did not open the app', opened.join() === 'app', opened);
    await page.context().close();
  }

  /** Choosing a drive and retrying never changes the native kit or its step names. */
  async function nativeSetup() {
    const label = 'native setup';
    const page = await open(label, 'native-no-space');
    await page.locator('#drives button').last().click();
    await page.waitForFunction(() => document.getElementById('folder-path').textContent.startsWith('F:'));
    expect(label, 'free space is for another drive', await page.textContent('#folder-free') === '3 GB free on F:');
    await page.click('#install');
    await asked(page, 'install');
    const sent = (await calls(page)).find(([name]) => name === 'install');
    expect(label, 'the selected folder was lost', sent?.[1].dir === 'F:\\Koaxia TTS', sent);
    await turnTo(page, 'native-runtime', 'installing');
    expect(label, 'the wrong step was announced', (await page.getAttribute('#bar', 'aria-valuetext')).includes('runtime'));
    await turnTo(page, 'native-stopped', 'stopped');
    await page.click('#retry');
    await page.waitForFunction(() => document.body.dataset.screen === 'permission');
    await turnTo(page, 'native-test', 'installing');
    expect(label, 'retry lost the speech check', (await page.textContent('#more')).includes('silently'));
    await page.context().close();
  }

  /** Close: at once on Setup, a question while it installs, answered both ways and with Esc; Alt+F4 comes as an event. */
  async function closing() {
    const label = 'closing';
    const closed = async (page) => (await calls(page)).filter(([name]) => name === 'close').length;
    const setup = await open(label, 'first');
    await setup.click('#btn-close');
    await asked(setup, 'close');
    await setup.context().close();
    const page = await open(label, 'python');
    await page.click('#btn-close');
    expect(label, 'the question did not open on Keep it open', await page.evaluate(() => document.activeElement.id === 'ask-stay'));
    await page.keyboard.press('Escape');
    expect(label, 'Esc closed the window', !(await page.isVisible('#ask')) && (await closed(page)) === 0);
    await page.evaluate(() => import('./dev/mock.js').then((m) => m.emit('setup://close')));
    expect(label, 'Alt+F4 did not ask', await page.isVisible('#ask'));
    await page.click('#ask-stay');
    expect(label, 'Keep it open closed the window', (await closed(page)) === 0);
    await page.click('#btn-close');
    await page.click('#ask-close');
    await asked(page, 'close');
    await page.click('#btn-close');
    await turnTo(page, 'done', 'done');
    expect(label, 'the question stays after the install is over', !(await page.isVisible('#ask')));
    await page.context().close();
  }

  /** On a first install only Open asks for the app. A slow launch, a failure and a retry each have a single owner. */
  async function firstOpen() {
    const label = 'first open';
    const finish = await open(label, 'done');
    await finish.click('#finish');
    await asked(finish, 'close');
    expect(label, 'Finish opened an app that was closed', !(await calls(finish)).some(([name]) => name === 'open'));
    await finish.context().close();
    const page = await open(label, 'done');
    await page.evaluate(() => {
      window.__setupMock.openApp = () => new Promise((_, reject) => { window.__failOpen = reject; });
      const button = document.getElementById('open-app');
      button.click();
      button.click();
    });
    await asked(page, 'open');
    expect(label, 'two starts while waiting', (await calls(page)).filter(([name]) => name === 'open').length === 1);
    await page.evaluate(() => window.__failOpen('Koaxia TTS could not open.'));
    await page.waitForFunction(() => document.getElementById('more').textContent === 'Koaxia TTS could not open.');
    expect(label, 'failed open closed the window', !(await calls(page)).some(([name]) => name === 'close'));
    expect(label, 'the retry lost the keyboard', await page.evaluate(() => document.activeElement.id === 'open-app'));
    await page.evaluate(() => { window.__setupMock.openApp = null; });
    await page.keyboard.press('Enter');
    await asked(page, 'close');
    const actions = (await calls(page)).map(([name]) => name).filter((name) => ['open', 'close'].includes(name));
    expect(label, 'wrong end after a successful retry', actions.join() === 'open,open,close', actions);
    await page.context().close();
  }

  /** Words from the installer are words: markup in them is shown, not made. */
  async function wordsOnly() {
    const label = 'words only';
    const page = await open(label, 'stopped');
    await page.evaluate(async () => {
      const { views } = await (await fetch('dev/setup.json')).json();
      const bad = '<img src=x onerror="window.__bad=1"><b>bold</b>';
      Object.assign(views.stopped, { title: bad, line: bad, more: bad, notes: [bad] });
      window.fetch = async () => ({ json: async () => ({ views, info: {} }) });
      window.__setupMock.view = 'stopped';
    });
    await page.click('#retry');
    await page.waitForFunction(() => document.body.dataset.screen === 'permission');
    await turnTo(page, 'stopped', 'stopped');
    const made = await page.evaluate(() => ({ elements: document.querySelectorAll('.setup-said img, .setup-said b, h1 *').length, line: document.getElementById('line').textContent, bad: window.__bad }));
    expect(label, "the installer's words became markup", made.elements === 0 && !made.bad && made.line.includes('<b>'), made);
    await page.context().close();
  }

  /** Every control by keyboard, in the order they stand, each with a ring that shows. */
  async function keyboard() {
    const label = 'keyboard';
    const page = await open(label, 'first');
    const at = [];
    await page.evaluate(() => document.body.focus());
    for (let i = 0; i < 14; i++) {
      await page.keyboard.press('Tab');
      const now = await page.evaluate(() => {
        const el = document.activeElement;
        if (el === document.body) return null;   // (once round)
        const s = getComputedStyle(el);
        return { id: el.id || el.className || el.tagName, ring: s.outlineStyle !== 'none' || s.boxShadow !== 'none' };
      });
      if (!now || at.some((x) => x.id === now.id)) break;
      at.push(now);
    }
    const ids = at.map((x) => x.id).join(' ');
    expect(label, 'the order is not the one on screen', /name change start install btn-minimize btn-close tjx-badge/.test(ids), ids);
    expect(label, 'a control has no focus ring', at.every((x) => x.ring), at.filter((x) => !x.ring));
    await page.context().close();
  }

  /** Nothing moves with reduced motion, nor while the window is hidden; it asks no more once it is over. */
  async function stillness() {
    const label = 'stillness';
    const moving = (page) => page.evaluate(() => document.getAnimations().filter((a) => a.playState === 'running').map((a) => a.animationName || a.transitionProperty));
    const calm = await open(label, 'python', { still: false, reducedMotion: 'reduce' });
    await calm.waitForTimeout(400);
    expect(label, 'something moves with reduced motion', (await moving(calm)).length === 0, await moving(calm));
    await calm.context().close();
    const page = await open(label, 'python');
    const reads = () => page.evaluate(() => {
      if (!window.__asked) {
        window.__asked = { n: 0 };
        const real = window.fetch;
        window.fetch = (...a) => { window.__asked.n++; return real(...a); };
      }
      return window.__asked.n;
    });
    await reads();
    await page.evaluate(() => import('./dev/mock.js').then((m) => m.emit('setup://visible', false)));
    await page.waitForTimeout(300);
    const before = await reads();
    await page.waitForTimeout(1300);
    expect(label, 'it goes on asking while hidden', (await reads()) === before);
    await page.evaluate(() => import('./dev/mock.js').then((m) => m.emit('setup://visible', true)));
    await page.waitForTimeout(900);
    expect(label, 'it does not ask again when shown', (await reads()) > before);
    await turnTo(page, 'done', 'done');
    const over = await reads();
    await page.waitForTimeout(1000);
    expect(label, 'it goes on asking after the end', (await reads()) === over);
    await page.context().close();
  }

  try {
    const work = [
      ...[wholeWay, nativeSetup, closing, firstOpen, wordsOnly, keyboard, stillness].map((check) => [check.name, check]),
      ...opts.screens.map((label) => [label, () => shoot(label)]),
    ];
    const worker = async () => {
      for (let next = work.shift(); next; next = work.shift()) {
        const [name, run] = next;
        await run().catch((e) => problems.push(`[${name}] ${e.message.split('\n')[0]}`));
      }
    };
    await Promise.all([worker(), worker(), worker()]);
  } finally {
    await browser.close();
  }
  if (problems.length) {
    console.error(`${problems.length} problem(s):`);
    for (const p of problems) console.error(`  ${p}`);
    process.exit(1);
  }
  console.log(`${opts.screens.length} screens (${pictures} pictures), every button, no console or page errors.`);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
