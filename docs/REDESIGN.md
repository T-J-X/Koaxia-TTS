# Koaxia TTS: the redesign hand-off

The final design for the full UI redesign the owner asked for on 2026-12-15 ("design first, then build; everything
is open"). The owner chose direction A, "Stage", out of three clickable directions, then refined it over about
25 review rounds. This file is what the build sessions follow. The owner's dated decisions in
`docs/PHASE2_DECISIONS.md` still win over it. The Manager records the design decisions there; this file
lists them in section 1 for the builders.

- **The clickable mock-up** shows every state: the window in ready, loading, offline and speaking, all four
  tabs, Settings, the update flow, the tray, the installer and download screens, and the logo sheet. Its link
  is in the PR that added this file, not in the repo.
- **Renders** of each state are in `docs/design/shots/`: the `window-*` ones are the real app
  (`tools/shot_app.js` at 1224 x 700), the rest the approved mock-up.
- **Brand files** (logo, marks, symbols, Kafka's recoloured portrait frame) are in `docs/design/brand/`.
- **Reference CSS and JS**, copied from the final mock-up, are in `docs/design/recipes/`:
  - `stage.css`: edge light, glass, Liquid Glass buttons, holo badge, liquid fill, step markers.
  - `lens.js`: the button lens.
- **Research notes** behind the choices are in `docs/design/research/`.

## 1. What the owner decided in the design rounds (2026-12-15)

**Direction**
- **Stage.** A cyberpunk night stage edged in neon, with Kafka on it. The floating pieces are liquid glass
  fragments: the rail, the composer dock, the status chip, the update toast and the tray. The owner asked for
  more effort, modern fonts, Kafka's colours first, and more blue and purple cyberpunk.

**Brand**
- **Koaxia TTS** is the owner's own coinage. A quick web and GitHub check found no other use; a trademark
  search is still open (section 15). It replaces "True Kafka TTS" in everything a user sees.
- The voice keeps its name ("Spoken Players Kafka") and Kafka stays the default hero.

**Logo**
- Modelled on the owner's reference login logo: a glass orb with quantum orbits, and a K built from the TJX
  artwork in TJX's colours.
- The K is bigger than the orb and breaks out of it, with a quantum animation. "Not stupid": it sits inside its
  pill with even padding.
- Then "OAXIA" in white spaced capitals, and "TTS" small and plain, not in the TJX lettering and not holographic.
- The version is a small holographic badge, like the owner's earlier Rust build.

**Kept from today**
- The "BY TJX" glitch burst, unchanged.

**Glass**
- "Liquid fractured glass" means quantum loops and fragmented dimensions: offset copies and parallel slices.
  It does not mean smashed glass: no cracks, no shards.
- Buttons are Liquid Glass with real refraction. After the last round the owner said "those buttons look
  perfect".

**Owner corrections that stand**
- No chamfers or clipped corners anywhere.
- Shapes: anything you click is a pill (buttons, segmented options, chips, tags, single-line fields); containers
  (window, panels, cards, rows) are rounded rectangles. Icon-only buttons are bare icons with no circle: hover and
  focus light the icon with a soft glow (owner: circles round icons look wrong). The rail's open tab is a rounded
  Liquid Glass tile across the rail; hovering a rail item only lights its icon and word.
- Glass must read as glass over the dark column too: a curved top sheen, top-left and bottom-right bevels, a light
  catch along the bottom edge, a rim that splits like a prism, and real refraction where something bright is behind.
- No pink buttons. The active and hover states are glass, not pink.
- No accent stripes. A coloured bar down the left (or along the top) of a card, row or callout reads as stock
  generated UI. Selected items are glass with an even rim all round, and a label such as "Active" carries the
  state.
- The rail tabs do not animate.
- Orbits belong to the logo only.
- Kafka is never restyled, tinted or circled by an orbit. Her portrait keeps her own frame, recoloured
  magenta to violet to blue.

**Edges**
- Gradients to the edges instead of the blue outline.
- A better menu, with a high-end icon set.

**Heroes**
- The real fitted heroes and threads, never placeholder skylines.
- No old art: the desk scene and the old download picture are dropped.
- The download screen uses the balcony, brought well into shot.

**Settings**
- A small Settings panel with a mature (18+) hero art option. The owner supplies the mature images at the
  same sizes as the standard ones.

**Progress and version**
- Download progress fills like water.
- The version badge is holographic and animated: its foil drifts slowly in colour.

**No moving shine** (their note of 2026-12-15, repeated in the decisions of 2026-12-23)
- No light sweeps over a page, a button, the badge or a bar, in the app, the tray, the installer, the downloader or the
  Setup Guide. Still highlights on the glass stay. `install/tests/test_ui_design.py` checks it.

## 2. Scope

These change:
- the app window (frame, rail, top bar, footer, all four tabs, Settings, the voice picker);
- the update pill and card;
- the tray flyout;
- the installer and download screens, and the Setup Guide page (`install/tutorial.html`);
- the logo and icons;
- the name.

These do not change: the server API, `guard.py`, the SAPI voice, the lexicon, model handling, and every rule in
`AGENTS.md`. The window stays 1224 x 700, with the 1200 x 676 shell inside its 12 px clear margin (the renders
show the window scaled by about 0.936), and there is no framework or bundler. It keeps one WebGL context, and nothing
moves while it is hidden. The redesign builds on Alpha 0.13.2: the tray says "TTS server", and the tab headers
from 0.13.2 stay.

## 3. Tokens

### Colour

On `:root` in `kit.css`. Each ratio is measured on the base `#080A1A`, then on the sheet `#0D1028`.

| Token | Value | Use | Ratio |
| :-- | :-- | :-- | :-- |
| `--bg` | `#080A1A` | window base | |
| `--sheet` | `#0D1028` | Health and Models sheet | |
| `--text` | `#EEF0FF` | body text | 17.4 / 16.5 |
| `--muted` | `#ADB3D9` | secondary text, text near edges | 9.6 / 9.1 |
| `--faint` | `#8C93C2` | meta only | 6.6 / 6.3 |
| `--mag` | `#F0509F` | Kafka: her voice level and the logo's K; never a button | 5.9 / 5.7 |
| `--blue` | `#4FB2FF` | information, state, focus rings | 8.6 / 8.2 |
| `--blue2` | `#3D7BFF` | data fills (meters) | 5.1 (UI 3:1) |
| `--purple` | `#8B5CF6` | ambient light only; never text | 4.6 |
| `--purple-t` | `#A98BFF` | tags | 7.3 / 7.0 |
| `--amber` | `#FFB84D` | loading, Piper | 11.4 / 10.9 |
| `--red` | `#FF5C77` | offline, auto-wake | 6.6 / 6.3 |
| action glass | `rgb(140 86 246 / .46)` to `rgb(82 112 250 / .46)` | primary buttons, tinted Liquid Glass | white on it: 5.1 to 7.8 measured |
| holo badge | foil gradient, text `#140A26` | version only | 7.1 minimum (the `#A98BFF` stop) |

Roles: violet-to-blue Liquid Glass is action, blue is information, purple is air, and magenta is Kafka.

Text on glass sits on a dark tint, so faint text stays above 4.5:1 against the brightest neon behind it. The
input well is `#05060F` at 55%; the rail and the update card are at 50 to 80%.

### Type

The fonts ship as local woff2 files in `install/assets/fonts/` (listed in `app/shell/ui-assets.txt`), with their OFL
texts. All three are subset to Latin, about 140 KB in all. The WPF installer cannot use woff2: D5 adds TTF copies.

- **Sora 600** for display: tab headings at 34 px and -0.02 em, card and dialog titles at 16 to 18 px.
- **Geist 400, 500 and 600** for the UI: body 15 px, controls 14 px, details 13 px, rail labels and meta 12 px.
  Buttons are semibold and sentence case.
- **Geist Mono** at 12.5 to 13 px for numbers, paths and the version only.

Nothing goes under 12 px, except inside the logo lockup. Use sentence case, and no letter-spaced capitals except
the logo's "TTS".

### Spacing and size

- The grid is 4 px. Spacing steps are 4, 8, 12, 16, 24 and 32.
- Heights:
  - 32 px: chips and pills;
  - 36 px: rows and quiet buttons;
  - 44 px: fields and primary buttons;
  - 50 px: Speak, in a 66 px dock;
  - 56 px: Install.
- Rail: a rounded panel (radius 24, not a capsule) 78 px wide, 12 px from the edge, with 64 x 56 items; the
  open tab is a glass tile with 13 px corners.
- Content column: 520 px on Voice and WoW, 600 px on the Health and Models sheet.
- Top area: 60 px. Footer: one 12 px line.
- One primary action per screen. CPU, GPU and VRAM appear once: in the footer, or as the meters on Models.
- Health fits 1224 x 700 with no scroll.

### Icons

Phosphor (MIT). Navigation uses the duotone style at 26 px in the rail. Inline actions use the regular style at
16 to 20 px. Ship a local SVG sprite with only the icons in use; no icon font and no CDN.

## 4. Window and frame

See `window-ready-voice.webp` and `stage.css` (`.edge`).

- The window is already transparent, with no decorations and no shadow (`tauri.conf.json`).
  - Content: one layer with today's 20 px radius (`tools/app_window_check.ps1` checks the cut on Windows), no stroke
    and no inner panel, inside today's 12 px clear margin.
- **Neon edge light.** It is static and never animated.
  - Inset glows with a 120 to 160 px falloff: magenta on the left, blue on the right, purple along the bottom.
  - Four corner pools hold the richest light.
  - A dark inner vignette, and a 1 px top highlight fading from magenta to blue.
  - This replaces the blue outline the owner disliked.
  - Text near the edges uses `--muted`. It measured 5.1 to 6.9:1 over the brightest backdrop pixels.
- **The clear margin still takes clicks.** If that is a problem on the owner's PC, the fallback is Windows 11
  DWM rounded corners and shadow:
  - `DWMWA_WINDOW_CORNER_PREFERENCE` set to round;
  - `DWMWA_BORDER_COLOR` set to `DWMWA_COLOR_NONE`;
  - the same inner edge light.
  The build session measures both and picks.
- **Top bar.** From left to right:
  - The logo pill, 50 px high (section 11).
  - The status chip: a state dot, the host's sentence (what it is bright, what follows its first dot muted), and a small
    bare Refresh at its end (F5). Offline it also shows a small "Start server" pill, the rail's Start by another door. Its
    buttons lie outside the live region, so the sentence is announced once.
  - The drag area.
  - The one update control (section 9).
  - The minimise and close glyphs.
- **Rail.** A glass capsule:
  - At the top: Kafka's portrait in her own recoloured frame, with her name and two locked slots for voices
    to come. Portrait and name are one button, which opens the voice picker.
  - Then Voice, WoW, Health and Models.
  - At the foot: Guide, Restart and Settings.
  - Hover and keyboard focus show a glass tooltip to the right of the rail, level with the item: the name, what it does
    and the shortcut. Focus also shows a blue ring.
  - **The active item** is a clear, cool glass tile:
    - a specular highlight;
    - a prismatic rim: white at the top, a hint of pink on the left, electric blue on the right;
    - a blue and violet underglow;
    - a white icon with a magenta and a blue echo.
  - Hover draws no shape: the icon and its word light up with a soft glow.
  - Every state switches instantly. The rail has no transitions at all.
- **Footer.** One quiet line on one baseline, aligned with the middle of the "BY TJX" mark (owner: the old
  row of stacked chips looked messy):
  - a small state dot (blue while a WoW that runs has the voice loaded, a hollow ring while it waits), then the WoW
    status ("WoW: voice loaded · Last: Kafka (21:47)", by the player's own clock);
  - a 1 px hairline, then "CPU 14%", "GPU 38%" and "VRAM 5.1 / 8.0 GB" as plain mono text with no boxes (left out on
    Models, which shows them as meters). The model is in the status chip, and in this group's hint;
  - it starts at the content column (left 118 px), sits 26 px from the bottom, and keeps at least 18 px clear of
    the content above it;
  - the "BY TJX" signature at the bottom right, 100 px wide. It links to the GitHub repo, which replaces the old
    repo chip.
  - Nothing else goes in the footer. The line counts and the key hints live in the Voice tab (section 7).

## 5. Liquid Glass

### Buttons

Covers Speak, primary, secondary and the update pill in its Restart state. Code: `stage.css` and `lens.js`.
Close-up render: `buttons.webp`.

- **Real refraction.** `backdrop-filter: var(--lens) blur(2.2px) saturate(1.8) brightness(1.04)`.
  - `lens.js` draws a capsule edge map for each button size on a canvas and feeds it into `feImage`, then
    `feDisplacementMap`.
  - The filter works in user-space pixels with `color-interpolation-filters="sRGB"`.
  - It makes two passes for a hint of dispersion: scale -44 for red, -52 for green and blue.
  - The maps are rebuilt on resize only.
- **Primary** is tinted violet to blue (`--ta: .46`). **Secondary** is clear (`--ta: 0`).
- **Rim.** Both have a thin two-tone specular rim (a conic gradient through `mask-composite`). A soft highlight
  follows the pointer. There is no gloss bar and there are no seams.
- **Press.** Buttons scale to 96% and spring back over 0.6 s with the `linear()` spring in `stage.css`.
  - Hover brightens them by 8% and lights the rim.
  - Focus is a 2 px blue outline at 3 px offset.
- **Contrast floor.** White text keeps 4.5:1 or more over the brightest backdrop pixel behind it (98th
  percentile, text hidden). Measured: 4.7 to 7.8.
  - The dark base (`--tb`) is .30 by default, .42 on the title-bar pill and .44 on clear secondaries.
  - A tight text halo backs it up. Keep those floors.
- **No nesting.** A button must not sit inside another `backdrop-filter` element: a backdrop inside a
  backdrop sees nothing. So the composer dock is tinted (`rgba(12,13,34,.6)`), not blurred, and Speak
  refracts the stage itself.

### Panels

Covers the rail, the update card, popovers, the tray and the installer card.

- **Tinted glass.** A dark tint, a 150-degree white sheen, `backdrop-filter: blur(12px) saturate(1.6)` and a
  1.2 px prismatic rim (`.glass` in `stage.css`).
- **Fragmented dimensions.** Larger panels add static details:
  - the backdrop split into 2 or 3 slices at one seam angle (100 degrees), each faintly hue-shifted, with 1 px
    white seams;
  - 1 or 2 echo outlines of the panel: violet at 4 px and blue at 9 px.
- No cracks, shards, random angles, triangles or second seam angle (`docs/design/research/quantum.md`).

### Budget

- Backdrop passes only on small surfaces: the buttons on screen, the active rail tile and an open popover. The rail
  body, chips and the update card are tinted glass without a backdrop.
- A lens map is built once per button size and kept.

### Fallback

- Software rendering (WARP, SwiftShader or llvmpipe, which `stage.js` already detects), Windows 10, or a WebView2
  without GPU compositing sets `html.fg-lite`.
- Under `fg-lite` there are no lenses and no blur; panels are tinted glass at 86%. The mock-up's
  "Glass: Solid fallback" switch shows it (`window-solid-fallback.webp`).

## 6. Hero stage

`app/ui/js/hero/` stays the one WebGL stage. Research: `docs/design/research/hero.md`.

### Scenes per tab

All are full-bleed, cover and centred:

| Where | Scene | App scene id (`app/ui/heroes/<id>.json`) |
| :-- | :-- | :-- |
| Voice, in turns | the penthouse at night (`kafka_hero_penthouse`), 2026-12-23 | `studio_penthouse` |
| | the studio microphone (`kafka_hero_lace_mic`) | `studio` |
| WoW | the gaming chair (`kafka_hero_lace_finger`) | `studio_wow` |
| Health | the clinic (`kafka_hero_lace_exam`) | `studio_health` |
| Models | the runway (`kafka_hero_lace_runway`) | `studio_models` |
| Installer setup and installing | the walk (`kafka_hero_lace_walk`) | `install` |
| Download | the balcony (`kafka_hero_lace_balcony`), anchored right so she sits fully in frame beside the card | `install_alt1` (replaces `download`, the desk) |

Moving the download screen from the desk to the balcony also changes `download.json`, the HERO block's
`$HeroSpec` and `get-kafka.ps1`'s fetch list (`install/tests/test_ui_design.py`); that is D5's.

The desk scene and `kafka_download_hero.jpg` are not used.

**The Voice tab's two scenes take turns** (owner, 2026-12-23), calmly (`js/hero/turns.js`):
- A turn comes only as the tab opens, when the picture changes anyway, or as the window's page is made again. Nothing
  changes by itself while someone is looking.
- It comes at most once in 30 minutes, so going round the tabs shows the same scene again, and never while she speaks.
- Which scene is up, and since when, is kept on the PC (`koaxia-scene` in the page's storage). The first one is the
  penthouse. Only the art of the scene that is shown is loaded.
- In the penthouse (`window-voice-penthouse.webp`) she stands with her back to us in a black evening dress, her coat
  slipped to her elbows. A small ring goes round the wrist of the hanging arm, one across her back, and one round
  her hips, under that arm.

### Layers, back to front

1. **The plate.** A 1 px blur, contrast and saturation 8 to 10% down, a 6% fog and faint scanlines. Depth goes
   on the plate only. The blur is baked once per scene.
2. **The scrim**, under her and never over her: the stage draws it (`BACK_FS`), so nothing dark lies on her leg or arm.
   - It is rgb(10,8,22) at 90% over the text column.
   - It eases off over 16 Larsen stops to zero, 40 px before her silhouette at face height (`SCENE_LIGHT` in
     `js/hero/look.js` has each scene's numbers, its key light and its shift).
   - Without WebGL2 the still picture has the same order: the art, a scrim in CSS, and her cut-out over it.
3. **The far parts of the threads.**
4. **Her cut-out.**
5. **The near parts of the threads.**
6. **The rim light.**
   - It is the plate, blurred and brightened.
   - It is masked to her light-facing outer 3 px: her mask minus itself shifted toward the key light.
   - It is screen-blended at 34%.

Her interior is never graded, tinted or filtered.

### Threads

- They come from the app's fitted layouts (`app/ui/heroes/*.json`), split by each thread's `front` ranges,
  including the runway helix.
- The colour runs along the picture: magenta, lilac, electric blue. Amber and red states have their own three inks; when
  offline the threads stay at 25%.
- Far parts: 70% width, about 45% brightness, half the glow. Near parts are brighter, with a strong soft glow. Two faint
  echo outlines per thread, at 103.5% and 96.5% of its size.
- Each light is a crisp white head with a tail that fades in three steps.

### Face safe zone

- No panel, no scrim above 10% and no UI within about 150 px of her face (each scene's `focus`).
- The update card opens in the text column for this reason.

### Health and Models

- A solid `#0D1028` sheet slides over the left 62% with a 56 px feather and dimension slices along its edge.
- The stage moves 90 px right, and the scene behind her dims by 30% (40% when offline).

### Voice-level motion

- **At rest** the stage moves as the owner decided on 2026-12-14: at the screen's refresh rate, with the slow camera drift,
  mouse parallax, dust and the Health heartbeat. Near threads sit at 78% and far threads at 42%, their lights running
  slowly. (The approved mock-up stood still at rest. Asked again on 2026-12-23, the owner said "Keep it moving gently".)
- **Speaking.** The level drives an envelope:
  - attack 40 ms, release 280 ms;
  - a 400 ms hold after speech, then it settles.
- The envelope raises the thread brightness and the rim light, moves the lights along each thread (capped at
  2x), and adds a tremble of at most 0.75 px to the near threads only.
- Her level also shows as five small bars in the Stop button: magenta for Kafka, amber for Piper, red for auto-wake.
- **Loading** draws a 2 px amber line along the top edge, as long as the load is far (the seconds so far against last
  time's). It only grows. **Offline** dims the scene behind her and fades her threads.

### Dimension slip

On a tab change and a hero swap, about 400 ms:
- The old picture leaves in three slices cut at 100 degrees (at 34% and 67% of the width), each sliding along the cut in
  turn and fading over 360 ms, while the new scene settles from 103% under it. A light on the cuts at most once a second.
- It lies under the UI, so it never crosses text being read, and it never loops. A change during a change takes the
  picture as it is: nothing jumps, dims or flashes.
- Under reduced motion the scene changes at once.

The rail tabs themselves stay static.

## 7. Tabs

The renders are `window-ready-<tab>.webp`. Each tab keeps today's features and commands; only the look changes,
with one exception the owner must rule on: the Health "TTS server engine" switch and the Settings "Server engine"
row are new (no command sets `ServerEngine` today; it is only read), so they wait for that ruling (section 15).
The tab headings stay as 0.13.2 has them.

- **Voice**
  - The heading, then the greeting line: "Hi there" when the Name is empty, or "Hi <name>".
  - "Play greeting" (secondary), then a "Your name" pencil link.
  - The chat log. Its header line holds "Ready through 'Spoken Players Kafka'" on the left, and on the right
    the line counts in quiet mono ("Qwen 37 · Piper 4 · Cache 5", today's `stats_line`), then Clear. Its scrollbar is a
    faint thin line at the column's edge, brighter while the pointer or the keyboard is on the chat.
  - Quick-test chips: Raid callout, Thunderfury, Pull timer, Guild whisper.
  - The message bar: one 60 px glass bar that is itself the text field (no box inside it; its rim lights blue
    while it has the keyboard), with one action at its right end: Speak (violet-blue Liquid Glass), or, while
    she talks, Stop in its place with her live level as five small bars (magenta Kafka, amber Piper, red
    auto-wake). No separate Stop circle and no line under the input (owner: both looked wrong).
  - The key hints sit inside the input, at its right end, only while it is focused and empty: "↑ History"
    and "Esc Stop" as small keycaps. Nothing sits under the dock.
- **WoW**
  - Three steps, round markers joined by a line:
    1. Addon ready, with an Installed tag and a quiet link to the addon page (a glass button until the addon is there).
    2. Restart WoW.
    3. Pick Kafka, with a "Spoken Players Kafka" pill that copies the name when pressed.
  - Then Custom pronunciations, with "Edit lexicon" (secondary).
  - "Copy /sp" (secondary) sits by the heading.
- **Health**
  - "Which voice is speaking": three cards, "Kafka (GPU)", "Piper (CPU)" and "Auto-wake", one height, with the active
    one clear glass and the word "Active". A SoVITS voice on the processor makes the first one "Kafka (CPU)", with why it
    is not on the graphics card. That is no error: it stays blue and ready. While she is not loaded it is "Kafka" alone.
  - "Windows voice health": the six checks in two columns, with "All 6 checks passed".
  - The path a line takes, on one quiet line.
  - "TTS server engine": a segmented switch, Python (Stable) or Rust (Preview, faster start), with "Changing
    it restarts the server; Piper speaks meanwhile." Not built: it waits for the owner (section 15, question 6).
  - The action row: Kafka Doctor (primary), Voice console, Open logs, Simulate WoW.
  - It fits with no scroll.
- **Models**
  - With the kit's three models it fits with no scroll, in every state.
  - "This PC now": segmented meters for CPU, GPU and VRAM, then one line with the GPU's name and the model's state.
  - The model list: Qwen3-TTS 1.7B, Qwen3-TTS 0.6B and LuxTTS Turbo, each with a tag, VRAM, speed, and an
    action (Download with its size in the button, Use model or Remove). The active model's row is a clear glass tile with an even hairline
    rim and an "Active" label, with no side stripe.
  - A voice the player trained (a folder in "Koaxia voices" in their user folder) is one more row, under the folder's
    name, with the tag "Your voice", no numbers and no Remove. The rows then stand closer, so that four still fit. One
    that this build cannot speak with says "Incomplete" and what to do. While the Python server runs, the line under the
    heading says that such a voice needs the Rust one.
  - "Voice stability" (Steady, Balanced, Expressive) and "Unload when idle" (Never, 5, 10, 30 min), plus
    "Free VRAM now", with one shared line under them that says what a change just did, and otherwise what a change of the
    voice stability does (it names it, as it stands under both).
  - While a SoVITS voice is picked, Voice stability rests: greyed, no pill lit, and the shared line says why. "Free VRAM
    now" reads "Unload now", in the tray "Unload the voice now". While she runs on the processor, "This PC now" says "On
    the processor" in place of the graphics card's name, and no hint names the card. The counts on the Voice tab and the
    route line on the Health tab say "Kafka" for "Qwen". For every other model the words stay.
  - "Find more voices on Hugging Face" is one greyed line, not callable (2026-12-15). The whole search comes back when the
    host allows it.

## 8. Settings and the voice picker

- **Settings** is a glass popover from the rail's foot (`window-settings.webp`).
  - **Your name.** An empty field with the placeholder "Your name". Below it: "Kafka greets you by name. Spell
    it the way it sounds, then press Enter." Enter saves it, closes Settings and puts the cursor in the message bar.
  - **Hero art.** Standard or Mature (18+). Only the standard art is in the app: Mature is greyed and a line under it says
    so. The rest of this is for when the owner adds a mature set.
    - Choosing Mature asks inline first: "Show mature hero art? Only for adults. You can switch back any time."
      The buttons are "Show mature art" and "Cancel".
    - It applies to every hero that has a mature set; heroes without one keep their standard art.
    - It is stored per user (HKCU) and defaults to Standard. The installer never pre-selects it.
  - **Hide hero art when sharing my screen or streaming** (not built yet). It shows the clean plate without her. See
    section 15 for how to detect it.
  - **Voice checks and tools**, with "Open Health". If the owner allows the engine switch (section 15), this row becomes
    "Server engine: Python" with "Change in Health".
  - **About.** "Koaxia TTS · Alpha 0.13.x" with "Check for updates", and a "Source on GitHub" link.
- **The voice picker** opens from the rail portrait (`window-voices.webp`).
  - Kafka is the only voice today: marked "In use", with her model and "Spoken Players Kafka". Two locked rows stand for the
    voices to come.
  - The brand is the app; each hero is a swappable pack. For the pack format, see section 13.

## 9. Update pill and card

See `window-update.webp`, `window-update-downloading.webp`, `window-update-declined.webp`, and `update-states.webp` for the
approved mock-up. Code: `app/ui/js/update.js`.

- **The one control**, by the window controls: a bare download icon. An update found makes it a glass pill, "Update ready:
  0.13.5"; while it downloads the pill fills with the liquid and says "Downloading 35%"; then "Ready to install". Pressing
  it checks by hand, or, while an update runs, opens its card: it never starts a second one.
- **The card** stands in the column's flow, at the column's full width: the open tab moves down for it, so it covers
  nothing. It slides in 250 ms (at once with reduced motion). Tinted glass with no backdrop (its Liquid Glass button must
  refract the stage itself), two still seams.
  - The logo lockup with the new version's badge, the title, one or two lines, the channel as quiet words that switch when
    pressed, Later (Close when nothing is offered), and the primary action.
  - While it downloads the liquid bar stands in for the button, with "Downloading · 1.4 of 3.3 GB · 35%".
- **An update that stops stays on the card** with the reason and **Try again**: a failed or closed download, No in Windows'
  permission prompt, an installer that did not finish. A check on its own does not take it away, and it opens again if the
  player had put it away. Once the kit is ready the page keeps asking until the installer closes the app.
- **Two ways to run**, and the card says the same in both: `get-kafka.ps1` in a window of its own, or the exe's own updater
  (`InstallerEngine` `rust`), which has none.
- **Liquid fill.** A glossy surface line and a deep violet-to-blue body. The leading edge is two waves moving at different
  speeds, so the front keeps changing shape.
  - It pauses with the page (`body.is-asleep`, set by `main.js` `wake()`) and is still under reduced motion.

## 10. Tray

See `tray.webp`.

- **Glass.** The tray menu is its own small transparent window, so `backdrop-filter` sees nothing there. Its
  glass is faked: a tint, the rim, dimension slices and echo outlines.
- **Header.** The logo lockup with the version badge, then the current voice (her portrait, "Kafka" and the
  state: "Qwen3-TTS 1.7B ready").
- **Rows.** 36 px rows with icons and access keys:
  - Open Koaxia TTS (Enter);
  - the Voice group: Test voice (T), Restart TTS server (R), Free VRAM now (F);
  - the Support group: Check for updates (U), Run Kafka Doctor (D), Open logs folder (L);
  - Quit Koaxia TTS (Q), apart at the bottom.
- **Wording.** The tray tooltip names the TTS server's state ("TTS server ready"), per the 2026-12-15 decision.
- **Tray icon**, and the taskbar's while the app runs: the simple mark with the TTS server's state. Never by colour alone:
  - ready: the clean mark;
  - Piper covers or the model loads: an amber dot;
  - offline: the mark dimmed, with a red dot;
  - before the first answer: the mark in grey.
  - The files keep their old names, `install/assets/kafka_ring_<green|amber|red|grey>.png`.

## 11. Logo and "BY TJX"

See `logo-sheet.webp` and `docs/design/brand/`.

### The mark

- A glass orb inside quantum orbits: Borromean crossings, echoes and a Möbius ribbon.
- The K is built from the TJX artwork: the T stem, the T-bar's end, and the right half of the X. It is in
  TJX's colours.
- The K breaks out of the orb and runs a quantum animation:
  - echoes, slices and a sweep on a 12 s cycle;
  - the orbit dots, in CSS;
  - all paused with the page (`body.is-asleep`) and still under reduced motion.
- The K source was upscaled 4x from the TJX artwork with Real-ESRGAN (the anime model), then rebuilt at 2x
  (518 x 564 px). It stays crisp up to a 512 px mark.

### The lockup

- The mark, then "OAXIA" in white spaced capitals drawn as paths, then "TTS" as HTML text: Geist 600, 9.5 px,
  0.2 em tracking, `rgba(201,204,242,.9)`.
- Then the holographic version badge, HTML text fed from the real version (`stage.css`, `.holo`).
- The pill heights are 50 px in the window, 88 px on the installer and 42 px in small places. The K stays inside
  each pill with even padding.

### Files

- `koaxia-symbols-quantum.svg` is the sprite with the final quantum animation. Do not inline it in the app's pages:
  it carries `style` attributes and a `<style>` block, which the app's CSP (`style-src 'self'`) blocks inline. The
  app shows it as images instead: `install/assets/koaxia_lockup.svg` (the lockup without its TTS, viewBox cropped)
  and `koaxia_mark.svg` (the small mark), each the sprite plus one `<use>`.
- It holds `koaxia-mark`, `koaxia-mark-ui`, `koaxia-mark-small`, `koaxia-mark-16`, `koaxia-lockup` and
  `koaxia-lockup-pill`. Every internal id is prefixed `kx-`.
- `koaxia-symbols.svg` is the same set without the animation.

| Where | Symbol |
| :-- | :-- |
| Lockups at 27 to 50 px | `koaxia-mark-ui` (a brightened K) |
| Tray, taskbar, alt-tab (17 to 32 px) | `koaxia-mark-small` |
| 16 px | `koaxia-mark-16` |
| Single-colour uses | `koaxia-mark-mono.svg`, `koaxia-lockup-mono.svg` |

- **The app icon.** `node tools/make_icons.js` makes `kafka_app.ico` and the four state icons from these drawings: the
  simple mark from 16 to 40 px, the full logo with its K breaking out of the orb from 48 px.

### "BY TJX"

- Today's burst stays exactly as it is.
  - Four stacked copies, with a 0.26 s burst of four 65 ms frames every 3.77 s (the first at 3.3 s).
  - The burst is CSS steps.
- It is placed as a signature: bottom right at 100 px in the window and 134 px on the installer. "Built by
  TJX" in the installer tagline links to it.
- It is still under reduced motion and while the window is hidden.

## 12. Installer and download screens

See `installer-setup.webp`, `installer-install.webp` and `installer-download.webp`.

### Layout

This is the PowerShell installer's and the download screen's layout. The window for the installer in the exe has a quieter
one (below, "How the window looks").

- One screen on the stage: the walk scene for setup and installing, the balcony for the download.
- On the left, a glass card with dimension slices:
  - the 88 px logo pill, and "Voices for World of Warcraft · built by TJX";
  - the title and one line ("Starts with Kafka's voice. More voices come later.").

### Setup

- Probes:
  - the GPU ("NVIDIA GeForce RTX 3070 Ti");
  - free space ("200 GB free on C:");
  - WoW found ("World of Warcraft found (retail, classic)").
- The Name field, empty, with the "Your name" placeholder.
- The install folder, with Change.
- "Start with Windows (in the tray)".
- The 56 px Install button.

### Installing and downloading

- The Install button becomes the progress bar, with the liquid fill.
- Round step markers count the steps, for example Probe, Download, Join, Verify (SHA-256), Unpack. The current
  step is violet-blue glass; done steps are blue.
- Below: speed and time left. The log stays folded until asked ("Show log").

### Build approach

- The PowerShell installer (`install/installer-ui.ps1`, `install/download-ui.ps1`) has this look since 0.13.3, in WPF.
- The installer never offers Mature art. The download screen uses the standard balcony.

### The window for the installer in the exe

`Koaxia TTS.exe --install` (R3, `docs/R3_INSTALLER.md`) worked in a console window only: seven headings in capitals, grey
lines, a typed Y or Q. This is the design of its window, and it is built that way (`docs/R3_INSTALLER.md`, "The window").

**Two processes, so nothing on screen runs as administrator**
- **The window** is the kit's own exe, not elevated: `--setup --kit <kit>`. It draws `installer.html` (the app's own
  `kit.css`, stage, Liquid Glass buttons, liquid bar and logo) in the same 1224 x 700 frame, with the walk scene
  (`app/ui/heroes/install.json`).
- **The installer** is today's `--install`, elevated, with a switch that says a window is watching. It then opens no
  console, asks nothing, and writes where it is to `%ProgramData%\KafkaTTS\install-progress.json`: a folder only
  administrators can write and everyone can read. It writes a whole new file and swaps it in, so the window never reads
  half of one. The log stays `install-live.log` in the same folder.
- The window sends one thing back: cancel, as a named event the installer makes and the player may set. The installer
  looks at it only before it changes anything.
- The window only reads. Paths and lines from the file are shown as text and never opened or run, except the two
  buttons that open the log and the app, whose paths the window works out itself.

**How the window looks** (owner, 2026-12-23: "make way more elegant")
- **No card.** The words stand straight on the walk scene, over its own scrim, as on the app's Voice tab: one column of
  500 px, 44 px from the window's edge. The scene shows whole beside it, and nothing lies over Kafka.
- The logo pill is the app's, in the app's place. "Voices for World of Warcraft" is the one quiet line at the bottom, level
  with BY TJX.
- One title (Sora, 36 px), one line under it, then room. From the permission prompt to Done the title stands at one height,
  so nothing jumps as the install goes on.
- **Setup:** what this PC has in one quiet line; then one pane with three rows (your name, the folder with its free space,
  Start with Windows as a switch); then Install, 56 px.
- **Installing:** what it does and how far it is stand over a slim liquid bar, never on it; the seven markers are small dots
  under it, and only the current one is lit.

**When it shows**
- **An update from the app.** The app downloads the kit in its update card, starts the window from the kit, and closes
  when the installer asks it to. The player sees one window hand over to the next, never a console. Install starts at
  once: pressing Download update was the yes.
- **A first install.** `get-kafka.ps1` shows its download screen, then starts the window with the Setup screen (below).
- **No WebView2 yet** (some Windows 10 PCs on a first install): the window cannot draw, so the console installer runs as
  today and installs the runtime.

**Setup gives back the three choices the console dropped**
- **The folder.** "Install folder: C:\Program Files\Koaxia TTS", its free space beside it, and Change, which opens Windows'
  own folder picker. A player without about 13 GB free on C: has no other way in: the line then turns amber, "C: has 6 GB
  free and Koaxia TTS needs about 13 GB. Choose another drive.", Install rests, and Change is the primary button. The
  window offers fixed drives that have the room and adds `\Koaxia TTS` to what is picked.
  - It is passed as `--install-dir`. The installer trusts nothing about it: it runs its own folder checks again (a local
    fixed drive, not a drive's root, nobody else can write there, room enough) and says no in words the window shows.
- **Your name**, empty with the placeholder "Your name": the greeting's name, `--player-name`. Optional: left empty, Kafka says
  "Hi there".
- **Start with Windows (in the tray)**, on: off passes `--no-task`.
- The answers of an earlier install are filled in. An update from the app asks none of this.

**It never closes on a failure**
- A failed, stopped or declined install stays on screen with the reason and Try again, until the player closes it. Try again
  starts the installer once more with the same choices; what is downloaded is kept.
- The app's own update card does the same for everything before the installer takes over (section 9): a declined permission
  prompt never leaves "Ready to install" standing.

**The seven steps**, as the round markers and the words on the bar:

| Marker | `run.rs` step | On the bar |
| :-- | :-- | :-- |
| Check | 1, and the voice model's checks | Checking this PC |
| Files | 2 | Copying and signing |
| Python | 3 | Python: installing packages (or: already installed) |
| Server | 4 | Registering the TTS server |
| Voice | 5 | Registering the Windows voice |
| App | 6 | Checking the voice, starting Koaxia TTS |
| Test | 7 | Loading Kafka's model (1 to 8 minutes the first time) |

The bar moves by step weight, measured on real runs, and never goes back. A step that takes long (Python, Test) shows its
seconds so it does not look stuck.

**Screens beside Setup, Installing and Done**
- **Waiting for permission.** "Windows is asking for permission. Click Yes to install." Declined: "Windows did not give
  permission, so nothing was changed." with Try again and Close.
- **WoW is running.** "Close World of Warcraft to carry on." It goes on by itself when WoW has closed. Cancel works here,
  because nothing has changed yet.
- **Stopped.** The bar holds where it stopped, drained of colour. The title says what failed, one line says what to do, in
  the installer's own words. Try again, Show log, Close.
- **Done with a warning.** Installed, but the voice was not ready in time or the PC needs a restart: one amber line each.
- **Close while installing** asks first: "Koaxia TTS is still installing. It carries on if you close this window." It comes
  back by itself when the install stopped, or left something to read.

**Done** offers Open Koaxia TTS (primary) and Finish. At the end one window is in front, never two (owner, task T4): when
the app was open as the install began and there is nothing to read, the window opens the app in front and goes by itself;
with something to read (a stop, a note) it stays alone, and opens the app when it is closed. Nothing opens over a game by
itself. The PowerShell installer's window does the same.

## 13. Hero art kit and mature art

### Per pose

Covers Voice, WoW, Health, Models and the installer.

- The scene with the character, and the same scene without her, at 2560 x 1440 or the current 1920 x 1080, with
  the character in the right 55% or so.
- Her mask at the same size.
- The build cuts her out with the mask and fits the threads (`tools/hero_threads.py`).

### Each hero pack

- A 512 px portrait for the picker, her name, a greeting line, and her voice model.
- The pack lives in `app/ui/heroes/<voice>.json` with the per-scene thread layouts already there.

### Mature sets

- Optional. Each is the same files with `.mature` in the name (`scene-balcony.mature.jpg` and so on), at the
  identical size, crop and mask, so the same threads fit.
- The owner has supplied one: the balcony.
- **It must not go into this public repo.** Section 15 asks how it is shipped.
- In the mock-up it lined up with the standard balcony mask and threads with no changes.

### Kafka's portrait

`kafka-avatar-frame-192.png` is `install/assets/kafka_avatar.png` with only the frame recoloured from magenta to
violet to blue (HSV, beyond radius 192). Her face and buckles are untouched.

## 14. Motion, performance and accessibility

### Motion at rest

- The hero stage, as section 6 says; the logo's orbit dots and K animation; the "BY TJX" burst; the version badge's slow
  drift of colour. Nothing else, and no light that passes over anything.
- The holo badge and the liquid fill move only while the window is shown. They pause with `body.is-asleep`, which
  `main.js` `wake()` sets on hide and minimise.

### Hidden and minimised

Nothing moves or polls: the canvas loop stops, CSS animations pause, and stats polling stops (today's rule).

### Reduced motion

- Windows animations off, or `prefers-reduced-motion`.
- No spring, no slip (the scene changes at once), no badge drift, no liquid waves, one still frame of the stage, and the
  logo still.

### GPU

- One WebGL context; everything that does not change is baked once per scene (`stage.js`). A renderer that is too slow is
  held to 30 frames a second, then stands still. Lens maps are made once per button size.
- The build measures frame time and GPU at rest and while speaking on the Windows CI job and the owner's PC.
  Report numbers, not guesses.

### Contrast

- WCAG 2.2 AA: 4.5:1 for text under 24 px (18.7 px bold) and 3:1 for UI outlines.
- Measure each text against the brightest backdrop pixel behind it (98th percentile, text hidden), including a
  thread head at full voice: `node tools/ui_contrast.js` does it for every line, state and tab, and with `--guide` for the Setup Guide. The mock-up's numbers are
  in section 3 and section 5.

### Keyboard

- Every control is reachable.
- Rail order: Kafka, Voice, WoW, Health, Models, Guide, Restart, Settings.
- Esc closes popovers and stops speech. Tray rows have access keys.
- Focus: a 2 px blue (or cyan) outline at 3 px offset, as an outline rather than a box-shadow, so it survives
  forced colours.

### Forced colours

Glass falls back to the system colours. The stage and the light go; icons, the open tab, buttons and cards keep a visible
shape in the system's own colours; the logo keeps the dark behind its white letters.

### Readable at 1x

Nothing under 12 px, except inside the logo.

## 15. Open questions

These are for the owner. The Manager asks.

1. **How is mature art shipped?** The repo is public, so the owner-supplied mature balcony cannot be committed.
   - Recommended: the app reads optional art packs from a local folder (for example
     `%LOCALAPPDATA%\KafkaTTS\heroes\`), and the owner places the files there.
   - Later, a separate opt-in download from the owner's own host, pinned by SHA-256.
   - The baseline says "no 21+ gate unless the owner decides"; the inline adult confirmation in Settings is
     the only gate in this design.
2. **Trademark.** "Koaxia" passed a quick web and GitHub check only. A UK, EU and US trademark search is
   advised before a public release.
3. **The exe and folder names after the rename.** Settled 2026-12-15 and shipped in 0.13.4: the exe, the Start menu
   and the install folder are Koaxia TTS; the registry keys, task names, AppUserModelID and SAPI voice keep their names.
4. **How the installer gets the look.** Settled: WPF for the PowerShell installer (shipped in 0.13.3); a window of its own
   for the installer in the exe (section 12).
5. **"Hide hero art when sharing my screen".** Windows has no reliable event for "the screen is being
   captured".
   - Recommended: a manual Streamer mode switch, plus automatic hiding while a known capture app runs (OBS,
     for example).
   - `SetWindowDisplayAffinity` would hide the whole window instead, which is not what is wanted.
6. **The TTS server engine switch.** Showing R1's Rust supervisor to players (Health's Python / Rust switch, and
   the Settings row) is not an owner decision yet, and no command sets `ServerEngine` today. If the owner says
   yes: a command, the HKCU write, mock answers for every state and a Rust review, in D3.
7. **A still stage at rest.** Settled 2026-12-23, owner: "Keep it moving gently". The stage moves when nothing is speaking,
   as decided on 2026-12-14 and built; the approved mock-up stood still.
8. **Update download progress.** Settled 2026-12-15 and shipped in 0.13.3: the app reads the download's own progress file.

## 16. Build plan

One new work session per cluster (`docs/PHASE2_DECISIONS.md`), merged into the phase branch. The estimates are
rough, in session-days of build work, including reviews.

**Status (2026-12-23).** D1 to D6 are built. A first pass went out in 0.13.3 (PR #92), the exe, folder and Start menu names in
0.13.4 (PR #93), and the approved look in full with PR #95: the hero stage, the tabs, the frame, the update card, the Setup
Guide and the app icon. Not built: mature art packs, streamer mode and the engine
switch, which wait for the owner (section 15). D7's numbers from a real graphics card come from the owner's live check.

| Cluster | Scope | Depends on | Estimate |
| :-- | :-- | :-- | :-- |
| D1 Foundation | Tokens in `kit.css`; fonts; Phosphor sprite; logo symbols; frame and edge light; top bar, rail and footer; Liquid Glass buttons and `lens.js`; `fg-lite`; tooltips and focus; the Settings popover (UI); the user-visible rename | none | 1.5 |
| D2 Stage | Scenes per tab; plate depth; scrim under her; rim light; far and near threads; dimension slip; voice envelope; Health/Models sheet; mature art sets and the art-pack folder | D1 | 1.5 |
| D3 Tabs | Voice, WoW, Health (no scroll) and Models restyled; Hugging Face greyed | D1 | 1.5 |
| D4 Update and tray | Update pill and liquid fill, toast, tray flyout and its wording | D1 | 0.75 |
| D5 Installer | Setup, installing and download screens in the new look (section 15, question 4); logo rasters | none | 1.5 |
| D6 Rename and icon | Product name, exe, `.ico`, README, READ ME FIRST, Setup Guide, kit text; SAPI and settings unchanged | D1, D5 | 1 |
| D7 Review | Contrast over the live stage, keyboard, reduced motion, forced colours, GPU and frame-time numbers, the owner's live check list | all | 0.75 |

**Order.** The owner's cap is two working sessions besides the orchestrator (2026-12-14), so in pairs:
1. D1 (with the first-pass build above) and D5.
2. D2 and D3.
3. D4 (update progress needs a ruling first) and D6. D6 is bigger than its name: "True Kafka TTS.exe" and the
   window title "True Kafka TTS by TJX" are hard-coded in about 22 files (the installer, `get-kafka.ps1`,
   `kafka_tray.py`, `server/kafka_server.py`, `app/core/src/launch.rs`, `tools/kit.py`, both workflows), and the
   installer must still find the old names.
4. D7.
In total about 8.5 session-days, or about 5 days in pairs. D1's rewrite of the shared files goes beyond the
"small changes" `AGENTS.md` allows them; the owner's same-day build request is that permission, recorded by the
Manager.

**Every UI cluster** uses `kafka-ui-review` with `design-critique` and `accessibility-review`, compares
`tools/shot_app.js` renders against `docs/design/shots/`, and runs `kafka-cluster-finish`.

**Rust work** follows the Rust skills in `SKILLS.md` and `AGENTS.md`:
- the HKCU hero-art setting, the capture detection, the art-pack folder (served as `blob:` URLs from a command,
  so the CSP does not change) and the rename in `app/shell`;
- `kafka-rust-app` first; the Rust CLI Skills by kind of work (`rust-filesystem`, `rust-io`, `rust-processes`,
  `rust-testing`); `kafka-rust-review`, `code-review`, `simplify` and a separate Rust review agent before a PR
  leaves draft; `kafka-windows-ci` for `cfg(windows)` code.

**Live checks the owner runs** (only they can):
- the window edge and the clear margin on Windows 11;
- the look on Windows 10 (`fg-lite`);
- GPU at rest against Task Manager;
- the installer from a clean PC;
- WoW still finds "Spoken Players Kafka" after the rename.
