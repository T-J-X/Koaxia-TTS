// The hero stage on the GPU (WebGL2): Kafka in her scene, crisp over a softened plate, in the approved "Stage"
// look (docs/REDESIGN.md, section 6).
//
// Layers, back to front: the back (the softened plate, her shadow on it, fog, wash, scanlines, shade and the
// scrim behind the text column, all in one pass), far dust, the stretches of her threads under her, Kafka (cut
// out of the art, never graded, with a rim of the scene's own light), the stretches over her, the heartbeat (exam
// scene), near dust. The mouse moves each layer by its depth; the camera drifts slowly in towards the scene's
// focus and back, nearer layers growing a little more. On a scene change the old picture slips away in three
// slices while the new scene settles. Her voice brightens and quickens the threads; the state colour tints them.
//
// Everything that does not change from frame to frame is baked once when a scene loads: the plate's blur, her
// cut-out, the light of her rim, her shadow and the glow of the threads. A frame at rest is drawn straight to the
// screen; only a slip needs a copy of the stage, of the picture it replaces.
//
// Motion: one frame per screen refresh (owner, 2026-12-14: 120 a second on a 120 Hz screen), at rest and
// while she speaks; her voice shows in the look, not the rate. 30 a second once a slow renderer is caught. It
// stops (one still frame) with prefers-reduced-motion, in a screenshot run, and while the window is hidden
// or minimised (pause()).

import { DEPTH, DRIFT, ECHOES, clamp, easeSlip, followVoice, inksFor, keyframes, lightOf, lookFor, mix, rgb, seeded, swing } from './look.js';
import { LAYOUT, centreOf, spotGeometry, threadGeometry, turnsOf } from './threads.js';
import * as S from './shaders.js';
import { dropTarget, imageTexture, indexBuffer, program, target, vertexArray } from './gl.js';

// The slip of a scene change: three slices leave 30 ms apart, each over SLIP_MS; the new scene settles over the
// same time, SETTLE_AFTER_MS later. The light on the cuts comes at most once a second, so tabbing quickly never
// flashes (WCAG 2.3.1).
const SLIP_MS = 360;
const SLICES = [-30, 39, -48];   // how far each slice slides down the cut, css px
const SLICE_GAP_MS = 30;
const SETTLE_AFTER_MS = 40;
const SETTLE_FROM = 1.03;
const FLASH_MS = 240;
const FLASH_GAP_MS = 1000;
const SLIP_END_MS = SLIP_MS + SLICE_GAP_MS * (SLICES.length - 1);
const CAP_FRAME_MS = 25;    // frames further apart than this (median; under 40 a second): keep to 30
const SLOW_FRAME_MS = 45;   // frames further apart than this (under 22 a second) mean drawing is too costly
const SLOW_COST_MS = 12;    // and so does a frame that really costs this much (a GPU draws one in under 2 ms)
const SHADOW = { offset: [26, 16], color: [8 / 255, 0, 15 / 255], opacity: 0.45 };
const SHADE = { sheet: 0.3, offline: 0.4 };   // how far the scene behind her is set back
const RIM = 3;              // her rim light's width, css px
const OFFLINE_THREADS = 0.25;
// The threads: how wide the stroke is over and under her (against its layout width), and the sigma (art px) and
// the number of copies of the glow round it
const OVER = { width: 1.05, sigma: 5, copies: 2 };
const UNDER = { width: 0.7, sigma: 2.5, copies: 1 };
const ECHO_WIDTH = 0.6;
const EVERY = [1, 1, 1, 1];
const KEEP_SCENES = 3;
const SPRITE_FLOATS = 10;
const CORNERS = [[-1, -1], [1, -1], [-1, 1], [-1, 1], [1, -1], [1, 1]];

// The heartbeat (Add-HeroSpot): the glow on the point and its ripple over one beat
const BEAT_GLOW = [[0, 0.2], [0.07, 0.95], [0.18, 0.4], [0.27, 0.8], [0.5, 0.2], [1, 0.2]];
const BEAT_SIZE = [[0, 0.8], [0.07, 1], [0.6, 2.6], [1, 2.6]];
const BEAT_RING = [[0, 0], [0.07, 0.7], [0.6, 0], [1, 0]];

// The art and the layouts come from the page's own files. A picture is decoded once, off the main thread,
// as it is: not premultiplied, no colour conversion (the mask's alpha is her outline).
async function loadImage(url) {
  if (typeof createImageBitmap !== 'function') {
    const img = new Image();
    img.src = url;
    await img.decode().catch(() => { throw new Error(`${url} did not load`); });
    return img;
  }
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  return createImageBitmap(await res.blob(), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
}

async function loadLayout(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  return res.json();
}

export class Stage {
  /**
   * @param {HTMLElement} host the stage element (the canvas fills it)
   * @param {{still?: boolean}} options still: a screenshot run (one still frame).
   * @param {(reason: string) => void} [options.onFail] called once if the stage cannot go on (a scene did
   *   not load, or the GPU context was lost and not given back): the page shows a still picture instead.
   */
  constructor(host, { still = false, onFail = null } = {}) {
    this.host = host;
    this.shot = still;
    this.onFail = onFail;
    this.canvas = document.createElement('canvas');
    this.canvas.className = 'stage-art hero-canvas';
    this.canvas.setAttribute('aria-hidden', 'true');
    Object.assign(this.canvas.style, { position: 'absolute', inset: '0', width: '100%', height: '100%' });
    const options = {
      alpha: false, antialias: false, depth: false, stencil: false, premultipliedAlpha: true,
      preserveDrawingBuffer: false, powerPreference: 'low-power',
    };
    // A GPU that is really the CPU (SwiftShader, Microsoft's WARP) refuses a context with this flag: the
    // stage then takes one without it and stands still (it would keep the browser process busy otherwise)
    let gl = this.canvas.getContext('webgl2', { ...options, failIfMajorPerformanceCaveat: true });
    const slowGpu = !gl;
    if (!gl) gl = this.canvas.getContext('webgl2', options);
    if (!gl) throw new Error('WebGL2 is not available');
    this.gl = gl;

    this.scenes = new Map();   // id -> scene (GPU resources), most recently used last
    this.top = null;           // the scene shown
    this.slip = null;          // a scene change under way: {start (ms), flash, at (ms in, for a still frame)}
    this.wanted = '';
    this.time = 0;             // seconds of motion so far (stands still while paused)
    this.last = 0;
    this.frames = 0;
    this.raf = 0;
    this.tickBound = (t) => this.tick(t);
    this.paused = false;
    this.voiceTarget = 0;
    this.voiceAt = -Infinity;
    this.voice = 0;
    this.pointerAt = 0;
    this.stillVoice = 0;       // the voice a still frame shows (0; screenshots of her speaking set it)
    this.lastFlash = -Infinity;
    this.tilt = [0, 0];
    this.tiltTarget = [0, 0];
    this.inks = inksFor('grey');
    this.inkTarget = this.inks;
    this.size = { w: 0, h: 0, dpr: 1 };
    this.waiting = [];         // setScene() calls waiting to see their scene drawn: resolve(drawn?)
    this.listeners = [];

    this.reduced = window.matchMedia ? window.matchMedia('(prefers-reduced-motion: reduce)') : null;
    // Windows high contrast: the stage is not drawn at all (the column's text keeps the window's colours)
    this.forced = window.matchMedia ? window.matchMedia('(forced-colors: active)') : null;
    // Drawn by the CPU (no usable GPU): one still frame, so the page's own work never waits on the stage
    const info = gl.getExtension('WEBGL_debug_renderer_info');
    const renderer = info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : '';
    this.software = slowGpu || /swiftshader|basic render|llvmpipe|software|warp/i.test(renderer);
    // The page's Liquid Glass drops its lenses and blur when the GPU is not doing the drawing (js/lens.js, kit.css).
    if (this.software) document.documentElement.classList.add('fg-lite');
    this.slow = false;         // set by the watchdog when drawing is too costly here (see watchdog)
    this.capped = false;       // set by the watchdog: 30 frames a second at most from then on
    this.fastIntervals = [];
    this.wasBusy = false;
    this.due = 0;
    this.intervals = [];
    this.costs = [];
    this.drawn = 0;
    this.onePixel = new Uint8Array(4);
    try {
      this.build();
    } catch (err) {
      this.loseContext();
      throw err;
    }
    host.appendChild(this.canvas);
    this.watch();
  }

  loseContext() {
    const lose = this.gl.getExtension('WEBGL_lose_context');
    if (lose) lose.loseContext();
  }

  /** Settles every setScene() still waiting: true once its scene is drawn, false if it never will be. */
  settle(drawn) {
    const waiting = this.waiting;
    this.waiting = [];
    for (const resolve of waiting) resolve(drawn);
  }

  fail(reason) {
    this.settle(false);
    if (this.failed) return;
    this.failed = true;
    this.stop();
    if (this.onFail) this.onFail(reason);
  }

  /** Whether anything moves: not with reduced motion, not in a screenshot run. */
  get motion() {
    return !this.shot && !this.software && !this.slow && !(this.reduced && this.reduced.matches)
      && !(this.forced && this.forced.matches);
  }


  // ---- GPU resources that do not depend on a scene ----

  build() {
    const gl = this.gl;
    const pos = ['a_pos'];
    this.p = {
      back: program(gl, S.BACK_VS, S.BACK_FS, []),
      fig: program(gl, S.LAYER_VS, S.FIG_FS, pos),
      glow: program(gl, S.LAYER_VS, S.GLOW_FS, pos),
      thread: program(gl, S.THREAD_VS, S.THREAD_FS, ['a_point', 'a_normal', 'a_side', 'a_s', 'a_limit']),
      sprite: program(gl, S.SPRITE_VS, S.SPRITE_FS, ['a_center', 'a_corner', 'a_radius', 'a_color', 'a_kind']),
      cut: program(gl, S.FULL_VS, S.CUT_FS, []),
      blur: program(gl, S.FULL_VS, S.BLUR_FS, []),
      slip: program(gl, S.FULL_VS, S.SLIP_FS, []),
    };
    // A quad in art px, set per draw (the whole art, or the part the threads' glow covers)
    this.quadData = new Float32Array(12);
    this.quad = vertexArray(gl, [2], this.quadData, gl.DYNAMIC_DRAW);
    this.spriteData = new Float32Array(SPRITE_FLOATS * 6 * 32);
    this.sprites = vertexArray(gl, [2, 2, 1, 4, 1], new Float32Array(SPRITE_FLOATS * 6 * 32), gl.DYNAMIC_DRAW);
    this.empty = gl.createVertexArray();
    this.old = null;   // the picture a slip takes away
    gl.disable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  }

  watch() {
    const on = (target, type, fn, opts) => {
      target.addEventListener(type, fn, opts);
      this.listeners.push(() => target.removeEventListener(type, fn, opts));
    };
    on(this.canvas, 'webglcontextlost', (e) => {
      e.preventDefault();
      this.stop();
      this.lost = true;
      this.settle(false);
      // Given back soon (a driver reset), the stage builds itself again; otherwise a still picture
      clearTimeout(this.lostTimer);
      this.lostTimer = setTimeout(() => { if (this.lost) this.fail('the GPU context was lost'); }, 3000);
    });
    on(this.canvas, 'webglcontextrestored', () => {
      if (this.failed) return;
      clearTimeout(this.lostTimer);
      this.lost = false;
      this.scenes.clear();
      this.top = null;
      this.slip = null;
      this.build();
      const id = this.wanted;
      this.wanted = '';
      if (id) this.setScene(id);
    });
    // The mouse: the stage lies under the controls and takes no pointer events, so ask the window
    on(window, 'pointermove', (e) => {
      const { w, h } = this.size;
      if (!w || !h) return;
      const r = this.hostRect || this.host.getBoundingClientRect();
      this.pointerAt = performance.now();
      this.tiltTarget = [
        clamp(((e.clientX - r.left) / w - 0.62) * 2.4, -1, 1),
        clamp(((e.clientY - r.top) / h - 0.5) * 2.0, -1, 1),
      ];
    }, { passive: true });
    const away = () => { this.tiltTarget = [0, 0]; };
    on(document.documentElement, 'pointerleave', away);
    on(window, 'blur', away);
    on(document, 'visibilitychange', () => this.kick());
    if (this.reduced) on(this.reduced, 'change', () => this.kick(true));
    const contrast = () => {
      this.canvas.style.display = this.forced && this.forced.matches ? 'none' : '';
      this.kick(true);
    };
    if (this.forced) on(this.forced, 'change', contrast);
    contrast();
    const measure = () => {
      this.hostRect = this.host.getBoundingClientRect();
      this.kick(true);
    };
    on(window, 'resize', measure);
    if (typeof ResizeObserver === 'function') {
      this.resizer = new ResizeObserver(measure);
      this.resizer.observe(this.host);
      this.listeners.push(() => this.resizer.disconnect());
    }
    measure();
  }

  // ---- Scenes ----

  /** Shows a scene. Resolves true once it is drawn; false if another scene was asked for first, or it
   *  cannot be drawn (it did not load, or the GPU context is gone). */
  setScene(id) {
    if (this.failed) return Promise.resolve(false);
    if (id === this.wanted && this.top && this.top.id === id) return Promise.resolve(true);
    this.wanted = id;
    return this.scene(id)
      .then((scene) => {
        if (this.wanted !== id || this.lost) return false;
        if (this.top !== scene) {
          // The picture on screen goes (a change while the last one still slips takes that picture as it is,
          // so nothing jumps, dims or flashes)
          if (this.top && this.motion && !this.asleep) this.startSlip(performance.now());
          else this.endSlip();
          this.top = scene;
          this.resetScene(scene);
        }
        return new Promise((resolve) => {
          this.waiting.push(resolve);
          // While nobody can see the window no frame comes: draw this one now, still
          if (this.asleep) this.frame(0);
          else this.kick(true);
        });
      })
      .catch((err) => {
        // The context went while it loaded: when it is given back the stage loads the scene again (and if
        // it is not, the still picture takes over after 3 s)
        if (this.lost) return false;
        console.error('hero', id, err);
        this.fail(`scene ${id} did not load`);
        return false;
      });
  }

  scene(id) {
    const cached = this.scenes.get(id);
    if (cached) {
      this.scenes.delete(id);
      this.scenes.set(id, cached);
      return cached.ready;
    }
    const entry = { id };
    entry.ready = this.loadScene(entry);
    this.scenes.set(id, entry);
    entry.ready.catch(() => this.scenes.delete(id));
    return entry.ready;
  }

  async loadScene(entry) {
    const data = await loadLayout(`heroes/${entry.id}.json`);
    const [art, clean, mask] = await Promise.all([data.art, data.clean, data.mask].map((f) => loadImage(`assets/${f}`)));
    if (this.lost) throw new Error('the GPU context was lost');
    const gl = this.gl;
    const [W, H] = data.size;
    const scene = entry;
    scene.W = W;
    scene.H = H;
    scene.focus = [data.focus[0] * W, data.focus[1] * H];
    scene.box = data.box || [0, 0, W, H];   // the part of the picture she fills
    scene.look = lightOf(entry.id);
    const from = { art: imageTexture(gl, art), clean: imageTexture(gl, clean), mask: imageTexture(gl, mask) };
    for (const bitmap of [art, clean, mask]) if (bitmap.close) bitmap.close();
    const room = this.hostRect || {};
    const css = 1 / Math.max((room.width || 1200) / W, (room.height || 676) / H);   // a css px in art px
    scene.tex = {
      // Kafka, cut out; the plate softened by 1 css px and a little flatter; the plate's light for her rim
      fig: this.cutOut(from.art, from.mask, W, H),
      plate: this.blurred(from.clean, W, H, css, [1, 0.92, 0.9]),
    };
    scene.tex.light = this.blurred(scene.tex.plate, W / 4, H / 4, 3, [1.6, 1, 1.3]);
    scene.tex.wide = this.blurred(scene.tex.fig, W / 4, H / 4, 3.5, null, 2);   // her outline, for her shadow
    for (const tex of Object.values(from)) gl.deleteTexture(tex);

    scene.threads = data.threads.map((t) => {
      const geo = threadGeometry(t);
      const va = vertexArray(gl, LAYOUT, geo.data);
      return {
        t, length: geo.length, open: geo.open, box: geo.box, centre: centreOf(t), va,
        lit: Math.max(70, t.share * geo.length * 0.55),
        far: indexBuffer(gl, va.vao, geo.far), near: indexBuffer(gl, va.vao, geo.near), head: 0,
      };
    });
    if (scene.threads.length > 4) throw new Error('more than four threads (the glow holds one in each channel)');
    scene.tex.nearGlow = this.threadGlow(scene, 'near', OVER);
    scene.tex.farGlow = this.threadGlow(scene, 'far', UNDER);
    if (data.spot && data.spot.path && data.spot.path.length > 1) {
      const geo = spotGeometry(data.spot);
      const va = vertexArray(gl, LAYOUT, geo.data);
      // seconds: one beat at rest (60 a minute); at: how far through the beat it is (0..1)
      const { x, y, r } = data.spot;
      scene.spot = { x, y, r, seconds: data.spot.beat || 1, length: geo.length, va, all: indexBuffer(gl, va.vao, geo.all), at: 0 };
    }
    scene.motes = this.motes(entry.id, W, H);
    this.evict(scene);
    return scene;
  }

  /** A blurred copy of a texture: w x h, sigma in target pixels, read at mip level lod, graded on the way
   *  ([brightness, contrast, saturation]). */
  blurred(tex, w, h, sigma, grade = null, lod = 0) {
    const gl = this.gl;
    const a = target(gl, Math.round(w), Math.round(h));
    const b = target(gl, Math.round(w), Math.round(h));
    gl.disable(gl.BLEND);
    this.blurPass(tex, lod, a, [1 / a.width, 0], sigma, null);
    this.blurPass(a.tex, 0, b, [0, 1 / b.height], sigma, grade);
    gl.enable(gl.BLEND);
    dropTarget(gl, a);
    gl.deleteFramebuffer(b.fb);
    return b.tex;
  }

  blurPass(tex, lod, dst, step, sigma, grade) {
    const gl = this.gl;
    const { prog, u } = this.p.blur;
    gl.bindFramebuffer(gl.FRAMEBUFFER, dst.fb);
    gl.viewport(0, 0, dst.width, dst.height);
    gl.useProgram(prog);
    this.bindTextures(u, { u_tex: tex });
    gl.uniform2fv(u.u_step, step);
    gl.uniform1f(u.u_sigma, sigma);
    gl.uniform1f(u.u_lod, lod);
    gl.uniform3fv(u.u_grade, grade || [1, 1, 1]);
    this.drawFull();
  }

  /** Kafka cut out of the art through her mask, with mipmaps (she is drawn at about two thirds of its size). */
  cutOut(art, mask, w, h) {
    const gl = this.gl;
    const out = target(gl, w, h, { mips: true });
    gl.bindFramebuffer(gl.FRAMEBUFFER, out.fb);
    gl.viewport(0, 0, w, h);
    gl.disable(gl.BLEND);
    gl.useProgram(this.p.cut.prog);
    this.bindTextures(this.p.cut.u, { u_art: art, u_mask: mask });
    this.drawFull();
    gl.enable(gl.BLEND);
    gl.bindTexture(gl.TEXTURE_2D, out.tex);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.deleteFramebuffer(out.fb);
    return out.tex;
  }

  /** The glow round one half of the threads (the stretches over her, or under her): their strokes and echoes
   *  drawn at half the art's size, a thread to a channel, and blurred. A blur of the whole keeps the light soft
   *  where a thread changes layer and on the tight ends of the small rings. */
  threadGlow(scene, half, kind) {
    const gl = this.gl;
    const w = scene.W / 2;
    const h = scene.H / 2;
    const raw = target(gl, w, h);
    gl.bindFramebuffer(gl.FRAMEBUFFER, raw.fb);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    const { prog, u } = this.p.thread;
    gl.useProgram(prog);
    // Art to target, the top of the art in the texture's first row (as the pictures are)
    gl.uniform2f(u.u_focus, 0, 0);
    gl.uniform4f(u.u_layer, 1, 1, 0, 0);
    gl.uniform3f(u.u_view, 0, -h, 0.5);
    gl.uniform2f(u.u_res, w, -h);
    gl.uniform1f(u.u_aa, 2);
    gl.uniform1i(u.u_mode, 3);
    this.bindTextures(u, { u_glow: scene.tex.wide });   // (not read here, but never the texture drawn into)
    gl.uniform1f(u.u_lights, 0);
    gl.uniform2f(u.u_nudge, 0, 0);
    scene.threads.forEach((th, i) => {
      gl.colorMask(i === 0, i === 1, i === 2, i === 3);
      const width = th.t.width * kind.width;
      for (const echo of ECHOES) this.stroke(u, th, th[half], width * ECHO_WIDTH, echo.scale, echo.opacity);
      this.stroke(u, th, th[half], width, 1, 1);
    });
    gl.colorMask(true, true, true, true);
    const out = this.blurred(raw.tex, w, h, kind.sigma / 2);
    dropTarget(gl, raw);
    return out;
  }

  /** Drops the scenes least recently shown, keeping a few: never the one on screen, the one asked for, or the one
   *  that has just loaded (`fresh`). */
  evict(fresh) {
    for (const [id, scene] of this.scenes) {
      if (this.scenes.size <= KEEP_SCENES) break;
      if (scene === this.top || scene === fresh || id === this.wanted || !scene.tex) continue;
      this.dropScene(scene);
      this.scenes.delete(id);
    }
  }

  dropScene(scene) {
    const gl = this.gl;
    for (const tex of Object.values(scene.tex || {})) gl.deleteTexture(tex);
    for (const th of [...(scene.threads || []), ...(scene.spot ? [scene.spot] : [])]) {
      gl.deleteVertexArray(th.va.vao);
      gl.deleteBuffer(th.va.buf);
      for (const ib of [th.far, th.near, th.all]) if (ib) gl.deleteBuffer(ib.buf);
    }
    scene.tex = null;
  }

  /** The threads start where a still frame shows them; the heartbeat at the start of a beat. */
  resetScene(scene) {
    for (const th of scene.threads) th.head = th.t.phase || 0;
    if (scene.spot) scene.spot.at = 0;
  }

  // Dust in the light (Add-HeroMotes): small sparks behind her, a few big soft ones floating in front
  motes(id, W, H) {
    const rnd = seeded(id);
    const out = [];
    for (let i = 0; i < 18; i++) {
      const near = i % 3 === 0;
      const size = near ? 18 + 30 * rnd() : 5 + 7 * rnd();
      const color = rgb(rnd() < 0.55 ? '#FF7AD9' : '#8FEFFF');
      const op = near ? 0.12 + 0.14 * rnd() : 0.35 + 0.45 * rnd();
      // (right of the text column, so no mote flickers behind its words)
      const x = W * (0.58 + 0.4 * rnd());
      const y = H * (0.06 + 0.88 * rnd());
      const rise = -(40 + 110 * rnd());
      const riseT = 9 + 12 * rnd();
      const sway = 8 + 22 * rnd();
      const swayT = 5 + 7 * rnd();
      const twinkleT = 2.5 + 4 * rnd();
      out.push({ near, r: size / 2, color, op, x, y, rise, riseT, sway, swayT, twinkleT });
    }
    return out;
  }

  // ---- Voice, state, pause ----

  setVoice(level) {
    if (!this.motion) return;   // a still stage stays at rest
    // Silence sets nothing: the last level holds for a moment, then falls away by itself (followVoice)
    const heard = clamp(Number(level) || 0, 0, 1);
    if (heard <= 0) return;
    this.voiceTarget = heard;
    this.voiceAt = performance.now();
  }

  setState(colour) {
    this.inkTarget = inksFor(String(colour || 'grey'));
    if (!this.motion) this.inks = this.inkTarget;
    this.kick(true);
  }

  pause() {
    this.paused = true;
    this.stop();
  }

  resume() {
    this.paused = false;
    this.kick(true);
  }

  get asleep() {
    return this.paused || document.visibilityState === 'hidden';
  }

  // ---- The frame loop ----

  /** Draws a frame soon: the loop while it moves and someone can see it, else one still frame when
   *  something changed (`changed`). */
  kick(changed = false) {
    if (this.lost) return;
    const state = this.motion ? 'moving' : 'still';
    if (this.canvas.dataset.motion !== state) this.canvas.dataset.motion = state;   // (for the shot tool)
    if (this.asleep) {
      this.stop();
      return;
    }
    if (this.motion) {
      if (!this.raf) {
        this.intervals = [];   // (the watchdog judges a run of frames, not the gap before it starts)
        this.fastIntervals = [];
        this.wasBusy = false;
        this.last = performance.now();
        this.due = this.last;
        this.raf = requestAnimationFrame(this.tickBound);
      }
    } else if (changed && !this.raf) {
      this.raf = requestAnimationFrame(() => {
        this.raf = 0;
        this.frame(0);
      });
    }
  }

  stop() {
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  tick(now) {
    this.raf = 0;
    if (this.asleep || this.lost) return;
    // Pace (owner, 2026-12-14): every screen refresh draws, at rest and while she speaks (60, 120 or 144 a
    // second); once the watchdog has capped the rate, 30 a second, at even steps (a 144 Hz screen gets 30,
    // not 29), never more than a step after the last frame drawn
    const busy = !this.capped;
    const budget = busy ? 0 : 1000 / 30;
    const due = Math.min(this.due, this.last + budget);
    if (busy || now >= due - 1) {
      const interval = now - this.last;
      const dt = Math.min(0.1, Math.max(0, interval / 1000));
      this.due = now - due < budget ? due + budget : now + budget;
      this.last = now;
      // What drawing really costs, on every 30th of the first 150 frames: the frame and the GPU's work on it
      // (reading one pixel back waits for that; gl.finish does not, in a browser)
      const timed = this.costs.length < 5 && ++this.drawn % 30 === 0;
      const t0 = timed ? performance.now() : 0;
      this.frame(this.motion ? dt : 0);
      if (timed) {
        const gl = this.gl;
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, this.onePixel);
        this.costs.push(performance.now() - t0);
      }
      this.watchdog(interval, busy && this.wasBusy);
      this.wasBusy = busy;
    }
    if (this.motion && !this.simulating) this.raf = requestAnimationFrame(this.tickBound);
  }

  /** The watchdog, for a GPU path that is really the CPU which the context flag and the renderer's name did
   *  not give away.
   *  - The rate cap: over the last 40 frames drawn back to back at the screen's rate, if they come more than
   *    CAP_FRAME_MS apart (the median, so one stall such as a scene's upload does not count; under 40 a
   *    second), the stage keeps to 30 a second from then on. A healthy 60, 120 or 144 Hz screen never
   *    comes near it.
   *  - Standing still: if the last 60 frames drawn come more than SLOW_FRAME_MS apart (median), or a frame
   *    really costs over SLOW_COST_MS (median of five of the first 150 frames), the stage stands still from
   *    then on, one frame per change. */
  watchdog(interval, fast) {
    const median = (list) => [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)];
    this.intervals.push(interval);
    if (this.intervals.length > 60) this.intervals.shift();
    if (fast) {
      this.fastIntervals.push(interval);
      if (this.fastIntervals.length > 40) this.fastIntervals.shift();
    }
    const cost = this.costs.length === 5 ? median(this.costs) : 0;
    const apart = this.intervals.length === 60 ? median(this.intervals) : 0;
    if (cost > SLOW_COST_MS || apart > SLOW_FRAME_MS) {
      this.slow = true;
      console.warn('hero: drawing is too costly here (%d ms a frame, %d ms apart); the stage stands still',
        Math.round(cost), Math.round(apart));
      this.kick(true);
    } else if (!this.capped && this.fastIntervals.length === 40 && median(this.fastIntervals) > CAP_FRAME_MS) {
      this.capped = true;
    }
  }

  /** Moves everything on by dt seconds and draws. */
  frame(dt) {
    const gl = this.gl;
    if (!this.top || !this.top.tex || gl.isContextLost()) return;
    this.resize();
    if (this.motion) {
      this.time += dt;
      this.voice = followVoice(this.voice, this.voiceTarget, performance.now() - this.voiceAt, dt);
      const kt = 1 - Math.exp(-dt / 0.35);
      this.tilt = [mix(this.tilt[0], this.tiltTarget[0], kt), mix(this.tilt[1], this.tiltTarget[1], kt)];
      const ki = 1 - Math.exp(-dt / 0.25);
      this.inks = this.inks.map((c, i) => c.map((v, j) => mix(v, this.inkTarget[i][j], ki)));
    } else {
      // Still: at rest, and a scene change (or one under way when motion was turned off) is done at once
      this.time = 0;
      this.voice = this.stillVoice;
      this.tilt = [0, 0];
      this.inks = this.inkTarget;
      if (this.slip && this.slip.at === undefined) this.endSlip();
    }
    const look = lookFor(this.voice);
    this.advance(this.top, dt, look);
    const ms = this.slip ? this.slipTime() : 0;
    if (this.slip && ms >= SLIP_END_MS) this.endSlip();
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    this.drawPicture(look, ms);

    this.frames++;
    if (!this.canvas.classList.contains('is-on')) this.canvas.classList.add('is-on');
    this.settle(true);
  }

  /** The whole picture into the bound target: the scene, and over it what is left of the last one. */
  drawPicture(look, ms) {
    const motion = this.motion;
    // The camera drift: the stage grows about the focus, nearer layers a little more
    const drift = motion ? swing(0, 1, DRIFT.seconds, this.time) : 0;
    const settled = this.slip ? easeSlip((ms - SETTLE_AFTER_MS) / SLIP_MS) : 1;
    const cam = {
      S: mix(DRIFT.from, DRIFT.to, drift) * mix(SETTLE_FROM, 1, settled),
      zoom: (depth) => 1 + DRIFT.perDepth * depth * drift,
      shift: (depth) => [-this.tilt[0] * depth, -this.tilt[1] * depth * 0.6],
    };
    this.drawScene(this.top, cam, look);
    if (this.slip) this.drawSlip(ms, 1 - settled);
  }

  // ---- The slip of a scene change ----

  slipTime() {
    return this.slip.at === undefined ? performance.now() - this.slip.start : this.slip.at;
  }

  /** Keeps the picture on screen now, to be sliced away; the scene shown next settles under it. */
  startSlip(now) {
    const gl = this.gl;
    if (!this.size.w || !this.top || !this.top.tex) return;
    const kept = target(gl, this.canvas.width, this.canvas.height);
    gl.bindFramebuffer(gl.FRAMEBUFFER, kept.fb);
    gl.viewport(0, 0, kept.width, kept.height);
    this.drawPicture(lookFor(this.voice), this.slip ? this.slipTime() : 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    dropTarget(gl, this.old);
    this.old = kept;
    const flash = now - this.lastFlash >= FLASH_GAP_MS;
    if (flash) this.lastFlash = now;
    this.slip = { start: now, flash };
  }

  endSlip() {
    this.slip = null;
    dropTarget(this.gl, this.old);
    this.old = null;
  }

  drawSlip(ms, whole) {
    const gl = this.gl;
    const { prog, u } = this.p.slip;
    const slide = [];
    const alpha = [];
    SLICES.forEach((far, i) => {
      const t = clamp((ms - i * SLICE_GAP_MS) / SLIP_MS, 0, 1);
      slide.push(far * easeSlip(t));
      alpha.push(t < 0.3 ? mix(1, 0.9, easeSlip(t / 0.3)) : mix(0.9, 0, easeSlip((t - 0.3) / 0.7)));
    });
    gl.useProgram(prog);
    this.bindTextures(u, { u_old: this.old.tex });
    gl.uniform2f(u.u_res, this.size.w, this.size.h);
    gl.uniform1f(u.u_dpr, this.canvas.height / this.size.h);
    gl.uniform1f(u.u_whole, whole);
    gl.uniform3fv(u.u_slide, slide);
    gl.uniform3fv(u.u_alpha, alpha);
    gl.uniform1f(u.u_flash, this.slip.flash ? keyframes([[0, 0], [0.35, 1], [1, 0]], ms / FLASH_MS) : 0);
    this.drawFull();
  }

  resize() {
    // The stage's size as last measured (resize and ResizeObserver), so a frame never forces a layout
    const w = Math.round(this.hostRect ? this.hostRect.width : 0);
    const h = Math.round(this.hostRect ? this.hostRect.height : 0);
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const pw = Math.max(1, Math.round(w * dpr));
    const ph = Math.max(1, Math.round(h * dpr));
    if (this.canvas.width === pw && this.canvas.height === ph && this.size.dpr === dpr) return;
    this.canvas.width = pw;
    this.canvas.height = ph;
    this.size = { w, h, dpr };
    this.endSlip();
  }

  advance(scene, dt, look) {
    for (const th of scene.threads) {
      th.head += (th.t.dir * dt * look.speed) / (th.t.period * turnsOf(th.t));
      th.head -= Math.floor(th.head);
    }
    if (scene.spot) scene.spot.at = (scene.spot.at + (dt * look.pulse) / scene.spot.seconds) % 1;
  }

  // ---- Drawing a scene ----

  view(scene) {
    const { w, h } = this.size;
    const scale = Math.max(w / scene.W, h / scene.H);
    return [w - scene.W * scale + scene.look.shift, (h - scene.H * scale) / 2, scale];
  }

  /** A layer's own growth and shift at `depth`: z, S, shift x, shift y. */
  layer(cam, depth) {
    return [cam.zoom(depth), cam.S, ...cam.shift(depth)];
  }

  /** Sets the art-to-screen uniforms of a program for a layer at `depth`. */
  place(u, scene, cam, depth) {
    const gl = this.gl;
    gl.uniform2fv(u.u_focus, scene.focus);
    gl.uniform4fv(u.u_layer, this.layer(cam, depth));
    gl.uniform3fv(u.u_view, this.view(scene));
    gl.uniform2f(u.u_res, this.size.w, this.size.h);
  }

  quadRect(x0, y0, x1, y1) {
    const gl = this.gl;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quad.buf);
    this.quadData.set([x0, y0, x1, y0, x0, y1, x0, y1, x1, y0, x1, y1]);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.quadData);
    gl.bindVertexArray(this.quad.vao);
    gl.drawArrays(gl.TRIANGLES, 0, 6);
  }

  /** Draws a triangle over the whole bound target (FULL_VS). */
  drawFull() {
    this.gl.bindVertexArray(this.empty);
    this.gl.drawArrays(this.gl.TRIANGLES, 0, 3);
  }

  bindTextures(u, map) {
    const gl = this.gl;
    Object.entries(map).forEach(([name, tex], i) => {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.uniform1i(u[name], i);
    });
  }

  drawScene(scene, cam, look) {
    const gl = this.gl;
    const { W, H, tex } = scene;
    this.drawBack(scene, cam);
    this.drawMotes(scene, cam, false, look.dust);
    this.drawThreads(scene, cam, look, 'far');
    const { prog, u } = this.p.fig;
    gl.useProgram(prog);
    this.place(u, scene, cam, DEPTH.fig);
    this.bindTextures(u, { u_fig: tex.fig, u_light: tex.light });
    gl.uniform2f(u.u_size, W, H);
    const rim = RIM / this.view(scene)[2];
    gl.uniform2f(u.u_key, scene.look.key[0] * rim, scene.look.key[1] * rim);
    gl.uniform1f(u.u_rim, look.rim);
    this.quadRect(...scene.box);
    this.drawThreads(scene, cam, look, 'near');
    if (scene.spot) this.drawSpot(scene, cam);
    this.drawMotes(scene, cam, true, 1);
    this.drawThreads(scene, cam, look, 'top');
  }

  /** Everything behind her but the threads and the dust, in one pass over the window. */
  drawBack(scene, cam) {
    const gl = this.gl;
    const { tex, look } = scene;
    const { prog, u } = this.p.back;
    const view = this.view(scene);
    gl.useProgram(prog);
    this.place(u, scene, cam, DEPTH.plate);
    // Her shadow lies down and to the right of her, a little nearer than the plate
    const layer = this.layer(cam, DEPTH.shade);
    layer[2] += SHADOW.offset[0];
    layer[3] += SHADOW.offset[1];
    gl.uniform4fv(u.u_shadowLayer, layer);
    gl.uniform2f(u.u_scrim, view[0] + look.scrim[0] * view[2], view[0] + look.scrim[1] * view[2]);
    this.bindTextures(u, { u_plate: tex.plate, u_wide: tex.wide });
    gl.uniform2f(u.u_size, scene.W, scene.H);
    gl.uniform1f(u.u_dpr, this.canvas.height / this.size.h);
    gl.uniform4f(u.u_shadow, ...SHADOW.color, SHADOW.opacity);
    gl.uniform1f(u.u_shade, mix(look.shift ? SHADE.sheet : 0, SHADE.offline, this.offline));
    gl.disable(gl.BLEND);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 36);
    gl.enable(gl.BLEND);
  }

  /** How far the look has gone to offline (0..1; it eases with the colours). */
  get offline() {
    return this.inks[5][0];
  }

  inkRun(u, inks) {
    const gl = this.gl;
    gl.uniform3fv(u.u_inkA, inks[0]);
    gl.uniform3fv(u.u_inkB, inks[1]);
    gl.uniform3fv(u.u_inkC, inks[2]);
  }

  drawThreads(scene, cam, look, half) {
    const m = this.measuring;
    // (measuring: 'top' draws the threads over everything, after the spot and the motes, so nothing of them
    // is hidden; the other passes then draw none)
    const allFront = Boolean(m && m.allFront);
    if (allFront !== (half === 'top')) return;
    const only = m && m.only !== undefined ? m.only : null;
    if (only === -1) return;
    for (const source of half === 'top' ? ['far', 'near'] : [half]) {
      if (!(m && m.layer) || source === m.layer) this.drawHalf(scene, cam, look, source, only);
    }
  }

  /** The threads' stretches under her ('far') or over her ('near'): the soft light round them, their echoes, and
   *  the strokes with the lights running along them. `only`: one thread, to measure it. */
  drawHalf(scene, cam, look, source, only) {
    const gl = this.gl;
    const near = source === 'near';
    const kind = near ? OVER : UNDER;
    const depth = near ? DEPTH.front : DEPTH.back;
    const opacity = mix(near ? look.over : look.under, OFFLINE_THREADS, this.offline);
    const glow = { u_glow: near ? scene.tex.nearGlow : scene.tex.farGlow };
    const who = only === null ? EVERY : EVERY.map((_, i) => (i === only ? 1 : 0));
    const copies = kind.copies * (1 + 0.75 * look.glow);
    const shown = scene.threads.filter((_, i) => only === null || only === i);

    const g = this.p.glow;
    gl.useProgram(g.prog);
    this.place(g.u, scene, cam, depth);
    this.bindTextures(g.u, glow);
    this.inkRun(g.u, this.inks);
    gl.uniform2f(g.u.u_size, scene.W, scene.H);
    gl.uniform4fv(g.u.u_who, who);
    gl.uniform1f(g.u.u_copies, copies);
    gl.uniform1f(g.u.u_opacity, opacity);
    const edge = 4 * kind.sigma + 12;   // (past the echoes and the blur)
    this.quadRect(Math.min(...shown.map((th) => th.box[0])) - edge, Math.min(...shown.map((th) => th.box[1])) - edge,
      Math.max(...shown.map((th) => th.box[2])) + edge, Math.max(...shown.map((th) => th.box[3])) + edge);

    const { u } = this.p.thread;
    this.threadUniforms(u, scene, cam, depth);
    this.bindTextures(u, glow);
    gl.uniform2f(u.u_size, scene.W, scene.H);
    gl.uniform1f(u.u_copies, copies);
    const scale = this.view(scene)[2];
    scene.threads.forEach((th, i) => {
      if (only !== null && only !== i) return;
      const width = th.t.width * kind.width;
      gl.uniform1i(u.u_mode, 0);
      gl.uniform1f(u.u_lights, 0);
      // Her voice makes the stretches over her tremble a little, each in its own time
      const a = near && this.motion ? look.tremble / scale : 0;
      gl.uniform2f(u.u_nudge, a * Math.sin(this.time * 75 + i * 1.7), 0.6 * a * Math.sin(this.time * 63 + i * 2.3));
      for (const echo of ECHOES) {
        this.inkRun(u, echo.inks);
        this.stroke(u, th, th[source], width * ECHO_WIDTH, echo.scale, echo.opacity * opacity);
      }
      this.inkRun(u, this.inks);
      gl.uniform1f(u.u_lights, th.t.lights || 1);
      gl.uniform1f(u.u_lit, th.lit);
      gl.uniform1f(u.u_head, th.head);
      gl.uniform1f(u.u_dir, th.t.dir >= 0 ? 1 : -1);
      if (near) {
        // The light's own glow, wherever the baked glow is (it reaches softly past the ends of a stretch)
        gl.uniform1i(u.u_mode, 2);
        gl.uniform4fv(u.u_who, EVERY.map((_, n) => (n === i ? 1 : 0)));
        this.stroke(u, th, th.near, 0, 1, opacity, 15);
        this.stroke(u, th, th.far, 0, 1, opacity, 15);
        gl.uniform1i(u.u_mode, 0);
      }
      this.stroke(u, th, th[source], width, 1, opacity);
    });
  }

  threadUniforms(u, scene, cam, depth) {
    const gl = this.gl;
    gl.useProgram(this.p.thread.prog);
    this.place(u, scene, cam, depth);
    const scale = this.view(scene)[2] * cam.S * cam.zoom(depth) * this.size.dpr;
    gl.uniform1f(u.u_aa, 1 / Math.max(scale, 1e-3));
  }

  /** One stretch of a thread (an index list), `width` art px wide, scaled about the thread's centre. */
  stroke(u, th, ib, width, scale, opacity, reach = width / 2 + 3) {
    if (!ib.count) return;
    const gl = this.gl;
    gl.uniform3f(u.u_echo, th.centre[0], th.centre[1], scale);
    gl.uniform1f(u.u_half, reach);
    gl.uniform1f(u.u_len, th.length);
    gl.uniform1f(u.u_width, width);
    gl.uniform1f(u.u_opacity, opacity);
    gl.uniform1f(u.u_open, th.open ? 1 : 0);
    gl.bindVertexArray(th.va.vao);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib.buf);
    gl.drawElements(gl.TRIANGLES, ib.count, gl.UNSIGNED_SHORT, 0);
  }

  // The heartbeat on her (Add-HeroSpot): light runs down the tube to the point, which glows twice a beat
  // (lub-dub) and sends out a ripple. It moves with her (the front layer).
  drawSpot(scene, cam) {
    const gl = this.gl;
    const spot = scene.spot;
    const motion = this.motion;
    const u01 = spot.at;
    const len = spot.length;
    const L = Math.min(70, len * 0.35);
    // The light's leading edge: from the tube's start to past its end, quickening as it nears the heart
    const lead = motion ? -L + (len + L) * u01 * u01 + L : 0.6 * len + L;
    const { u } = this.p.thread;
    this.threadUniforms(u, scene, cam, DEPTH.front);
    gl.uniform1i(u.u_mode, 1);
    gl.uniform3f(u.u_echo, 0, 0, 1);
    gl.uniform2f(u.u_nudge, 0, 0);
    gl.uniform1f(u.u_half, 16);
    gl.uniform1f(u.u_head, lead);
    gl.uniform1f(u.u_lit, L);
    gl.uniform3fv(u.u_headInk, this.inks[3]);
    gl.uniform3fv(u.u_glowInk, this.inks[4]);
    gl.bindVertexArray(spot.va.vao);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, spot.all.buf);
    gl.drawElements(gl.TRIANGLES, spot.all.count, gl.UNSIGNED_SHORT, 0);

    const sprites = [];
    const r = spot.r;
    sprites.push({ x: spot.x, y: spot.y, r: 1.5 * r, color: [1, 1, 1], op: motion ? keyframes(BEAT_GLOW, u01) : 0.55, kind: 1 });
    if (motion) {
      const grow = keyframes(BEAT_SIZE, u01);
      const stroke = 2 * grow;
      const radius = r * grow + stroke / 2;
      sprites.push({ x: spot.x, y: spot.y, r: radius, color: this.inks[3], op: keyframes(BEAT_RING, u01), kind: 2 + Math.min(0.99, stroke / radius) });
    }
    this.drawSprites(sprites, scene, cam, DEPTH.front);
  }

  drawMotes(scene, cam, near, opacity) {
    const t = this.time;
    const motion = this.motion;
    const list = [];
    for (const m of scene.motes) {
      if (m.near !== near) continue;
      const dx = motion ? swing(-m.sway, m.sway, m.swayT, t) : 0;
      const dy = motion ? swing(0, m.rise, m.riseT, t) : 0;
      const op = motion && !near ? swing(m.op * 0.35, m.op, m.twinkleT, t) : m.op;
      list.push({ x: m.x + m.r + dx, y: m.y + m.r + dy, r: m.r, color: m.color, op: op * opacity, kind: 0 });
    }
    this.drawSprites(list, scene, cam, near ? DEPTH.near : DEPTH.dust);
  }

  drawSprites(list, scene, cam, depth) {
    if (!list.length) return;
    const gl = this.gl;
    const need = list.length * 6 * SPRITE_FLOATS;
    if (this.spriteData.length < need) this.spriteData = new Float32Array(need);
    const data = this.spriteData.subarray(0, need);
    let o = 0;
    for (const s of list) {
      for (const [cx, cy] of CORNERS) {
        data[o] = s.x; data[o + 1] = s.y; data[o + 2] = cx; data[o + 3] = cy; data[o + 4] = s.r;
        data[o + 5] = s.color[0]; data[o + 6] = s.color[1]; data[o + 7] = s.color[2];
        data[o + 8] = s.op; data[o + 9] = s.kind;
        o += SPRITE_FLOATS;
      }
    }
    const { prog, u } = this.p.sprite;
    gl.useProgram(prog);
    this.place(u, scene, cam, depth);
    gl.bindVertexArray(this.sprites.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.sprites.buf);
    if (data.length > this.sprites.count * SPRITE_FLOATS) {
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.DYNAMIC_DRAW);
      this.sprites.count = data.length / SPRITE_FLOATS;
    } else {
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, data);
    }
    gl.drawArrays(gl.TRIANGLES, 0, list.length * 6);
  }

  /** For screenshots of her speaking: a still frame at this voice level (0..1), drawn now. */
  showStillVoice(level) {
    this.stillVoice = clamp(Number(level) || 0, 0, 1);
    if (!this.motion) this.frame(0);
  }

  /** For the screenshot tool: draws a still frame drawn as `measuring` says and reads the stage back. */
  readStill(measuring) {
    const gl = this.gl;
    this.measuring = measuring;
    this.frame(0);
    this.measuring = null;
    const { width, height } = this.canvas;   // (read in the same task, before the page shows it)
    const px = new Uint8Array(width * height * 4);
    gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, px);
    return px;
  }

  /** How many pixels are at least 10 levels brighter in one reading than in another. */
  static litPixels(with_, without) {
    let n = 0;
    for (let i = 0; i < with_.length; i += 4) {
      const a = 0.2126 * with_[i] + 0.7152 * with_[i + 1] + 0.0722 * with_[i + 2];
      const b = 0.2126 * without[i] + 0.7152 * without[i + 1] + 0.0722 * without[i + 2];
      if (a - b >= 10) n++;
    }
    return n;
  }

  /** For the screenshot tool: how much of each thread shows in the still frame, as the share of the pixels it
   *  lights drawn over her for its whole length that it lights as it is drawn (what she hides, it does not
   *  light): [{id, body (a thread round her body), visible (0..1)}]. */
  threadVisibility() {
    const scene = this.top;
    if (!scene || !scene.tex || this.lost) return [];
    const scene0 = this.readStill({ only: -1 });
    const out = scene.threads.map((th, index) => {
      const shown = Stage.litPixels(this.readStill({ only: index }), scene0);
      const whole = Stage.litPixels(this.readStill({ only: index, allFront: true }), scene0);
      return { id: th.t.id, body: th.t.kind === 'helix' || th.t.rx >= 150, visible: whole ? shown / whole : 0 };
    });
    this.frame(0);
    return out;
  }

  /** How many pixels differ by at least 10 levels in any colour between two readings (a thread over white
   *  barely brightens it, but tints it). */
  static changedPixels(with_, without) {
    let n = 0;
    for (let i = 0; i < with_.length; i += 4) {
      if (Math.abs(with_[i] - without[i]) >= 10 || Math.abs(with_[i + 1] - without[i + 1]) >= 10
        || Math.abs(with_[i + 2] - without[i + 2]) >= 10) n++;
    }
    return n;
  }

  /** For the screenshot tool, the depth order: for the threads round her body, the share of the pixels the
   *  stretches drawn under her ("far") and over her ("near") light as drawn, against drawn over everything.
   *  Under her they light fewer (she hides them); over her, all. */
  depthOrder() {
    const scene = this.top;
    if (!scene || !scene.tex || this.lost) return null;
    const scene0 = this.readStill({ only: -1 });
    const share = (layer) => {
      let shown = 0;
      let whole = 0;
      scene.threads.forEach((th, index) => {
        if (!(th.t.kind === 'helix' || th.t.rx >= 150)) return;
        shown += Stage.changedPixels(this.readStill({ only: index, layer }), scene0);
        whole += Stage.changedPixels(this.readStill({ only: index, layer, allFront: true }), scene0);
      });
      return whole ? shown / whole : null;
    };
    const out = { far: share('far'), near: share('near') };
    this.frame(0);
    return out;
  }

  /** For the screenshot tool: how many pixels the threads light in a still frame at this voice level. */
  threadLight(level) {
    if (!this.top || !this.top.tex || this.lost) return 0;
    const before = this.stillVoice;
    this.stillVoice = clamp(Number(level) || 0, 0, 1);
    const lit = Stage.litPixels(this.readStill({ only: null }), this.readStill({ only: -1 }));
    this.stillVoice = before;
    this.frame(0);
    return lit;
  }

  /** For looking at the slip: a still frame `ms` into the change from one scene to another, drawn now and kept
   *  until something else draws. `flash`: with the light on the cuts. `and`: a third scene asked for `then` ms
   *  into the first change. */
  async showSlip(from, to, ms, { flash = true, and = '', then = 0 } = {}) {
    const [a, b, c] = await Promise.all([from, to, and || to].map((id) => this.scene(id)));
    const begin = (scene, lit) => {
      this.startSlip(0);
      this.slip = { at: 0, flash: lit };
      this.top = scene;
      this.resetScene(scene);
    };
    this.endSlip();
    this.top = a;
    this.resetScene(a);
    this.frame(0);
    begin(b, flash);
    if (and) {
      this.slip.at = then;
      begin(c, false);
    }
    this.slip.at = ms;
    this.wanted = this.top.id;
    this.frame(0);
  }

  /** For looking at her voice's envelope: the voice the look shows every `step` ms, for levels heard at given
   *  times ([[ms, level], ...]). */
  static envelope(levels, until, step = 1000 / 60) {
    const out = [];
    let voice = 0;
    for (let t = 0; t <= until; t += step) {
      const heard = levels.filter(([at, level]) => at <= t && level > 0).pop();
      voice = followVoice(voice, heard ? heard[1] : 0, heard ? t - heard[0] : Infinity, step / 1000);
      out.push([Math.round(t), Number(voice.toFixed(3))]);
    }
    return out;
  }

  /** For the screenshot tool, the frame pacing: runs the real scheduler (tick) against a screen refreshing
   *  `hz` times a second for `seconds`, at a voice level, without drawing, and says how many frames it drew
   *  a second and whether it ended capped. `slowMs`: each refresh arrives this late (a slow renderer);
   *  `stallMs`: one refresh a second in arrives this late (a stall).
   *  Leaves the stage as it was. */
  pacing({ hz = 60, seconds = 2, voice = 0, capped = false, slowMs = 0, stallMs = 0 } = {}) {
    const keep = {};
    for (const key of ['voice', 'voiceTarget', 'capped', 'slow', 'intervals', 'fastIntervals', 'costs', 'drawn',
      'last', 'due', 'wasBusy', 'pointerAt', 'slip', 'tilt', 'tiltTarget', 'shot', 'raf'])
      keep[key] = this[key];
    const frame = this.frame;
    let frames = 0;
    this.frame = () => { frames++; };
    Object.assign(this, {
      voice, voiceTarget: voice, capped, slow: false, intervals: [], fastIntervals: [], costs: [0, 0, 0, 0, 0],
      drawn: 0, wasBusy: false, pointerAt: -Infinity, slip: null, tilt: [0, 0], tiltTarget: [0, 0], shot: false,
      simulating: true, last: 0, due: 0,
    });
    try {
      let now = 0;
      const step = 1000 / hz + slowMs;
      let stalled = !stallMs;
      while (now < seconds * 1000) {
        now += step;
        if (!stalled && now > 1000) {   // one refresh a second in comes stallMs late
          now += stallMs;
          stalled = true;
        }
        this.tick(now);
      }
      return { perSecond: frames / seconds, capped: this.capped, slow: this.slow };
    } finally {
      this.frame = frame;
      this.simulating = false;
      if (this.raf && this.raf !== keep.raf) cancelAnimationFrame(this.raf);   // one the slow path asked for
      Object.assign(this, keep);
    }
  }

  /** For the screenshot tool: draws a frame now and says what is on the canvas (read back in the same
   *  task, before the page shows it). */
  probe() {
    if (!this.top || !this.top.tex || this.lost) return { mode: 'webgl', scene: null, frames: this.frames };
    this.frame(0);
    const gl = this.gl;
    const { width, height } = this.canvas;
    const px = new Uint8Array(width * height * 4);
    gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, px);
    let lit = 0;
    let sum = 0;
    let sum2 = 0;
    const n = px.length / 4;
    for (let i = 0; i < px.length; i += 4) {
      const y = (0.2126 * px[i] + 0.7152 * px[i + 1] + 0.0722 * px[i + 2]) / 255;
      if (y > 0.04) lit++;
      sum += y;
      sum2 += y * y;
    }
    const mean = sum / n;
    return {
      mode: 'webgl', scene: this.top.id, threads: this.top.threads.length, spot: Boolean(this.top.spot),
      lit: lit / n, spread: Math.sqrt(Math.max(0, sum2 / n - mean * mean)),
      frames: this.frames, motion: this.motion,
    };
  }

  destroy() {
    this.stop();
    this.failed = true;
    clearTimeout(this.lostTimer);
    this.settle(false);
    for (const off of this.listeners) off();
    this.listeners = [];
    this.loseContext();
    this.canvas.remove();
  }
}
