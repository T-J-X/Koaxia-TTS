---
name: kafka-ui-review
description: Visual, design and accessibility review of the True Kafka TTS app UI (app/ui) from screenshots, against the WPF app it replaces. Use after any UI change, before a PR leaves draft, or when asked to check how the app looks.
---

# UI review for the True Kafka TTS app

## 1. Take the shots

```
node tools/shot_app.js --state all --tab all --scale 2 --out <scratch>/shots
```

Each picture is `<state>-<tab>.png` at 1224x700 (the window). The tool fails on any console error, failed
request or missing file: fix those first. Look at every shot yourself (open the PNGs); do not review from code
alone. For motion, also run one shot with reduced motion and one with a voice level set (see the tool's
options and `dev/mock.js`).

## 2. Compare with the app it replaces

The WPF screens are rendered by the `ui screens` workflow (`.github/workflows/ui.yml`, artifact `ui-shots`).
Fetch the latest successful run's artifact:

```
gh api "repos/T-J-X/True-Kafka-TTS/actions/artifacts?name=ui-shots&per_page=1" --jq '.artifacts[0].archive_download_url'
gh api <that url> > ui-shots.zip
```

Put each new shot beside its WPF twin. The owner wants "an improved version of how it does now": same layout,
same art and colours, same words, but crisper glass, smoother motion and modern controls. Flag anything that
moved, vanished, got renamed, or reads as a different app.

## 3. Check the design

- The 676 px frosted column on the left blurs a live copy of the stage; text on it is readable at every state.
- Kafka is on the right, uncovered; the art fills and is right-aligned.
- Spacing on the kit's grid (cards 18,14 padding, 12 between); one primary action per card; type scale from
  `kit.css` (Exo 2 for display, JetBrains Mono for text).
- State colours with words: blue-violet ready, amber Piper or resting, red offline, grey checking.
- Every state renders sensibly: ready, loading, piper, offline, empty lists, long names, long errors, a
  1.0 voice level.
- Words match the WPF app unless `docs/PHASE2_DECISIONS.md` says otherwise ("Voice Studio" is not shown).

## 4. Check accessibility

- Contrast: body text 4.5:1 and large text 3:1 against the glass behind it at its darkest and lightest.
- Every control has a name (visible label or `aria-label`), a role and a visible focus ring; tab order follows
  reading order; tabs use `role="tablist"`/`tab`/`tabpanel` with arrow keys.
- Status changes are announced politely (`aria-live`), not by colour alone.
- `prefers-reduced-motion` stops the hero, the threads and the equaliser; `forced-colors` keeps controls usable.
- Hit targets at least 24x24 px.

## 5. Check the weight (owner: lightweight)

- No framework or bundler; one WebGL context; nothing animates or polls while hidden.
- In the shot run, note the page's JS heap and any long tasks if the tool reports them.

Write findings as: shot name, what is wrong, why it matters, the fix. Fix them, take the shots again and look
again before the PR leaves draft. Use the platform's design-critique and accessibility-review skills too when
they are available (see `SKILLS.md`).
