# Quantum loop / fragmented dimensions: research summary

> Research notes from the design rounds (2026-12-15). The final rules are in `docs/REDESIGN.md`; where this file
> and that one differ, `REDESIGN.md` wins (the owner overrode several points: orbits only in the logo, no pink
> buttons, no chamfers, no motion on the rail tabs). The prototypes these notes mention were not committed.

Meaning: ONE object seen as several offset copies at once, cut by PARALLEL seams along ONE axis, closed by LOOPS.
The opposite of smashed glass: no random angles, every copy stays whole and rounded.

## Motifs (references)
1. Misregistered copies (Spider-Verse offset print). 2. Flat slices shifted along one axis (Doctor Strange folding city;
EEAAO verse-jump cuts). 3. Echoes in depth / parallel stacks (Interstellar tesseract slit-scan; ZZZ Hollow CRT grid).
4. Recursion (Droste, tesseract). 5. Loops as lines (Loki's Sacred Timeline; EEAAO bagel): Kafka's threads = timelines.
6. Interference (Field.io IBM Quantum). 7. Portal rims (Loki time doors). 8. Calm frame, wild inside (Control).
Kafka commands by voice (Spirit Whisper): the dimension effects respond to her voice. Avoid Destiny's Pyramid look
(triangles, chamfers).

## Shared rules
- ONE seam angle everywhere: 100deg (leans 10°, like the TJX italic). At most 3 slices and 2 echoes per object.
- Echo corner radius = base radius minus its inset (always rounded).

## (a) Glass panels (tested)
3 slices, seams at 38% and 71% of the width: each seam a 1 px white core (.50, second .36) with a cyan fringe (.42)
before and a magenta fringe (.38) after. Slice 2 tinted cyan 3.5%, slice 3 violet 5.5%. An inner echo frame
(insets 5/5/11/13, radius 12, violet .34) visible only through slice 3. One 1 px SVG loop curve (cyan->violet .28->magenta)
crossing both seams. Don't shift content under a heavy blur (invisible).
```css
.glass.dim { --sa: 38%; --sb: 71%; position: relative;
  background:
    linear-gradient(100deg,
      transparent calc(var(--sa) - 1.5px), rgb(94 225 255/.42) calc(var(--sa) - .5px),
      rgb(255 255 255/.5) var(--sa), rgb(236 90 168/.38) calc(var(--sa) + .75px), transparent calc(var(--sa) + 1.75px),
      transparent calc(var(--sb) - 1.5px), rgb(94 225 255/.3) calc(var(--sb) - .5px),
      rgb(255 255 255/.36) var(--sb), rgb(236 90 168/.28) calc(var(--sb) + .75px), transparent calc(var(--sb) + 1.75px)),
    linear-gradient(100deg, transparent var(--sa), rgb(94 225 255/.035) var(--sa) var(--sb), rgb(139 63 232/.055) var(--sb)),
    linear-gradient(180deg, var(--fill-a), var(--fill-b)); }
.glass.dim::after { content: ""; position: absolute; inset: 5px 5px 11px 13px; border-radius: 12px;
  border: 1px solid rgb(192 132 252/.34); pointer-events: none;
  -webkit-mask: linear-gradient(100deg, transparent var(--sb), #000 var(--sb)) -13px -5px / calc(100% + 18px) calc(100% + 16px) no-repeat;
          mask: linear-gradient(100deg, transparent var(--sb), #000 var(--sb)) -13px -5px / calc(100% + 18px) calc(100% + 16px) no-repeat; }
```
Pitfall: don't move the echo with transform (the mask moves too); offset with uneven inset and pull the mask back.
Real displacement (Chromium only): backdrop-filter: url(#f) with feOffset dx=14 + feColorMatrix hueRotate 18 on a masked
band: one extra backdrop pass per frame; one small surface over sharp art only, never across her face.

## (b) Static active rail tile (48 px, radius 14) -- OWNER OVERRIDE: no pink fill; use blue/violet tints
```css
.rail-tile[aria-selected="true"] { color: #fff; border-color: rgb(255 255 255/.34);
  background:
    linear-gradient(100deg, transparent calc(56% - .5px), rgb(255 255 255/.55) 0 calc(56% + .5px), transparent 0),
    linear-gradient(100deg, rgb(79 178 255/.22) 56%, rgb(139 63 232/.30) 0), rgb(20 28 51/.80);
  box-shadow: inset 0 1px 0 rgb(255 255 255/.22),
    -3px -2px 0 -1px rgb(94 225 255/.6), 3px 2px 0 -1px rgb(236 90 168/.55), 0 0 18px rgb(99 120 255/.32); }
.rail-tile[aria-selected="true"]::before { content: ""; position: absolute; inset: -6px; border-radius: 20px;
  border: 1px solid rgb(192 132 252/.30); transform: translate(2px, 2px); pointer-events: none; }
.rail-tile[aria-selected="true"] svg { filter: drop-shadow(-1px 0 0 rgb(94 225 255/.85)) drop-shadow(1px 0 0 rgb(236 90 168/.85)); }
.rail-tile:focus-visible { outline: 2px solid var(--cyan); outline-offset: 9px; }
```
No transition on the tile. Outer box-shadows read as offset colour fringes (copies), never through the glass.

## (c) Window edges and background
Calm shell: static 1 px prism hairline at .35 (magenta->violet->blue->cyan, conic + mask-composite border). Two inset
echoes of the shell at 6 px (r 14, .07) and 12 px (r 8, .035), hero side only. Two ghost edges right of the glass column
at +8 px (.12) and +16 px (.06). Faint interference in uncovered corners: two repeating-radial-gradient sets (period 7 and
7.6 px, centres 40 px apart) at <= .04.

## (d) Hero stage (behind/in front of her, never over her face, never tinting her)
Timeline echoes: each thread drawn twice more at depth scale 1.035 / 0.965, alpha .22 / .12, hue +12° / -12°.
Portal rim: an ellipse behind her shoulders, tilt 14-18°, 1.5 px core + 24 px falloff, back layer only.
Interference inside the rim: centres 48 px apart, 9 px period, violet <= .04, static.
While speaking: 3 delayed trails behind the threads (-80/-160/-240 ms; alpha .3/.18/.08); one thread may branch.
Face ellipse per scene: multiply every effect's alpha by smoothstep(r, r+40px, dist).

## (e) Transitions (reduced motion: 150 ms fade)
Tab content, 360 ms (transform/opacity): old content fades out with translateX(-10px) over 140 ms; an overlay with the
two seams sweeps -30% -> 130% over 260 ms (cubic-bezier(.2,.7,.2,1)); new content fades in from translateX(12px) over
220 ms starting at 100 ms. (The rail tabs themselves stay static.)
Hero swap, 420 ms: 4 bands at the seam angle slide in from alternate sides 18-36 px, scale 1.02 -> 1, 30 ms stagger;
a 3 px RGB split decays to 0; seams flash once. Keep >= 1 s between flashes.

## (f) Logo orbits (optional, owner is happy with the logo: don't change without asking)
Borromean crossings, one static echo per ring, one ring as a Möbius ribbon.

## Cost and fallback
Static gradients/masks/box-shadows: ~free. Every backdrop-filter is a full pass and reruns every frame over the animating
canvas: no blur per slice. Animated feTurbulence/feDisplacementMap only during transitions. Software rendering:
failIfMajorPerformanceCaveat / SwiftShader / Basic Render -> art + figure only, pre-blurred lens, opacity-only transitions;
CSS slices and echoes stay.

## Don't
No cracks, shards, Voronoi, random angles, triangles or chamfers. No RGB split on body text, nothing over her face or
tinting her. No animation on the rail/tabs, no looping glitch, max one flash per transition. No second seam angle, no new
WebGL context, no backdrop-filter per slice.
