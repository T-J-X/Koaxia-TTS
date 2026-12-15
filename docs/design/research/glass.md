# Fractured liquid glass in Chromium/WebView2: research summary

> Research notes from the design rounds (2026-12-15). The final rules are in `docs/REDESIGN.md`; where this file
> and that one differ, `REDESIGN.md` wins (the owner overrode several points: orbits only in the logo, no pink
> buttons, no chamfers, no motion on the rail tabs). The prototypes these notes mention were not committed.

## Plan
- Fake the fracture everywhere: one static SVG per shape (shard facets around an off-centre impact point, crack lines
  that fade out before the icon, one prismatic ray, a glint) + a CSS prismatic rim (1 px ring via padding + mask-composite
  exclude, over a conic hue band and a white linear specular).
- Live refraction only where it shows: the active rail tile and panels floating over the sharp art (the toast).
  backdrop-filter: url(#fg-lens) with feImage + feDisplacementMap, primitiveUnits="objectBoundingBox",
  color-interpolation-filters="sRGB" (required), 2-pass dispersion (scale -.30 / -.36, R vs GB, screen blend).
  The shard displacement map reuses the facet wedges (each shard shifts the backdrop 1-3 px its own way).
  Over the already-blurred column the refraction is barely visible: there, fake it.
- Budget: at most 3 backdrop surfaces (column, active tile, toast). Never animate backdrop-filter values or element
  size; rebuild maps only on resize; animate only opacity/transform of pseudo-elements; contain: layout paint on rail and
  panels; no will-change on ancestors of glass. Ancestors with opacity<1, filter, mask, clip-path, mix-blend-mode or
  backdrop-filter blind the glass (backdrop root). Keep the filter <svg> defs static in index.html.
- Software renderer (stage.js detects WARP/SwiftShader/llvmpipe): set html.fg-lite: drop url() lenses, keep the static
  facets/cracks/rims; panels get a solid rgb(14 19 38/.86) fill.
- Best fake in the app: the stage's LENS_FS already samples the blurred stage for the column; pass up to 4 pane rects
  as uniforms and offset the lookup inside them (pane-shift.glsl): refraction + shards + dispersion at ~zero cost.
- Tray: its own transparent window, so backdrop-filter sees nothing there: faked glass only.
- Measured (software compositing): column blur 26 px +13-18 ms/frame; toast lens +0.1-1.3; active tile + toast +0.3-1.2;
  4 tiles + toast +1.7-3. GPU numbers need the owner's PC or the Windows CI job.

## Owner's rules that override the recipe
- Rail tabs: NO animation at all (no hover fade, no RGB split, no press scale, no sliding indicator). States switch
  instantly.
- Active/hover are NOT pink: blue/violet underglow; magenta only on primary buttons and the voice level.
- No chamfers anywhere. Pink primary buttons bounce (spring), already in v2.
- Kafka is never tinted.

## Focus
2 px cyan outline at offset 3 px over a 3 px dark gap, instant; outline (not box-shadow) so it survives forced colours.

## References
kube.io/blog/liquid-glass-css-svg ; github.com/rdev/liquid-glass-react (MIT) ; github.com/shuding/liquid-glass (MIT) ;
gist rebane2001 (ideas only) ; aave.com/design/building-glass-for-the-web ; frontendmasters.com/blog/liquid-glass-on-the-web ;
joshwcomeau.com/css/backdrop-filter ; WWDC25 session 219 ; css-tricks holographic cards (ideas only) ;
21st.dev shatterable-glass-card ; W3C C40.
