// The hero stage on the GPU (WebGL2): Kafka in her scene, drawn as the WPF window's layer stack, with the
// frosted glass of the left column drawn from the same frame.
//
// Layers, back to front: the clean plate, her soft shadow, far dust, the halo of light round her, the far
// halves of her threads, Kafka (the art through her mask, with light wrap and a rim light on her edges), the
// near halves of the threads, the heartbeat (exam scene), near dust. The mouse moves each layer by its depth;
// the camera drifts slowly in towards the scene's focus and back, nearer layers growing a little more. A
// scene change cross-fades with two quick frames of torn tape. Her voice brightens, quickens and opens the
// threads; the state colour tints them.
//
// Motion: one frame per screen refresh (owner, 2026-12-14: 120 a second on a 120 Hz screen), at rest and
// while she speaks; her voice shows in the look, not the rate. 30 a second once a slow renderer is caught. It
// stops (one still frame) with prefers-reduced-motion, in a screenshot run, and while the window is hidden
// or minimised (pause()).

import { DEPTH, DRIFT, clamp, easeOutCubic, inksFor, keyframes, lookFor, mix, rgb, seeded, swing } from './look.js';
import { LAYOUT, spotGeometry, threadGeometry, turnsOf } from './threads.js';
import * as S from './shaders.js';
import { dropTarget, imageTexture, indexBuffer, program, target, vertexArray } from './gl.js';

const FADE_MS = 460;
// The tape glitch: two quick frames (WPF 0.9 and 0.7, softer here), and none if the last scene change was
// under a second ago, so tabbing quickly never flashes more than twice a second (WCAG 2.3.1)
const GLITCH = [[0, 0], [80, 0.6], [150, 0], [210, 0.45], [280, 0]];   // ms, opacity (held until the next)
const GLITCH_GAP_MS = 1000;
const CAP_FRAME_MS = 25;    // frames further apart than this (median; under 40 a second): keep to 30
const SLOW_FRAME_MS = 45;   // frames further apart than this (under 22 a second) mean drawing is too costly
const SLOW_COST_MS = 12;    // and so does a frame that really costs this much (a GPU draws one in under 2 ms)
const SHADE = { offset: [26, 16], color: [8 / 255, 0, 15 / 255], opacity: 0.45 };
// The glass: as strong as the CSS blur it replaces (blur(26px) saturate(150%)), so text on it reads as well
const LENS = { sigma: 26, saturate: 1.5 };   // css px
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
   * @param {{lens?: HTMLElement|null, still?: boolean}} options lens: the glass column's element (its blur
   *   is drawn here); still: a screenshot run (one still frame).
   * @param {() => void} [options.onStill] called if the stage stands still for good because drawing is too
   *   costly here (a software renderer, or the watchdog): it then leaves the glass to the CSS blur.
   * @param {(reason: string) => void} [options.onFail] called once if the stage cannot go on (a scene did
   *   not load, or the GPU context was lost and not given back): the page shows a still picture instead.
   */
  constructor(host, { lens = null, still = false, onFail = null, onStill = null } = {}) {
    this.host = host;
    this.lensEl = lens;
    this.shot = still;
    this.onFail = onFail;
    this.onStill = onStill;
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
    this.top = null;           // the scene shown (fading in while fadeStart is set)
    this.under = null;         // the scene it replaces, while the fade runs
    this.fadeStart = 0;
    this.wanted = '';
    this.time = 0;             // seconds of motion so far (stands still while paused)
    this.last = 0;
    this.frames = 0;
    this.raf = 0;
    this.tickBound = (t) => this.tick(t);
    this.paused = false;
    this.voiceTarget = 0;
    this.voiceAt = 0;
    this.voice = 0;
    this.pointerAt = 0;
    this.stillVoice = 0;       // the voice a still frame shows (0; screenshots of her speaking set it)
    this.lastChange = -Infinity;
    this.glitchOn = false;
    this.tilt = [0, 0];
    this.tiltTarget = [0, 0];
    this.inks = inksFor('grey');
    this.inkTarget = this.inks;
    this.size = { w: 0, h: 0, dpr: 1 };
    this.lensRect = null;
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
    if (this.software && !this.shot) this.leaveGlass();   // (screenshots show the GPU glass, still anyway)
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
      plate: program(gl, S.LAYER_VS, S.PLATE_FS, pos),
      glow: program(gl, S.LAYER_VS, S.GLOW_FS, pos),
      fig: program(gl, S.LAYER_VS, S.FIG_FS, pos),
      glitch: program(gl, S.LAYER_VS, S.GLITCH_FS, pos),
      thread: program(gl, S.THREAD_VS, S.THREAD_FS, ['a_center', 'a_off', 'a_normal', 'a_side', 'a_s', 'a_light', 'a_limit']),
      sprite: program(gl, S.SPRITE_VS, S.SPRITE_FS, ['a_center', 'a_corner', 'a_radius', 'a_color', 'a_kind']),
      copy: program(gl, S.FULL_VS, S.COPY_FS, []),
      blur: program(gl, S.FULL_VS, S.BLUR_FS, []),
      lens: program(gl, S.FULL_VS, S.LENS_FS, []),
    };
    // A quad in art px, set per draw (the whole art, or one band of it for the tape glitch)
    this.quadData = new Float32Array(12);
    this.quad = vertexArray(gl, [2], this.quadData, gl.DYNAMIC_DRAW);
    this.spriteData = new Float32Array(SPRITE_FLOATS * 6 * 32);
    this.sprites = vertexArray(gl, [2, 2, 1, 4, 1], new Float32Array(SPRITE_FLOATS * 6 * 32), gl.DYNAMIC_DRAW);
    this.empty = gl.createVertexArray();
    this.targets = {};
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
      this.under = null;
      this.targets = {};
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
      this.measureLens();
      this.kick(true);
    };
    on(window, 'resize', measure);
    if (typeof ResizeObserver === 'function') {
      this.resizer = new ResizeObserver(measure);
      this.resizer.observe(this.host);
      if (this.lensEl) this.resizer.observe(this.lensEl);
      this.listeners.push(() => this.resizer.disconnect());
    }
    measure();
  }

  measureLens() {
    if (!this.lensEl || !this.lensEl.isConnected) {
      this.lensRect = null;
      return;
    }
    const h = this.hostRect;
    const l = this.lensEl.getBoundingClientRect();
    if (l.width < 1 || l.height < 1) {
      this.lensRect = null;
      return;
    }
    const radius = parseFloat(getComputedStyle(this.lensEl).borderTopLeftRadius) || 0;
    this.lensRect = { x: l.left - h.left, y: l.top - h.top, w: l.width, h: l.height, radius };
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
          if (this.top) {
            // A change while the last fade still runs: the picture under it goes now, the one fading in
            // is made whole first (so the window never dims)
            const now = performance.now();
            this.under = this.motion ? this.top : null;
            this.glitchOn = now - this.lastChange >= GLITCH_GAP_MS;
            this.lastChange = now;
            this.fadeStart = now;
          }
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
    scene.tex = { art: imageTexture(gl, art), clean: imageTexture(gl, clean), mask: imageTexture(gl, mask) };
    for (const bitmap of [art, clean, mask]) if (bitmap.close) bitmap.close();
    // Her outline blurred a little (rim, light wrap) and wide (shadow, halo); the plate blurred (light wrap)
    scene.tex.soft = this.blurred(scene.tex.mask, W / 2, H / 2, 1, 1.5);
    scene.tex.wide = this.blurred(scene.tex.mask, W / 4, H / 4, 2, 3.5);
    scene.tex.plateBlur = this.blurred(scene.tex.clean, W / 4, H / 4, 2, 2.5);

    scene.threads = data.threads.map((t) => {
      const geo = threadGeometry(t);
      const va = vertexArray(gl, LAYOUT, geo.data);
      // Only the path's length and whether it has ends are needed once the geometry is on the GPU
      return {
        t, length: geo.length, open: geo.open, va,
        far: indexBuffer(gl, va.vao, geo.far), near: indexBuffer(gl, va.vao, geo.near), head: 0,
      };
    });
    if (data.spot && data.spot.path && data.spot.path.length > 1) {
      const geo = spotGeometry(data.spot);
      const va = vertexArray(gl, LAYOUT, geo.data);
      // seconds: one beat at rest (60 a minute); at: how far through the beat it is (0..1)
      const { x, y, r } = data.spot;
      scene.spot = { x, y, r, seconds: data.spot.beat || 1, length: geo.length, va, all: indexBuffer(gl, va.vao, geo.all), at: 0 };
    }
    scene.motes = this.motes(entry.id, W, H);
    scene.glitch = this.glitchSlices(entry.id, W, H);
    this.evict();
    return scene;
  }

  /** A blurred copy of a texture: w x h, read at mip level lod, sigma in target pixels. */
  blurred(tex, w, h, lod, sigma) {
    const gl = this.gl;
    const a = target(gl, Math.round(w), Math.round(h));
    const b = target(gl, Math.round(w), Math.round(h));
    gl.disable(gl.BLEND);
    this.blurPass(tex, [0, 0, 1, 1], lod, a, [1 / a.width, 0], sigma);
    this.blurPass(a.tex, [0, 0, 1, 1], 0, b, [0, 1 / b.height], sigma);
    gl.enable(gl.BLEND);
    dropTarget(gl, a);
    gl.deleteFramebuffer(b.fb);
    return b.tex;
  }

  blurPass(tex, rect, lod, dst, step, sigma) {
    const gl = this.gl;
    const { prog, u } = this.p.blur;
    gl.bindFramebuffer(gl.FRAMEBUFFER, dst.fb);
    gl.viewport(0, 0, dst.width, dst.height);
    gl.useProgram(prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.uniform1i(u.u_tex, 0);
    gl.uniform4fv(u.u_rect, rect);
    gl.uniform2fv(u.u_step, step);
    gl.uniform1f(u.u_sigma, sigma);
    gl.uniform1f(u.u_lod, lod);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  /** Drops the scenes least recently shown, keeping a few (and never the two on screen). */
  evict() {
    for (const [id, scene] of this.scenes) {
      if (this.scenes.size <= KEEP_SCENES) break;
      if (scene === this.top || scene === this.under || !scene.tex) continue;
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
      // (right of the glass column, so no mote flickers behind its text)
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

  // Torn tape (Start-HeroGlitch): bands of the new art knocked sideways, with a scan line on each
  glitchSlices(id, W, H) {
    const rnd = seeded(`${H}:${id}`);
    const out = [];
    for (let i = 0; i < 6; i++) {
      const y = (H - 90) * rnd();
      const h = 10 + 60 * rnd();
      out.push({ y, h, shift: ((i % 2) * 2 - 1) * (14 + 46 * rnd()), ink: i % 2 ? 4 : 1 });
    }
    return out;
  }

  // ---- Voice, state, pause ----

  setVoice(level) {
    if (!this.motion) return;   // a still stage stays at rest
    this.voiceTarget = clamp(Number(level) || 0, 0, 1);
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
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.targets.stage.fb);
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, this.onePixel);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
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
   *    then on, one frame per change, and leaves the glass to the CSS blur. */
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
      this.leaveGlass();
      this.kick(true);
    } else if (!this.capped && this.fastIntervals.length === 40 && median(this.fastIntervals) > CAP_FRAME_MS) {
      this.capped = true;
    }
  }

  /** The stage stands still for good: the glass goes back to the CSS blur (the page's own lens). */
  leaveGlass() {
    this.lensEl = null;
    this.lensRect = null;
    if (this.onStill) this.onStill();
  }

  /** Whether the stage draws the glass column's blur (not when it stands still because drawing is costly). */
  get glass() {
    return Boolean(this.lensEl);
  }

  /** Moves everything on by dt seconds and draws. */
  frame(dt) {
    const gl = this.gl;
    if (!this.top || !this.top.tex || gl.isContextLost()) return;
    this.resize();
    const motion = this.motion;
    if (motion) {
      this.time += dt;
      // Her voice: the threads rise with it quickly and settle back slowly; silence after a while
      if (performance.now() - this.voiceAt > 600) this.voiceTarget = 0;
      const k = this.voiceTarget > this.voice ? 0.07 : 0.3;
      this.voice += (this.voiceTarget - this.voice) * (1 - Math.exp(-dt / k));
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
      this.under = null;
    }
    const look = lookFor(this.voice);
    const t = this.time;
    // The camera drift: the stage grows about the focus, nearer layers a little more
    const drift = motion ? swing(0, 1, DRIFT.seconds, t) : 0;
    const cam = {
      S: mix(DRIFT.from, DRIFT.to, drift),
      zoom: (depth) => 1 + DRIFT.perDepth * depth * drift,
      shift: (depth) => [-this.tilt[0] * depth, -this.tilt[1] * depth * 0.6],
    };

    // The fade between two scenes
    let alpha = 1;
    let glitch = 0;
    if (this.under) {
      const ms = performance.now() - this.fadeStart;
      alpha = easeOutCubic(ms / FADE_MS);
      if (this.glitchOn) for (const [at, value] of GLITCH) if (ms >= at) glitch = value;
      if (ms >= FADE_MS && ms >= GLITCH[GLITCH.length - 1][0]) {
        this.under = null;
        this.evict();
      }
    }

    const stageT = this.targets.stage;
    gl.bindFramebuffer(gl.FRAMEBUFFER, stageT.fb);
    gl.viewport(0, 0, stageT.width, stageT.height);
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (this.under && alpha < 1) {
      this.advance(this.under, dt, look);
      this.drawScene(this.under, cam, look);
      const fadeT = this.targets.fade;
      gl.bindFramebuffer(gl.FRAMEBUFFER, fadeT.fb);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      this.advance(this.top, dt, look);
      this.drawScene(this.top, cam, look);
      gl.bindFramebuffer(gl.FRAMEBUFFER, stageT.fb);
      this.copy(fadeT.tex, alpha);
    } else {
      this.advance(this.top, dt, look);
      this.drawScene(this.top, cam, look);
    }
    if (glitch > 0) this.drawGlitch(this.top, cam, glitch * alpha);
    // The stage's smaller copies, which the glass blurs from (the target has them from the start, so it is
    // complete and readable without the glass too)
    if (this.lensRect) {
      gl.bindTexture(gl.TEXTURE_2D, stageT.tex);
      gl.generateMipmap(gl.TEXTURE_2D);
    }

    // On screen: the stage, then the glass column's blurred copy of it
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.disable(gl.BLEND);
    this.copy(stageT.tex, 1);
    gl.enable(gl.BLEND);
    this.drawLens();

    this.frames++;
    if (!this.canvas.classList.contains('is-on')) this.canvas.classList.add('is-on');
    this.settle(true);
  }

  resize() {
    const gl = this.gl;
    // The stage's size as last measured (resize and ResizeObserver), so a frame never forces a layout
    const w = Math.round(this.hostRect ? this.hostRect.width : 0);
    const h = Math.round(this.hostRect ? this.hostRect.height : 0);
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const pw = Math.max(1, Math.round(w * dpr));
    const ph = Math.max(1, Math.round(h * dpr));
    if (this.canvas.width === pw && this.canvas.height === ph && this.targets.stage) return;
    this.canvas.width = pw;
    this.canvas.height = ph;
    this.size = { w, h, dpr };
    dropTarget(gl, this.targets.stage);
    dropTarget(gl, this.targets.fade);
    this.targets.stage = target(gl, pw, ph, { mips: true });
    this.targets.fade = target(gl, pw, ph);
    this.dropLensTargets();
  }

  dropLensTargets() {
    dropTarget(this.gl, this.targets.lensA);
    dropTarget(this.gl, this.targets.lensB);
    this.targets.lensA = null;
    this.targets.lensB = null;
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
    return [w - scene.W * scale, (h - scene.H * scale) / 2, scale];
  }

  /** Sets the art-to-screen uniforms of a program for a layer at `depth`. */
  place(u, scene, cam, depth) {
    const gl = this.gl;
    const [sx, sy] = cam.shift(depth);
    gl.uniform2fv(u.u_focus, scene.focus);
    gl.uniform4f(u.u_layer, cam.zoom(depth), cam.S, sx, sy);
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
    const inks = this.inks;
    // Overscan: the plate reaches past the art's edges so no layer shift uncovers the background
    const pad = 40;
    this.drawBack(scene, cam, look, pad);
    this.drawThreads(scene, cam, look, 'far');
    {
      const { prog, u } = this.p.fig;
      gl.useProgram(prog);
      this.place(u, scene, cam, DEPTH.fig);
      this.bindTextures(u, { u_art: tex.art, u_mask: tex.mask, u_soft: tex.soft, u_plateBlur: tex.plateBlur });
      gl.uniform2f(u.u_size, W, H);
      gl.uniform3fv(u.u_rim, inks[0]);
      gl.uniform1f(u.u_aura, look.aura);
      this.quadRect(0, 0, W, H);
    }
    this.drawThreads(scene, cam, look, 'near');
    if (scene.spot) this.drawSpot(scene, cam);
    this.drawMotes(scene, cam, true, 1);
    this.drawThreads(scene, cam, look, 'top');
  }

  /** The layers behind the threads: the plate, her shadow, far dust, the halo round her. */
  drawBack(scene, cam, look, pad) {
    const gl = this.gl;
    const { W, H, tex } = scene;
    const inks = this.inks;
    let { prog, u } = this.p.plate;
    gl.useProgram(prog);
    this.place(u, scene, cam, DEPTH.plate);
    this.bindTextures(u, { u_clean: tex.clean });
    gl.uniform2f(u.u_size, W, H);
    this.quadRect(-pad, -pad, W + pad, H + pad);

    ({ prog, u } = this.p.glow);
    gl.useProgram(prog);
    gl.uniform2f(u.u_size, W, H);
    this.bindTextures(u, { u_wide: tex.wide });
    this.place(u, scene, cam, DEPTH.shade);
    gl.uniform2fv(u.u_offset, SHADE.offset);
    gl.uniform3fv(u.u_color, SHADE.color);
    gl.uniform1f(u.u_opacity, SHADE.opacity);
    gl.uniform1f(u.u_topFade, 0);
    this.quadRect(-pad, -pad, W + pad, H + pad);

    this.drawMotes(scene, cam, false, look.dust);

    gl.useProgram(prog);
    this.bindTextures(u, { u_wide: tex.wide });
    this.place(u, scene, cam, DEPTH.aura);
    gl.uniform2f(u.u_offset, 0, -4);
    gl.uniform3fv(u.u_color, inks[0]);
    gl.uniform1f(u.u_opacity, look.aura);
    gl.uniform1f(u.u_topFade, 1);
    this.quadRect(-pad, -pad, W + pad, H + pad);
  }

  threadUniforms(u, scene, cam, depth) {
    const gl = this.gl;
    const inks = this.inks;
    gl.useProgram(this.p.thread.prog);
    this.place(u, scene, cam, depth);
    gl.uniform3fv(u.u_silk, inks[0]);
    gl.uniform3fv(u.u_tail, inks[1]);
    gl.uniform3fv(u.u_body, inks[2]);
    gl.uniform3fv(u.u_headInk, inks[3]);
    gl.uniform3fv(u.u_glowInk, inks[4]);
    const scale = this.view(scene)[2] * cam.S * cam.zoom(depth) * this.size.dpr;
    gl.uniform1f(u.u_aa, 1 / Math.max(scale, 1e-3));
  }

  drawThreads(scene, cam, look, half) {
    const m = this.measuring;
    // (measuring: 'top' draws the threads over everything, after the spot and the motes, so nothing of them
    // is hidden; the other passes then draw none)
    const allFront = Boolean(m && m.allFront);
    if (allFront !== (half === 'top')) return;
    const gl = this.gl;
    const { u } = this.p.thread;
    const only = m && m.only !== undefined ? m.only : null;
    const sources = (half === 'top' ? ['far', 'near'] : [half]).filter((source) => !(m && m.layer) || source === m.layer);
    sources.forEach((source) => {
      this.threadUniforms(u, scene, cam, source === 'far' ? DEPTH.back : DEPTH.front);
      gl.uniform1f(u.u_mode, 0);
      gl.uniform1f(u.u_threads, look.threads);
      gl.uniform1f(u.u_glow, look.glow);
      gl.uniform1f(u.u_swell, look.swell);
      // the faint shadow under a thread over her; none while measuring, so both readings draw alike
      gl.uniform1f(u.u_front, source === 'near' && !m ? 1 : 0);
      scene.threads.forEach((th, index) => {
        if (only === null || only === index) this.drawThread(u, th, th[source], look);
      });
    });
  }

  /** One stretch of a thread (an index list: its part under or over her). */
  drawThread(u, th, ib, look) {
    if (!ib.count) return;
    const gl = this.gl;
    const t = th.t;
    const share = t.share / turnsOf(t);
    gl.uniform1f(u.u_half, 4 * t.width + 2);
    gl.uniform1f(u.u_len, th.length * look.swell);
    gl.uniform1f(u.u_width, t.width);
    gl.uniform1f(u.u_head, th.head);
    gl.uniform1f(u.u_dir, t.dir >= 0 ? 1 : -1);
    gl.uniform1f(u.u_lights, t.lights || 1);
    gl.uniform4f(u.u_runs, 0.24 * share, share, 0.6 * share, 0.1 * share);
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
    gl.uniform1f(u.u_mode, 1);
    gl.uniform1f(u.u_swell, 1);
    gl.uniform1f(u.u_half, 16);
    gl.uniform1f(u.u_head, lead);
    gl.uniform4f(u.u_runs, 0, L, 0, 0);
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

  drawGlitch(scene, cam, opacity) {
    const gl = this.gl;
    const { prog, u } = this.p.glitch;
    gl.useProgram(prog);
    this.place(u, scene, cam, 0);   // the tape glitch lies over the whole stage, with no depth of its own
    this.bindTextures(u, { u_art: scene.tex.art });
    gl.uniform2f(u.u_size, scene.W, scene.H);
    for (const s of scene.glitch) {
      gl.uniform1f(u.u_kind, 0);
      gl.uniform1f(u.u_shift, s.shift);
      gl.uniform1f(u.u_opacity, opacity);
      this.quadRect(-80, s.y, scene.W + 80, s.y + s.h);
      gl.uniform1f(u.u_kind, 1);
      gl.uniform3fv(u.u_color, this.inks[s.ink]);
      gl.uniform1f(u.u_opacity, opacity * 0.7);
      this.quadRect(-80, s.y, scene.W + 80, s.y + 2);
    }
  }

  copy(tex, alpha) {
    const gl = this.gl;
    const { prog, u } = this.p.copy;
    gl.useProgram(prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.uniform1i(u.u_tex, 0);
    gl.uniform1f(u.u_alpha, alpha);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  // The frosted glass: the stage under the column, blurred at a quarter (or an eighth) of its resolution
  // (read from the stage's own mip levels) and drawn back inside the column's rounded rectangle. The blurred area reaches
  // past the glass on every side, so the blur has no dark rim.
  drawLens() {
    const lens = this.lensRect;
    if (!lens) return;
    const gl = this.gl;
    const { w, h, dpr } = this.size;
    const margin = 3 * LENS.sigma;
    const rect = { x: lens.x - margin, y: lens.y - margin, w: lens.w + 2 * margin, h: lens.h + 2 * margin };
    // A quarter of the device resolution (mip level 2), or an eighth on a dense screen, so the kernel stays
    // under 25 taps either way
    const level = (LENS.sigma * dpr) / 4 > 8 ? 3 : 2;
    const shrink = 2 ** level;
    const tw = Math.max(1, Math.ceil((rect.w * dpr) / shrink));
    const th = Math.max(1, Math.ceil((rect.h * dpr) / shrink));
    if (!this.targets.lensA || this.targets.lensA.width !== tw || this.targets.lensA.height !== th) {
      this.dropLensTargets();
      this.targets.lensA = target(gl, tw, th);
      this.targets.lensB = target(gl, tw, th);
    }
    const stageT = this.targets.stage;
    const sigma = (LENS.sigma * dpr) / shrink;
    const src = [rect.x / w, 1 - (rect.y + rect.h) / h, rect.w / w, rect.h / h];
    gl.disable(gl.BLEND);
    this.blurPass(stageT.tex, src, level, this.targets.lensA, [src[2] / tw, 0], sigma);
    this.blurPass(this.targets.lensA.tex, [0, 0, 1, 1], 0, this.targets.lensB, [0, 1 / th], sigma);
    gl.enable(gl.BLEND);

    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    const { prog, u } = this.p.lens;
    gl.useProgram(prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.targets.lensB.tex);
    gl.uniform1i(u.u_tex, 0);
    gl.uniform4f(u.u_rect, rect.x, rect.y, rect.w, rect.h);
    gl.uniform4f(u.u_lens, lens.x, lens.y, lens.w, lens.h);
    gl.uniform1f(u.u_radius, lens.radius);
    gl.uniform1f(u.u_dpr, dpr);
    gl.uniform1f(u.u_height, this.canvas.height);
    gl.uniform1f(u.u_saturate, LENS.saturate);
    gl.bindVertexArray(this.empty);
    // Only the glass's pixels run the shader
    gl.enable(gl.SCISSOR_TEST);
    gl.scissor(Math.floor(lens.x * dpr), Math.floor(this.canvas.height - (lens.y + lens.h) * dpr),
      Math.ceil(lens.w * dpr) + 1, Math.ceil(lens.h * dpr) + 1);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.disable(gl.SCISSOR_TEST);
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
    const t = this.targets.stage;
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.fb);
    const px = new Uint8Array(t.width * t.height * 4);
    gl.readPixels(0, 0, t.width, t.height, gl.RGBA, gl.UNSIGNED_BYTE, px);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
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

  /** For the screenshot tool, the frame pacing: runs the real scheduler (tick) against a screen refreshing
   *  `hz` times a second for `seconds`, at a voice level, without drawing, and says how many frames it drew
   *  a second and whether it ended capped. `slowMs`: each refresh arrives this late (a slow renderer);
   *  `stallMs`: one refresh a second in arrives this late (a stall).
   *  Leaves the stage as it was. */
  pacing({ hz = 60, seconds = 2, voice = 0, capped = false, slowMs = 0, stallMs = 0 } = {}) {
    const keep = {};
    for (const key of ['voice', 'voiceTarget', 'capped', 'slow', 'intervals', 'fastIntervals', 'costs', 'drawn',
      'last', 'due', 'wasBusy', 'pointerAt', 'under', 'tilt', 'tiltTarget', 'shot', 'raf'])
      keep[key] = this[key];
    const frame = this.frame;
    const watch = this.leaveGlass;
    let frames = 0;
    this.frame = () => { frames++; };
    this.leaveGlass = () => {};
    Object.assign(this, {
      voice, voiceTarget: voice, capped, slow: false, intervals: [], fastIntervals: [], costs: [0, 0, 0, 0, 0],
      drawn: 0, wasBusy: false, pointerAt: -Infinity, under: null, tilt: [0, 0], tiltTarget: [0, 0], shot: false,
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
      this.leaveGlass = watch;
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
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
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
      lit: lit / n, spread: Math.sqrt(Math.max(0, sum2 / n - mean * mean)), lens: Boolean(this.lensRect),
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
