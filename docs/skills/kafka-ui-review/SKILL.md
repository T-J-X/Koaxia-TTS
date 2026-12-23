---
name: kafka-ui-review
description: Visual, design and accessibility review of the Koaxia TTS app UI (app/ui) from screenshots, against the design the owner approved. Use after any UI change, before a PR leaves draft, or when asked to check how the app looks.
---

# UI review for the Koaxia TTS app

The design is `docs/REDESIGN.md` (direction "Stage"); its section 1 is the owner's own decisions. It replaced the WPF
app's look: the KIT and HERO blocks of `install/helper-ui.ps1` are no longer what the app should look like.

## 1. Take the shots

```
node tools/shot_app.js --state all --tab all --out <scratch>/shots
```

Each picture is `<state>-<tab>.png`, the window at 1224x700. The tool fails on any console error, failed request, missing
file or broken behaviour: fix those first. Take them again with `--scale 1.25` and `--scale 1.5` (Windows display scaling)
when you touched sizes or hairlines. Look at every shot yourself (open the PNGs); never review from code alone. The WPF
installer screens are rendered by the `ui screens` workflow: `python tools/ui_shots.py`.

## 2. Compare with the approved design

Put each shot beside its twin in `docs/design/shots/`. Flag anything that is clipped, cut short with "...", wrapped by
accident, unevenly spaced, or lying over Kafka's face. A shot that differs because the owner decided something later is
right: the dated decisions win (`docs/PHASE2_DECISIONS.md`, then section 1 of the spec).

## 3. The owner's rules (each one came from a complaint)

- What you click is a pill; what holds content is a rounded rectangle. No chamfers.
- Icon-only buttons are bare icons that glow on hover. No circle round an icon.
- No accent stripe on the side or top of a card, row or callout. The selected item is a clear glass tile with an even rim,
  and a word such as "Active".
- No pink buttons. Magenta is Kafka's voice level and the logo's K, nothing else.
- Buttons read as glass: a sheen, a rim, a light catch along the bottom, refraction where something bright is behind.
- Orbits belong to the logo only. Nothing circles Kafka's portrait.
- Kafka is never dimmed, tinted or covered; the scrim lies under her.
- The rail does not animate. At rest only the logo, the BY TJX burst and the stage move.
- The bottom line is one quiet line of text.
- Sentence case. No letter-spaced capitals except the logo's "TTS". Nothing under 12 px outside the logo.
- No old art (the desk scene, the first download picture), and never mature art in the repo or the kit.
- Every state renders sensibly: ready, loading, piper, offline, empty lists, long names, long errors, no GPU counters.

## 4. Check accessibility

- Contrast, measured on the picture: `node tools/ui_contrast.js` (add `--voice 0.9` and `--update`). No line under its limit.
- Every control has a name, a role and a visible focus ring; tab order follows reading order; the rail's tabs answer the
  arrow keys; Esc closes what opened, and the focus goes back to what opened it.
- Status changes are announced politely (`aria-live`), once, and never told by colour alone.
- `prefers-reduced-motion` stops everything that moves; `forced-colors` keeps every control and state visible.
- Hit targets are at least 24x24 px.

## 5. Check the weight (owner: lightweight)

- No framework or bundler; one WebGL context; nothing animates or polls while the window is hidden.
- A `backdrop-filter` re-runs whenever what is behind it changes, and the stage changes every frame: keep them to the few
  glass buttons and the open tab. Never one inside another (the inner one sees nothing).

Write findings as: shot name, what is wrong, why it matters, the fix. Fix them, take the shots again and look
again before the PR leaves draft. Use the platform's design-critique and accessibility-review skills too when
they are available (see `SKILLS.md`).
