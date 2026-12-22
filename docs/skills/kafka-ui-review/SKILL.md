---
name: kafka-ui-review
description: Visual, design and accessibility review of the Koaxia TTS app UI (app/ui) from screenshots, against the redesign it is built to. Use after any UI change, before a PR leaves draft, or when asked to check how the app looks.
---

# UI review for the Koaxia TTS app

## 1. Take the shots

```
node tools/shot_app.js --state all --tab all --scale 2 --out <scratch>/shots
```

Each picture is `<state>-<tab>.png` at 1224x700 (the window), plus the tray menu, the window's corners and a few
scenes in use. The tool fails on any console error, failed request or missing file: fix those first. Look at every
shot yourself (open the PNGs); do not review from code alone. For motion, `ready-voice-speaking.png` is the window while
she speaks. The tool has no reduced-motion shot: load the page with Playwright's `reducedMotion: 'reduce'` for that.

## 2. Compare with the redesign

The look is the owner's "Stage" redesign: `docs/REDESIGN.md`, with a render of each state in `docs/design/shots/`.
Put each new shot beside its render (`window-ready-voice.webp`, `tray.webp` and so on). Flag anything that moved,
vanished, changed colour or reads as another app. A difference stands only when a newer dated decision in
`docs/PHASE2_DECISIONS.md` asks for it.

What a control does still follows the WPF window the app was ported from (`install/helper-ui.ps1`).

## 3. Check the design

Go through "Owner corrections that stand" in section 1 of `docs/REDESIGN.md` one by one, then section 3 (colours,
type, sizes). The ones that break most often:

- What you click is a pill, containers are rounded rectangles, icon-only buttons are bare icons. No chamfers.
- No pink buttons, no coloured stripe down a card, nothing animated in the rail, orbits on the logo only.
- Nothing covers Kafka's face, and she is never tinted.
- Sora for headings, Geist for text, Geist Mono for numbers and paths; sentence case; nothing under 12 px.
- One primary action per screen. Health fits the window without scrolling.
- State colours always come with words: blue-violet ready, amber loading or Piper, red offline, grey checking.
- Every state renders sensibly: ready, loading, piper, offline, empty lists, long names, long errors, a 1.0 voice
  level.
- Words: Koaxia TTS, TTS server, Qwen3-TTS 1.7B and 0.6B. Labels are not renamed unless the owner asks.

## 4. Check accessibility

- Contrast: 4.5:1 for text under 24 px and 3:1 for UI outlines, against the brightest art behind them.
- Every control has a name (visible label or `aria-label`), a role and a visible focus ring; tab order follows
  reading order; tabs use `role="tablist"`/`tab`/`tabpanel` with arrow keys.
- Status changes are announced politely (`aria-live`), not by colour alone.
- `prefers-reduced-motion` stops the hero, the threads and the logo; `forced-colors` keeps controls usable.
- Hit targets at least 24x24 px.

## 5. Check the weight (owner: lightweight)

- No framework or bundler; one WebGL context; nothing animates or polls while hidden.
- In the shot run, note the page's JS heap and any long tasks if the tool reports them.

Write findings as: shot name, what is wrong, why it matters, the fix. Fix them, take the shots again and look
again before the PR leaves draft. Use the platform's design-critique and accessibility-review skills too when
they are available (see `SKILLS.md`).
