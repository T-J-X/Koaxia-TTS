// The hero stage's shaders (GLSL ES 3.00). Every colour leaves a fragment shader premultiplied by its alpha;
// the stage blends with (ONE, ONE_MINUS_SRC_ALPHA).

// Art pixels to clip space: a layer grows by z about the focus F and moves by its parallax shift, then the
// whole stage grows by S about F (the camera drift), then the art is placed in the window (UniformToFill,
// right-aligned, centred vertically): css = origin + art * scale.
const ART_TO_CLIP = `
uniform vec2 u_focus;
uniform vec4 u_layer;   // z, S, shift x, shift y
uniform vec3 u_view;    // origin x, origin y, scale (css px per art px)
uniform vec2 u_res;     // the stage in css px
vec4 toClip(vec2 p) {
  vec2 q = u_focus + u_layer.y * (u_layer.x * (p - u_focus) + u_layer.zw);
  vec2 css = u_view.xy + q * u_view.z;
  return vec4(css.x / u_res.x * 2.0 - 1.0, 1.0 - css.y / u_res.y * 2.0, 0.0, 1.0);
}`;

/** A quad over the art (or part of it), in art pixels. */
export const LAYER_VS = `#version 300 es
in vec2 a_pos;
out vec2 v_art;
${ART_TO_CLIP}
void main() {
  v_art = a_pos;
  gl_Position = toClip(a_pos);
}`;

/** The clean plate: the art with Kafka painted out. */
export const PLATE_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_clean;
uniform vec2 u_size;
out vec4 o;
void main() {
  o = vec4(texture(u_clean, v_art / u_size).rgb, 1.0);
}`;

/** Her outline, blurred, in one colour: her shadow on the plate (dark, cast down and right) or the halo of
 *  light round her (the threads' colour, strongest at the top of the picture). */
export const GLOW_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_wide;     // the mask, blurred wide
uniform vec2 u_size;
uniform vec2 u_offset;        // art px
uniform vec3 u_color;
uniform float u_opacity;
uniform float u_topFade;      // 1: fade to a quarter towards the bottom of the picture
out vec4 o;
void main() {
  float m = texture(u_wide, (v_art - u_offset) / u_size).a;
  float fade = mix(1.0, mix(1.0, 0.25, clamp(v_art.y / u_size.y, 0.0, 1.0)), u_topFade);
  float a = m * fade * u_opacity;
  o = vec4(u_color * a, a);
}`;

/** Kafka: the art through her mask. Where she meets the plate, a little of the plate's blurred light wraps
 *  onto her edge (so she sits in the scene's light, not cut out over it), and a rim of light in the threads'
 *  colour catches the edges that face up. */
export const FIG_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_art;
uniform sampler2D u_mask;
uniform sampler2D u_soft;       // the mask, blurred a little
uniform sampler2D u_plateBlur;  // the plate, blurred
uniform vec2 u_size;
uniform vec3 u_rim;
uniform float u_aura;
out vec4 o;
void main() {
  vec2 uv = v_art / u_size;
  float a = texture(u_mask, uv).a;
  if (a < 0.002) discard;
  vec3 col = texture(u_art, uv).rgb;
  float soft = texture(u_soft, uv).a;
  float edge = clamp((1.0 - soft) * 2.4, 0.0, 1.0);
  vec3 wrap = texture(u_plateBlur, uv).rgb;
  col = 1.0 - (1.0 - col) * (1.0 - wrap * edge * 0.42);
  // Only edges that face up: her outline here is more solid than 10 px above it
  float above = texture(u_soft, uv - vec2(0.0, 10.0) / u_size).a;
  float rim = clamp((soft - above) * 2.5, 0.0, 1.0) * mix(1.0, 0.3, uv.y);
  col += u_rim * rim * u_aura * 0.5;
  o = vec4(col * a, a);
}`;

/** A slice of torn tape for the scene change: a band of the new art knocked sideways, its colours split a
 *  little; or (u_kind 1) a thin scan line in one colour. */
export const GLITCH_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_art;
uniform vec2 u_size;
uniform float u_shift;
uniform float u_kind;
uniform vec3 u_color;
uniform float u_opacity;
out vec4 o;
void main() {
  if (u_kind > 0.5) { o = vec4(u_color, 1.0) * u_opacity; return; }
  vec2 uv = (v_art - vec2(u_shift, 0.0)) / u_size;
  vec2 split = vec2(4.0 / u_size.x, 0.0);
  vec3 col = vec3(texture(u_art, uv - split).r, texture(u_art, uv).g, texture(u_art, uv + split).b);
  o = vec4(col, 1.0) * u_opacity;
}`;

/** A thread (or the heartbeat's tube): a strip along its path. */
export const THREAD_VS = `#version 300 es
in vec2 a_center;
in vec2 a_off;
in vec2 a_normal;
in float a_side;
in float a_s;
in float a_light;
in float a_limit;
uniform float u_swell;
uniform float u_half;
out float v_s;
out float v_light;
out float v_lat;
${ART_TO_CLIP}
void main() {
  // On the inside of a tight bend the strip stops short of the bend's centre (it would fold over itself)
  float half_ = min(u_half, a_limit * u_swell);
  vec2 p = a_center + a_off * u_swell + a_normal * a_side * half_;
  v_s = a_s;
  v_light = a_light;
  v_lat = a_side * half_;
  gl_Position = toClip(p);
}`;

/** The light along a thread: the faint whole silk, a soft glow round the leading part, a long tail, a
 *  violet body and a white-hot head, all ending together at the head (as the WPF window's dashes). The
 *  strip is 4 widths + 2 px each side of the path, room for the glow (sigma 1.2 widths). */
export const THREAD_FS = `#version 300 es
precision highp float;
in float v_s;
in float v_light;
in float v_lat;
uniform float u_mode;     // 0 a thread, 1 the heartbeat's tube (s and the head in art px)
uniform float u_len;      // the path's length, art px
uniform float u_width;
uniform float u_head;     // where the head is (share of the path; art px for the tube)
uniform float u_dir;
uniform float u_lights;
uniform vec4 u_runs;      // the lengths of the glow, tail, body and head (share of the path)
uniform float u_threads;
uniform float u_glow;
uniform float u_front;    // 1 where the thread is drawn over her: a faint shadow under it, so it reads as in front
uniform float u_open;     // 1: the path has ends (a helix), which fade in and out
uniform float u_aa;       // a device pixel in art px
uniform vec3 u_silk;
uniform vec3 u_tail;
uniform vec3 u_body;
uniform vec3 u_headInk;
uniform vec3 u_glowInk;
out vec4 o;

vec4 over(vec4 dst, vec3 c, float a) { return vec4(c * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a)); }
// A line of width w at distance d, a pixel wide at least (a thinner one is that pixel, fainter)
float line(float d, float w) {
  float wide = max(w, u_aa);
  return clamp((0.5 * wide - d) / u_aa + 0.5, 0.0, 1.0) * (w / wide);
}
// Distance from a point e behind the head (art px) and lat across, to a run of length L ending at the head
float toRun(float e, float L, float lat) { return length(vec2(max(0.0, max(-e, e - L)), lat)); }
float halo(float d, float w) { return exp(-d * d / (2.0 * w * w)); }

void main() {
  float lat = abs(v_lat);
  float w = u_width;
  vec4 c = vec4(0.0);
  if (u_mode > 0.5) {
    float e = u_head - v_s;
    float L = u_runs.y;
    c = over(c, u_glowInk, 0.55 * halo(toRun(e, L, lat), 4.5));
    c = over(c, u_headInk, 0.95 * line(toRun(e, L, lat), 3.0));
    o = c;
    return;
  }
  float n = u_lights;
  float span = u_len / n;
  float e = fract(u_dir * (u_head - v_s) * n) * span;   // art px behind the nearest head
  if (e > 0.5 * span) e -= span;                          // just ahead of it
  // The silk itself, whole and softly glowing, so a thread reads round her even where no light runs
  c = over(c, u_silk, 0.14 * halo(lat, 1.2 * w));
  c = over(c, u_silk, 0.7 * line(lat, max(1.6, 0.55 * w)));
  // A soft bloom of the silk's colour round the whole lit run, under the glow at its front
  c = over(c, u_silk, 0.2 * (0.6 + 0.4 * u_glow) * halo(toRun(e, u_runs.y * u_len, lat), 1.6 * w));
  c = over(c, u_glowInk, 0.5 * u_glow * halo(toRun(e, u_runs.x * u_len, lat), 1.2 * w));
  c = over(c, u_tail, 0.6 * line(toRun(e, u_runs.y * u_len, lat), 0.85 * w));
  c = over(c, u_body, 0.88 * line(toRun(e, u_runs.z * u_len, lat), w));
  c = over(c, u_headInk, line(toRun(e, u_runs.w * u_len, lat), 1.25 * w));
  float k = v_light * u_threads;
  if (u_open > 0.5) k *= smoothstep(0.0, 0.04, v_s) * smoothstep(1.0, 0.96, v_s);
  // Light adds to what is under it more than it covers it: half the alpha, so the threads glow on the
  // dark scene and still read over her skin. Under it, over her, a faint dark shadow.
  vec4 light = vec4(c.rgb * k, c.a * k * 0.5);
  float shade = 0.3 * u_front * halo(lat, 1.4 * w) * k;
  o = vec4(light.rgb, light.a + shade * (1.0 - light.a));
}`;

/** Round sprites: dust (kind 0, a soft dot), the heartbeat's glow (kind 1) and its ripple (kind 2, a thin
 *  ring; the fraction of the kind is the ring's stroke against the sprite's radius). */
export const SPRITE_VS = `#version 300 es
in vec2 a_center;
in vec2 a_corner;
in float a_radius;
in vec4 a_color;
in float a_kind;
out vec2 v_uv;
out vec4 v_color;
out float v_kind;
${ART_TO_CLIP}
void main() {
  v_uv = a_corner;
  v_color = a_color;
  v_kind = a_kind;
  gl_Position = toClip(a_center + a_corner * a_radius);
}`;

export const SPRITE_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
in vec4 v_color;
in float v_kind;
out vec4 o;
void main() {
  float r = length(v_uv);
  if (r > 1.0) discard;
  float kind = floor(v_kind + 0.001);
  if (kind < 0.5) {
    float a = (1.0 - r) * v_color.a;
    o = vec4(v_color.rgb * a, a);
  } else if (kind < 1.5) {
    // White at the heart, the threads' cyan round it
    vec3 cyan = vec3(0.561, 0.937, 1.0);
    vec4 s;
    if (r < 0.3) s = mix(vec4(1.0, 1.0, 1.0, 0.949), vec4(cyan, 0.8), r / 0.3);
    else if (r < 0.62) s = mix(vec4(cyan, 0.8), vec4(cyan, 0.333), (r - 0.3) / 0.32);
    else s = mix(vec4(cyan, 0.333), vec4(cyan, 0.0), (r - 0.62) / 0.38);
    float a = s.a * v_color.a;
    o = vec4(s.rgb * a, a);
  } else {
    float stroke = fract(v_kind + 0.001);
    float d = abs(r - (1.0 - 0.5 * stroke));
    float aa = fwidth(r);
    float a = clamp((0.5 * stroke - d) / aa + 0.5, 0.0, 1.0) * v_color.a;
    o = vec4(v_color.rgb * a, a);
  }
}`;

/** A triangle over the whole target, with uv 0..1. */
export const FULL_VS = `#version 300 es
out vec2 v_uv;
void main() {
  vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
  v_uv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}`;

/** One target drawn over another (premultiplied), at an opacity. */
export const COPY_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform float u_alpha;
out vec4 o;
void main() {
  o = texture(u_tex, v_uv) * u_alpha;
}`;

/** One pass of a Gaussian blur: the source's rectangle u_rect (uv) into the whole target, read at mip level
 *  u_lod, along u_step (uv per target pixel), sigma in target pixels. */
export const BLUR_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec4 u_rect;
uniform vec2 u_step;
uniform float u_sigma;
uniform float u_lod;
out vec4 o;
void main() {
  vec2 uv = u_rect.xy + v_uv * u_rect.zw;
  int radius = min(40, int(ceil(u_sigma * 3.0)));
  vec4 sum = vec4(0.0);
  float total = 0.0;
  for (int i = -radius; i <= radius; i++) {
    float w = exp(-float(i * i) / (2.0 * u_sigma * u_sigma));
    sum += textureLod(u_tex, uv + float(i) * u_step, u_lod) * w;
    total += w;
  }
  o = sum / total;
}`;

/** The frosted glass of the left column: the blurred copy of the stage under it, its colours a little
 *  richer, inside the column's rounded rectangle. */
export const LENS_FS = `#version 300 es
precision highp float;
uniform sampler2D u_tex;
uniform vec4 u_rect;      // the blurred copy's area, css px
uniform vec4 u_lens;      // the glass, css px
uniform float u_radius;   // its corner radius, css px
uniform float u_dpr;
uniform float u_height;   // the canvas in device px
uniform float u_saturate;
out vec4 o;
void main() {
  vec2 css = vec2(gl_FragCoord.x, u_height - gl_FragCoord.y) / u_dpr;
  vec2 half_ = 0.5 * u_lens.zw;
  vec2 q = abs(css - (u_lens.xy + half_)) - (half_ - vec2(u_radius));
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - u_radius;
  float a = clamp(0.5 - d * u_dpr, 0.0, 1.0);
  if (a <= 0.0) discard;
  vec2 uv = vec2((css.x - u_rect.x) / u_rect.z, 1.0 - (css.y - u_rect.y) / u_rect.w);
  vec3 c = texture(u_tex, uv).rgb;
  float lum = dot(c, vec3(0.2126, 0.7152, 0.0722));
  c = clamp(mix(vec3(lum), c, u_saturate), 0.0, 1.0);
  // A little noise under one step of 8 bits, so the dark gradients do not band
  c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
  o = vec4(c, 1.0) * a;
}`;
