// The hero stage's shaders (GLSL ES 3.00). Every colour leaves a fragment shader premultiplied by its alpha;
// the stage blends with (ONE, ONE_MINUS_SRC_ALPHA).

// Art pixels to clip space: a layer grows by z about the focus F and moves by its parallax shift, then the
// whole stage grows by S about F (the camera drift), then the art is placed in the window (UniformToFill,
// right-aligned, centred vertically, a scene's own shift to the right added): css = origin + art * scale.
const PLACE = `
uniform vec2 u_focus;
uniform vec4 u_layer;   // z, S, shift x, shift y
uniform vec3 u_view;    // origin x, origin y, scale (css px per art px)
uniform vec2 u_res;     // the stage in css px`;
const ART_TO_CLIP = `${PLACE}
vec4 toClip(vec2 p) {
  vec2 q = u_focus + u_layer.y * (u_layer.x * (p - u_focus) + u_layer.zw);
  vec2 css = u_view.xy + q * u_view.z;
  return vec4(css.x / u_res.x * 2.0 - 1.0, 1.0 - css.y / u_res.y * 2.0, 0.0, 1.0);
}`;

// The threads' colour at art x: A at 950, B 55% of the way, C at 1900.
const INK_RUN = `
uniform vec3 u_inkA;
uniform vec3 u_inkB;
uniform vec3 u_inkC;
vec3 inkAt(float x) {
  float t = clamp((x - 950.0) / 950.0, 0.0, 1.0);
  return t < 0.55 ? mix(u_inkA, u_inkB, t / 0.55) : mix(u_inkB, u_inkC, (t - 0.55) / 0.45);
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

/** The back of the stage, over the whole window: columns at the scrim's stops (36 vertices as a triangle strip),
 *  so its curve is drawn exactly for the cost of one interpolated number. The scrim stands still in the window
 *  (the text on it sits on something steady) while the plate and her shadow drift with the camera. */
export const BACK_VS = `#version 300 es
${PLACE}
uniform vec4 u_shadowLayer;   // her shadow's own depth: z, S, shift x, shift y
uniform vec2 u_scrim;         // where the scrim starts to ease off and where it ends, css px
out vec2 v_css;
out vec2 v_art;
out vec2 v_shadow;
out float v_scrim;
const float AT[16] = float[16](0.0, 0.079, 0.153, 0.222, 0.287, 0.348, 0.406, 0.462, 0.517, 0.572, 0.628, 0.687, 0.752,
  0.826, 0.912, 1.0);
const float DARK[16] = float[16](1.0, 0.945, 0.883, 0.815, 0.743, 0.667, 0.589, 0.509, 0.429, 0.348, 0.269, 0.193, 0.121,
  0.059, 0.015, 0.0);
vec2 toArt(vec2 css, vec4 layer) {
  vec2 q = (css - u_view.xy) / u_view.z;
  return ((q - u_focus) / layer.y - layer.zw) / layer.x + u_focus;
}
void main() {
  int column = gl_VertexID / 2;
  float x = column == 0 ? 0.0 : column == 17 ? u_res.x : mix(u_scrim.x, u_scrim.y, AT[column - 1]);
  v_scrim = column == 0 ? 1.0 : column == 17 ? 0.0 : DARK[column - 1];
  v_css = vec2(x, gl_VertexID % 2 == 0 ? 0.0 : u_res.y);
  v_art = toArt(v_css, u_layer);
  v_shadow = toArt(v_css, u_shadowLayer);
  gl_Position = vec4(v_css.x / u_res.x * 2.0 - 1.0, 1.0 - v_css.y / u_res.y * 2.0, 0.0, 1.0);
}`;

/** The plate (softened once, when the scene loads), her soft shadow on it, a thin fog, a blue to violet wash at
 *  the seam angle, faint scanlines, the shade that sets the scene back (Health, Models, offline), and the scrim:
 *  the dark behind the text column, a little along the top for the title bar and along the bottom for the
 *  footer. All of it lies under Kafka. */
export const BACK_FS = `#version 300 es
precision highp float;
in vec2 v_css;
in vec2 v_art;
in vec2 v_shadow;
in float v_scrim;
uniform sampler2D u_plate;
uniform sampler2D u_wide;      // her outline, blurred wide
uniform vec2 u_size;
uniform vec2 u_res;
uniform float u_dpr;
uniform vec4 u_shadow;         // her shadow's colour and strength
uniform float u_shade;
out vec4 o;
void main() {
  vec3 c = texture(u_plate, v_art / u_size).rgb;
  c = mix(c, u_shadow.rgb, u_shadow.a * texture(u_wide, v_shadow / u_size).a);
  c = mix(c, vec3(70.0, 62.0, 120.0) / 255.0, 0.06);
  // 100 degrees, corner to corner, as a CSS gradient runs
  vec2 dir = vec2(0.98481, 0.17365);
  float t = clamp(dot(v_css - 0.5 * u_res, dir) / dot(u_res, dir) + 0.5, 0.0, 1.0);
  vec4 wash = mix(vec4(40.0, 70.0, 190.0, 255.0) / 255.0 * 0.07, vec4(120.0, 70.0, 200.0, 255.0) / 255.0 * 0.05, t);
  c = c * (1.0 - wash.a) + wash.rgb;
  // A line of 1 css px every 4, by how much of this pixel it covers (even at 125% and 150%)
  float y = mod(v_css.y, 4.0);
  float half_ = 0.5 / u_dpr;
  float line = max(0.0, min(y + half_, 1.0) - max(y - half_, 0.0)) + max(0.0, y + half_ - 4.0);
  c = mix(c, vec3(200.0, 210.0, 255.0) / 255.0, 0.03 * line * u_dpr);
  c = mix(c, vec3(5.0, 6.0, 15.0) / 255.0, u_shade);
  vec3 dark = vec3(10.0, 8.0, 22.0) / 255.0;
  c = mix(c, dark, 0.5 * max(0.0, 1.0 - (u_res.y - v_css.y) / 130.0));
  c = mix(c, dark, 0.9 * v_scrim);
  c = mix(c, vec3(5.0, 6.0, 15.0) / 255.0, 0.35 * max(0.0, 1.0 - v_css.y / 70.0));
  // A little noise under one step of 8 bits, so the dark gradients do not band
  c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
  o = vec4(c, 1.0);
}`;

/** Kafka, cut out of the art: never graded, tinted or dimmed. Four samples a pixel keep her crisp at the size
 *  she is drawn. The scene's own light (the plate, blurred and brightened) lies on the outer few pixels of the
 *  edges that face her key light. */
export const FIG_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_fig;
uniform sampler2D u_light;
uniform vec2 u_size;
uniform vec2 u_key;      // the rim's width towards the key light, art px
uniform float u_rim;
out vec4 o;
void main() {
  vec2 uv = v_art / u_size;
  if (textureLod(u_fig, uv, 2.0).a <= 0.0) discard;
  vec2 dx = dFdx(uv);
  vec2 dy = dFdy(uv);
  vec4 c = 0.25 * (texture(u_fig, uv + 0.125 * dx + 0.375 * dy, -1.0) + texture(u_fig, uv - 0.375 * dx + 0.125 * dy, -1.0)
    + texture(u_fig, uv + 0.375 * dx - 0.125 * dy, -1.0) + texture(u_fig, uv - 0.125 * dx - 0.375 * dy, -1.0));
  float open = 1.0 - texture(u_fig, uv + u_key / u_size).a;
  vec3 light = texture(u_light, uv).rgb * open * u_rim;
  c.rgb += light * (c.a - c.rgb);
  o = c;
}`;

/** A thread (or the heartbeat's tube): a strip along its path, scaled about the thread's centre for an echo and
 *  nudged a little for the tremble. */
export const THREAD_VS = `#version 300 es
in vec2 a_point;
in vec2 a_normal;
in float a_side;
in float a_s;
in float a_limit;
uniform float u_half;
uniform vec3 u_echo;    // the centre and the scale
uniform vec2 u_nudge;
out float v_s;
out float v_lat;
out vec2 v_art;
${ART_TO_CLIP}
void main() {
  // On the inside of a tight bend the strip stops short of the bend's centre (it would fold over itself)
  float reach = min(u_half, a_limit);
  vec2 p = u_echo.xy + (a_point - u_echo.xy) * u_echo.z + a_normal * a_side * reach + u_nudge;
  v_s = a_s;
  v_lat = a_side * reach;
  v_art = p;
  gl_Position = toClip(p);
}`;

/** The threads' crisp part, by u_mode:
 *  0 the stroke, its colour running along the picture, and on it the running light: a white head and a tail that
 *    fades in three steps;
 *  1 the heartbeat's tube (s and the head in art px);
 *  2 the light's own glow: the baked glow round the stroke turned white behind the head;
 *  3 the stroke's coverage alone (to bake the glow from). */
export const THREAD_FS = `#version 300 es
precision highp float;
in float v_s;
in float v_lat;
in vec2 v_art;
uniform int u_mode;
uniform float u_len;      // the path's length, art px
uniform float u_width;
uniform float u_head;     // where the head is (share of the path; art px for the tube)
uniform float u_dir;
uniform float u_lights;   // how many lights run along it (0: none)
uniform float u_lit;      // the length of a light's tail, art px
uniform float u_opacity;
uniform float u_open;     // 1: the path has ends (a helix), which fade in and out
uniform float u_aa;       // a device pixel in art px
uniform vec3 u_headInk;   // the heartbeat's
uniform vec3 u_glowInk;
uniform sampler2D u_glow;
uniform vec4 u_who;
uniform float u_copies;
uniform vec2 u_size;
out vec4 o;
${INK_RUN}
const float HEAD = 14.0;
const vec3 TAIL_INK = vec3(1.0, 0.902, 0.957);

vec4 over(vec4 dst, vec3 c, float a) { return vec4(c * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a)); }
// A line of width w at distance d, a pixel wide at least (a thinner one is that pixel, fainter)
float line(float d, float w) {
  float wide = max(w, u_aa);
  return clamp((0.5 * wide - d) / u_aa + 0.5, 0.0, 1.0) * (w / wide);
}
// Distance from a point e behind the head (art px) and lat across, to a run of length L ending at the head
float toRun(float e, float L, float lat) { return length(vec2(max(0.0, max(-e, e - L)), lat)); }
float halo(float d, float w) { return exp(-d * d / (2.0 * w * w)); }
// How bright the tail is e behind the head: three steps, each edge softened over k art px
float tail(float e, float k) {
  float x = e - HEAD;
  return 0.6 * smoothstep(-k, k, x) - 0.3 * smoothstep(-k, k, x - 0.25 * u_lit)
    - 0.18 * smoothstep(-k, k, x - 0.55 * u_lit) - 0.12 * smoothstep(-k, k, x - u_lit);
}

void main() {
  float lat = abs(v_lat);
  if (u_mode == 1) {
    float e = u_head - v_s;
    vec4 c = over(vec4(0.0), u_glowInk, 0.55 * halo(toRun(e, u_lit, lat), 4.5));
    o = over(c, u_headInk, 0.95 * line(toRun(e, u_lit, lat), 3.0));
    return;
  }
  float k = u_opacity;
  if (u_open > 0.5) k *= smoothstep(0.0, 0.02, v_s) * (1.0 - smoothstep(0.98, 1.0, v_s));
  if (u_mode == 3) { o = vec4(k * line(lat, u_width)); return; }
  float e = -1e4;   // art px behind the nearest head
  if (u_lights > 0.0) {
    float span = u_len / u_lights;
    e = fract(u_dir * (u_head - v_s) * u_lights) * span;
    if (e > span - 16.0) e -= span;   // just ahead of it
  }
  if (u_mode == 2) {
    float white = smoothstep(-8.0, 6.0, e) * (1.0 - smoothstep(HEAD - 8.0, HEAD + 6.0, e));
    float a = max(white, tail(e, 8.0));
    if (a <= 0.0) discard;
    float g = dot(texture(u_glow, v_art / u_size), u_who);
    a *= (1.0 - pow(1.0 - g, u_copies)) * k * (1.0 - smoothstep(10.0, 15.0, lat));
    o = vec4(mix(TAIL_INK, vec3(1.0), white) * a, a);
    return;
  }
  vec4 c = over(vec4(0.0), inkAt(v_art.x), line(lat, u_width));
  if (u_lights > 0.0) {
    c = over(c, TAIL_INK, tail(e, 2.0) * line(lat, u_width));
    c = over(c, vec3(1.0), line(toRun(e, HEAD, lat), 0.9 * u_width + 0.6));
  }
  o = c * k;
}`;

/** The soft light round the threads: their strokes blurred once when the scene loads (a thread to a channel, so
 *  one can be measured alone), in the threads' colours. u_copies: how many copies of the blur lie on each other
 *  (more is stronger and wider). */
export const GLOW_FS = `#version 300 es
precision highp float;
in vec2 v_art;
uniform sampler2D u_glow;
uniform vec2 u_size;
uniform vec4 u_who;
uniform float u_copies;
uniform float u_opacity;
out vec4 o;
${INK_RUN}
void main() {
  float g = min(1.0, dot(texture(u_glow, v_art / u_size), u_who));
  float a = (1.0 - pow(1.0 - g, u_copies)) * u_opacity;
  o = vec4(inkAt(v_art.x) * a, a);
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

/** Kafka cut out of the art, once per scene: the art through her mask, premultiplied. */
export const CUT_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_art;
uniform sampler2D u_mask;
out vec4 o;
void main() {
  float a = texture(u_mask, v_uv).a;
  o = vec4(texture(u_art, v_uv).rgb * a, a);
}`;

/** One pass of a Gaussian blur, the source into the whole target: read at mip level u_lod, along u_step (uv per
 *  target pixel), sigma in target pixels; then graded: brightness, contrast, saturation (1, 1, 1: as it is). */
export const BLUR_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec2 u_step;
uniform float u_sigma;
uniform float u_lod;
uniform vec3 u_grade;
out vec4 o;
void main() {
  int radius = min(40, int(ceil(u_sigma * 3.0)));
  vec4 sum = vec4(0.0);
  float total = 0.0;
  for (int i = -radius; i <= radius; i++) {
    float w = exp(-float(i * i) / (2.0 * u_sigma * u_sigma));
    sum += textureLod(u_tex, v_uv + float(i) * u_step, u_lod) * w;
    total += w;
  }
  sum /= total;
  vec3 c = (sum.rgb * u_grade.x - 0.5) * u_grade.y + 0.5;
  c = mix(vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))), c, u_grade.z);
  o = vec4(clamp(c, 0.0, 1.0), sum.a);
}`;

/** The slip, over the new scene: the picture before the change, whole but going (u_whole), and on it the same
 *  picture in three slices cut at 100 degrees, each sliding along the cut and fading; and a brief light on the
 *  two cuts. The new scene is under it all, so nothing dark ever shows through. */
export const SLIP_FS = `#version 300 es
precision highp float;
uniform sampler2D u_old;
uniform vec2 u_res;      // css px
uniform float u_dpr;
uniform float u_whole;
uniform vec3 u_slide;    // css px down the cut, per slice
uniform vec3 u_alpha;
uniform float u_flash;
out vec4 o;
const vec2 ACROSS = vec2(0.98481, 0.17365);
const vec2 ALONG = vec2(-0.17365, 0.98481);

vec4 slice(vec2 p, float slide, float alpha) {
  vec2 q = p - ALONG * slide;
  vec2 inside = clamp(min(q, u_res - q) * u_dpr + 0.5, 0.0, 1.0);
  float a = alpha * inside.x * inside.y;
  return vec4(texture(u_old, vec2(q.x, u_res.y - q.y) / u_res).rgb * a, a);
}
// The light of a cut, d css px across it: cyan, a white heart, magenta
vec4 seam(float d, vec3 strength) {
  vec4 c = mix(vec4(0.0), vec4(0.369, 0.882, 1.0, 1.0) * strength.x, smoothstep(-1.5, -0.5, d));
  c = mix(c, vec4(strength.y), smoothstep(-0.5, 0.0, d));
  c = mix(c, vec4(0.925, 0.353, 0.659, 1.0) * strength.z, smoothstep(0.0, 0.75, d));
  return c * (1.0 - smoothstep(0.75, 1.75, d));
}
void main() {
  vec2 p = vec2(gl_FragCoord.x / u_dpr, u_res.y - gl_FragCoord.y / u_dpr);
  float across = dot(p - 0.5 * u_res, ACROSS);
  float span = dot(u_res, ACROSS);
  float first = across + 0.16 * span;    // css px right of the cut at 34%
  float second = across - 0.17 * span;   // and of the one at 67%
  vec4 c = vec4(texture(u_old, vec2(p.x, u_res.y - p.y) / u_res).rgb, 1.0) * u_whole;
  vec4 s = mix(slice(p, u_slide.x, u_alpha.x), slice(p, u_slide.y, u_alpha.y), clamp(first * u_dpr + 0.5, 0.0, 1.0));
  s = mix(s, slice(p, u_slide.z, u_alpha.z), clamp(second * u_dpr + 0.5, 0.0, 1.0));
  c = s + c * (1.0 - s.a);
  vec4 light = (seam(first, vec3(0.50, 0.60, 0.46)) + seam(second, vec3(0.38, 0.45, 0.34))) * u_flash;
  o = light + c * (1.0 - light.a);
}`;
