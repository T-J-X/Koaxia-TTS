# Hero and UI integration: research report

> Research notes from the design rounds (2026-12-15). The final rules are in `docs/REDESIGN.md`; where this file
> and that one differ, `REDESIGN.md` wins (the owner overrode several points: orbits only in the logo, no pink
> buttons, no chamfers, no motion on the rail tabs). The prototypes these notes mention were not committed.

[u] = from knowledge of the games or one secondary source, not checked on a screenshot this session.
CSS px figures assume the 1224x700 window (1 art px is about 0.65 CSS px at 1920x1080 art).

## Techniques, ranked by impact against cost

1. Scrim UNDER her, never over her. Darken only the plate, before she is drawn. Use the scene's shadow colour
   (e.g. #0B0714), not black; peak alpha 0.82 at x=0, falling to 0 about 40 CSS px before her leftmost silhouette at
   face height. Eased stops (Larsen) at 0/7.9/15.3/22.2/28.7/34.8/40.6/46.2/51.7/57.2/62.8/68.7/75.2/82.6/91.2/100% of
   the scrim width: alpha 1,.945,.883,.815,.743,.667,.589,.509,.429,.348,.269,.193,.121,.059,.015,0 times 0.82.
2. Face safe zone: at least 150 CSS px clear round the face centre (`focus` in the scene JSON): no panel, no scrim
   above 10%, no thread head. On narrow windows crop the plate's left, never her. A per-scene safe box from the mask,
   exposed as --hero-safe-left; panels max-width up to it minus 24 px.
3. Atmospheric depth on the plate only: blur sigma 1-1.5 art px, contrast -6..10%, saturation about -10%, mix 5-8%
   toward a fog colour (mean of the plate's top third). She stays native and sharp.
4. Light wrap from the plate: edge = mask*(1-softMask(sigma 6-10)); wrap = blurPlate(sigma 16-24)*edge*0.35-0.5,
   screen-added, only where blurred plate luminance > 0.25; reaches the outer 3-6 art px only.
5. Directional rim light from the mask: rim = mask(uv)*(1-mask(uv+L*w)), w 2-3 art px, L toward the painted key
   light; colour from the blurred plate at uv+L*24px; opacity 0.25-0.4 (+0.1 while speaking). Only light-facing
   edges (a full outline looks like a sticker).
6. Threads in 3D: back half brightness x0.4, width x0.7, glow x0.5, 20% toward fog. Width w0*(0.75+0.25*sin theta).
   Soft-mask occlusion with 1.5-2 px feather; back-to-front handover over 6-10% of the path at the ellipse ends.
   A faint shadow on her under front segments (multiply 0.15-0.25, offset 2-4 px away from the light). Static glint
   pow(1-abs(dot(T,L)),24)*0.6. Dash: sharp 1 px head, exponential tail tau 0.12-0.2 of the run, tail x(1+0.6*speed).
7. Thread heads light the scene (max 6 front heads): colour x0.06-0.10, radius 40-70 art px; on her only through
   the edge term (no-tint rule).
8. Voice reaction: level dB clamp((20*log10(rms)+50)/40,0,1); one-pole envelope attack 30-50 ms, release 220-320 ms.
   Envelope -> threads brightness +25-35%, width +8-12%, glow +50%, neon edge +10-15%. Tremble max 0.75 CSS px of
   10-14 Hz noise x envelope, front threads only. Phase speed integrated, capped x2. After speech: hold 300-500 ms,
   decay 600-900 ms, then stop the loop.
9. Mouse parallax (optional, off under reduced motion): plate 2-3 CSS px, her and threads 4-5, near dust 6-8, UI 0.
   Critically damped spring tau 120-180 ms; back to 0 over 250 ms on pointer leave; stop the loop below 0.05 px/frame;
   oversize layers by the max shift. Today's DEPTH near: 20 (about 13 CSS px) is too high.
10. Glass panels: blur sigma 16-24 CSS px, saturation 120-140%, dark tint 45-60%; 1 px inner top line
    rgba(255,255,255,.14), 1 px outer line rgba(0,0,0,.35); optional 2% noise. Blur in WebGL from the stage's mips
    (dual filter at 1/4 res) only on frames the stage changes; CSS backdrop-filter re-blurs every canvas frame (one
    anecdote: +15-17% GPU for a 5 px bar over an animated canvas). Refraction, if any: 2-4 px within 8-12 px of edges.
11. Text contrast: 4.5:1 under 24 px (18.7 px bold), 3:1 larger and for control outlines; measure the worst pixel
    behind each glyph incl. a #F2FCFF thread head at full voice. Fix with panel tint or a halo
    (0 0 1px, 0 1px 3px rgba(0,0,0,.6)); clip thread glow at the scrim's end.
12. Scene change: no 50/50 crossfade between two Kafkas (ghost face). Dip through the plate: old figure out 120-160 ms,
    plates crossfade 200-250 ms, new figure in 260-340 ms along sdf(mask)+noise*0.15 with a 2-3 px cyan edge band at
    0.5-0.7; total 420-520 ms, cubic-bezier(0.2,0,0,1), interruptible. Threads retract 150 ms, redraw along their
    paths 400-600 ms once the figure is 60% in. Reduced motion: plain 150-200 ms crossfade.
13. Glitch accent only at the change: 80-160 ms, 2-4 slices offset 4-12 px, RGB split 1-2 px, kept to the dissolve
    band or her mask; at least 1 s between bursts.
14. Vignette and neon colour match: radial vignette on the focus, clear inside 45% radius, 18-25% at the corners in
    the shadow colour. The neon edge takes the scene's rim colours (the side nearest her in her rim colour); inner
    spill 24-40 px at 8-12%.
15. Breathing: low impact, risky. Uniform 1.003 scale reads as a zoom pulse and breaks "still at rest". If used at
    all, only while speaking, as a torso-only warp of at most 1-1.5 art px, period 3.2-4.5 s. Keep DRIFT zoom to 1.5%
    or less and only while speaking.

## References
- HoYoPlay backgrounds: https://github.com/orilights/hoyoplay-background ; notes https://github.com/deruta74/MacGacha/pull/94
- Collapse Launcher parallax: https://github.com/CollapseLauncher/Collapse/blob/main/CollapseLauncher/XAMLs/Theme/CustomControls/LayeredBackgroundImage.Event.ParallaxGrid.cs
- Steam library hero: https://partner.steamgames.com/doc/store/assets/libraryassets
- Apple HIG Materials: https://developer.apple.com/design/human-interface-guidelines/materials
- Apple HIG Images (layered): https://developer.apple.com/design/human-interface-guidelines/images
- Nuke LightWrap: https://learn.foundry.com/nuke/14.1/content/reference_guide/draw_nodes/lightwrap.html
- Godot rim light: https://godotshaders.com/shader/2d-rim-light/ , https://godotshaders.com/shader/3d-sprite-edge-lighting/
- ARM dual filter (SIGGRAPH 2015): https://community.arm.com/cfs-file/__key/communityserver-blogs-components-weblogfiles/00-00-00-20-66/siggraph2015_2D00_mmg_2D00_marius_2D00_notes.pdf
- Larsen easing gradients: https://larsenwork.com/easing-gradients
- WCAG 1.4.3 and G18: https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html , https://www.w3.org/WAI/WCAG21/Techniques/general/G18
- WebKit motion: https://webkit.org/blog/7551/responsive-design-for-motion/
- Riot Hextech client: https://technology.riotgames.com/node/57

## Don't
- Tint, grade or bloom her; effects only on her outer 2-6 px, as light.
- Scrim over her, or a neutral grey/black scrim.
- A full even outline round her; a hard binary mask cut on the threads.
- Pulse her or the stage with the voice; uniform-scale breathing.
- 50/50 double exposure on scene change; sliding the plate; looping or idle glitch; glitch on text.
- CSS backdrop-filter over the canvas while it animates; animating blur radius.
- Bright thread heads behind body text; panels or thread heads over her face.
- Parallax above about 8 CSS px, or under reduced motion.
- Any frame at rest; particles and drift only while speaking.
- Max speed/brightness on every syllable: use the envelope and hold.
