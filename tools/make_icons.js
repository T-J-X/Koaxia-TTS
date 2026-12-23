#!/usr/bin/env node
'use strict';
/*
 * Makes the app's icon files from the brand drawings (docs/design/brand, docs/REDESIGN.md section 11):
 *
 *   node tools/make_icons.js [--out DIR]      (default: install/assets)
 *
 *   kafka_app.ico                      the exe, the Start menu, the desktop icons and the installer's windows
 *   kafka_ring_<green|amber|red|grey>.png   the tray, and the taskbar while the app runs: the same mark with
 *                                      the TTS server's state (the files keep their first names, which the exe
 *                                      and the scripts know them by)
 *
 * Small sizes (16 to 40 px) use the simple mark, an orb with the K in it and one orbit, so they read on a dark and
 * on a light taskbar; from 48 px the full logo, its K breaking out of the orb. A state is never told by colour
 * alone: ready is the clean mark, Piper or loading has an amber dot, offline is dimmed with a red dot, and before the
 * first answer the mark is grey.
 *
 * Needs only the playwright package (and its Chromium), which does the drawing.
 */

const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '..');
const BRAND = path.join(ROOT, 'docs', 'design', 'brand');
const STATE_PX = 256;
const DOT = { amber: '#FFB84D', red: '#FF5C77' };

const read = (name) => fs.readFileSync(path.join(BRAND, name), 'utf8');

/** One symbol of the logo sprite as a picture of its own. */
function fromSprite(symbol, box) {
  const sprite = read('koaxia-symbols-quantum.svg');
  const inner = sprite.slice(sprite.indexOf('>', sprite.indexOf('<svg')) + 1, sprite.lastIndexOf('</svg>'));
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${box} ${box}">${inner}<use href="#${symbol}" width="${box}" height="${box}"/></svg>`;
}

/** The simple mark at any size: the 32 px drawing with the sprite's sharp K in place of its 32 px pictures. */
function simpleMark() {
  const sprite = read('koaxia-symbols-quantum.svg');
  const picture = (id) => {
    const at = sprite.indexOf(`id="${id}"`);
    const found = at < 0 ? null : /href="(data:image\/[a-z]+;base64,[A-Za-z0-9+/=]+)"/.exec(sprite.slice(at));
    if (!found) throw new Error(`the sprite has no picture ${id}`);
    return found[1];
  };
  const parts = [picture('kx-g-Kiu'), picture('kx-g-Ksu')];   // the K, then its stem again over the orbit
  let n = 0;
  const svg = read('koaxia-mark-32.svg').replace(/href="data:image\/[a-z]+;base64,[A-Za-z0-9+/=]+"/g, () => `href="${parts[n++]}"`);
  if (n !== 2) throw new Error(`the 32 px mark has ${n} pictures, not 2`);
  return svg;
}

/** The simple mark with a state: a dot with a dark edge at its foot, or the colour taken out of it. */
function stateMark(state) {
  const svg = simpleMark();
  const dim = state === 'red' ? 'saturate(0.35) brightness(0.72)' : state === 'grey' ? 'saturate(0) brightness(0.86)' : '';
  const open = svg.indexOf('>', svg.indexOf('</defs>')) + 1;
  const body = svg.slice(open, svg.lastIndexOf('</svg>'));
  const dot = DOT[state]
    ? `<circle cx="25" cy="25.2" r="6.8" fill="#0A0C1E"/><circle cx="25" cy="25.2" r="5.3" fill="${DOT[state]}"/>` : '';
  return `${svg.slice(0, open)}<g${dim ? ` style="filter:${dim}"` : ''}>${body}</g>${dot}</svg>`;
}

/** A .ico file of PNG pictures: [{px, png}], in the order given. */
function ico(pictures) {
  const head = Buffer.alloc(6 + 16 * pictures.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(pictures.length, 4);
  let offset = head.length;
  pictures.forEach(({ px, png }, i) => {
    const at = 6 + 16 * i;
    head.writeUInt8(px % 256, at);
    head.writeUInt8(px % 256, at + 1);
    head.writeUInt16LE(1, at + 4);
    head.writeUInt16LE(32, at + 6);
    head.writeUInt32LE(png.length, at + 8);
    head.writeUInt32LE(offset, at + 12);
    offset += png.length;
  });
  return Buffer.concat([head, ...pictures.map((p) => p.png)]);
}

async function main() {
  const i = process.argv.indexOf('--out');
  const out = i > 0 ? path.resolve(process.argv[i + 1]) : path.join(ROOT, 'install', 'assets');
  fs.mkdirSync(out, { recursive: true });
  const browser = await chromium.launch();
  try {
    // Reduced motion: the logo stands at its first frame.
    const page = await (await browser.newContext({ reducedMotion: 'reduce' })).newPage();
    /** An SVG at `px`, drawn large and scaled down smoothly, as PNG bytes. */
    const draw = async (svg, px) => {
      const png = await page.evaluate(async ({ svg, px }) => {
        const img = new Image();
        img.src = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
        img.width = img.height = 1024;
        await img.decode();
        let from = document.createElement('canvas');
        from.width = from.height = 1024;
        from.getContext('2d').drawImage(img, 0, 0, 1024, 1024);
        for (let size = 512; ; size = Math.floor(size / 2)) {
          const to = document.createElement('canvas');
          to.width = to.height = Math.max(px, size);
          const x = to.getContext('2d');
          x.imageSmoothingQuality = 'high';
          x.drawImage(from, 0, 0, to.width, to.height);
          from = to;
          if (to.width === px) break;
        }
        return from.toDataURL('image/png').split(',')[1];
      }, { svg, px });
      return Buffer.from(png, 'base64');
    };

    const simple = simpleMark();
    const pictures = [{ px: 16, png: await draw(read('koaxia-mark-16.svg'), 16) }];
    for (const px of [20, 24, 32, 40]) pictures.push({ px, png: await draw(simple, px) });
    for (const px of [48, 64]) pictures.push({ px, png: await draw(fromSprite('koaxia-mark-ui', 256), px) });
    for (const px of [128, 256]) pictures.push({ px, png: await draw(fromSprite('koaxia-mark', 256), px) });
    fs.writeFileSync(path.join(out, 'kafka_app.ico'), ico(pictures));
    console.log(`kafka_app.ico: ${pictures.map((p) => p.px).join(', ')} px`);
    for (const state of ['green', 'amber', 'red', 'grey']) {
      fs.writeFileSync(path.join(out, `kafka_ring_${state}.png`), await draw(stateMark(state), STATE_PX));
      console.log(`kafka_ring_${state}.png: ${STATE_PX} px`);
    }
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
