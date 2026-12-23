# Phase 2: parity of the exe with the WPF app

**Finished on 2026-12-15, before Alpha 0.13.0.** It is the record of that check. The redesign (0.13.3) has replaced the
look since, and the exe is `Koaxia TTS.exe` since 0.13.4.

C8's feature-by-feature audit of `install/helper-ui.ps1` (and the `install/common.ps1` functions it calls) against
`True Kafka TTS.exe` (`app/`). It is a rolling audit (decision 2026-12-14): this pass covers what is merged on the
phase branch (C1, C2, C3, C5, C7 and its follow-up) plus the open cluster PRs read from their branches (C3's rounded
window, #34; C4's WoW and Health tabs, #25; C6's updater work in progress). Each later cluster is re-audited as it
lands, and this file is updated then.

First pass: 2026-12-14, on the phase branch at `64ee65a`, #34 at `93115b4`, #25 at `feff38d`, C6 at `46518e7`.

Status words: **same** (behaviour and words match), **better** (matches and improves), **different (decided)** (a
dated decision in `docs/PHASE2_DECISIONS.md` changes it), **different** (no decision behind it), **missing** (no
counterpart yet; the owning cluster is named), **n/a** (WPF plumbing with no player-visible effect). Evidence is a
`file:line` in the exe and, where one exists, the test that covers it. "PB" is the merged phase branch.

## Summary

| Area | Owner | Rows | same | better | different (incl. decided) | missing | n/a |
| :-- | :-- | --: | --: | --: | --: | --: | --: |
| Window and frame | C3 (#34 for the corners) | 81 | 53 | 7 | 14 | 5 | 2 |
| Voice tab | C3 | 69 | 47 | 10 | 9 | 1 | 2 |
| Host lifecycle and tray | C2 | 74 | 38 | 16 | 8 | 6 | 6 |
| Models tab and live readout | C5 | 102 | 70 | 19 | 11 | 0 | 2 |
| Hero stage and motion | C7 | 48 | 22 | 12 | 9 | 1 | 4 |
| WoW, Health, updater | C4 (#25), C6 | 81 | 39 | 19 | 4 | 15 | 4 |

Most of the app is the WPF app, word for word, with modern controls. What is missing is what has not landed yet:
the WoW and Health tabs (#25), the rounded window (#34) and the updater and installer (C6).

### Bugs (each checked against the code by C8)

| # | Bug | Where | Owner |
| :-- | :-- | :-- | :-- |
| 1 | The hero's 30 fps cap barely applies: `!this.capped && this.voice > 0.005 \|\| ...` binds as `(!capped && voice) \|\| ...`, so a capped stage still draws at 60 fps while she speaks, the mouse moves or a fade runs. And the cap is set on every healthy PC: at rest a frame is drawn every 33.3 ms (60 Hz) or 34.7 ms (144 Hz), over `CAP_FRAME_MS = 33`, so after 2 s every PC counts as slow. Fix both together (fixing only the first would hold every PC at 30 fps). No test covers the watchdog on a GPU path. | `app/ui/js/hero/stage.js:25`, `:524-526`, `:567` | C7 |
| 2 | A Hugging Face download that cannot start never says why: `applyProgress` writes the reason (another download running, needs a login, offline, failed), then `drawView` writes "Kafka can speak with N of these models." over it. | `app/ui/js/tabs/models.js:610-611`, `:547` | C5 |
| 3 | Alt+F4 or the taskbar's Close hides the window while a test line goes on speaking; only the page's X stops it. WPF's `Hide-AppWindow` stopped it (`helper-ui.ps1:4997`). `host.rs:35` says the page stops speaking when hidden; it does not. | `app/shell/src/host.rs:583-598`, `:603-611` | C2 |
| 4 | Esc or Stop pressed in the moment before `speak` has stored the line can find nothing to stop; the line plays (a second press works). | `app/ui/js/tabs/voice.js:201-204`, `app/shell/src/commands/voice.rs:102-137` | C3 |
| 5 | The tray's Check for updates after a `--minimized` start: the window is made on a thread, so `app://check-updates` is emitted before the page listens and is lost (also once C6 adds the listener). | `app/shell/src/host.rs:943-946` | C2, with C6 |
| 6 | `hide_to_tray` (the page's X) hides the window even when the tray icon could not be made: the app runs on with no window and no icon. The window event checks `tray::exists`; the command does not. | `app/shell/src/commands/app.rs:155-158` | C2 |
| 7 | Ctrl+1..4 matches `e.key`, so it fails where the digit row types other characters (AZERTY). `e.code` (`Digit1`..) works on every layout. | `app/ui/js/main.js:122` | C3 |
| 8 | WebView2's own context menu (Refresh, Save as, Print) and keys (Ctrl+R reloads the whole page, Ctrl+P, Ctrl+F) are left on. | `app/shell/src/main.rs` (no setting), no `contextmenu` handler in `app/ui` | C3 |
| 9 | `app://server` (the tray's Start or Restart) is emitted, but the page never listens, so the window shows no "Restarting Kafka server..." when the tray restarts it. | `app/shell/src/host.rs:780-794` | C2, C3 |

Withdrawn after checking: "the installer's exit leaves a `--speak` child running" (the voice plugin stops it on
`RunEvent::Exit`, `commands/voice.rs:257-265`); "`core::LINKS` lacks CurseForge" (#25 adds it).

### Gaps by owner (missing, or different with no decision)

- **C2:** the taskbar and Alt+Tab icon no longer takes the state colour (`kafka_ring_<colour>.png`, as the tray
  does); the quit question is centred on the monitor and not modal to the window; Quit stops a line only at exit,
  after up to 15 s for the server; Windows tests missing for the WoW quit question and `QuitWithoutAsking`,
  restarting a killed server, a real WM_CLOSE (Alt+F4), the menu hiding on blur and Esc, Free VRAM and the balloon.
- **C3:** the rounded window (#34, below); no intro Kafka bubble at start ("Type a sentence below...",
  `helper-ui.ps1:5400`); no fallback to the HKLM `PlayerName` when HKCU is blank (no example-name default is an
  accepted change); Restart turns the rings and hero amber too (WPF only the words and dot), and says
  nothing when no way could start the server; the feedback line is grey, not accent, when the server has no voice;
  Play greeting before the first status poll says nothing.
- **C3, PR #34 (rounded window):** it meets the decision (transparent window, 20 px shell, hairline, everything
  clipped, the tray menu rounded) but: its shadow (`0 3px 9px`) is far lighter than WPF's (blur 28, depth 6, 0.78);
  its Windows corner check samples only the margin pixel (1,1), so a square shell would pass; its idle check prints
  CPU and asserts nothing; clicks on the 12 px margin do nothing (allowed) and are not tested. It conflicts with the
  phase branch in `tools/shot_app.js` (it predates the C5 merge).
- **C4 (#25):** the GPU tier always says "NVIDIA GPU"; it keeps naming the last model after the server goes
  offline; a failed re-check leaves each row's old tick and detail; the tray's Kafka Doctor and the Health tab's
  look in different folders; the pipeline line shows port 41729 until the checks answer.
- **C5:** Remove asks inline ("Delete files?" within 4 s) instead of a Yes/No box; downloads are followed only while
  the Models tab is open (the header's DL% every 3.5 s, not 1.2 s); the hardware line offline forgets the last
  reading; no Rust test checks the tab's routes against `supervisor.py`, the fields it reads against what the server
  writes, or `fixture.json` against `server/kafkatts/models.py`; the shots never click Download, Cancel, Use,
  Remove, Free VRAM or the chips (bug 2 hid there); `sysstats.js` does not ask `app_visibility` at start.
- **C6 (in progress, #36):** the update check (button, tray item, 30-minute timer, channel, banner states, dismiss,
  Download update) is not on the phase branch yet. The installer side is done on C6's branch (`bdad6cb`, re-read
  after C6's reply): `Get-VoiceStudioProcesses` matches the exe by image name, `Stop-VoiceStudio` sets the exit
  event first, and the logon task, shortcut and `Start-VoiceStudio` start the exe (`install/tests/reinstall_checks.ps1`).
  After Download update the banner moves to "starting" on purpose (no second get-kafka); a later check shows
  Download again. The ready banner keeps the WPF wording (ruling below).
- **C7:** no exe test equals `test_the_threads_are_calm_at_rest_and_follow_her_voice` or
  `test_the_scene_has_depth`.
- **None (C8):** the lifecycle test now asserts the weight of the opened window (below); the caret item is measured
  there.

### Routing and rulings (Rust orchestrator, 2026-12-14)

Each fix is re-checked here when it lands.

| Item | Routed to | Ruling | Fix (re-checked by C8) |
| :-- | :-- | :-- | :-- |
| Bug 1 (hero cap) | C7 | fix | #43 (`96a5b05`): every refresh draws uncapped, at rest and speaking; capped holds 30; the cap needs a 40-gap median over 25 ms; pacing tested at 60, 75, 120 and 144 Hz. Closed: merged at `8e89ac6` |
| Bug 2 (download error) | C5 | fix | Closed: #44 merged at `37bf17c`. The reason stays until the next action; a shot scene, route, field and catalogue tests |
| Bugs 3, 5, 6; the taskbar icon colour | C2 | fix | Closed: #40, merged at `934ad34`. Speech stops on every hide, Quit and close; the update check is kept until the page is up (it acts once C6's listener lands); no tray icon closes leaving the server; the window icon follows the ring. CI has no sound device, so stopping on hide is a live check |
| Bugs 4, 7, 9; the intro bubble; Restart's amber | C3, follow-up PR | fix | Closed: #50 merged at `eb9fec7`. A Stop before `speak` answers is kept and sent; Ctrl+1..4 by `e.code`; `app://server` shows the words and dot only and says why when nothing could start it; the intro line; the page also takes the host's word for its visibility at boot |
| Bug 8 (browser keys and menu) | C8 | fix | Closed: #42 merged at `3e73427`. Browser keys off in both windows; no browser menu but in text fields (Cut, Copy, Paste). Live check 16 |
| #34's shadow, corner check, idle check, conflict | C3, in #34 | fix | Closed: #34 merged (`ced0ca7` after the rewrite). The hairline is WPF's `#483EE6FF` exactly; the shadow is as close to WPF's as the 12 px margin allows (accepted); the corner check samples along each visible corner's curve; idle CPU transparent at most opaque plus one point |
| #25's items | C4, before merge | fix | 57fdb43: the GPU tier's words when offline, a failed re-check resets rows, one Kafka Doctor launcher, the real port. "NVIDIA GPU" stays (accepted: the GPU voice is CUDA-only, as in WPF) |
| C6's items | C6, in #36 | fix | #36 merged (`ddb4db3`). The updater re-audit (C8) found the banner line cut to half its words, a stale tooltip after Download update, Download re-enabled after 30 s (a second installer could race the first), no `CREATE_NEW_CONSOLE` for the update shell, a 45 s budget per phase not overall, and a tray check stuck if the page fails to boot: all fixed in #53, code checked. Closed: #53 merged at `46dc69c` |
| `PlayerName` default to an example name | C3 | accepted change: no default ("Hi there", "You"); the HKLM fallback when HKCU is blank stays a gap to fix | Closed: #50 (`eb9fec7`), HKCU then HKLM, skipping blanks |
| Remove's inline "Delete files?" | C5 | accepted if it is an explicit second click, reachable by keyboard and announced | #44: met |
| Rest glow 0.35 and rim light 0.30 | C7 | accepted, with the owner's legibility change (threads 0.75 at rest) | - |
| C6's ready banner sentence | C6 | keeps the WPF wording | Done in #36; #53 lets it wrap to two lines so it is read whole |
| WebView2 memory while hidden (about 450 to 480 MB) | C2, follow-up | not a WPF gap: invisible and `TrySuspend` on hide, the window closed after about 5 minutes hidden, with numbers | Closed: #51 merged at `f120dfd` (0 WebView2 processes after 5 minutes in the tray; exe 38 MB, reopens in 1.1 s) |
| `stop_servers` PID reuse (final-pass Rust review): servers listed by PID were re-opened by number to end them, so a PID freed in that moment could be an unrelated process (`app/core/src/win/process.rs`) | C2 | the same race as WPF's `Stop-KafkaServer`, ruled after 0.13.0 | Closed early: #63 merged at `ae7c14c` (each candidate opened once, checked and ended through that handle) |
| A WebView2 Runtime that is present but broken can still hang window creation (#63 handles a missing one: the message box and the tray) | C2, after 0.13.0 | not a WPF gap | Closed: `app/shell/src/window_watch.rs` tells the player when the page has said nothing after 45 s |

### Accepted changes (decided, not gaps)

The hero runs at the display's refresh rate (for example 120 fps on a 120 Hz screen), at rest and while she
speaks, on a capable GPU; the software-renderer still frame and the slow-renderer cap stay, and nothing runs while
hidden (owner, 2026-12-14, superseding the 30 fps at rest of 2026-12-11). The window is rounded (2026-12-14); threads brighter at rest, 0.75 (2026-12-14); a still stage on software WebGL
(2026-12-14); engines as data, so no fixed three cards before the server answers (2026-12-14); the live CPU, GPU and
model readout (2026-12-11); controls redone modern on the same glass (2026-12-11); never "Voice Studio" (baseline);
the server in a Job Object (plan decision 8); `--speak` instead of a PowerShell SAPI process (plan decision 9); the
WoW and Health checks run when their tab opens or on F5 rather than at start (lightweight, 2026-12-11).

### Lightweight (owner, 2026-12-11)

- **One WebGL context:** the only `getContext` calls are on the stage's one canvas (`app/ui/js/hero/stage.js:86`,
  `:88`); the tray window has no canvas.
- **Nothing moves or polls while hidden or minimised:** `wake(false)` (`app/ui/js/main.js:161`) pauses the stage,
  stops the status poll and the sheen and logo pulses, and `body.is-asleep` pauses every infinite CSS animation
  (`kit.css:279`); the readout stops and closes its GPU query (`system_stats_pause`); a `--minimized` start makes
  no window and no WebView2 until opened. The lifecycle test (step 1b) asserts it on Windows: no frame requests and
  no host calls from the page while hidden or minimised, and WebView2 under 1% CPU.
- **Measured on the Windows runner** (lifecycle step 1b, at `804cc23`; no GPU there, so the stage stands still
  and the live stage's cost is a live check on the RTX PC):

  | State | WebView2 CPU | WebView2 memory (6 processes) | The exe | Page |
  | :-- | --: | :-- | :-- | :-- |
  | Started `--minimized`, never opened (C2's step) | none running | none | 0.00% CPU, 15 MB working set, 3 MB private | - |
  | Shown | 0.94% over 10 s | 449 MB working set, 175 MB private | 40 MB working set, 11 MB private | 2 MB JS heap, 1 canvas, 11 host calls in 10 s (`health`, `bridge_summary`, `system_stats`) |
  | Hidden to the tray, composer focused | 0.06% over 20 s | 459 MB working set, 175 MB private | - | 0 frame requests, 0 host calls |
  | Hidden to the tray, nothing focused | 0.06% over 20 s | - | - | - |
  | Minimised | 0.08% over 20 s | 447 MB working set | - | 0 frame requests, 0 host calls |

  CPU is a share of the whole machine. Once opened, WebView2 keeps its memory while hidden: the page's
  `document.visibilityState` stays "visible" when the window is hidden or minimised (the host does not tell
  WebView2), so the page's own `wake(false)` is what stops the work, and Chromium neither throttles nor trims the
  hidden page. Suggestion for C2 (not a gap against WPF, whose window also kept its memory): set the WebView2
  controller invisible on hide (`put_IsVisible(false)`, then `TrySuspend`) to give memory back, and measure it.
  The host-call count first wrapped `__TAURI__.core.invoke` (a read-only module export: it counted nothing),
  then `__TAURI_INTERNALS__.invoke` (also read-only; the new assertion caught it). It now counts the page's
  requests to `ipc.localhost` in its resource timing, and the step asserts it sees the status poll while shown.
- **The caret:** nothing blurs the composer on hide, and it costs nothing measurable: hidden with the box focused
  0.06% CPU, blurred 0.06% (the first run: 0.08% and 0.10%). The carried item is closed with no change.

### Live checks for the owner

They went into `docs/ALPHA_TODO.md` section 10 (rewritten since, on 2026-12-22), one numbered list: C6's nine (the update over 0.12.2, WoW speaks, sign-out and
in, Quit, Check for updates and the channel, WebView2 offered, VRAM on a swap and Free VRAM, the tray hover, uninstall) and
the others the clusters reported (10 to 22: the rounded window, the Voice tab and Alt+F4, the hero at the refresh rate, the
readout against Task Manager, the taskbar icon colour, the tray's update check after a logon start, the browser keys and
menu, C4's WoW and Health checks, an update started mid-line).

### Re-audit log

- 2026-12-14: first pass (this file).
- 2026-12-14: C2's #40 (bugs 3, 5, 6, the taskbar icon), C7's #43 (bug 1, then the refresh-rate decision), C3's #34 (the
  rounded window) and C6's #36 merged and re-checked; C4's fixes in `57fdb43` checked; C5's #44 (bug 2) and C3's #50 (bugs
  4, 7, 9, the intro bubble, Restart's words, the PlayerName fallback) checked in code, waiting to merge; C8's #42 (bug 8)
  reviewed and green, waiting its turn. The four API merge commits were rewritten as TJX by the merge orchestrator
  (`tools/hygiene-known-commits.txt` is empty); `tools/hygiene.py` lets through only the two placeholder user names of
  `server/tests/test_guard.py`.
- 2026-12-14 (late): C5's #44 and C3's #50 merged and closed; C6's updater re-audited (fixes in #53). A suspected
  "page asleep while shown" was this audit's own test error (C2's WM_CLOSE step, merged ahead of step 1b, had left the
  window in the tray) and is withdrawn; step 1b now shows the window first. Still real and with C2 (#51): WebView2's
  document stays "visible" while the window is hidden, so only the page's own `wake(false)` stops it; #51 tells WebView2
  and suspends it.
- 2026-12-15: C6's #53 (the updater re-audit's fixes) merged at `46dc69c`, C2's #51 (the hidden page suspended, the
  window closed after its time in the tray) at `f120dfd`, C8's #42 at `3e73427` and #37 at `0157bc2`. Measured after
  #51 (lifecycle steps 1b and 1c): shown, WebView2 0.82% CPU, 462 MB working set, 11 host calls in 10 s, one canvas;
  hidden to the tray (suspended) 0.12% CPU, 429 MB; minimised (suspended) 0.00%, 308 MB; at rest once the window is
  closed after its time in the tray, no WebView2 at all and the exe at 44 MB; reopened from rest, the window is on
  screen in 0.5 s and the page up in 1.0 s.
- 2026-12-15: the final pass's four reviews (Rust, security, the page's JavaScript, UI and accessibility) ran on the
  merged phase branch. Security: the app clean; the installer's two medium findings fixed in C6's #57. JavaScript:
  seven, with their owners (Restart twice at once in C2's #59 and C3; Download re-enabled by an automatic check, C6;
  the hero after a lost context and in picture mode, C7; a stale settings read, C5; the WoW and Health double search,
  C4's #58). UI and accessibility: with the Release session. Rust: a normal start that cannot make its window aborts
  silently (C2, #59, blocks 0.13.0); a non-ASCII release date can panic the update check (C6); the PID-reuse race
  above (after 0.13.0); four unsafe items without their safety text (written in C8's last PR).

## Detail by area

The tables below are the audit itself, one per area, each with its own gaps and bugs as first found (the summary above
is the checked list).

### Window and frame (C3, and #34)

Audited: `install/helper-ui.ps1` window XAML (108-125, 900-1150, 1845-1916), KIT chrome notes (207-300, 536-630, 810-860),
functions 2713-2923, 2924-3058, 3212-3298, 4250-4420, 4662-4753, 4764-4800, 4929-4960, 5361-5447, against the
phase branch at `cbed5bd` (the C8 branch) and PR #34 (#34's branch, head `93115b4`).
Paths below: `ui/` = `app/ui/`, `shell/` = `app/shell/`, `core/` = `app/core/`. "PR34" rows are only true on PR #34.
Note: C4 (#25) and C6 are not merged on this branch: `ui/js/tabs/wow.js` and `health.js` are empty stubs,
`shell/src/commands/wow.rs` and `update.rs` declare no commands.

#### Parity table

##### Window and chrome

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 1 | Title "True Kafka TTS by TJX" | helper-ui.ps1:110 | shell/tauri.conf.json:18; ui/index.html:6 | same | |
| 2 | Size 1224x700, centred, no resize/maximise | :111-117 | tauri.conf.json:20-26 | same | resizable/maximizable false, center true |
| 3 | Transparent window (AllowsTransparency, Background Transparent) | :114-115 | phase: tauri.conf.json:25,29 (`shadow:true`, opaque `#070A14`); PR34: tauri.conf.json `transparent:true`, `backgroundColor:#00000000` | phase: different / PR34: same | on PR #34 |
| 4 | Shell Border 12 px margin, 1200x676 visible | :903 | phase: ui/css/frame.css:7-12 (full 1224x700, square); PR34: kit.css `.shell { inset: 12px }` | phase: different / PR34: same | phase branch lays out shell coordinates (lens 12, column 24) on the 1224x700 window, so everything sits 12 px off and 24 px more art shows. On PR #34 |
| 5 | CornerRadius 20 (inner clip 19) | :903, :908 | PR34: kit.css `.shell { border-radius: 20px; overflow: hidden }` | phase: missing (square) / PR34: same | on PR #34; tools/shot_app.js `cornerSheet` checks alpha at (14,14),(16,16) |
| 6 | Hairline 1.1 px #483EE6FF | :903 | phase: frame.css:14-17 (1 px, square); PR34: kit.css `.shell::after` 1 px rgba(62,230,255,0.28), radius inherit | same (1 px vs 1.1) | on PR #34; colour exact (0x48 = 0.28) |
| 7 | Drop shadow blur 28, depth 6 down, 0.78 | :904-906 | phase: native DWM shadow (`shadow:true`); PR34: kit.css `.shell` `0 0 0 1px rgba(0,0,0,.35), 0 3px 9px rgba(0,0,0,.55)` | different (minor) | on PR #34. Smaller than WPF's; WPF's own shadow overran the 12 px margin and was cut at the window edge, the exe's is sized to fit. Acceptable; owner live check |
| 8 | Stage, canvas, glass, sheen clipped to the radius | :908 ClipToBounds | PR34: `.shell` overflow hidden + isolation; stage/lens/sheen are its children (index.html:22-25,156); hero/stage.js:268 measures the lens relative to the stage | PR34: same/better | on PR #34. (WPF ClipToBounds clips to the rectangle, not the curve; the exe clips to the curve.) Verified in Chromium by shot_app.js; on Windows app_window_check.ps1 only samples (1,1) in the margin, not the curve |
| 9 | Clicks on the transparent margin | WPF layered window: pass through | PR34: body/html have no handlers, margin is not a drag region | different (decided-allowed) | on PR #34. Decision allows "pass through or do nothing"; WebView2 hit-tests the whole rect, so they do nothing (unverified on Windows: no test clicks the margin) |
| 10 | Tray menu window corners | :5211-5227 (radius 14, 10 margin, shadow 18/3/0.5) | phase: tray.css `.card` radius 14 margin 10; PR34: `.tray-shell.shell` radius 20 + hairline, tray.rs `background_color(0,0,0,0)`, tray.js:+24 margin | different (decided) | on PR #34: 2026-12-14 "the tray menu window gets the same corners" |
| 11 | Idle cost of transparency | decision 2026-12-14 | PR34: tools/app_window_check.ps1 measures idle CPU transparent vs opaque | different | on PR #34: printed only, no threshold asserted; GPU not measured (runner has none). Needs the owner's live check |
| 12 | PR #34 mergeable | - | merge-base 21f3278 (before C5 merge 802c5ef) | - | `git merge-tree` vs phase head: CONFLICT in tools/shot_app.js |
| 13 | Window/taskbar/Alt+Tab icon = app icon at start | :2794 | tauri.conf.json:52 bundle icon | same | |
| 14 | Taskbar/Alt+Tab icon follows state (ring png) | Set-RingStateTheme :3055 | none (only the tray icon: shell/src/tray.rs:180) | missing | C2/C3; grep finds no main-window `set_icon` |
| 15 | AppUserModelID TJX.TrueKafkaTTS.VoiceStudio | :62-70 | core/src/win/notify.rs:20 | same | C2 |
| 16 | Drag the window by the top bar (44 high, full width) | :954, :4251 | ui/index.html:119-120 `data-tauri-drag-region`; frame.css:62-67; sysstats.js:27,41 keep the readout draggable; capabilities/main.json allow-start-dragging | same | unverified on Windows (no test drags); a double-click calls `internal_toggle_maximize`, which main.json does not allow (see Bugs) |
| 17 | Minimise button "Minimize" | :971, :4252 | index.html:131; main.js:133; api.js:36 | same | lifecycle.ps1 minimises via the JS API |
| 18 | Close button "Close (Alt+F4)": stops speech, hides to tray | :974, :4253, :5361-5367 | index.html:134 (aria "Close to the tray"); main.js:135-143 (`stop_speaking`, `hide_to_tray`); host.rs:603-617 (X/Alt+F4) | same | lifecycle.ps1 "hidden: the page asks for no frames" |
| 19 | Refresh button "Refresh live status (F5)" | :967, :4256 | index.html:128; main.js:144,246-249 | same (frame) | status + bridge re-read; tabs get `kafka:refresh` (see #47) |
| 20 | Update button "Check GitHub for updates" + green dot | :960-965 | index.html:124-127; frame.css:77-81; main.js:145 fires `kafka:check-updates` | missing (wiring) | C6: nothing listens; markup is C3's and present |
| 21 | Caption "VOICE STUDIO  ·  ALPHA 0.x.y", re-read on Activated | :956, :4776-4779, :4910 | index.html:120; main.js:24-30,102-105,425-428 (tab caption + `app_info.kit_version`, read once) | different (decided) | "Voice Studio" never shown (Baseline/Product). Caption now names the tab (Voice / WoW Setup / Bridge & Health / Voice Model Swapper): better |
| 22 | Live CPU/GPU/model slot | - | index.html:122; frame.css:71-76 | better (decided) | 2026-12-11 live readout; C5 fills it; shot_app.js checks "CPU" and "GPU" |
| 23 | Kit sheen: 0.9 s pass every 14 s, only while seen and animations on | :227-268, :2742-2748 | index.html:156; frame.css:327-338; main.js:179-204 | same | |
| 24 | Button states (veil hover 0.10/0.14, press scale 0.94/0.97, Tab focus ring, disabled 0.4) | :207-225, :536-630, :810-860 | kit.css:160-245 (hover lifts fill/edge, press 1 px, 2 px cyan ring on :focus-visible, disabled 0.45, 0.14 s eased) | different (decided) | 2026-12-11 "Glass stays, controls go modern" |
| 25 | Close hover red | :596 #E5484D | kit.css:241 rgba(214,22,44,.9) | same | |
| 26 | Tooltips | WPF system ToolTip | main.js:340-394 glass tip, keyboard focus too; PR34 fixes its coords for the margin | better | |
| 27 | Text and UI scale | UseLayoutRounding, ClearType | - | n/a | WPF rendering flags |
| 28 | Browser behaviour (right-click menu, Ctrl+R/Ctrl+P/Ctrl+F) | none in WPF | none disabled: no `contextmenu` handler, no accelerator-key setting (grep) | different | Unverified on Windows; WebView2 defaults show "Refresh/Save as/Print" and Ctrl+R reloads the page (restarts boot). C3 |

##### Glass, stage layers (frame part)

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 29 | Lens 676 wide at 12, radius 18, blur 26, opacity 0.78 | :917-923 | frame.css:34-45 (CSS fallback); C7 GPU blur | same/better | adds a top highlight, edge and shadow (improve "the glass and the edges") |
| 30 | LeftScrim gradient (Apply-GlassTheme) | :926-936, :3012-3025 | frame.css:47-52 | same | stops 0.77/0.67/0.35/0 at 0/46/56/65% |
| 31 | EdgeShade top/bottom | :937-946 | frame.css:50 | same | |
| 32 | LensGrain 0.05 | :948-949 | frame.css:55-59 | same | |
| 33 | Hero scene per tab | :2867-2871 | main.js:25-30,84 `hero.setScene` | same | C7 stage |

##### Header

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 34 | Avatar 78 circle in rings 102/90, dashes "18 5 4 5" / "10 6" | :1000-1043 | index.html:30-50; frame.css:94-119 | same | dash arrays scaled by stroke, radii match |
| 35 | Rings turn 16 s / 11 s opposite ways | :2851-2860 | frame.css:104-109 | same | stop with reduced motion: decided (Baseline Look) |
| 36 | Ring colours and glows per state (green/amber/red) | Set-RingStateTheme :3028-3052 | frame.css:175-198 | same | plus grey "checking": better |
| 37 | Glow breathes at rest 0.74-0.80, period 2.55 s | animTimer :4681-4685 | frame.css:106,110 (0.68-0.86, 5.2 s cycle) | different (minor) | slower and wider than WPF; not player-relevant |
| 38 | Glow 0.8+0.2*level while speaking | :4682 | main.js:330 | same | |
| 39 | Title "TRUE KAFKA TTS" with dark shade | :1048-1052 | index.html:52; frame.css:122 | same | |
| 40 | State dot + line, state ink (accent/warn/bad), dot glow = ring glow | :1055-1063, :3254-3257, :3049 | index.html:53-56 (role=status); frame.css:124-134; main.js:216-233 | same/better | live region writes only on change (main.js:210-214); long lines ellipsised with a tooltip |
| 41 | Status words (ready, DL, loading+ETA, idle, piper, issue, offline "Server offline (port N)") | Update-LiveStatus :3212-3252 | core/src/health.rs:97-188 | same | tests health.rs: offline, ready_with_speed_cache_and_counts, ready_rounds_half_to_even_and_names_the_model_and_download, loading_is_amber_with_an_eta, eta_words, idle_is_resting, error_with_piper_up_is_amber, error_with_no_voice_is_red; core/tests/mock_health.rs |
| 42 | "Qwen N  ·  Piper N  ·  Cache N" | :3258-3264 | health.rs:164-171; index.html:59; frame.css:172 (white-space pre) | same | tests line_counts, checking_is_grey |
| 43 | Equaliser: 11 bars, ripple 4-5.5 px at 0.7 (green/amber), 3 px at 0.26 (red), voice-driven 65 ms | :1066-1079, :4687-4700 | index.html:58; frame.css:140-170; main.js:314-336 (`voice://level` every 65 ms) | same | ripple period 5.1 s and 0.47 s step match the tick maths |
| 44 | Status refresh after a line ends | :4712-4720 | tabs/voice.js:189 `api.refresh()` | same | |

##### Tab bar and keyboard

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 45 | Tabs Voice/WoW/Health/Models, raised pill when open | :1095-1102, :2895-2916 | index.html:66-71; frame.css:221-239; main.js:65-91 | same | ARIA tabs, roving tabindex: better |
| 46 | Tab tooltips "Voice Studio (Ctrl+1)", "WoW Setup (Ctrl+2)", "Bridge & Health (Ctrl+3)", "Voice Model Swapper (Ctrl+4)" | :1098-1101 | index.html:67-70 ("Voice (Ctrl+1)") | different (decided) | no "Voice Studio" |
| 47 | Ctrl+1..3 (WPF has no Ctrl+4 handler despite the tooltip) | :4258-4263 | main.js:121-124 (Ctrl+1..4) | better | Ctrl+4 works. But matched by `e.key`, not the physical key (see Bugs) |
| 48 | Arrow keys/Home/End in the tab bar | - | main.js:114-120 | better | |
| 49 | F5: status + PC checks + addon detection | :4263, :4256 | main.js:125-127, 246-249 (`kafka:refresh`) | missing (partly) | frame part same; only tabs/models.js:228 listens; PC checks and addon detection are C4 (stubs here) |
| 50 | Esc stops a line anywhere in the window | :4264-4269 | tabs/voice.js:94-99 (document keydown) | same | shot_app.js "Esc left the reply saying ..." |
| 51 | Tab entrance: 185 ms fade, 7 px rise 200 ms ease-out | Start-ViewEntrance :2881-2893 | main.js:94-100; frame.css:265-266 | same | skipped with reduced motion: decided |
| 52 | Voice tab takes the keyboard (composer) on open | :2914 | main.js:86-90; tabs/voice.js:112-114 | same | |
| 53 | Models tab refreshes on open | :2915 | tabs/models.js (show) | same | C5 |

##### Name, Guide, Restart

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 54 | NAME label + 88x28 field | :1107-1114 | index.html:73-75; frame.css:209-211 | same | maxlength 40, then cleaned to 24 |
| 55 | Field tooltip "...(for <YourName>, type it the way it sounds). Press Enter to save." | :1114 | index.html:75 "...(spell it the way it sounds). Press Enter to save." | different | no dated decision; follows the repo's "no real names" rule. Harmless |
| 56 | Read PlayerName: HKCU, else HKLM if HKCU blank, else an example name | :93-96 | core/src/win/settings.rs:26-31; voice.rs:62-66 | different | HKLM only when the HKCU value is missing (an emptied HKCU name stays empty); no an example name default |
| 57 | Get-CleanPlayerName (quotes, {icons}, [links], <tags>, 24 chars) | :4320-4328 | core/src/health.rs:215-250 | same | test player_names_are_cleaned_as_the_wpf_app_does |
| 58 | Empty name saves as an example name; greeting "Hi <example name>" | :4326, :2965 | health.rs:217-219 (stays empty); commands/health.rs:25 ("there"); main.js:272 "Greeting name cleared" | different | no decision; player sees "Hi there". Fine, but undocumented in PHASE2_DECISIONS |
| 59 | Save on Enter (then composer focus), on leaving the box, before Play greeting | :4346-4350, :4291 | main.js:262-293; frameApi.savePlayerName (main.js:412, tabs/voice.js:212) | same | |
| 60 | Save writes HKCU\SOFTWARE\KafkaTTS\PlayerName | :4337-4340 | settings.rs:33-35; voice.rs:77-81 | same | error now reported (main.js:278-279): better |
| 61 | Saved tick 30 ticks (1.95 s) + "Greeting name saved as 'X'" in ok ink | :4343-4345, :4701-4704 | main.js:272-276 (2 s); notify to Voice feedback or toast (main.js:46-57) | same/better | toast on other tabs is new |
| 62 | Guide button opens tutorial.html ($Here, $AppRoot) | :1118, :4364-4368 | index.html:78; main.js:295-297; voice.rs:162-185 (rundll32 url.dll,FileProtocolHandler) | same/better | says so when the file is missing (WPF silent). Unverified on Windows with the spaced `C:\Program Files\KafkaTTS` path: no test |
| 63 | Restart / Start (amber when offline) | :1120, :3267-3268 | index.html:79; main.js:229-231; frame.css:220 | same | |
| 64 | Restart click: "Restarting/Starting Kafka server..." amber, runs tray-helper.ps1 -Action | :4369-4380 | main.js:299-309; commands/app.rs:141-144; host.rs:776-796 | different (minor) / better | in-process stop+start, re-poll at 1.5 s, error shown. But `setState('amber')` also turns rings and hero amber (WPF: words and dot only), and `how: ""` (nothing could start it) is not reported |

##### Update banner (markup only, C6 wires)

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 65 | Banner card: dot, "UPDATE READY", "A new True Kafka TTS release is ready on GitHub." | :1127-1139 | index.html:84-89; frame.css:242-254 | same | hidden until C6 shows it |
| 66 | Channel "ALPHA" tooltip, DOWNLOAD UPDATE tooltip, dismiss "x" | :1141-1145 | index.html:91-95 | same/better | dismiss is an icon with aria-label |
| 67 | States checking/ready/current/failed tones | Show-UpdateBanner :4792-4801 | frame.css:247-254 (data-state) | missing (wiring) | C6 |
| 68 | Update timer 30 min, check at start | :4929-4932, :5390 | none | missing | C6 |

##### Footer and badge

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 69 | "WoW: waiting" / "WoW: voice loaded" | :1849, Read-BridgeSummary :2989-3008 | index.html:109; main.js:237-243; voice.rs `bridge_summary`; health.rs `BridgeLog` | better | loaded while a WoW that runs is in the bridge's log, however many lines ago (the WPF app: the last 80 lines, running or not); exe-name check tightened; log re-read only on size/time change. Test wow_has_the_voice_while_the_wow_that_loaded_it_runs |
| 70 | "Last: none yet" / "Last: Kafka (HH:MM)" / "Backup" | same | same | better | by the player's clock (the WPF app shows the log's UTC). Test the_last_line_is_timed_by_the_players_clock |
| 71 | "Up: history   Esc: stop" | :1853 | index.html:111; frame.css:273 (pre) | same | |
| 72 | GitHub link "T-J-X/True-Kafka-TTS" + tooltip | :1854-1855, :4255 | index.html:112; main.js:147-152; app.rs:107-118; core/src/lib.rs:30-47 | same/better | keyboard-reachable; allow-list test only_listed_links_open |
| 73 | BY TJX badge, bottom right 22/16, opens GitHub | :1865-1910, :4254 | index.html:142-150; frame.css:279-294 | same | |
| 74 | VHS logo glitch: 4 x 65 ms frames every 58 ticks (3.77 s), first at 3.3 s | :4721-4751 | frame.css:296-323; main.js:179-182 | same | slice rects convert exactly (e.g. 4..26 of 54 = 7.4%/51.9%) |
| 75 | Logo halo #7C6BFF 0.72 | :1897 | frame.css:293 | same | |

##### Timers, polling, motion

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 76 | Health poll 3500 ms, `GET /health` 450 ms timeout | :4934-4938, :2932-2945 | main.js:21,251-257; commands/health.rs:21-28; core/src/server_api.rs:20,154 | same | test health_is_offline_unless_2xx |
| 77 | Poll runs while hidden (tray shares it) | :4937, :5359 | main.js:161-174 (page stops); host.rs:491 start_poll (tray) | better (decided) | 2026-12-11 Lightweight; lifecycle.ps1 "hidden/minimised: the page calls nothing on the host" |
| 78 | Poll at once when shown | - | main.js:167 `schedulePoll(0)` | better | |
| 79 | Live motion timer 65 ms (eq, glow, glitch) stops while unseen | :4670-4753, Add-HeroTimer :2727 | main.js:161-204; kit.css:279 (`is-asleep` pauses CSS) | same | lifecycle.ps1 "the page sleeps while minimised" |
| 80 | Show timers keep running with Windows animations off | :2714-2716 | kit.css:280-282, main.js:186 | different (decided) | Baseline Look: motion stops when animations are off |
| 81 | Visible = shown and not minimised | Update-HeroAwake :2722-2725 | host.rs:603-622 (Resized), :528-552 | same | |
| 82 | Start minimised: nothing moves until first shown | :5435-5437 | main.js:156-158; host.rs:416-418 | same | lifecycle.ps1 "started minimized: no WebView2 at all" |
| 83 | Name-saved and COPY /sp tick counters | :4701-4708 | main.js:274-276 (setTimeout) | same | COPY /sp is C4 |
| 84 | Screenshot hook KAFKA_UI_SHOT | :5401-5428 | tools/shot_app.js | n/a | dev tooling |

##### Previews (mock)

| # | Feature | WPF source | Exe | Status | Evidence / note |
| --- | --- | --- | --- | --- | --- |
| 85 | PreviewState green/amber/red | :16-17, :2925-2931 | ui/dev/mock.js:13-14 (ready/loading/piper/offline) | better | mock_health.rs checks the mock against core |
| 86 | Frame commands have mock answers | - | mock.js:126-224 (app_info, health, open_link, restart_server, hide_to_tray, voice_info, set_player_name, bridge_summary, open_guide) | same | duplicate keys (see Bugs) |

#### Gaps

- #3-#9, #11: on the phase branch the window is square and opaque with the native shadow, and the frame is laid out 12 px off (shell coordinates on the full window). PR #34 fixes it; it must be brought up to date (conflict in tools/shot_app.js against the phase head) and merged. Owner C3.
- #7: PR #34's shadow (0 3px 9px) is much lighter than WPF's (blur 28, depth 6, 0.78). Looks fine but differs; confirm in the owner's live check. C3.
- #11: PR #34's idle-cost check only prints CPU, asserts nothing and cannot see GPU. Add a threshold (transparent within, say, 0.5 point of opaque) and put "idle GPU with the transparent window" on the ALPHA_TODO section 10 live list. C3/C8.
- #8: on Windows, app_window_check.ps1 checks only the margin pixel (1,1), so a square shell would pass; add a sample at about (14,14) from the window corner (inside the margin box, outside the 20 px curve), as shot_app.js does. C3.
- #9: margin clicks do nothing rather than pass through (WebView2 hit-tests the whole window). Allowed by the decision; a 12 px band round the window swallows clicks meant for what is behind. Unverified on Windows. C3.
- #14: the taskbar and Alt+Tab icon no longer follow the state colour (WPF set `$window.Icon` to `kafka_ring_<colour>.png`). Players lose the at-a-glance state in the taskbar. C2 (host) or C3; fix: `set_icon` on the main window when the tray's colour changes (tray.rs:180 already has the images).
- #20, #67, #68: the update button, banner states and 30-minute check are not wired (nothing listens to `kafka:check-updates`). C6, not started.
- #28: WebView2 browser behaviour is not turned off: the default right-click menu (Refresh, Save as, Print) and Ctrl+R / Ctrl+Shift+R (reload: the page boots again), Ctrl+P, Ctrl+F. WPF had none. Unverified on Windows but nothing in the code disables them. C3; fix: `contextmenu` preventDefault plus a keydown guard for reload/print/find in main.js and tray.js, or WebView2 settings (`AreDefaultContextMenusEnabled`, `AreBrowserAcceleratorKeysEnabled` false).
- #49: F5 no longer re-runs the PC checks and addon detection (WoW and Health tabs are stubs on this branch). C4 (#25): listen to `kafka:refresh`.
- #55, #56, #58: the name tooltip example, the example-name default and the HKCU-blank fallback to HKLM differ. Player-harmless, but no dated decision records them. C3: log one line in PHASE2_DECISIONS.md (or restore the HKLM fallback for a blank HKCU value).
- #64: Restart's interim state recolours the rings and hero amber (WPF only the words and dot), and a start that found no way to run the server (`how: ""`) says nothing. C3; fix: keep the rings, and `notify('The server could not be started...', 'bad')` when `how` is empty.
- #37: the glow breathes at half the WPF rate with a wider range. Cosmetic. C3 (optional).

#### Bugs spotted

- ui/js/main.js:122: Ctrl+1..4 matches `e.key` ('1'..'4'). On AZERTY and other layouts where the top-row digits need Shift, Ctrl+1 gives `e.key === '&'` and the shortcut does nothing (WPF matched the physical key, `Key.D1`). Use `e.code` (`Digit1`..`Digit4`, plus `Numpad1`..`Numpad4`).
- ui/dev/mock.js:134-146 vs 235-244: `restart_server`, `hide_to_tray` and `quit_app` are declared twice in `ANSWERS`. The later C2 stubs win, so the preview's `restart_server` answers `null`, not `{ action, how }`, and `quit_app` ignores `confirmed`. Preview only; delete the stale block at 234-244.
- shell/capabilities/main.json: a double-click on the `data-tauri-drag-region` bar makes Tauri's drag script call `internal_toggle_maximize`, which this capability does not allow. The call is refused (an unhandled rejection in the console). The window is not maximisable anyway, so the player sees nothing. Unverified at runtime. Add `core:window:allow-internal-toggle-maximize`, or leave it and note it.
- core/src/lib.rs:28-30: the doc says the allow-list covers "the footer, CurseForge, Hugging Face", but `LINKS` holds only the GitHub URL. Once C4's CURSEFORGE button (or any Hugging Face link) uses `open_link` it will be refused. C4/C5 must add their prefixes.
- ui/js/main.js:299-309: while `restart_server` blocks (stop and start can take seconds), the regular 3.5 s poll keeps running and can overwrite "Restarting Kafka server..." with "Server offline" partway through. WPF did the same. Cosmetic; clear `pollTimer` before the await.

### Voice tab (C3)

WPF: `install/helper-ui.ps1` (phase 1). Exe: `app/` on the C8 branch. Paths below are short:
`voice.js` = `app/ui/js/tabs/voice.js`, `voice.css` = `app/ui/css/voice.css`, `main.js` = `app/ui/js/main.js`,
`voice.rs` = `app/shell/src/commands/voice.rs`, `speech.rs` = `app/core/src/speech.rs`,
`wspeech.rs` = `app/core/src/win/speech.rs`, `health.rs` = `app/core/src/health.rs`,
`settings.rs` = `app/core/src/win/settings.rs`, `host.rs` = `app/shell/src/host.rs`, `shot` = `tools/shot_app.js`.
Voice tab does not call `common.ps1`: `Invoke-SpeakLine` builds its own SAPI script (helper-ui.ps1:4235-4249).

#### 1. Table

##### Greeting card

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 1 | Greeting text, start "Checking Kafka TTS status..." | 1176 | voice.js:53 | same | |
| 2 | Greeting refreshed on every status poll | 3277 | voice.js:101,119-122; main.js:232 | same | written only when changed (no live-region churn) |
| 3 | Format-GreetingLine: offline / ready / loading / idle / restart-in-Ns / needs attention words | 2964-2989 | health.rs:361-391 | same | word for word; tests `offline`, `loading_is_amber_with_an_eta`, `idle_is_resting`, `error_with_piper_up_is_amber`, `error_with_no_voice_is_red` (health.rs:503-605); `mock_statuses_are_what_core_computes` (core/tests/mock_health.rs:11) |
| 4 | Format-EtaText (<45 s, about N min half-even, >=120 s "just a few more minutes") | 2948-2962 | health.rs:339-358 | same | test `eta_words` (health.rs:556) |
| 5 | Name in greeting: fallback to an example name when none saved | 2965, 98 | commands/health.rs:25 ("there"); health.rs:213-215 | different | No saved name: exe says "Hi there", WPF "Hi <example name>". No dated decision (only a code comment). Better for a new player. |
| 6 | Play greeting button "PLAY GREETING", play icon, tooltip "Hear this greeting in Kafka's voice" | 1178-1186 | voice.js:54 | different (decided) | words and tooltip same; style ghost button not KBtnGlass ("controls go modern", 2026-12-11) |
| 7 | Play greeting saves a name still being typed first, then speaks the greeting | 4291 | voice.js:210-214; main.js:262-283 | same | exe re-polls /health after a save so the spoken greeting carries the new name. If no status has arrived yet, exe says nothing (WPF spoke the offline greeting); only before the first poll answer. |

##### Chat

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 8 | Label "VOICE CHAT" | 1200 | voice.js:78 (`k-label` uppercase, kit.css:103) | same | |
| 9 | Feedback line: "Ready", then "Ready through '<voice>'" | 1202, 2846 | voice.js:55,105-108 | better | `role=status` (read by screen readers), tooltip with full text, 2-line clamp |
| 10 | Clear button "Clear", tooltip "Clear the chat", disabled when empty, focuses composer | 1206, 4283-4289 | voice.js:56,277-288 | same | shot: "Clear is enabled with nothing to clear", "Clear does not bring the empty hint back" |
| 11 | Empty hint "Nothing said yet. Type a line below and press Enter." | 1209 | voice.js:57,283-288 | same | |
| 12 | Startup Kafka bubble "Type a sentence below and press Enter to hear my voice through Spoken Players, or click Play greeting above." | 5400 | none | missing (C3) | exe opens with the empty hint instead; the WPF intro line (points at Play greeting) is gone. Minor. |
| 13 | Player bubble right, tint #33DB2F8C, header in body ink; Kafka bubble left raised glass; 80 px side margin, 8 px gap, padding 12,8 | 4141-4165 | voice.js:251-265; voice.css:45-59 | same | |
| 14 | Bubble entrance: fade 170 ms + rise 6 px 185 ms, cubic ease-out | 4171-4180 | voice.css:48,56 | same | one 185 ms animation; off with reduced motion and paused while asleep (kit.css:278-280) |
| 15 | Header "<sender>  HH:mm" | 4155 | voice.js:252-253 | same | 24 h, 2-digit (checked: midnight reads 00:xx) |
| 16 | Player bubble sender = player name (always set, example-name fallback) | 4224 | voice.js:139 | different | "You" when no name saved (follows row 5) |
| 17 | Reply header names the voice: "Qwen 1.7B" when ready, "Piper CPU" when Piper, "Backup voice" offline | 4211-4227 | health.rs:189-205; voice.js:138,254-259 | better | exe names the loaded model from /health (`model_name`, e.g. "Qwen 1.7B Neural", "LuxTTS Turbo") and colours it with a state dot. test `speaker_names_the_voice_that_answers` (health.rs:632); shot checks voice word per state |
| 18 | Server up with no voice: no engine, feedback in accent colour | 4212-4214, 4233 | health.rs:203; voice.js:142 | different | exe muted grey instead of accent (documented in health.rs:185-188, no decision). Cosmetic. |
| 19 | Reply states "speaking...", "spoken in Xs", "stopped" | 4229, 4711, 4193 | voice.js:141,177-185 | same | secs shown "2.0s" where WPF showed "2s" for whole seconds (trivial) |
| 20 | Reply state for a missing Kafka voice / SAPI failure | none (silent; default voice used, exit not read) | voice.js:180-183; voice.rs:267-273; wspeech.rs:43-48 | better | "spoken in Xs, Windows voice" + warn feedback; "not spoken" + "Kafka could not speak: ... Kafka Doctor (Health tab) can find out why." test `outcomes_by_exit_code` (voice.rs:389); app.yml:138-151 (exit 10/11/12) |
| 21 | Feedback "Speaking with <engine>..." / "Speaking..." in state colour | 4232-4233 | voice.js:142 | same | |
| 22 | Feedback "Spoken in Xs" (ok colour), "Speech stopped" (muted) | 4715-4716, 4198-4199 | voice.js:179-181,188 | same | shot: "the feedback does not say the speech stopped" |
| 23 | Feedback "Greeting name saved as '<name>'" (ok colour) | 4343-4344 | main.js:272, voice.js:125-127 | same | plus "Greeting name cleared" (exe allows an empty name) |
| 24 | Chat scrolls to the newest bubble | 4182 | voice.js:263 | same | smooth unless reduced motion |
| 25 | Chat scrollbar thumb in muted ink, 0.5 / 0.85 hover | 1214-1250 | voice.css:41-43 | same | |
| 26 | Clear while speaking: line can still be stopped | 4283-4289 (bubble detached, proc kept) | voice.js:184-187 | same | shot "Clear while she speaks" scene |

##### Quick tests

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 27 | Label "QUICK TEST" | 1260 | voice.js:70 | same | `role=group` labelled: better for a11y |
| 28 | Raid callout: "Kill {skull} first, then {cross}. <name>, you tank the adds." | 4352 | voice.js:18 | different | with no name saved: "...You tank the adds." (row 5) |
| 29 | Thunderfury: "Did someone say [Thunderfury, Blessed Blade of the Windseeker]?" | 4353 | voice.js:19 | same | shot checks the spoken text |
| 30 | Pull timer: "Pulling in three, two, one. Pop lust on pull!" | 4354 | voice.js:20 | same | |
| 31 | Guild whisper: "Hey <name>, ready check is up. Drop a feast when you zone in." | 4355 | voice.js:21 | different | "Hey, ready check..." with no name (row 5) |
| 32 | Chip style | 1262-1269 | voice.js:71; kit.css:222-228 | different (decided) | modern controls (2026-12-11) |

##### Composer

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 33 | Capsule radius 23, padding 16,4,4,4, well fill, hairline | 1279-1280 | voice.css:74-79 | same | |
| 34 | Focus hairline turns accent (#5EE1FF) while the box has the keyboard | 2862-2864 | voice.css:81 (`:focus-within`) | same | also lit when Stop/Speak hold focus; hover edge added (voice.css:80); forced-colors outline (voice.css:93-94): better |
| 35 | Placeholder "Type a line for Kafka to say, then press Enter", cyan caret, 12 px, 36 high | 866-899, 1287-1289 | voice.js:59-62; voice.css:82-87 | same | `sr-only` label + `aria-keyshortcuts`: better |
| 36 | Line length | no limit | voice.js:60 (maxLength 2000); speech.rs:22,36 | better | keeps the speak command line small; test `lines_are_trimmed_and_capped` |
| 37 | Enter speaks (empty: nothing), box cleared, focus kept | 4273-4280, 4293-4297 | voice.js:216-231 | better | ignores Enter during IME composition (`isComposing`) |
| 38 | Up / Down walk history, caret to end, Down past newest clears | 4298-4313 | voice.js:232-246 | same | shot: "Up does not bring back the last line", "Down past the newest line does not clear the box" |
| 39 | History: every spoken line (typed, greeting, quick tests), no duplicate of the last | 4209-4212 | voice.js:135-136 | same | |
| 40 | Esc stops speech anywhere in the window (only while speaking) | 4265-4270 | voice.js:94-99 | same | shot: "Esc left the reply saying ...", "Stop is still enabled after Esc" |
| 41 | Stop button: red square, tooltip "Stop speaking (Esc)", disabled until speaking | 1290-1294 | voice.js:63-66,146,197 | better | aria-label; focus returns to the composer when Stop disables under the keyboard (voice.js:196) |
| 42 | Speak button "SPEAK" with play icon, tooltip "Speak this line (Enter)" | 1295-1300 | voice.js:67 | same | |
| 43 | Composer gets focus at start and when the Voice tab opens | 5401, 2915 | main.js:86-90; voice.js:113-115 | better | arrow keys in the tab bar keep focus on the tab bar (ARIA tabs) |
| 44 | Footer hint "Up: history   Esc: stop" | 1852 | app/ui/index.html:111 | same | aria-hidden (keys are on the input) |
| 45 | Name field Enter returns focus to the composer | 4348 | main.js:287-292 | same | on the Voice tab; on other tabs the open tab takes focus |

##### Speaking (process, voice, stop)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 46 | Test line spoken in a separate hidden process through SAPI with the Kafka voice | 4235-4249 (`powershell.exe -EncodedCommand`, `SAPI.SpVoice`) | voice.rs:102-131 (`True Kafka TTS.exe --speak --voice <name> --text <line>`, CREATE_NO_WINDOW app.rs:122-126); main.rs:14; voice.rs:278-300; wspeech.rs:24-51 | different (decided) | PHASE2_PLAN decision 9. Bridge DLL loads only in the speak process. tests `the_command_line_round_trips`, `only_the_first_argument_starts_the_speak_mode`, `exit_codes` (speech.rs:146-215); app.yml:138-151 |
| 47 | Voice chosen by name (`GetDescription() -eq $VoiceName`), else Windows default voice | 4241-4243 | wspeech.rs:43,54-74 | same | token default value, case-insensitive, trimmed; test `an_unknown_voice_is_not_found` |
| 48 | SAPI flags | `Speak(text)` default flags (XML autodetect) | wspeech.rs:45 `SPF_IS_NOT_XML` | better | a line starting with `<` is read as text, not SAPI markup |
| 49 | Voice name from registry: `HKLM\SOFTWARE\KafkaTTS\TokenKey` (default SpokenPlayers_kafka) -> `HKLM\...\Speech\Voices\Tokens\<key>` default value (default "Spoken Players Kafka") | 100-105 | settings.rs:38-54; speech.rs:17-19 | same | |
| 50 | PlayerName read HKCU then HKLM; saved to HKCU | 95-98, 4336-4338 | settings.rs:26-35; voice.rs:61-81 | same | name cleaning `Get-CleanPlayerName` (4317-4326) -> health.rs:215, test `player_names_are_cleaned_as_the_wpf_app_does` (except empty stays empty, row 5) |
| 51 | A new line stops the line being spoken first | 4206 | voice.rs:107-110 | same | previous reply marked "stopped" (voice.js:168-186) |
| 52 | Stop kills the speak process | 4190-4201 | voice.rs:134-137,186-199 | same | TerminateProcess; exit code 1 maps to "stopped" (speech.rs:89-118) |
| 53 | X button stops speech, then hides | 4253, 4997 | main.js:135-143 | same | |
| 54 | Alt+F4 / system close: Hide-AppWindow stops speech | 5361-5366 -> 4997 | host.rs:603-611 -> host.rs:583-598 | different | exe hides to tray but the line keeps playing. See Gaps. |
| 55 | Quit / installer exit / window closed stop speech | 5164, 5177, 5371 | voice.rs:257-265 (RunEvent::Exit) | same | |
| 56 | End of line detected | animTimer 65 ms, only while visible (4710-4718) | voice.rs:207-248 (thread, 65 ms, even while hidden) | better | WPF left "speaking..." until the window was shown again |
| 57 | After a spoken line, status refreshed (Update-LiveStatus) | 4718 | voice.js:189 (`api.refresh()`, not after Stop) | same | runs once even when hidden (one /health call) |
| 58 | Speak start failure | none | voice.js:157-161 | better | "Kafka could not speak: <why>", reply "not spoken" |

##### Speech meter (her level -> threads, equaliser, portrait glow)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 59 | Peak meter on the speak process's own audio session, default speakers until found, lookup every 3rd read | 4481-4597 (C# `KafkaAudio.Meter`) | wspeech.rs:93-213 | same | test `the_meter_reads_a_level_or_says_there_is_none` |
| 60 | Meter built async (C# compile); flutter until ready; build error noted | 4599-4630 (Test-SpeechMeter) | voice.rs:335-373 | n/a | native COM, nothing to build; meter is there from the first tick |
| 61 | Broken meter -> -1 -> flutter | 4507-4513 | wspeech.rs:120-139 (3 failed lookups -> None) | same | exe tolerates a transient device switch before giving up |
| 62 | Get-SpeechLevel: <0.004 -> 0.1+0.05 sin(0.2t); sqrt(peak)*1.2; no meter -> flutter | 4638-4649 | speech.rs:124-133 | same | test `level_follows_the_meter` (speech.rs:218) |
| 63 | Tick 65 ms | 4669 | speech.rs:25; voice.rs:237 | same | |
| 64 | Level read only while the window can be seen | animTimer under Add-HeroTimer (4750) | voice.rs:228-235 (window_seen every 8 ticks), main.js:328 | same | |
| 65 | Set-HeroVoice smoothing (up 0.55, down 0.2 per tick), off when animations are off | 2658-2670 | stage.js:462-466, 593-596 (C7) | same | time-constant form of the same rise-fast/settle-slow |
| 66 | Equaliser while speaking: 3+(3+15L)(0.5+0.5 rand), opacity 1 | 4683-4686 | main.js:331-334 | same | reduced motion: rest heights |
| 67 | Portrait glow 0.8+0.2L while speaking | 4677-4678 | main.js:330 | same | |
| 68 | CI shot reads the meter once (`ui-info: speech meter ...`) | 4650-4660 | none | n/a | WPF CI plumbing; exe meter is tested by the win test in row 59 |

##### Hidden window / carried caret item

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 69 | Composer keeps keyboard focus (caret) while the window is hidden or minimised | WPF caret stops when the window deactivates | main.js:155-174 (`wake(false)`), host.rs:583-586 (`w.hide()` only) | unverified | No code blurs the box or stops the caret. See "Caret" below. |

##### Mock and states

| # | Feature | WPF source | Exe | Status | Evidence / note |
|:--|:--|:--|:--|:--|:--|
| 70 | Every voice command answers in ready/loading/piper/offline | (`-PreviewState`) | mock.js:71-106,183-200 | same | `default_voice` and `failed` outcomes are never produced by the mock, so their words are not in any shot |

#### 2. Caret (carried item, PHASE2_DECISIONS.md, 2026-12-14)

- Nothing blurs `#speak-input` or hides its caret on hide. On `visibilitychange` or the host's `app://visibility`
  "hidden", `main.js:161-174` `wake(false)` only adds `body.is-asleep`, calls `hero.pause()`, clears the poll
  timer and stops the sheen/logo pulses. `sysstats.js:49-50` and `models.js:230-231` only stop their own polls.
- `body.is-asleep *` sets `animation-play-state: paused` (kit.css:279), which does not touch the native caret
  blink. `caret-color: var(--cyan)` (voice.css:84) is never changed.
- The host's `hide_main` (host.rs:583-598) calls `w.hide()` and emits `app://visibility`; it does not move
  WebView2 focus. Minimising (host.rs:617-621) is the same.
- `grep '\.blur()' app/ui` finds nothing. The only blur is in the CI test: `lifecycle.ps1:319` focuses the
  composer, hides to the tray, measures WebView2 CPU for 20 s (line 329, asserts < 1% at 332), then
  `lifecycle.ps1:335` blurs and measures again (line 338) for comparison.
- So in Chromium the caret blinks on while hidden. Whether WebView2 stops it (the hidden host window loses
  activation) has not been seen in a log yet: the run that includes this measure (49298655752) was still
  going while this was written. If the focused figure is above the unfocused one, the fix is one line in
  `wake(false)`: `if (document.activeElement && document.activeElement.matches('input, textarea'))
  document.activeElement.blur()` (and remember it to focus it again in `wake(true)`).

#### 3. Gaps

1. Row 54, Alt+F4 / system close keeps speaking. It matters: the window disappears and a line goes on with no
   Stop button in view. WPF's Hide-AppWindow stopped it. Owner C2 (host) / C3. Fix: call `voice::stop_current()`
   (make it `pub(crate)`) from `host::hide_main`, which serves X, Alt+F4 and `hide_to_tray`.
2. Row 12, no welcome bubble at start. Minor: the WPF intro line told a new player to press Enter or use Play
   greeting. Owner C3. Fix: add the same Kafka bubble in `mount()` (no voice, no state), or keep the empty hint and
   record it as a decision.
3. Rows 5, 16, 28, 31, no example-name fallback. A player with no saved name hears "Hi there", sees "You" on bubbles,
   and the raid/whisper tests drop the name. This is arguably better, but there is no dated decision. Owner C3.
   Fix: log a decision in PHASE2_DECISIONS.md (recommended), or restore a fallback.
4. Row 18, server up with no voice: the feedback is grey, not accent. Cosmetic. Owner C3. Fix: none needed; it is
   documented in health.rs.
5. Row 7, Play greeting before the first status: nothing is spoken (WPF spoke the offline greeting). Edge case of a
   second or so. Owner C3. Fix: fall back to `checking` greeting text from `#greeting-text`.
6. Row 69, the caret item is still open: measured in CI but no result recorded yet. Owner C8. Fix: read the two
   "measure: hidden to the tray" lines from the windows job and blur on hide if focused > unfocused.
7. Row 70, the mock never returns `default_voice` / `failed`, so those messages are not in any shot. No effect on
   players. Owner C3. Fix: a `?speech=missing|fail` mock mode and a shot check.

#### 4. Bugs spotted

1. Esc or Stop before `speak` answers can be lost. Where: voice.js:201-204, voice.rs:102-137. Both are async
   commands on separate threads. If `stop_speaking` takes `CURRENT` before `speak` stores the new line,
   `stop_current()` finds nothing and returns false, then the line starts and plays. The UI stays on
   "speaking..." with Stop enabled, so a second press works. When: Enter then Esc within a few ms, or a quick
   test then Esc. Fix: if `current.id === null`, mark a pending stop and send `stop_speaking` once `speak`
   answers (voice.js:149-150), or pass the id to `stop_speaking`.
2. Alt+F4 keeps speaking (Gap 1). host.rs:603-611 goes to `hide_main` without stopping the line; only the X
   button's JS (main.js:136) stops it.

### Host lifecycle and tray (C2)

Scope: `install/helper-ui.ps1` 1-126, 4928-4937 (timers), APP block 4940-5368, 5368-5447, the `install/common.ps1`
functions they call, and `tray-helper.ps1` (what the WPF Restart runs). Exe: `app/shell/src/{main,host,tray,smoke}.rs`,
`commands/app.rs`, `app/ui/tray.html`, `js/tray.js`, `app/core/src/{paths,launch,supervise,tray,health}.rs`,
`core/src/win/*`, `tauri.conf.json`, `capabilities/`. Branch the C8 branch. Read only.

Paths: `host` = app/shell/src/host.rs, `tray` = app/shell/src/tray.rs, `ctray` = app/core/src/tray.rs,
`win/` = app/core/src/win/, `LC` = app/shell/tests/lifecycle/lifecycle.ps1 (Windows CI, test-hooks build).

#### 1. Parity table

##### Start, arguments, one app (helper-ui.ps1 1-126)

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 1 | `-StartMinimized` (logon task): start in the tray | helper-ui.ps1:21, 5438-5442 | host:59-69, host:416-422 | better | Also takes `--minimized`, `/minimized`, `-Minimized`. No window and no WebView2 at all until opened (WPF built the window and paused the hero). Test `host::tests::minimized_from_the_logon_task`; LC "started minimized: no window on screen", "no WebView2 at all until the app is opened" |
| 2 | Mutex `Local\KafkaTTS-App`, initially owned | helper-ui.ps1:30-33, common.ps1:1029 | win/instance.rs:48-70 | same | Elevated holder (access denied) counts as second. Tests `instance::tests::one_app_and_its_two_events`, `phase1_names::the_names_match_common_ps1`; LC "one app process" |
| 3 | Second start sets the show event (not with `-StartMinimized`), exits | helper-ui.ps1:34-41 | host:320-334, win/instance.rs:80-86 | better | Retries 3 s while a first app is still making its events. LC "a second start ends", "exits 0", "the first app shows its window", "a second start with --minimized shows nothing" |
| 4 | Fallback for a pre-show-event app: focus a `powershell` window titled `True Kafka TTS*` | helper-ui.ps1:42-56 | none | n/a | Pre-0.12 WPF apps only; the 0.13 installer removes earlier kits first (Decisions, Versions) |
| 5 | Mutex skipped in a screenshot run (`KAFKA_UI_SHOT`) | helper-ui.ps1:31 | main.rs:19-27 (`--smoke-test`) | n/a | CI plumbing |
| 6 | AppUserModelID `TJX.TrueKafkaTTS.VoiceStudio` | helper-ui.ps1:61-68 | host:34, host:322, win/notify.rs:17-21 | same | Set before any window. Not set in a smoke run. No test (taskbar icon/grouping is a live check) |
| 7 | AppRoot: repo checkout, else `%ProgramFiles%\KafkaTTS` | helper-ui.ps1:71-79 | host:114-117 (exe folder); host:895-901 (`<dir>` or `<dir>\install`) | different | Kit tools are found only if C6 installs the exe in the kit folder. No player effect if so |
| 8 | `-Port` param, else `HKLM\...\KafkaTTS\Port` | helper-ui.ps1:13, 89-92 | host:123-125, win/settings.rs:59-69 | same | No CLI port (only tests passed `-Port`); DWORD or string. Test `settings::tests::the_hosts_flags_round_trip` (reads without failing) |
| 9 | PlayerName HKCU, then HKLM, default to an example name | helper-ui.ps1:93-98 | win/settings.rs:26-29, commands/voice.rs:62-67 | different | No default: an unnamed player gets "Hi there". C3 area; likely deliberate (no real names in code) but not in a decision |
| 10 | TokenKey (HKLM, default `SpokenPlayers_kafka`), voice name from the token | helper-ui.ps1:99-104 | win/settings.rs:38-53 | same | `settings::tests::the_voice_has_a_name_and_a_key` |
| 11 | `-VoiceName`, `-PlayerName`, `-PreviewState`, `-PreviewVoice` params | helper-ui.ps1:14-20 | app/ui/dev/mock.js, tools/shot_app.js `--state` | n/a | Preview/CI plumbing |
| 12 | Window title `True Kafka TTS by TJX`, 1224x700, centred, minimise only | helper-ui.ps1:109-118 | tauri.conf.json `windows[0]` | same | Frame look (rounded, transparent) is C3; not audited here. LC finds the window by this title |
| 13 | Logs folder `%LOCALAPPDATA%\KafkaTTS` | helper-ui.ps1:86 | core/src/paths.rs:27-39 | same | `paths::tests::under_local_appdata`, `falls_back_to_home` |

##### Timers

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 14 | Live health poll 3500 ms (UI + tray + supervision, always) | helper-ui.ps1:4935-4937, 5359 | host:44, host:491-526 (host thread, always); ui/js/main.js:21 (page, only while visible) | better | Same interval; the page stops polling while hidden. LC "the exe is idle in the tray (<1% CPU)", "hidden: the page calls nothing on the host" |
| 15 | Update check every 30 min | helper-ui.ps1:4929-4932 | none (commands/update.rs is empty) | missing | C6 |
| 16 | App-event timer 400 ms (exit first, then show) | helper-ui.ps1:5340-5357 | host:345-374, win/instance.rs:90-99 | better | Blocking wait, no polling; exit wins over show. `instance::tests::one_app_and_its_two_events` |

##### Log and server start (APP block, common.ps1)

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 17 | `Write-AppLog`: `app.log`, `yyyy-MM-dd HH:mm:ss text` CRLF, moved to `app.log.1` past 200 000 bytes | helper-ui.ps1:4963-4973 | core/src/paths.rs:84-102, host:201-207 | better | Same rule; one line per call (newlines flattened), serialised across threads. `paths::tests::the_log_rotates_past_200_kb`, `utc_stamps` |
| 18 | Server owned only in real use (`appOwnsServer`) | helper-ui.ps1:4961 | main.rs:29 (`!smoke`) | same | |
| 19 | `Start-AppServer`: reset the 5 min and 20 s, start, log `starting the server (<why>): <how>` / `nothing could start it` | helper-ui.ps1:4975-4984 | host:640-674 | better | Per-way failures logged too; no start after Quit (checked under the lock). LC "app.log: the server started directly" |
| 20 | `Start-KafkaServerDirect`: clear flag + `restarts.txt`; base pythonw with `__PYVENV_LAUNCHER__`, hidden; else token `StartCommand`; else task | common.ps1:1082-1116 | core/src/launch.rs:127-154, host:649-726, win/settings.rs:73-87 | better | Same order and values; server spawned suspended inside a kill-on-close job (decision 8). `launch::tests::the_base_interpreter_comes_from_pyvenv_cfg`, `started_on_the_base_interpreter_as_the_venv`, `then_the_start_command_then_the_task`, `start_commands`; LC "runs as the venv", "sys.executable is the venv pythonw", "one server process", "child is in the server's own job" |
| 21 | `Get-BasePythonw` (`pyvenv.cfg` home lines) | common.ps1:1062-1075 | core/src/launch.rs:178-195 | same | tests above |
| 22 | `Clear-LoadTries` in `Get-LogDir` (honours `KAFKA_TTS_LOG_DIR`) | common.ps1:575-600 | core/src/paths.rs:71-73 | different | Exe ignores `KAFKA_TTS_LOG_DIR` (dev/test override only; no player effect). `paths::tests::the_quit_flag_is_set_and_cleared` |
| 23 | Server process = `python*` with `kafka_server.py` in its command line | common.ps1:1077-1080 | core/src/launch.rs:209-212, win/process.rs:115-122 | same | `launch::tests::server_processes_by_name_and_command_line`, `process::tests::finds_a_process_and_its_command_line` |
| 24 | Server in a Job Object; killing the app kills server + worker | none (WPF left it running) | win/job.rs:31-98, host:714-724 | different (decided) | Plan decision 8. `job::tests::*` (3); LC "the server ends with the killed app", "the server's child ends too (nested jobs)" |

##### Window show / hide, balloon

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 25 | `Show-AppWindow`: hide menu, show, un-minimise, activate, topmost flip | helper-ui.ps1:4986-4994 | host:556-580 | better | Makes the window on first open. LC "the show event shows the window again", "restores the minimised window", "the page is told it is shown" |
| 26 | `Hide-AppWindow` stops the line being spoken | helper-ui.ps1:4996-4998 | host:583-587; ui/js/main.js:134-142 | different | Only the page's X button calls `stop_speaking`. Alt+F4 / taskbar "Close window" (CloseRequested, host:606-617) hides with the line still playing. See Bugs B2 |
| 27 | First hide: balloon "True Kafka TTS is still running" / "Kafka's voice keeps working in WoW. Click the tray icon to open the app; right-click it to quit.", 6 s, no icon; `TrayHintShown`=1 | helper-ui.ps1:4999-5009 | host:588-597, ctray:11-12, win/notify.rs:43-62, win/settings.rs:99-101 | better | Same words; flag read at start (WPF re-read at each hide); a balloon that fails is retried next hide. No test shows the balloon (live check) |
| 28 | Balloon click opens the app | helper-ui.ps1:5331 | tray:134-150, win/notify.rs:74-103 | same | Depends on tray-icon 0.27's callback message (6002), pinned. No test |
| 29 | X / Alt+F4 hide to the tray; close only on quit, shot, or no tray icon | helper-ui.ps1:5361-5367 | host:603-617 | same | No tray: closes and leaves the server running (job released). LC tests only `hide_to_tray` (the page's X), not a real WM_CLOSE |
| 30 | Minimised counts as hidden for motion | helper-ui.ps1:2718-2724 | host:618-622 | same | LC "the page sleeps while minimised" |

##### Tray icon

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 31 | Icon from `kafka_ring_<colour>.png` at 32 px, cached; app icon if missing | helper-ui.ps1:5011-5029 | tray:32-104, ctray:129-163 | better | PNGs embedded (never missing); alpha-weighted downscale. `tray::tests::the_icon_is_scaled_down_by_averaging` |
| 32 | Starts grey, tip `True Kafka TTS` | helper-ui.ps1:5316-5322 | tray:107-116 | same | |
| 33 | Colour per poll: green / amber / red (grey before an answer) | helper-ui.ps1:5044-5053 | host:504-507, tray:177-183 | same | Set only on change |
| 34 | Tip `True Kafka TTS: ` + Kafka is ready / Kafka is resting, VRAM free / Kafka's Piper backup speaks / the voice server is off / the voice has a problem / checking; cut to 63 | helper-ui.ps1:5031-5042 | core/src/health.rs (`tray_tip`), tray:186-191 | different (decided 2026-12-15: the tip names the TTS server's state, e.g. "TTS server ready", "TTS server offline") | `ctray::tests::every_tray_tip_fits_in_63_characters`, `health::tests::tray_tip_fits_windows`, `checking_is_grey` |
| 35 | Left click opens, right click opens the menu (mouse up), errors to app.log | helper-ui.ps1:5323-5330 | tray:118-132 | same | No Windows test clicks the icon (live check) |
| 36 | No tray icon: log `no tray icon: ...`, window shown even when minimised | helper-ui.ps1:5333-5337, 5438 | host:385-391, 416 | same | Untested |
| 37 | `Remove-TrayIcon` (Quit, installer, exit) | helper-ui.ps1:5146-5152 | tray:194-204 | same | Removal is queued to the main thread right before `app.exit`; that it runs first is unverified (a leftover icon would vanish on hover anyway) |

##### Supervision

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 38 | Server down 20 s and not started in the last 5 min: start again (`it was not running`) | helper-ui.ps1:5054-5062 | core/src/supervise.rs:44-55, host:514-520 | better | Adds a 10 s guard so a Restart that has not listened yet is not doubled (host:48, 643). `supervise::tests::*` (6). No Windows test kills the server and waits for the restart |
| 39 | Opening the app: clear flag, log `True Kafka TTS opened[ in the tray] (pid N)`, start the server if down (`the app opened`) | helper-ui.ps1:5388-5395 | host:399-414, host:515-516 | same | LC "opening the app clears the quit flag", "app.log: opened in the tray", "opening the app after Quit clears the flag" |
| 40 | A running server not started by the app is adopted (not started again) | helper-ui.ps1:5394 | host:515 | same | LC "a running server is not started again (adopted)" |

##### Tray menu window

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 41 | Own glass window: frameless, transparent, topmost, not in taskbar; card radius 14, padding 8, margin 10, drop shadow | helper-ui.ps1:5207-5228 | tray:229-249, ui/css/tray.css:16, ui/tray.html:16-21 | same | Plan decision 7. Shots `tools/shot_app.js` tray-<state>.png |
| 42 | Header `TRUE KAFKA TTS  ·  ALPHA 0.x.y` (name alone with no version) | helper-ui.ps1:5291-5292 | ctray:16-22, host:147-152 | same | Version read once (installer closes the app first). `ctray::tests::the_menu_reads_as_the_wpf_one`; LC "the tray menu has its 8 items" |
| 43 | Status dot + state line (one line, ellipsis at 196 px) | helper-ui.ps1:5230-5246, 5293-5294 | ui/tray.html:18, ui/css/tray.css:22-36, tray:262-272 | better | Two lines then clamped; dot glows in the state colour |
| 44 | State line copies the window's, incl. transient `Restarting Kafka server...` | helper-ui.ps1:5293, 4374 | tray:264-270 (last poll) | different | Minor: a menu opened mid-restart shows the last polled line |
| 45 | Items: Open True Kafka TTS (bold), Test voice, Restart/Start TTS server (decided 2026-12-15), Free VRAM now, Check for updates, Run Kafka Doctor, Open logs folder, rule, Quit True Kafka TTS | helper-ui.ps1:5250-5275 | ctray:27-92 | same | Restart/Start from the last answer. `ctray::tests::the_menu_reads_as_the_wpf_one`; LC "says Restart server" |
| 46 | Open → `Show-AppWindow` | helper-ui.ps1:5250 | tray:412 | same | |
| 47 | Test voice → `cmd /d /c "Test Kafka Voice.cmd"` in AppRoot | helper-ui.ps1:5251-5255 | tray:413, host:895-925 | same | New console; logs when missing |
| 48 | Restart/Start server → main Restart button → hidden `tray-helper.ps1 -Action Restart|Start` (Stop-KafkaServer + Start-KafkaServerDirect); window line `Restarting Kafka server...` amber; resets the 5 min | helper-ui.ps1:5256-5261, 4369-4380, tray-helper.ps1:26-28 | tray:414-419, host:776-796 | different | In process, in the job (decision 8). The host emits `app://server` (host:42, 780-794) but nothing in app/ui listens, so the window shows no "Restarting..." for a tray restart. Bugs B3 |
| 49 | Free VRAM now → POST `/unload` `{}`, 15 s, log `freed the model from VRAM (tray menu)` / `freeing VRAM failed: ...` | helper-ui.ps1:5064-5080, 5262 | tray:420-423, host:799-811 | same | Via `server_api` (guard-safe headers). No test |
| 50 | Check for updates → show window + `Start-UpdateCheck -Manual` | helper-ui.ps1:5263 | tray:424, host:943-946 | missing | Host emits `app://check-updates`; no page listener (C6 not started). Bugs B1. Owner C6 (+C2 for B1) |
| 51 | Run Kafka Doctor → `Kafka Doctor.cmd` | helper-ui.ps1:5264-5268 | tray:425, host:895-925 | same | |
| 52 | Open logs folder → Explorer on `%LOCALAPPDATA%\KafkaTTS` if it exists | helper-ui.ps1:5269-5273 | tray:426, host:928-940 | same | |
| 53 | Quit True Kafka TTS → `Invoke-AppQuit` | helper-ui.ps1:5275 | tray:427-429 | same | |
| 54 | Menu item error → app.log, never up | helper-ui.ps1:5181-5197 | tray:407-431 | same | |
| 55 | Placed at the pointer inside the work area (any taskbar edge), DPI | helper-ui.ps1:5296-5310 | tray:292-308, 357-388, ctray:107-118 | better | Per-monitor work area and scale (WPF: primary monitor only). `ctray::tests::the_menu_opens_above_the_pointer_on_a_bottom_taskbar`, `..._below_the_pointer_on_a_top_taskbar`, `..._stays_on_a_left_taskbar_and_a_second_monitor` |
| 56 | Takes the focus; hides on deactivate and Esc | helper-ui.ps1:5279-5283, 5311-5313 | tray:385-387, 401-405, host:623-627, ui/js/tray.js:87-92 | same | No test (shots only) |
| 57 | Keyboard in the menu | none (Tab through buttons) | ui/js/tray.js:76-121 | better | Arrows, Home/End, focus follows pointer, no Tab stops |

##### Quit and close

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 58 | Ask while WoW runs (Wow, WowT, WowB, WowClassic, WowClassicT, WowClassicB) unless `QuitWithoutAsking` | helper-ui.ps1:5157-5159, common.ps1:1032-1036 | host:823-836, win/process.rs:141-143, core/src/wow.rs:4-21 | same | Registry read first. `phase1_names::the_names_match_common_ps1`; LC only "no WoW: Quit does not ask" |
| 59 | Question words: "World of Warcraft is running" / "Quitting True Kafka TTS stops Kafka's voice. WoW speaks with the backup Windows voice until you open True Kafka TTS again." / Don't ask again / Keep running / Quit | helper-ui.ps1:5100-5130 | ui/tray.html:23-31 | same | Shot tray-confirm.png |
| 60 | Esc = Keep running, Enter = Quit, drag anywhere | helper-ui.ps1:5121, 5126, 5135 | ui/js/tray.js:87-106, tray.html:24 (drag on title) | same | Tab trapped in the dialog (better); drag only by the title |
| 61 | Modal, topmost, centred on the window (or screen), in taskbar as "Quit True Kafka TTS" | helper-ui.ps1:5083-5098 | tray:311-332, ctray:121-125 | different | Centred on the monitor's work area, not over the window; not modal; not in the taskbar. Minor |
| 62 | Don't ask again → `QuitWithoutAsking`=1 only with Quit | helper-ui.ps1:5137-5142 | host:837-839, win/settings.rs:99-101 | same | `settings::tests::the_hosts_flags_round_trip` (registry); no flow test |
| 63 | Quit: flag, tray icon gone, speech stopped, window hidden, `Stop-KafkaServer`, log `quit: done (N server processes left)`, close | helper-ui.ps1:5154-5170 | host:847-871, voice.rs:257-264 | better | Flag + stop under the server lock (no start can clear the flag). Speech stops only at exit, after the stop wait (B5). LC "Quit ends the app", "leaves the quit flag", "no server process", "the server's child ends with it", "quit: done (0 ...)" |
| 64 | `Set-AppQuitFlag` text | common.ps1:1048-1054 | core/src/paths.rs:60-63 | same | Stamp format differs; only presence matters (launch.py). `paths::tests::the_quit_flag_is_set_and_cleared` |
| 65 | `Stop-KafkaServer`: end task, terminate by command line, wait up to 15 s | common.ps1:474-485 | host:738-764, win/process.rs:126-139 | better | Also terminates the job. LC §3, §5 "Quit ends the adopted server by its command line" |
| 66 | Exit event (installer): log `closing for the installer`, no flag, server left, tray gone, speech stopped | helper-ui.ps1:5172-5179 | host:356-358, 875-889 | same | Job released first. LC §2 (4 checks) |
| 67 | Closed: stop speech, timers, events, mutex, dispatcher | helper-ui.ps1:5370-5383 | commands/voice.rs:257-264 (RunEvent::Exit), process exit | n/a | Plumbing |
| 68 | Message loop, `finally Remove-TrayIcon` | helper-ui.ps1:5436-5447 | main.rs:30-45 | n/a | |
| 69 | Screenshot hook `KAFKA_UI_SHOT` (1600 ms render) | helper-ui.ps1:5403-5432 | tools/shot_app.js, smoke.rs | n/a | Dev/CI tooling |
| 70 | Start-up `Start-UpdateCheck` | helper-ui.ps1:5399 | none | missing | C6 |

##### Installer-side lifecycle functions (common.ps1) that must see the exe

| # | Feature | WPF source | Exe | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 71 | `Get-VoiceStudioProcesses` / `Stop-VoiceStudio`: find the app (powershell + `helper-ui.ps1`), set the exit event, close, terminate | common.ps1:974-1004 | exe answers the exit event (host:356) | missing | The finder matches only powershell running helper-ui.ps1, never `True Kafka TTS.exe`, so an install over a running exe skips the exit event. C6 |
| 72 | `Start-VoiceStudio` (Start menu `.lnk` or helper-ui.ps1) | common.ps1:1006-1026 | none | missing | C6 (shortcut to the exe) |
| 73 | `Register-StudioTrayTask` logon task with `-StartMinimized` | common.ps1:867-883 | exe accepts `-StartMinimized` (host:64) | missing | Task must target the exe. C6 |
| 74 | `start-server.cmd` / `launch.py` honour the flag | common.ps1:497-545 | unchanged; same flag path | same | Decision 6. `phase1_names::the_quit_flag_matches_launch_py` |

#### 2. Phase 1 lifecycle tests and their exe equivalents (plan decision 11)

| Phase 1 test | Exe equivalent | Covered? |
| :-- | :-- | :-- |
| test_app_lifecycle.py::test_one_mutex_for_the_whole_app_and_a_second_start_only_shows_the_first | `instance::tests::one_app_and_its_two_events`, `phase1_names::the_names_match_common_ps1`, LC §1 second start (plain and `--minimized`) | yes |
| ::test_the_tray_icon_lives_in_the_app | `ctray::tests::the_menu_reads_as_the_wpf_one`, `every_tray_tip_fits_in_63_characters`, `health::tests::tray_tip_fits_windows`, LC "8 items" | partial: hide on focus loss / Esc has no test |
| ::test_x_hides_to_the_tray_and_only_quit_ends_the_app | LC "X hides the window to the tray" (via `hide_to_tray`) | partial: no test closes the window for real (WM_CLOSE / Alt+F4) |
| ::test_quit_stops_the_server_and_leaves_the_flag | LC §3 and §5 | partial: the WoW question and `QuitWithoutAsking` are untested (no fake `Wow.exe` run) |
| ::test_the_installer_closes_the_app_without_marking_a_quit | LC §2 | partial: exe side yes; `Stop-VoiceStudio` finding the exe is not (C6) |
| ::test_opening_the_app_starts_the_server_and_keeps_it_running | LC §1, `supervise::tests::*` | partial: "keeps it running" only as a unit test; no Windows test restarts a killed server |
| ::test_the_quit_flag_has_one_name_everywhere | `phase1_names::the_quit_flag_matches_launch_py`, `the_names_match_common_ps1` | yes |
| ::test_one_logon_task_starts_the_app_hidden_and_the_server_task_has_no_trigger | `host::tests::minimized_from_the_logon_task`, LC §1 `--minimized` | partial: task registration is C6, untested for the exe |
| ::test_the_server_starts_on_the_base_interpreter | `launch::tests::*` (base pythonw, order), LC §1 (prefix, executable, one process) | yes |
| ::test_the_app_is_called_true_kafka_tts | tools/tests/test_app_ui_text.py::test_what_the_player_sees_never_says_voice_studio; LC finds the window by title | yes |
| ::test_the_retired_python_tray_steps_aside_for_the_app | `phase1_names` (same mutex name the retired tray opens) | yes (by name) |
| test_launch.py::test_quit_flag_lives_next_to_the_logs | `paths::tests::under_local_appdata`, `the_quit_flag_is_set_and_cleared` | yes |
| ::test_a_server_started_after_quit_exits_at_once_without_taking_the_port | none (server behaviour, unchanged) | no: no exe test that a server start after the exe's Quit exits |
| ::test_direct_python_skips_the_venv_launcher_on_windows | `launch::tests::started_on_the_base_interpreter_as_the_venv`, LC §1 | yes |
| ::test_direct_python_falls_back_to_the_base_executable_named_by_python | `launch::tests::the_base_interpreter_comes_from_pyvenv_cfg` (home lines) | partial: exe reads only `pyvenv.cfg`, as `Get-BasePythonw` does |
| ::test_direct_python_leaves_the_command_alone_when_it_cannot_help | `launch::tests::then_the_start_command_then_the_task` (no base: venv pythonw) | yes |
| ::test_the_worker_is_started_through_direct_python | LC §1 "child is in the server's own job" | n/a (server-internal) |
| ::test_the_marker_name_is_the_same_in_every_script | `phase1_names::the_quit_flag_matches_launch_py` | yes |

#### 3. Gaps

- G1 (missing, C6; B1 is C2): tray "Check for updates" only opens the window; no `app://check-updates` listener and no update check. A player who asks gets nothing. Fix: C6 listens in main.js; C2 makes the host emit after the page is up (B1).
- G2 (missing, C6): 30-minute update timer and the start-up update check. Players miss update banners. C6.
- G3 (missing, C6): `Get-VoiceStudioProcesses`/`Stop-VoiceStudio` cannot find `True Kafka TTS.exe`, so the installer never sets the exit event for the exe and may replace files under a running app. C6: match the exe by path/name, then exit event, then terminate.
- G4 (missing, C6): logon task, Start menu shortcut and `Start-VoiceStudio` still point at helper-ui.ps1. C6.
- G5 (different, C2): Alt+F4 / taskbar Close hides to the tray with a test line still speaking (WPF stopped it). Fix: stop the current line in `hide_main` (host:583) or in the CloseRequested arm.
- G6 (different, C2/C3): tray Start/Restart shows no "Restarting Kafka server..." in the window. Fix: main.js listens to `app://server` and reuses the Restart button's begin/done handling.
- G7 (different, C2): tray menu state line is the last poll's, not a transient restart line. Minor; fixed by G6 if the host also updates its last status.
- G8 (different, C2): the quit question is centred on the monitor, not over the window, and is not modal. Minor; centre on the main window's rect when visible.
- G9 (different, C3): no example default player name (greeting says "there"). Confirm it is intended (hygiene) and log a decision, or restore.
- G10 (different, C2 or C6): exe finds kit tools only in its own folder or `install\`; fine if C6 installs the exe in the kit root.
- G11 (test gaps, C2): no Windows test for the WoW quit question + `QuitWithoutAsking`, the 20 s / 5 min restart of a killed server, a real WM_CLOSE, the tray menu's blur/Esc hide, Free VRAM, or the balloon. The WoW case can run in CI with a renamed copy of any exe as `Wow.exe`; the restart case by killing the stub and waiting about 25 s with a shortened `NOT_STARTED_WITHIN` behind the test-hooks feature, or 5 minutes.

#### 4. Bugs spotted

- B1 host:943-946 `check_updates`: `show_main` makes a missing window on another thread and returns at once, so `emit_to(MAIN, CHECK_UPDATES_EVENT)` goes to no window. After a `--minimized` logon start (the normal case), the first tray "Check for updates" can never check, even once C6 adds a listener; a page still loading misses it too. Fix: record a pending check in HostState that the page reads on load (like `app_visibility`), or emit after `ui_ready`.
- B2 host:35-36 says the frame "stops speaking on hidden", but ui/js/main.js `wake(false)` (161-175) does not stop speech. Only the X button calls `stop_speaking` (main.js:136). Alt+F4 → host:606-611 `hide_main` leaves the line playing while the window is gone (G5).
- B3 host:780-794 emits `app://server` begin/done with no listener anywhere in app/ui (grep: only api/mock). Dead event; the tray Restart gives no feedback in the window (G6).
- B4 commands/app.rs:155-158 `hide_to_tray` calls `host::hide_main` without checking `tray::exists`. If tray creation failed (host:385-391), the page's X hides the window with no tray icon to bring it back; the app keeps running invisibly until a second start. The CloseRequested path (host:610-616) handles this; the command does not. Fix: same check as host:610.
- B5 host:847-871: Quit stops the speaking line only at `RunEvent::Exit` (voice.rs:257-264), after `stop_locked` waits up to 15 s; WPF stopped it first. Fix: call the voice stop at the start of `quit_now`.
- B6 (minor) host:561-570 and tray:347-352: two quick opens before the window exists (double click on the icon, or a show event during the first open) start two `make_main`/`make_menu_window` threads; the second fails with a duplicate label and logs "the window could not be made". Harmless log noise. Fix: an AtomicBool "making" guard.

### Models tab and live readout (C5)

Scope: `install/helper-ui.ps1` Models XAML (1629-1844) and functions 3298-4131, against `app/ui/js/tabs/models.js`,
`app/ui/css/models.css`, `app/ui/js/sysstats.js`, `app/ui/dev/mock.js` (+ `dev/models.json`),
`app/shell/src/commands/models.rs`, `app/core/src/models.rs`, `app/core/src/sysstats.rs`,
`app/core/src/win/sysstats.rs`, `app/core/src/server_api.rs`. Read only; branch the C8 branch.

Abbreviations: `mjs` = app/ui/js/tabs/models.js, `cm` = app/core/src/models.rs, `sm` = app/shell/src/commands/models.rs,
`ss` = app/core/src/sysstats.rs, `wss` = app/core/src/win/sysstats.rs, `sjs` = app/ui/js/sysstats.js,
`mt` = app/core/src/models/tests.rs, `st` = app/core/src/sysstats/tests.rs, `mm` = app/core/tests/mock_models.rs,
`lc` = app/shell/tests/lifecycle/lifecycle.ps1, `shot` = tools/shot_app.js. WPF lines are helper-ui.ps1.

#### 1. Parity table

##### Tab, header, note

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 1 | Tab button "Models", tip "Voice Model Swapper (Ctrl+4)", Ctrl+4 | 1101, 2921 | index.html:70, main.js:122 | same | caption main.js:29 |
| 2 | Opening the tab reads the panel | 2916 | mjs:234-239 `show` -> refreshAll | same | |
| 3 | F5 / refresh re-reads the tab | (RefreshBtn 967 -> Update-LiveStatus) | main.js:125,247 -> mjs:228 refreshAll(true) | better | F5 forces hardware+settings reads too |
| 4 | Tab scrolls (ScrollViewer) | 1632 | frame.css:258-262 `.panel`, models.css:6 | same | shot renders scrolled scenes shot:284,300 |
| 5 | Title "Voice model swapper" + subtitle "Hot-swap Kafka models from Hugging Face. Switching offloads 100% of the old model's VRAM." | 1637-1639 | mjs:152-153 | same | |
| 6 | Note top right, initial "1 active · Piper covers swaps" | 1641 | mjs:149 | same | role=status (better a11y) |
| 7 | Note "Active: <name>" / "Downloading from Hugging Face..." / "1 active · Piper covers swaps" | 3410-3416 | cm:341-347 | same | mt:252 cards_follow_the_server_list |
| 8 | Note "Start server to swap models" when list empty / no answer | 3352-3355 | cm:378, sm:85-95 | same | mt:325 |
| 9 | NEW: "This PC now" card (CPU, GPU, VRAM meters, GPU name, Model + detail) | - | mjs:157-164, 315-339 | different (decided) | PHASE2_DECISIONS.md, 2026-12-11 "Live CPU, GPU and loaded model" |

##### Model cards (GET /models, POST /model, POST /model/delete)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 10 | Card list: WPF fixed 3 XAML cards keyed by `$script:modelIds`; exe one card per entry of `GET /models`, server order | 1645-1733, 3298, 3357-3360 | cm:329-355, mjs:343-359 | different (decided) | 2026-12-14 SoVITS entry: engines are data. mt:201 every_model_the_server_lists_gets_a_card (4th engine) |
| 11 | Before any list read (server off at start) | XAML shows 3 hard-coded cards, Qwen 1.7B "ACTIVE" | no cards, note "Start server to swap models" | different (decided) | cm:359-382; follows #10. Player sees an empty card area offline at first open |
| 12 | Server off after a list was read | cards keep last state, buttons still clickable | last list, buttons "OFFLINE" disabled, tip "Start the server to swap models" | better | cm:359-382, sm:95; mt:325 |
| 13 | GET /models timeout | 700 ms, synchronous on UI thread (3310-3311) | 3 s, off main thread | better | cm:138, sm:84 |
| 14 | Card name, badge, tagline (from server) | 3362-3364 | cm:241-257, mjs:364-369 | same | desc gets a tooltip (better: trimmed text readable) |
| 15 | Badge colours: 1.7B accent, 0.6B muted, Lux ok (XAML) | 1656,1686,1716 | cm:167-178 | same | unknown engines muted (mt:201) |
| 16 | Spec "<vram> GB VRAM · <speed>" + " · <size> GB HF" when not installed | 3365-3367 | cm:245-252 | same | PowerShell number formatting via ps_number (health.rs:479) |
| 17 | Active: raised fill, green edge, "ACTIVE" disabled green | 3377-3383 | cm:268-273, models.css:53 | same | |
| 18 | Downloading: accent edge, button "<pct>%" disabled, bar, text = download_status or "Downloading <name>..." | 3384-3393 | cm:274-289, mjs:376-383 | same | bar min width 8 px in WPF; exe scaleX(pct) (0% invisible; trivial) |
| 19 | Installed: "USE MODEL" enabled, InkHi | 3394-3400 | cm:290-294 | same | |
| 20 | Not installed: "DOWNLOAD" accent; download_error -> "Download error: <e>" warn, bar 0 | 3401-3415 | cm:295-304 | same | mt:252 |
| 21 | Button tooltips: XAML static ("Switch to or download this model" card 0; "Download from Hugging Face and switch live" cards 1-2), never updated | 1670,1700,1730 | cm:233-237 per state ("Kafka speaks with this model now", "Switch to this model live", "Download from Hugging Face and switch live", "Downloading from Hugging Face") | better | tip follows the state |
| 22 | Remove (ghost) shown when can_delete, tip "Delete downloaded model files to free disk space" | 1669, 3375 | mjs:118, 374 | same | |
| 23 | Card click: note "Switching to <id>..." | 3424 | mjs:401 "Switching to <name>..." | better | shows the name, not the id |
| 24 | Card switch POST /model {id}, 4 s blocking | 3326-3349, 3425 | sm:103-106 (20 s, off thread) | better | cm:139 |
| 25 | No answer -> "Server offline - click Start above first" | 3426-3427 | cm:401-406 | same | mt:344 |
| 26 | Server refused (ok false) | WPF just redraws, says nothing | "Could not switch: <error>" bad | better | cm:415-422, mt:344 |
| 27 | After switch: Update-ModelsPanel + Update-LiveStatus | 3429-3430 | mjs:438-444 (cards from answer's `models`, api.refresh, pokeStats) | better | also refreshes the readout |
| 28 | Remove asks first: MessageBox "Delete the downloaded files for '<id>' to free disk space?" Yes/No | 3435-3436 | mjs:412-418 two-press: button "Delete files?" + note "Delete the downloaded files for <name>? Press again to delete." for 4 s | different | no dated decision on dialogs; works by keyboard; 4 s window can lapse. Low impact |
| 29 | Remove POST /model/delete {id}; result ignored, redraw | 3437-3439 | sm:108-121; cm:426-454 "Not removed: <message>" | better | says why (in use, bundled) |
| 30 | Cards re-read on every health poll while on the tab (3.5 s) and while any model downloads even off the tab | 3293-3295 | mjs:254-261 (on each `kafka:status`, only while tab shown and window visible) | different | off-tab download progress not followed by the tab (header DL% still from /health, C3). Lightweight; fine for a player |
| 31 | Poll speeds to 1.2 s while downloading (global `$pollTimer`, header too) | 3409-3415 | mjs:304-311 tab-local 1.2 s timer; frame stays 3.5 s | different | header DL% updates every 3.5 s instead of 1.2 s. Minor |

##### Voice stability (GET/POST /voice-settings)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 32 | Label "VOICE STABILITY", now-text initial "Checking..." | 1740-1743 | mjs:169,176 | same | k-label uppercases |
| 33 | Chips Steady / Balanced / Expressive + 3 tooltips | 1746-1751 | mjs:25-29, cm:515-531 | same | mt:183 the_stability_names_are_the_server_presets |
| 34 | Hint "Qwen models only. A change reloads the voice; Piper speaks until it is back." | 1753 | mjs:170, cm:621 | same | |
| 35 | Chip on = raised fill, accent edge, bright text (Set-ChipRow) | 3657-3667 | models.css:83-89 `aria-pressed` | better | state exposed to screen readers |
| 36 | "Now: <name>" (or "Now: <raw preset>") | 3680-3682 | cm:582-604 | same | mt:372 |
| 37 | GET /voice-settings every 20 s on the tab, 5 s timeout | 3707-3713, 4116 | mjs:279-281, cm:141 | same | |
| 38 | Click: "Setting <name>..."; second click while out "Still saving..." | 3716, 3743 | mjs:475-481 | same | |
| 39 | POST {consistency}, 15 s | 3717 | sm:157-166, cm:142 | same | preset whitelisted in sm:160 (better) |
| 40 | OK: "Reloading the voice as <n>. Piper speaks until it is back." warn / "...resting; the next line wakes it with this." ok / "Voice stability is <n>." ok; then live status | 3723-3734 | cm:634-651, mjs:486-488 | same | mt:397 |
| 41 | Failed: "The server did not answer. Click Start above first." / "Not saved: <err>"; chips back to previous | 3736-3739 | cm:653-673 | same / better | on no answer exe shows the offline rows ("Server offline", no chip) instead of the stale chip |

##### Memory (POST /unload, idle_unload_minutes)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 42 | Label "MEMORY", note initial "Checking..." | 1757-1760 | mjs:171,179 | same | |
| 43 | Button "FREE VRAM NOW", tip "Unload the voice model now. The next line loads it again." | 1768-1770 | mjs:172 | same | btn-caps |
| 44 | Free VRAM: disabled + "Freeing VRAM..."; POST /unload {} 15 s | 3762-3765 | mjs:510-525, sm:185-193, cm:144 | same | |
| 45 | Free VRAM results: "VRAM freed. The next line loads the voice again." ok / "Server offline" / "Could not free VRAM: <err>"; re-read hardware; live status | 3767-3778 | cm:696-704, mjs:515-524 | better | also pokes the readout (model -> none) |
| 46 | "Unload when idle" + chips Never/5/10/30 min with tips | 1772-1778 | mjs:30-35, cm:534-539 | same | |
| 47 | Idle click: "Saving..."; POST {idle_unload_minutes} 10 s; note "Stays loaded" / "Unloads after N idle min"; fail "Server offline"/"Not saved" (bad) | 3745-3758, 3648-3653 | mjs:495-508, sm:169-182, cm:552-558, 676-693 | same | value whitelisted cm:707 (better). mt:438 |
| 48 | Static line "VRAM in use: LuxTTS about 0.5 GB, Qwen 0.6B about 2.2 GB, Qwen 1.7B about 4.2 GB. Piper and the bridge use none." | 1781 | cm:310-325 built from the list ("LuxTTS Turbo about 0.5 GB, Qwen3-TTS 0.6B about 2.2 GB, ...") ; before a list "VRAM in use: Piper and the bridge use none." | different (decided) | engines are data (2026-12-14); mt:201 |
| 49 | Offline: StabilityNow and MemoryNote "Server offline" (muted) | 4106-4111 | mjs:452-460, 282-285 | same | |
| 50 | Tray "Free VRAM now" (same route) | 5065-5078, 5262 | shell/tray.rs:422 -> host.rs:799-802 | same (C2 area) | not audited in depth |

##### This PC (GET /hardware)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 51 | Line initial "This PC: checking..." | 1797 | mjs:185 | same | |
| 52 | Format: "This PC: <GPU minus NVIDIA [GeForce]> <n> GB VRAM · CPU <n> threads · <n> GB RAM · <n> GB free disk"; "(no CUDA)"; "No GPU found" | 3596-3617 | cm:460-498 | same | mt:153 hardware_line_and_settings_words |
| 53 | Read every 60 s on the tab, only online, 15 s timeout | 4114, 3623-3630 | mjs:275-277, sm:198-212, cm:140 | same | |
| 54 | First read fails: "This PC: could not read it just now. It is tried again in a minute." | 3628 | cm:509, sm:206-208 | same | |
| 55 | Offline: WPF shows last known line (Format-HardwareLine $script:hwInfo), or "start the server" if none | 4106 | mjs:272-274 always "This PC: start the server to check it" | different | loses last known hardware while offline; harmless |
| 56 | Search answer's hardware updates the line | 3954-3955 | sm:224-226, mjs:572 | same | |

##### Find more voices (GET /hf/search, POST /hf/download, GET /hf/status, POST /hf/cancel, POST /model)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 57 | Heading "Find more voices" + "HUGGING FACE" | 1792-1795 | mjs:200-201 | same | |
| 58 | Search box, tip "Search text-to-speech models. Leave it empty for the most downloaded. Press Enter to search." | 1803-1806 | mjs:186-189 | better | adds placeholder, sr-only label, max 120 chars (cm:954) |
| 59 | SEARCH button, tip "Search Hugging Face and check each model against this PC" | 1807-1810 | mjs:190 | same | |
| 60 | Enter in box searches | 4072-4075 | mjs:217-222 | same | shot:290-291 |
| 61 | Checkbox "Also show models Kafka cannot use", tip "Models without voice cloning can be downloaded, but Kafka cannot speak with them" | 1812-1813 | mjs:204-205 | same | shot:296-298 |
| 62 | Status initial "Search to see which models run well on this PC." | 1830 | mjs:197, cm:902 | same | |
| 63 | GET /hf/search?limit=20&q=<EscapeDataString> 30 s; "Searching Hugging Face..." + button disabled | 3946-3972 | cm:941-960, sm:218-230, mjs:566-584 | same | mt:474 search_paths_escape_the_query |
| 64 | Search no answer: "The server did not answer. Click Start above first, then search again." bad | 3961-3963 | cm:1032-1039 | same | mt:490 |
| 65 | Search refused: "Could not reach Hugging Face. Check the internet connection and try again." warn, tip = server error | 3964-3967 | cm:1040-1048, mjs:575-576 | same | mt:490 |
| 66 | Status lines: "No text-to-speech models found[ for '<q>']." / "<n> models found. Kafka can speak with <u> of them." / "Kafka can speak with <u> of these models.[ <o> more cannot clone her voice (tick the box to see them).]" / "None of these models can clone Kafka's voice.<more>" | 3933-3941 | cm:979-1002, mjs:547 | same | mt:516 an_empty_search_says_so |
| 67 | Rows: usable first; others only with box ticked | 3922-3930 | cm:973-978, mjs:540-549 | same | shot:293-299 |
| 68 | Row name (tip = repo), fit badge in caps (tip = compat_reason) | 3866-3880 | mjs:559-560, cm:870-871 | same | |
| 69 | Fit: "Needs login" warn / "Runs great" ok / "Runs" accent (tight, cpu_only) / "Too big" bad / "Size unknown" muted | 3802-3812 | cm:722-732 | same | mt:134 fit_badges_and_meta |
| 70 | Meta "author · <w> GB on disk/size unknown · ~<v> GB VRAM/CPU only · licence/license not listed" | 3829-3843 | cm:794-821 | same | mt:26, mt:103 |
| 71 | Note: gated "Needs a Hugging Face login, so True Kafka TTS cannot download it." warn / Qwen Base / LuxTTS "...clones Kafka from refs\kafka_ref_clean.wav." / "Download only: it cannot clone Kafka from her reference clip." | 3845-3852 | cm:824-837 | better | other `native_*` engines get "Kafka can speak with it: it clones her from refs\kafka_ref_clean.wav." (engines as data) |
| 72 | Action: LOGIN NEEDED / ACTIVE / <pct>% / USE / DOWNLOADED / TOO BIG / DOWNLOAD, tones | 3815-3827 | cm:752-791 | same | mt:26, mt:103 |
| 73 | Row button tips: "Switch Kafka to this model" / "Download from Hugging Face" / else the note | 3902 | cm:860-864 | same | |
| 74 | ACTIVE row has green edge | 3858 | mjs:556, models.css:113 | same | |
| 75 | Rows redrawn when the model in use changes | 4123 | mjs:287-289, sm:233-236 | same | |
| 76 | Download click: progress "Checking <repo> on Hugging Face..."; POST /hf/download {repo} 30 s | 3999-4000 | mjs:633-646, sm:239-247, cm:146 | same | repo whitelisted cm:153 |
| 77 | Download started (200/202 ok): "Downloading <repo>...", row marked, fast poll | 4004-4011 | cm:1083-1100 | same | mt:540 |
| 78 | Download could not start: gated "That model needs a Hugging Face login, so True Kafka TTS cannot download it." / 409 "Another download is running. Wait for it, or cancel it, then try again." / "The server did not answer. Click Start above first." / "Download failed: <err>" in the status line | 4013-4027 | cm:1101-1123 correct; mjs:610-611 then overwrites it | different (bug) | see Bugs 1: the message is replaced at once by the result count line |
| 79 | Progress while downloading: "<pct>% · <status or Downloading <repo>...>" accent; rows show <pct>% | 4031-4042 | cm:1139-1159 | same | announce only start/end (mjs:594-608, better a11y) |
| 80 | Download ended: gated text warn / "Download cancelled." muted / "Download failed: <e>" bad / "Download finished. Models Kafka can speak with now say Use." ok; live status | 4044-4058 | cm:1161-1208, mjs:612-615 | better | adds "The download stopped before it finished. Try it again." when no error but repo not installed (cm:1192-1198); mt:581 |
| 81 | HF status polled while a download runs (incl. card downloads via /health downloading_model), 5 s timeout | 4117-4121 | mjs:286, 309, sm:251-258, cm:147 | different | exe only while the tab is shown; end is reported on return (host keeps `watching`) |
| 82 | Cancel button "Cancel", tip "Stop this download"; "Cancelling..."; POST /hf/cancel {} 5 s, then status | 1825-1826, 4063-4069 | mjs:195, 660-664, sm:267-276, cm:148 | better | WPF left Cancel visible after the end; exe hides it when nothing downloads (mjs:607) |
| 83 | Use: "Switching to <name>..."; POST /model {id} 20 s; "Downloading it first. Kafka switches to it when it is ready." / "Switching models. Piper speaks while the new one loads." ok / no answer / "Could not switch: <e>"; live status | 4071-4091 | mjs:622-632, sm:280-283, cm:1227-1239 | better | also pokes the readout. mt:652 |
| 84 | Footer "Kafka speaks with Qwen3-TTS Base and LuxTTS models: they clone her ... so they are Download only." | 1832 | mjs:207 | same | still names two engines (text, not logic) |
| 85 | Reference note "Every model clones Kafka from the bundled clip (refs\kafka_ref_clean.wav). Only one model is loaded in VRAM at a time." | 1839 | mjs:209 | same | |

##### Call machinery

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 86 | One call per kind in flight (Start-StudioCall key) | 3517 | mjs:89-97 `once` | same | |
| 87 | Async calls + 250 ms DispatcherTimer to collect; per-call timeouts | 3497-3499, 3558-3591 | sm:62-72 spawn_blocking; cm:136-149; server_api.rs:187 clamp <= 30 s | n/a | plumbing; same timeouts except #13, #24 |
| 88 | 4xx/5xx JSON body still read (403 gated, 409 busy, 502) | 3576-3581 | cm:114-131 | same | mt:696 call_reads_the_servers_refusals |
| 89 | Get-CallError: server error, "HTTP <code>", exception, "no answer" | 3510-3516 | cm:98-109 | same | mt:671 |
| 90 | ServicePoint connection limit 16, Proxy null | 3524-3528 | server_api.rs:191 one TcpStream per call to 127.0.0.1 | n/a | no proxy, no pool |
| 91 | Headers: guard-safe (Host 127.0.0.1, JSON on POST, no Origin) | 3529-3536 | server_api.rs:231-245 | same | server_api tests :417, :445, :462 |
| 92 | Route whitelist | - | server_api.rs:59-61, 111-120 | better | :523 only_the_app_routes_are_sent |
| 93 | Previews: Get-StudioPreviewReply fixed answers | 3462-3501 | dev/mock.js:46-51, 202-232 + dev/models.json, made by core | better | mm:197 mock answers = what core computes, for ready/loading/piper/offline |

##### Live readout (new, decision 2026-12-11)

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 94 | Strip in the frame on every tab: "CPU <n>%", "GPU <n>% · <used> GB", "Model <name / name, loading / none / offline / checking>" + tooltips | - (WPF header only names the model in the state line, 3231-3248) | index.html:122, sjs:37-121, models.css:130-137 | different (decided) | 2026-12-11 decision; shot:282-283 checks CPU and GPU words |
| 95 | CPU from GetSystemTimes deltas | - | wss:31-40, ss:39-49 | same as decision | st:69; wss test cpu_times_move_forward (Windows CI) |
| 96 | GPU busy from PDH `\GPU Engine(*)\Utilization Percentage` (busiest 3D/compute engine), dedicated memory `\GPU Adapter Memory(*)\Dedicated Usage`, name/total from DXGI; no nvidia-smi | - | wss:22-24, 101-157; ss:157-221 | same as decision | st:99-249; wss:249 gpu_counters_read_and_their_cost (app.yml:112) |
| 97 | Loaded model from /health (no extra server call): ready -> name, loading -> "<name>, loading", idle -> "none" ("VRAM is free..."), else "none" ("...not loaded. Piper speaks."), no health -> "offline" | - | ss:274-312, sjs:45-48 | same as decision | st:262, st:291 |
| 98 | Poll about every 2 s | - | sjs:12, 70-90 (2 s after each reading) | same as decision | ss:24 |
| 99 | Stops when hidden/minimised: page `visibilitychange` + host `app://visibility` -> clearTimeout, then `system_stats_pause` closes the PDH query and forgets CPU times; an in-flight reading pauses in `finally` | - | sjs:49-61, 85-89; sm:303-306; ss:414-422; host.rs:531-543, 579-621 | same as decision | lc:329 and lc:350 assert hidden/minimised page makes 0 host calls; lc:330,351 CPU < 1% |
| 100 | Nothing polls in the tray | - | tray.html loads no sysstats; minimised start makes no main window (host.rs:416-417, made on first show host.rs:556-566) | same as decision | lc:271-280 exe < 1% CPU in tray |
| 101 | Models tab detail: 3 meters (CPU, GPU, dedicated memory "used / total GB"), GPU full name (tip = counter error), model line + detail | - | mjs:157-164, 315-339; ss:346-385 | same as decision | mm (system_stats answers per state) |
| 102 | Readout re-read at once after Free VRAM / switch / Use | - | sjs:124-126; mjs:443, 524, 631 | better | |

#### 2. Gaps

1. #78 download-start failure text is hidden (bug, see below). Matters: a player clicking DOWNLOAD on a model while another
   download runs, or when the server refuses, sees nothing happen. Owner C5. Fix: in `applyProgress` (mjs:604-617) draw
   the view first and set `r.status` after it, or skip `drawView` when `r.status` is set.
2. #28 Remove confirmation is an inline two-press (4 s) instead of a Yes/No box. Low impact; no decision covers it.
   Owner C5. Fix: keep, or name it under the 2026-12-11 "controls go modern" decision in the PR body.
3. #30/#31/#81 the tab follows downloads only while it is shown; the frame does not speed up to 1.2 s during a
   download. Header DL% refreshes every 3.5 s instead of 1.2 s. Low impact, in line with "lightweight". Owner C5 (C3 for
   the header). Fix: none needed; or log it as decided.
4. #55 offline "This PC" line forgets the last reading. Harmless. Owner C5. Fix: keep the last line, as WPF did.
5. #11 offline at first open shows no cards (WPF showed 3 fixed ones). Follows the engines-as-data decision. Owner C5.
   Fix: optional "Start the server to see the models" placeholder card.
6. Tests: of `install/tests/test_models_tab.py`, these have Rust equivalents: `test_result_rows_from_real_search_output`
   (mt:26), `test_installed_usable_model_says_use` (mt:103), `test_hardware_line_and_settings_words` (mt:153),
   `test_the_stability_names_are_the_server_presets` (mt:183, reads backends.py), `test_the_reference_clip_is_named...`
   (partly, mt:46,146,246), `test_new_text_names_the_app_true_kafka_tts` (tools/tests/test_app_ui_text.py).
   Partial: `test_every_new_button_is_wired` (shot only drives search, Enter, the checkbox; no click test for
   stability, idle, Free VRAM, Remove, Download, Cancel, Use), `test_no_call_can_hold_the_window` (spawn_blocking +
   server_api clamp; server_api a_silent_server_times_out), `test_the_tab_calls_each_route` (server_api whitelist only).
   No equivalent: `test_each_route_the_tab_calls_is_served` (nothing checks GET_ROUTES/POST_ROUTES against
   supervisor.py do_GET/do_POST), `test_every_json_field_the_tab_reads_is_written_by_the_server`, and
   `test_idle_unload_and_consistency_go_by_the_server_names` (body keys in sm:105,165,176,243,282 untested against
   supervisor `req.get`). `fixture.json` is static: nothing regenerates or checks it against `server/kafkatts/models.py`.
   `test_the_models_tab_has_its_new_controls` / `_scrolls_and_keeps_its_cards` / `_rows_built_in_code_wear_kit_styles`
   / `_models_panel_refresh_starts_the_extras` are WPF-structure tests (n/a). Owner C5 (or C8). Fix: a core test that
   reads supervisor.py and asserts each route in GET_ROUTES/POST_ROUTES and each body key is served; a Python or Rust
   test that the fixture's search rows match `search_hf_models` output shape; a shot scene that clicks DOWNLOAD (409 and
   gated answers) and Free VRAM.
7. Observation (no owner; server frozen in phase 2): every `GET /models` (each 3.5 s while the tab is visible, 1.2 s
   during a download) and `/hardware` makes the server run `detect_hardware()`, which spawns `nvidia-smi`
   (server/kafkatts/supervisor.py:804-811, hardware.py:38-50,131-134). Same as WPF; the exe's own readout is native as
   decided. Could be cut by reading `/models` only when `/health` changes (model_id, state, downloading_model).

#### 3. Bugs spotted

1. **Download-start errors are overwritten** - `app/ui/js/tabs/models.js:610-611`. `hf_download` failure returns
   `status` (e.g. 409 "Another download is running. Wait for it, or cancel it, then try again.") and `view` with
   `searched: true` (cm:1117-1123; a search always preceded the DOWNLOAD button). `applyProgress` sets `#hf-status` to
   the error, then `drawView(r.view)` -> `drawRows()` (mjs:547) sets it back to "Kafka can speak with N of these
   models." in the same tick. Scenario: a card download (POST /model, 202) is running; the player presses DOWNLOAD on a
   search row; the server answers 409; the progress row hides and the status shows only the count. Same for gated (403),
   no answer, and "Download failed: ...". Core is right (mt:625 passes); the page loses it. Not caught by shot_app (no
   download click).
2. (Minor, not a defect today) `sjs:51` takes the starting visibility from `document.visibilityState` only, unlike
   main.js:158 which also asks `app_visibility`. Safe now because a tray start makes no main window
   (host.rs:416-417); if that ever changes, the strip would poll in the tray until the first host event.

### Hero stage and motion (C7)

Branch the C8 branch (HEAD 64ee65a, C7 #17 and #30 merged). Read only. WPF = `install/helper-ui.ps1`.
Exe paths are relative to the repo. `tools/tests/test_hero_threads.py` was run here: 34 passed.
Abbreviations: `stage.js` = `app/ui/js/hero/stage.js`, `look.js` = `app/ui/js/hero/look.js`,
`threads.js` = `app/ui/js/hero/threads.js`, `hero.js` = `app/ui/js/hero.js`, `main.js` = `app/ui/js/main.js`,
THT = `tools/tests/test_hero_threads.py`, SHOT = `tools/shot_app.js`, LC = `app/shell/tests/lifecycle/lifecycle.ps1`.

#### 1. Table

##### Scenes, data and the tab mapping

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 1 | Tabs to scenes: Voice=studio, WoW=studio_wow, Health=studio_health, Models=studio_models | 2866-2870, 2914 | main.js `TABS`; js/hero/turns.js | different (decided) | WoW, Health and Models are the same. The Voice tab has two scenes that take turns, `studio_penthouse` and `studio` (owner, 2026-12-23): SHOT `scenesTakeTurns`. THT `test_every_screen_of_the_app_has_a_layout_and_its_art_is_staged`. Ctrl+1..4 and arrow keys go through the same `selectTab`. |
| 2 | First scene at start: `Show-Hero 'studio'` | 2784 | main.js `sceneOf`; js/hero/turns.js | different (decided) | The Voice tab's scene whose turn it is: the penthouse the first time (row 1). The `?tab=` query can pick another tab (preview only). |
| 3 | `$HeroSpec` art per scene (mic, finger, exam, runway, desk, walk, balcony) | 1956-1964 | app/ui/heroes/*.json `art`, hero.js `SCENES` | same | All but the desk, which nothing shows since the redesign, and the penthouse (row 1). Only the app's five scenes are in hero.js `SCENES`. |
| 4 | Focus per scene (drift target) | 1957-1963 | heroes/*.json `focus` (0.71,0.22 / 0.76,0.26 / 0.75,0.21 / 0.75,0.14 ...); stage.js:338 | same | Checked all 7 against WPF: identical. |
| 5 | Rings per pose (cx cy rx ry tilt period dir share width) | 1957-1963 | heroes/*.json `threads`; tools/hero_threads.py | better | Body rings refitted from the mask, with a radius profile, `front` weave intervals and limb or prop rings (decision 2026-12-11 "threads intertwine"; 2026-12-14 follow-up). Periods, dirs, shares and widths are the WPF values. THT `test_the_json_is_what_the_tool_makes_from_the_masks`, `test_the_body_rings_hug_her_and_the_runway_has_a_helix`. |
| 6 | Runway: 3 rings | 1963 | studio_models.json: 1 helix | different (decided) | Plan C7 and decisions baseline: "a helix on the runway". THT helix climb test. |
| 7 | Thread rules: far half >= 30% beside her, far-half ends not both inside, near half >= 20% crossing her, no two scenes share a thread | install/tests/test_ui_design.py:338, :364 | THT:91, :106, :239, :296, :331 | better | Adds the weave tests (over and under, arms in front) and a pixel check in the drawn frame: SHOT:195-206 (every body thread >= 50% visible at rest). |
| 8 | Spot (exam heartbeat): `1362 462 15` + tube path | 1962, 2288-2386 | studio_health.json `spot`; stage.js:355-361, :856-886 | same | Beat 1 s, keyframes BEAT_GLOW/SIZE/RING = WPF frames (stage.js:36-38); light length min(70, 0.35*len), ease-in (u^2); still frame shows the light 0.6 of the way and the dot at 0.55. THT `test_the_exam_heartbeat_runs_down_the_tube_to_the_chestpiece`. |
| 9 | Alternates `<id>_altN` and `Get-HeroPick` (random per window, kept); `KAFKA_UI_HERO` | 2540-2560 | none | n/a | The app window's scenes have no alternates (the Voice tab's two take turns, row 1); only `install_alt1` (installer) has one. Nothing a player of the app sees. |
| 10 | `Get-HeroBitmap` cache (6 pictures = 2 heroes) and fallback `kafka_hero.png` | 2018-2046 | stage.js:31 `KEEP_SCENES = 3`, :400-418 | n/a | Art is embedded in the exe (ui-assets.txt). Note: 4 tabs with an LRU of 3 means cycling tabs in order reloads a scene on every change (fetch, decode, 3 texture uploads, 3 blur passes). The WPF cache held 2 heroes, so it reloaded too. |
| 11 | Flat art without mask or clean plate (no threads) | 2445-2467 | stage.js:308-311 -> hero.js:88-114 | different | Exe: a scene that fails to load turns the whole stage into still pictures for good (lens back to the CSS blur). WPF degraded per scene and kept moving. Low impact: the files are embedded. |

##### Layer stack and look

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 12 | Layer order: Plate, Shade, Dust, Aura, Back, Fig, Front, Near, Glitch | 2113 | stage.js:743-799 (plate, shade, far dust, aura, far threads, fig, near threads, spot, near dust), :652 glitch | same | Spot is drawn in the Front layer, as WPF (2385). |
| 13 | Art UniformToFill, right-aligned, centred vertically | 2100-2104 | stage.js:709-713; still picture: frame.css:25-28 | same | Fallback picture is `object-position: 100% 0%` (top), GPU view is centred. At 1224x700 the art is fitted by height, so no visible difference. |
| 14 | Kafka = art through her mask | 2451-2454 | shaders.js FIG_FS (:58-90), stage.js:751-760 | better | Adds a light wrap from the blurred plate and a rim light on her edges (shaders.js:58-60, :83-84). |
| 15 | Shade: outline, offset (26,16), #08000F, 0.45, blur 42 | 2066-2097 | stage.js:28, :778-787 | same | Blurred once at load (`tex.wide`), as WPF BitmapCache. |
| 16 | Aura rim: Silk ink, offset (0,-4), top fade, blur 36 | 2066-2097 | stage.js:791-798 (`u_topFade` 1, inks[0]) | same | |
| 17 | Motes: 18 per scene, seeded by id, every 3rd near (18-48 px, op 0.12-0.26), far 5-12 px op 0.35-0.8, pink/cyan; rise, sway, twinkle | 2240-2274 | stage.js:427-446, :888-900 | different | x range 0.58-0.98 W (WPF 0.54-0.98), so no mote sits behind the glass column's text. No decision; not noticeable. |
| 18 | Threads: faint whole silk (0.28) + glow/tail/body/head runs (0.24, 1, 0.6, 0.1 of share) | 2140-2238 | shaders.js:133-200, stage.js:836-852 | different (decided) | Runs and widths as WPF. The silk is brighter (0.7 line + halo) and the far half is 0.5 not 0.34 (threads.js:9-10): legibility of the weave, decision 2026-12-14 (C7 threads); the decision names only the 0.75 at rest. |
| 19 | Light head start `(0.2 + 0.1*i) % 1` of the ring | 2160-2163 | heroes JSON `phase` 0.2, 0.3, ...; stage.js:421-424 | same | |
| 20 | Tint per state: amber, red, else magenta/cyan; all states except green/amber show red | 1998-2009, 3051 | look.js:17-32, hero.js:122-125, main.js:216-221 | better | Same inks. Exe eases the colour over ~0.25 s (stage.js:599-600). `grey` (checking, before the first poll, core health.rs:78-92) maps to the ready inks, as the WPF start tint `Set-HeroTint 'green'` (2009). |
| 21 | Look at rest vs voice: Threads 0.5+0.5v | 2613-2623 | look.js:54 0.75+0.25v | different (decided) | Decision 2026-12-14 "brightness at rest stays at 0.75". |
| 22 | Glow 0.28+0.72v | 2617 | look.js:55 0.35+0.65v | different | No decision; slightly brighter halo at rest. Not a player issue. |
| 23 | Aura 0.45+0.35v | 2621 | look.js:59 0.3+0.35v | different | No dated decision (comment: "softer, no cut-out outline"). Minor. |
| 24 | Swell 1+0.05v, Speed 0.45+1.4v, Dust 0.6+0.4v, Pulse 1+0.5v | 2618-2620, 2652 | look.js:56-60 | same | |
| 25 | `Set-HeroVoice`: rises fast (k 0.55), settles slow (k 0.2) per 65 ms tick; 120 ms ease; still when animations off | 2658-2670 | stage.js:462-466, :593-596 (tau 0.07 s up, 0.3 s down; back to rest 600 ms after the last level) | same | Level comes from the host (`voice://level`, only while the window is seen: app/shell/src/commands/voice.rs:229-235, :250-254) via voice.js:164-207 and main.js:316-336. No test asserts calm-at-rest values in the exe (WPF had `test_the_threads_are_calm_at_rest_and_follow_her_voice`). |

##### Motion: parallax, drift, scene change, glass

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 26 | Parallax depths Plate 4, Shade 6, Dust 7, Aura/Back/Fig/Front 11, Near 20 | 1969 | look.js:8 `DEPTH` | same | No exe test of the depth order (WPF `test_the_scene_has_depth`). |
| 27 | Mouse tilt: x (p/w - 0.62)*2.4, y (p/h - 0.5)*2, clamp +-1; shift -n*depth, y *0.6 | 2672-2703 | stage.js:226-235, :616 | same | |
| 28 | Parallax polled every 90 ms while awake; eased 900 ms cubic; 0 when the mouse is off the window | 2689-2711 | stage.js:226-238 (pointermove, no polling), :597-598 (tau 0.35 s) | better | No timer. Difference: the exe also centres the tilt when the window loses focus (`window` blur, stage.js:238); WPF used IsMouseOver only. Minor. |
| 29 | Camera drift 1.03 -> 1.075, 27 s each way, each layer +0.002*depth | 2388-2399 | look.js:12, stage.js:611-617 | same | |
| 30 | Scene change: cross-fade 460 ms cubic out; a fast change makes the incoming one whole first | 2562-2611 | stage.js:20, :288-298, :619-630 | same | |
| 31 | Tape glitch: 6 slices, shifts +-(14..60), cyan/magenta scan lines; opacity frames 0.9@80 ms, 0.7@210 ms | 2482-2515 | stage.js:21-24, :449-458, :931-948 | better | Softer (0.6, 0.45) and skipped if the last change was under 1 s ago (WCAG 2.3.1 flashes). |
| 32 | Lens: VisualBrush of the stage, blur radius 26, reaches 30 px past the glass, Border opacity 0.78 | 916-921, 2517-2538 | stage.js:962-1011 (GPU blur sigma 26 css px, 3-sigma margin, saturate 1.5); hero.js:37-43 turns off the CSS backdrop blur; frame.css:33-44 fallback | different (decided) | Decisions 2026-12-11 "Glass stays" (opaque) and "C7's stage turns [the CSS blur] off and draws the blur on the GPU". Strength: CSS blur(26px) is sigma 26, WPF BlurEffect Radius 26 is a smaller sigma, so the exe glass is blurrier (unverified visually against WPF; C3 chose 26px). |
| 33 | `Update-HeroLens` on size change | 2531-2538 | stage.js:247-260 (resize + ResizeObserver on stage and lens) | same | |
| 34 | Stage clipped to the window's 19/20 px rounded corners | 908, decision 2026-12-14 "nicely rounded" | frame.css:7-17 (no radius); tauri.conf.json:24-25 (`shadow: true`, not transparent); no `.transparent(true)` for main in app/shell/src | missing | Owner C3 with C7 for the stage clip. The square frame is player-visible. Frame auditor will list the window itself. |
| 35 | High contrast: (none in WPF) | - | stage.js:120-121, :241-246 (canvas hidden under forced-colors); frame.css:339 | better | |

##### When motion stops

| # | Feature | WPF source | Exe | Status | Evidence / note |
|---|---|---|---|---|---|
| 36 | `Test-HeroMotion`: still when Windows animations are off (ClientAreaAnimation), read once | 2011-2016 | stage.js:119, :164-167, :240 (`prefers-reduced-motion`, live `change`) | better | Chromium derives the media query from the same Windows setting; the exe follows a change without restart. |
| 37 | Still on software rendering (`RenderCapability.Tier` < 1) | 2014 | stage.js:84-89, :122-125 (`failIfMajorPerformanceCaveat`, renderer name), :139 glass to CSS | same | Decision 2026-12-14 (software WebGL). SHOT:309-345 `stillWithoutGpu` (headless SwiftShader: motion still, lens `picture`, long tasks counted). |
| 38 | Watchdog: frames averaging > 33 ms for 2 s drop to 30 fps, then still | decision 2026-12-14 | stage.js:25-27, :519-571 | different | Does not do what the decision says; see Bugs 1 and 2. No test exercises the watchdog (SHOT covers only the software-renderer path). |
| 39 | Screenshot runs (`KAFKA_UI_SHOT`) get a still frame | 2012, 2544 | hero.js:49-64 (`?shot=1`), stage.js:165; probes `__kafkaHero.probe/voice/threads` | same | SHOT:186-206 asserts GPU, not blank, not moving. |
| 40 | Window watched once (StateChanged, IsVisibleChanged): seen = visible and not minimised | 2713-2725 | host.rs:612-622 (Resized -> visibility), :560-603 (show/hide) -> `app://visibility`; main.js:153-174; stage.js:239, :484-486 | same | LC:322-353: hidden and minimised assert 0 frame requests, 0 host calls, WebView2 < 1% CPU; `is-asleep` checked. Runs on a GPU-less runner, so it proves the still path, not the live rAF loop stopping (the code does: stage.js:496-499, :521). |
| 41 | `Suspend-Hero`: stops parallax timer, ring clocks, drift; clears threads and motes | 2750-2766 | hero.js:128-133, stage.js:474-477 | better | Exe just stops the rAF loop and keeps the scene; no rebuild. |
| 42 | `Resume-Hero`: rebuilds the same scene moving | 2768-2781 | hero.js:135-139, stage.js:479-482 | better | Continues where it stood. |
| 43 | A scene shown while hidden starts still | 2585 | stage.js:303-305 (one frame drawn now, no loop) | same | |
| 44 | `Add-HeroTimer`: the 65 ms show timer (equaliser, portrait glow, logo glitch, voice feed) runs only while seen | 2727-2732, 4688-4751 | no timer: CSS animations (frame.css:104-110, :163-170) paused by `body.is-asleep` (kit.css:279); logo glitch is a timed one-shot (main.js:179-204) stopped on sleep | better | No 15 Hz timer at all at rest. |
| 45 | `Add-HeroSpin`: portrait rings 16 s / 11 s, off while hidden, on with animations off | 2734-2740, 2851-2860 | frame.css:104-109 (same periods), paused by kit.css:279; none under reduced motion (kit.css:280-282) | better | WPF kept them spinning with Windows animations off; exe stops them (baseline decision "Motion stops when Windows animations are off"). |
| 46 | `Update-HeroSheen`: sheen 0.9 s every 14 s, collapsed while hidden or animations off | 228-260, 2742-2748 | main.js:179-204 (first after 1.2 s), frame.css:326-338 (`display:none` under reduced motion) | same | |

##### Lightweight checks (owner 2026-12-11, 2026-12-14)

| # | Check | Result | Evidence |
|---|---|---|---|
| L1 | Exactly one WebGL context in the page | pass | Only `getContext` in app/ui: stage.js:86 and :88 (same canvas; the second only if the first returned null). The fallback destroys the context (`destroy` -> `loseContext`, stage.js:1084-1093). Tray (tray.html, tray.js) has no canvas and no `getContext`. LC logs the canvas count (LC:181, :317) but does not assert it. |
| L2 | rAF loops stop while hidden or minimised | pass | stage.js:496-499 (`kick` stops when `asleep`), :521 (`tick` returns), `asleep` = paused or page hidden (:484-486). Other rAF uses: tray.js:62 (two one-shot frames), main.js none. LC:332, :352 assert 0 frames. |
| L3 | Timers stop while hidden | pass (my area) | Pulses cleared (main.js:199-204), health poll (main.js:171), sysstats (sysstats.js:55-61), Models fast poll (models.js:303-306). The hero has no timers except the 3 s context-loss timer (stage.js:210). |
| L4 | Stage frame rate: 60 while busy, 30 at rest | partly | stage.js:524-527. The cap meant for slow machines is broken (Bug 1). |
| L5 | Reduced motion | pass | Stage still (stage.js:165), all CSS animations and transitions off (kit.css:280-282), sheen hidden (frame.css:338), pulses not started (main.js:186), panel entrance skipped (main.js:95), equaliser at the XAML rest heights (main.js:314, :332), voice ignored by the stage (stage.js:463). |

CSS `@keyframes` in app/ui/css (all files searched; health.css, wow.css and tray.css have none):

| Animation | Where | Loop | Paused while hidden | Reduced motion |
|---|---|---|---|---|
| `ring-turn` (outer ring, 16 s; glow ring, 16 s) | frame.css:104, :106, :108 | infinite | yes, `body.is-asleep` play-state (kit.css:279) | off (kit.css:281) |
| `ring-turn-inner` (11 s) | frame.css:105, :109 | infinite | yes | off |
| `glow-breathe` (2.6 s alternate; not while speaking) | frame.css:106, :110 | infinite | yes | off |
| `eq-ripple` (2.55 s alternate, green/amber states only) | frame.css:163-169 | infinite | yes | off (JS keeps rest heights) |
| `panel-in` (0.2 s) | frame.css:265-266 | once per tab change | n/a (finite) | off; main.js:95 also skips it |
| `tjx-base`, `tjx-cyan`, `tjx-mag`, `tjx-tear` (0.26 s burst every 3.77 s) | frame.css:296-324 | one-shot, restarted by a timer | timer stopped (main.js:199-204) | not started (main.js:186) and off |
| `sheen-pass` (0.9 s every 14 s) | frame.css:333-337 | one-shot, restarted by a timer | timer stopped | not started; `.sheen` hidden |
| `bubble-in` (0.185 s) | voice.css:48, :56 | once per bubble | n/a | off |

No SMIL (`<animate>`), GIF or animated image anywhere in app/ui (searched).

#### 2. Gaps

- #38 Watchdog's 30 fps step does not work as decided (Bugs 1-2); no test of the watchdog. Matters on weak GPUs (iGPU laptops) where the stage keeps asking for 60 fps while she speaks or the mouse moves. Owner C7. Fix: gate the whole busy test with `!capped`, judge the cap on busy frames only (or against the target rate), add a unit test with a fake clock.
- #34 Window and stage not rounded (decision 2026-12-14). Player-visible. Owner C3, C7 for the stage clip. Fix: transparent main window, `shadow: false`, 20 px radius and clip on `.window` (the canvas inherits it), hairline and shadow in CSS.
- #22 Glow at rest 0.35 (WPF 0.28) and #23 Aura at rest 0.30 (WPF 0.45): no decision behind them. Not a player problem. Owner C7. Fix: log them in PHASE2_DECISIONS.md with the 0.75 threads ruling, or restore the WPF values.
- #17 Motes x from 0.58 W (WPF 0.54 W). Not noticeable. Owner C7. Fix: note it with the reason, or none.
- #11 A scene that fails to load turns the whole stage into still pictures for good. Low impact (embedded art). Owner C7. Fix: none needed; optionally only that scene falls back.
- #28 Tilt recentres when the window loses focus (WPF: mouse-over only). Minor. Owner C7. Fix: drop the `window` blur listener or accept.
- Tests: no exe equivalent of WPF `test_the_threads_are_calm_at_rest_and_follow_her_voice` and `test_the_scene_has_depth` (look.js values, DEPTH order, drift); LC logs but does not assert one canvas. Owner C7 (C8 for LC). Fix: a small Python text test over look.js, as `test_app_ui_text.py` does, and `Assert-True ($pg.canvases -le 1)` in LC.

#### 3. Bugs spotted

1. **The 30 fps cap gates only the voice term** (stage.js:524-526). `const busy = !this.capped && this.voice > 0.005 || this.voiceTarget > 0 || this.under || now - this.pointerAt < 1500 || ...`: `&&` binds before `||`, so once `capped` is set the stage still runs at 60 fps whenever she speaks (`voiceTarget > 0`), the mouse moved in the last 1.5 s, the tilt is easing, or a fade runs. The comment at :127 says "30 frames a second at most, busy or not". Scenario: a weak GPU averaging 35-44 ms frames is never held to 30 fps while she talks. Checked with a copy of the expression in node: busy is `true` with capped, speaking.
2. **The cap is set on every healthy machine after 2 s at rest** (stage.js:25, :527, :567). At rest a frame is drawn when `now - last >= 31.3 ms`, which on a 60 Hz display is every 2nd vsync = 33.33 ms, and on 144 Hz every 5th = 34.7 ms. The 60-frame mean is then > `CAP_FRAME_MS` (33), so `capped = true` on any display. Today it only makes the voice fall-off run at 30 fps (because of Bug 1), but fixing Bug 1 alone would hold every PC at 30 fps for good after 2 s idle. The two must be fixed together. Node simulation of the tick and watchdog: "60 Hz: capped after 2.00 s at rest, mean 33.33 ms"; "144 Hz: capped after 2.08 s, mean 34.72 ms".
3. (Minor, not a defect for players) `KEEP_SCENES = 3` (stage.js:31) with 4 tabs: going round the tabs in order evicts exactly the scene needed next, so each change re-fetches 3 images, uploads them with mipmaps and runs 3 blurs on the main thread (stage.js:329-366). Keeping 4 (about 4x 3 textures of 1920x1080 plus blurs) would avoid the hitch on tab change at some VRAM cost. Owner C7, judgement call.

### WoW tab, Health tab and updater (C4, #25; C6)

Auditor's scope: `install/helper-ui.ps1` PanelWow (XAML 1308-1429), PanelTools (1434-1626), `Find-WowSpokenPlayers` /
`Update-WowAddonDetection` (3058-3137), `Set-CheckBadge` / `Update-PcHealthChecks` (3138-3212), the tier and pipeline
parts of `Update-LiveStatus` (3212-3298, 2844-2848), the tool / Copy /sp / CurseForge / lexicon handlers (4356-4409),
the updater (950-967, 1126-1147, 4753-4934, 5263, 5399) and `Exit-AppForUpdate` (5172-5179, 5350); `install/common.ps1`
`Get-VoiceChecks` (700-789), version functions (885-972).

Where the exe code is (paths relative to `app/` unless they start with `install/` or `tools/`):

- **C4:** = branch #25's branch @ feff38d (PR #25, open, draft, NOT merged). Read with `git show`.
  Its Windows CI job was green at 5c5dbef (C4 code + C2); at the head feff38d it was still running at audit time.
- **PB:** = the merged phase branch the phase branch @ 64ee65a. On PB the WoW and Health tabs are
  placeholders: `ui/js/tabs/wow.js` and `health.js` only mount an sr-only `<h2>`; `shell/src/commands/wow.rs` declares
  `area_commands![]`; `core/src/wow.rs` has only `PROCESS_NAMES` / `is_wow_exe`; `core/src/checks.rs`, `ui/css/wow.css`,
  `ui/css/health.css` are 1-line stubs. So every C4 row below is "missing on PB, done on C4".
- **C6wip:** = branch C6's branch @ 46518e7 (commits 0885add, 46518e7; unmerged, no PR checked).
  Updater rows say what C6wip has, for the C6 session's benefit; the status is judged on PB, as briefed.

#### 1. Parity table

##### WoW tab: layout and words

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 1 | Tab button "WoW", tooltip "WoW Setup (Ctrl+2)", Ctrl+2 | helper-ui.ps1:1099, 4262 | PB ui/index.html:68; ui/js/main.js:122 | same | C3; aria-keyshortcuts too |
| 2 | Caption "WoW Setup" in the drag bar; hero scene studio_wow | 2895-2916 (Select-HelperTab) | PB ui/js/main.js:27, 102-104 | same | caption + version, see #63 |
| 3 | Heading "World of Warcraft setup" + "Three steps to hear Kafka inside Spoken Players." | 1316-1318 | C4 ui/js/tabs/wow.js:60-63 | same | |
| 4 | COPY /sp button, tooltip "Copy /sp, then paste it into WoW chat", min width 112 | 1321-1325 | C4 wow.js:47-48; css/wow.css:74 | same | |
| 5 | Copy /sp: clipboard "/sp", label "COPIED /sp" for 26 ticks x 65 ms (~1.7 s) | 4357-4362, 4705-4708 | C4 wow.js:15-17, 151-172 | better | 1.8 s; adds green edge (wow.css:76), sr-only announcement (wow.js:166), execCommand fallback (175-189) and a warn toast if the clipboard refuses (160); WPF failed silently |
| 6 | Step 01 number, badge "CHECKING" (muted) before detection | 1353-1357 | C4 wow.js:40, 49; core/src/wow.rs:177-186 | better | number uses muted ink, not faint, for 3:1 contrast on the lit glass (wow.css:86-88) |
| 7 | Step 01 title "Install the addon", text "Install Spoken Players - Chat TTS from CurseForge. If you use the Voicepack, install that first." | 1359-1363 | C4 wow.js:50-51 | same | |
| 8 | CurseForge button "CURSEFORGE", primary, tooltip "Open the Spoken Players page on CurseForge" | 1364-1365 | C4 wow.js:52 | same | |
| 9 | CurseForge click opens https://www.curseforge.com/wow/addons/spoken-players-chat-tts | 4382 | C4 wow.js:14, 80-82 -> shell/src/commands/app.rs:108-113 (open_link), core/src/lib.rs LINKS | better | URL allow-listed (lib.rs test asserts the exact page and refuses look-alikes); error toast on failure |
| 10 | Step 02 "Restart WoW" + its sentence | 1369-1384 | C4 wow.js:67-68 | same | |
| 11 | Step 03 "Pick Kafka" + "Type /sp in WoW chat and select '<voice>'. It is also under Esc > Options > Accessibility > TTS." | 1396-1400, 2844 | C4 wow.js:53, 143-147; core/src/wow.rs:228-232 | same | test `step_three_names_the_voice` |
| 12 | Voice badge (exact voice name in a well), tooltip "The voice to pick in WoW" | 1402-1406, 2845 | C4 wow.js:54, 144-145; css/wow.css:94-99 | better | tooltip also names the voice |
| 13 | Voice name: `$VoiceName` = HKLM token default value of `TokenKey`, else "Spoken Players Kafka" | 98-105 | PB core/src/win/settings.rs voice_name/token_key; C4 shell/src/commands/wow.rs:30 | same | test `the_voice_has_a_name_and_a_key` (win/settings.rs, Windows CI) |
| 14 | Custom pronunciations card: "Custom pronunciations" + "Teach Kafka how to say guild, raid and player names (<YourName> = <how it sounds>) in lexicon.txt. It applies from the next spoken line." | 1411-1428 | C4 wow.js:71-75 | same | |
| 15 | EDIT LEXICON button, tooltip "Open lexicon.txt in Notepad" | 1424-1426 | C4 wow.js:55 | different (decided) | ghost style instead of raised glass: C3 kit controls ("Glass stays, controls go modern", 2026-12-11) |

##### WoW tab: detection (Find-WowSpokenPlayers, Update-WowAddonDetection)

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 16 | Registry `HKLM\SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft` and `...\Blizzard Entertainment\...` `InstallPath` | 3061-3064 | C4 core/src/wow.rs:30-34; core/src/win/wow.rs:11-17 | same | test `roots_are_folders_that_exist` (Windows) |
| 17 | InstallPath trimmed, walked up from `_flavour_` leaf; must exist | 3066-3070 | C4 core/src/wow.rs:62-80, 107-113 | same | test `install_paths_lead_to_the_main_folder` |
| 18 | Usual folders on C: D: E: F: (5 relative paths) | 3074-3080 | C4 core/src/wow.rs:37-44, 83-92, 114-118 | same | test `the_usual_folders_on_four_drives`, `roots_from_the_registry_first_each_once` (dedupe case-insensitive: better than WPF's case-sensitive List.Contains) |
| 19 | Flavours `_retail_ _forever_ _classic_ _classic_era_ _cata_ _anniversary_ _ptr_` | 3085 | C4 core/src/wow.rs:47-55 | same | |
| 20 | Addon = a dir in `<flavour>\Interface\AddOns` matching `Spoken.*Player|SpokenPlayers` (case-insensitive) | 3090-3095 | C4 core/src/wow.rs:123-128, 138-163 | same | tests `spoken_players_folder_names`, `the_addon_found_in_some_flavours`, `an_addon_folder_reached_through_a_link` |
| 21 | Addon found: badge INSTALLED (ok), title "Addon ready", text "Spoken Players is installed (<fl>). Restart WoW...", button "ADDON PAGE" | 3117-3123 | C4 core/src/wow.rs:190-201 | same | test `the_addon_found_in_some_flavours` |
| 22 | WoW only: badge WOW FOUND (warn), "Install the addon", "WoW (<fl>) is here, but...", button "INSTALL ADDON" | 3124-3130 | C4 core/src/wow.rs:202-213 | same | test `wow_without_the_addon` |
| 23 | Nothing: badge ADDON NEEDED (muted), "...Already have it? Go to step 02...", button "CURSEFORGE" | 3131-3136 | C4 core/src/wow.rs:214-224 | same | test `nothing_found` |
| 24 | Detection failure | (none: WPF errors swallowed) | C4 wow.js:113-118 | better | badge "NOT CHECKED" + reason instead of CHECKING for ever |
| 25 | Step 01 text trimmed with ellipsis | 1361-1363 (TextTrimming) | C4 wow.js:138 | better | full text in the row's tooltip |
| 26 | When detection runs: at start (5398), F5 (4264), Refresh button (4256) | 4256, 4264, 5398 | C4 wow.js:86, 91-96, 103-127 | different (decided) | runs when the tab opens and on F5/Refresh while open, never on a timer or hidden ("Lightweight", 2026-12-11). Player sees the same result whenever they look |

##### Health tab: the three voice tiers

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 27 | Tab "Health", tooltip "Bridge & Health (Ctrl+3)", caption "Bridge & Health", scene studio_health | 1100, 4263 | PB ui/index.html:69; ui/js/main.js:28, 122 | same | |
| 28 | Tier cards: "Kafka's voice (GPU)" / "Backup voice (CPU)" / "Auto-wake" with their sentences and dot colours (#3EE6FF->#A855F7, #F5B726, #FF4265) | 1452-1500 | C4 ui/js/tabs/health.js:17-22, 80-85; css/health.css:14-17 | same | |
| 29 | GPU tier sentence "Qwen 1.7B on the NVIDIA GPU. Blue-violet ring." | 1469 | C4 health.js:159-165 | better | names `/health` model_name ("<model> on the NVIDIA GPU...") per PHASE2_DECISIONS.md, 2026-12-14 (SoVITS note). "NVIDIA GPU" stays hard-coded (see gaps) |
| 30 | Live tier raised (ThemeGlassRaised) + "ACTIVE" tag: green->GPU, amber->Piper, red->Auto-wake | 3282-3288 | C4 health.js:118-121, 147-156; css/health.css:12, 18-22 | better | same mapping (PB core/src/health.rs:135-150 colours); adds aria-current and a glow on the live dot |
| 31 | Before the first status (grey): no tier active | 3214 (currentColour grey) | C4 health.js:147-156 | same | grey matches no tier |

##### Health tab: the six checks

WPF's own tab runs a simplified `Update-PcHealthChecks`; the plan (PHASE2_PLAN C4) says the exe does `Get-VoiceChecks`
in Rust, so the exe is stricter than the WPF tab and matches the installer / Kafka Doctor.

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 32 | Card "Windows voice health", summary "Checking this PC..." | 1513-1519 | C4 health.js:87, 105-108 | same | summary is role=status |
| 33 | Rows start with a dash glyph and the XAML labels (incl. "Windows lists Kafka voice") | 1521-1593 | C4 health.js:25-35, 88-96 | same | |
| 34 | Glyph: tick (ThemeOk) / exclamation (ThemeBad), shape carries the result | 3140-3158 | C4 health.js:35, 198-205; css/health.css:39-41 | same | forced-colors handled (health.css:57-62) |
| 35 | Glyph tooltip "Passed" / "Failed: run Kafka Doctor" | 3150, 3157 | C4 health.js:208-211 (row data-tip) | better | tooltip and a visible detail line say what was found and the fix; sr-only "Passed:/Failed:" word and fix |
| 36 | Row 0 "64-bit SAPI registered (WoW)": WPF = token key exists | 3164-3167 | C4 core/src/checks.rs:215-250; core/src/win/checks.rs:60-74 | better | also checks token CLSID = kafka engine and the 5 attributes (Get-VoiceChecks 706-726). Tests `no_token`, `a_token_of_another_engine`, `a_token_without_its_attributes` |
| 37 | Row 1 "Rust COM engine (kafka_sapi.dll)": WPF = file in AppRoot or Program Files | 3169-3173 | C4 checks.rs:252-268; win/checks.rs:77-90 | better | reads the 64-bit COM InprocServer32 path, as Get-VoiceChecks 728-739; says "missing (antivirus...)". Test `the_engine_file` |
| 38 | Row 2 "Authenticode signature valid": Get-AuthenticodeSignature Status = Valid | 3175-3185 | C4 checks.rs:84-134, 270-283; win/checks.rs:94-136 (WinVerifyTrust, no revocation, cache-only) | same | status words mirror PowerShell's; tests `a_signature_windows_does_not_accept`, `an_unsigned_engine`, `trust_words`; Windows `a_signed_windows_file`, `an_unsigned_file` |
| 39 | Row 3 "Per-PC signing cert trusted": WPF = Valid and a signer present | 3180-3181 | C4 checks.rs:284-316; win/checks.rs:142-243 | better | checks the signer thumbprint is in LocalMachine Root AND TrustedPublisher (Get-VoiceChecks 750-760). Windows test `a_certificate_not_in_the_store` |
| 40 | Row 4 "Windows lists '<voice>'": WPF = SAPI.SpVoice GetVoices, description == voice name | 3187-3193 | C4 checks.rs:320-359; win/checks.rs:246-289 (SpObjectTokenCategory SPCAT_VOICES) | better | matches our token id `\Tokens\<key>`, so a voicepack voice with the same name no longer passes; "too many voices" (>60) folded into the detail. Tests `the_voice_list`, `too_many_voices_is_said_but_still_passes`; Windows `windows_lists_its_voices` |
| 41 | Row 5 "WoW allowed to list voices": WPF tests `HKLM:\SOFTWARE\Wine` | 3195-3197 | C4 checks.rs:189-200; win/checks.rs:55 (HKCU `Software\Wine`) | better | WPF looked in the wrong hive; Get-VoiceChecks (783-788) and Blizzard use HKCU. Test `the_wine_key` |
| 42 | Summary "All 6 checks passed" (ok) / "<n> of 6 checks passed. Run Kafka Doctor." (warn) | 3199-3206 | C4 checks.rs:369-387; health.js:213-214 | same | test `a_healthy_pc_passes_all_six`, `nothing_installed` |
| 43 | 32-bit PowerShell warning row (Get-VoiceChecks 763-764) | common.ps1:763 | - | n/a | exe is 64-bit only |
| 44 | Check failure path | (none) | C4 health.js:179-186; shell/src/commands/health.rs:120-123 | better | "The checks did not run: <why>" in warn; "Not checked" per row (see bug B3) |
| 45 | When checks run: start (5397), F5, Refresh | 4256, 4264, 5397 | C4 health.js:122, 126-131, 170-196; shell health.rs:106-113 (spawn_blocking) | different (decided) | on tab open and F5/Refresh while open ("Lightweight") |

##### Health tab: pipeline line and tools

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 46 | "Spoken Players -> 64-bit SAPI 5 -> signed kafka_sapi.dll -> 127.0.0.1:<Port> (Qwen / Piper)" with the installed port | 1597-1599, 2847-2848 | C4 core/src/checks.rs:390-394; shell health.rs:110-112; health.js:98, 137-139, 215 | same | test `the_pipeline_names_the_port`; shows 41729 until the first check answers (gap G7) |
| 47 | KAFKA DOCTOR (primary), tooltip "Check every part of the voice and write a report to the desktop" | 1614-1615 | C4 health.js:39, 100 | same | |
| 48 | Doctor: `cmd.exe /d /c "Kafka Doctor.cmd"` in its folder, from AppRoot or Here | 4393-4397 | C4 core/src/tools.rs:31-38, 66-76, 116-122; shell health.rs:127-153 | better | std's .cmd launch (cmd /d /c, Rust-quoted) in a new console; 4 candidate folders; error toast if missing (WPF silent). Tests `the_cmd_tools_run_in_their_own_folder_with_a_console`; Windows `a_cmd_tool_starts_from_an_awkward_folder` |
| 49 | VOICE CONSOLE: "Test Kafka Voice.cmd", tooltip "Speak a test line the way WoW does and print a short report" | 1616-1618, 4388-4392 | C4 health.js:40; tools.rs:34, 116-122 | same | + success/failure toast |
| 50 | OPEN LOGS: create `%LOCALAPPDATA%\KafkaTTS`, open in Explorer; tooltip "Open the folder that holds the log files" | 1619-1621, 4398-4401 | C4 health.js:41; shell health.rs:134-136; tools.rs:102-110 | same | test `the_logs_open_in_explorer`; Explorer by full path |
| 51 | SIMULATE WOW: `powershell -NoExit -NoProfile -ExecutionPolicy Bypass -File simulate-wow.ps1 -Voice "<voice>"`; tooltip "Drive the voice the way WoW and Spoken Players do, without WoW" | 1622-1624, 4402-4408 | C4 health.js:42; tools.rs:123-143 | same | System32 Windows PowerShell by full path, starts in the script's folder; test `simulate_wow_names_the_voice` |
| 52 | Tool feedback | (none) | C4 health.js:220-227 | better | "Kafka Doctor started: its report goes to the desktop" etc.; error toast names the missing file |
| 53 | EDIT LEXICON: Notepad on `AppRoot\server\lexicon.txt` (or `..\server\lexicon.txt`); silent if missing | 4383-4387 | C4 shell/src/commands/wow.rs:43-50; core/src/tools.rs:79-85, 148-157 | better | notepad.exe by full System32 path, path quoted; warn toast if missing. Test `the_lexicon_opens_in_notepad`, `kit_files_are_looked_for_in_the_install_folder_first` |
| 54 | Tray "Run Kafka Doctor", "Open logs folder" (same tools from the tray) | 5264-5273 | PB shell/src/tray.rs:425-426; shell/src/host.rs:895-941 | same | C2. Note: a second launcher for Doctor (2 candidate folders vs 4 in tools.rs) |
| 55 | Mock answers for wow_setup, edit_lexicon, voice_checks, run_tool in every state | n/a | C4 ui/dev/mock.js:46-91, 262-277 | n/a | previews; `tools/shot_app.js --state all --tab all` renders both tabs in 4 states (exits 1 on console errors) |

##### Updater (C6, in progress; judged on PB)

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 56 | Update button (download glyph) in the drag bar, tooltip "Check GitHub for updates" | 960-966 | PB ui/index.html:124-127 | same (markup) | click fires 'kafka:check-updates' (main.js:145); nothing answers it on PB |
| 57 | Update-ready dot on the button (ThemeOk) | 964, 4836, 4845 | PB index.html:126; css/frame.css:77-81 | missing (C6, in progress) | markup only; C6wip ui/js/update.js:48-52 |
| 58 | Button tooltip "Check for updates (<ch> channel)" / "Update ready: <name> (click to see it)" | 4788, 4837, 4846, 4907 | - | missing (C6, in progress) | C6wip core/src/update.rs:109-111, 147 |
| 59 | Banner card (row 2): dot, title, desc, channel button, DOWNLOAD UPDATE, dismiss "x"; tooltips "Current update channel (click to switch between Alpha and Stable)", "Download and install the newest True Kafka TTS update from GitHub", "Dismiss" | 1126-1147 | PB ui/index.html:83-97 | same (markup) | hidden until C6 wires it |
| 60 | Banner tones: checking/current accent, ready ThemeOk, failed ThemeWarn; edge coloured for ready/failed; DOWNLOAD only in ready | 4792-4802 | PB css/frame.css:241-254 | same (CSS) | needs C6 JS to set data-state |
| 61 | Kit version rule (Get-KitVersion, Format-KitVersion "Alpha 0.x.y", Select-KitUpdate: not draft, kit-*, kit.json asset, stable skips prerelease, later upload wins) | common.ps1:885-972 | PB core/src/version.rs:21-140 | same | shared vectors app/core/tests/version_vectors.json + version_vectors.rs; install/tests/test_version_rule.py; tests `the_built_in_checks_of_version_checks_ps1`, `edge_tags`, `a_non_list_has_no_update` |
| 62 | Installed tag: `kit-version.txt` in install folder(s), else `%LOCALAPPDATA%\KafkaKit\installed.txt` | 4764-4768, common.ps1:909-928 | PB core/src/version.rs:77-88; shell/src/host.rs:147-151 | same | WPF also looks in $Here and its parent (dev checkout only); preview fallback 'kit-v11' is n/a |
| 63 | Version label "VOICE STUDIO  ·  ALPHA 0.x.y" (refreshed on Activated and after each check) | 4776-4779, 4909-4910, 4818 | PB ui/js/main.js:102-104, 426; host.rs:147-151 | different (decided) | "<tab caption>  ·  Alpha 0.x.y": "Voice Studio" never shown (Baseline, Product). Read once (OnceLock), not on Activated: harmless because the installer closes the app first |
| 64 | Channel: `HKCU\SOFTWARE\KafkaTTS\UpdateChannel`, alpha unless "stable"; button shows ALPHA/STABLE | 4770-4774, 4781-4790, 4905-4906 | - | missing (C6, in progress) | C6wip core/src/win/settings.rs:103-112, core/src/update.rs:49-54, update.js:40-46 |
| 65 | Channel button toggles alpha<->stable, saves, then a manual check | 4913-4917 | - | missing (C6, in progress) | C6wip update.js:105-113, shell/src/commands/update.rs:60-65 |
| 66 | Check at start (5399), every 30 min (DispatcherTimer 30 min) | 4929-4932, 5399 | - | missing (C6, in progress) | C6wip update.js:17, 85-97, 137-145: only while the window can be seen (Lightweight decision; WPF also checked while hidden) |
| 67 | Manual check: button, tray "Check for updates" (shows the window), channel change; clears the dismissed tag | 4868-4877, 4912, 5263 | PB host.rs:943-946 emits `app://check-updates`, tray.rs:424 | missing (C6, in progress) | PB shows the window but nothing listens to the event. C6wip update.js:56-60, 100-101 |
| 68 | GET `https://api.github.com/repos/T-J-X/True-Kafka-TTS/releases?per_page=50`, User-Agent, Accept: application/vnd.github+json, TLS 1.2 | 4888-4897 | - | missing (C6, in progress) | C6wip core/src/update.rs:20-27, core/src/win/http.rs:48-60 (WinHTTP, system proxy) |
| 69 | 45 s limit; one check at a time; 400 ms poll of the task | 4854-4866, 4878-4881 | - | missing (C6, in progress) | C6wip CHECK_TIMEOUT 45 s (update.rs:25), single flight + 10 s reuse (shell update.rs:25-30, 104-114). The 400 ms poll itself is n/a (WPF threading) |
| 70 | Banner "CHECKING FOR UPDATES  ·  <CH> CHANNEL" / "Asking GitHub Releases for the newest kit..." (manual only) | 4877 | - | missing (C6, in progress) | C6wip update.rs:97-106 (same words, CSS caps) |
| 71 | Banner "UPDATE READY  ·  <NAME>" / "You have <v>. A fast update from the <ch> channel keeps your voice model and settings." | 4839-4842 | - | missing (C6, in progress) | C6wip update.rs:153-158 changes the sentence to "...Your voice models and settings stay." (no decision; harmless) |
| 72 | Banner "UP TO DATE  ·  <V or NEWEST>" / "Nothing newer is ready on the <ch> channel." (manual only) | 4847-4850 | - | missing (C6, in progress) | C6wip update.rs:162-176 |
| 73 | Banner "UPDATE CHECK FAILED" / "Could not read GitHub Releases just now. Try again in a moment." (manual only) | 4827-4829 | - | missing (C6, in progress) | C6wip update.rs:131-141 (also a non-list answer, e.g. rate limit) |
| 74 | A timed check re-shows "ready" unless that tag was dismissed | 4839 | - | missing (C6, in progress) | C6wip update.rs:153 |
| 75 | Dismiss: hide banner, remember the tag (dot stays) | 4924-4927 | - | missing (C6, in progress) | C6wip update.js:129-133 (also returns focus to the update button) |
| 76 | DOWNLOAD UPDATE: `$PSHOME\powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$env:KAFKA_UPDATE_CHANNEL='<ch>'; $env:KAFKA_KIT_PAUSE='1'; irm .../main/get-kafka.ps1 \| iex"` | 4918-4923 | - | missing (C6, in progress) | C6wip update.rs:198-213, shell update.rs:119-155: identical command, System32 PowerShell by full path, plus an "Update starting" banner |
| 77 | Test hook KAFKA_UI_RELEASES; no automatic check in previews/CI shots | 4870, 4882-4887 | - | n/a | test plumbing; C6wip has KAFKA_APP_TEST_RELEASES behind `test-hooks` (shell update.rs:176-199) |
| 78 | Window Closed: stop the update timer and download | 5374-5375 | - | n/a | WPF threading plumbing |

##### Exit-AppForUpdate (installer's exit event)

| # | Feature | WPF source | Exe (file:line) | Status | Evidence / note |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 79 | `Local\KafkaTTS-App-Exit` checked every 400 ms -> Exit-AppForUpdate | 5345-5352 | PB core/src/launch.rs:18; core/src/win/instance.rs; shell/src/host.rs:345-372 (blocking wait thread) | better | event wait, no polling. app/shell/tests/lifecycle/lifecycle.ps1:358-368 |
| 80 | Log "closing for the installer"; no app-quit.flag; server left running; tray icon removed; window closed | 5172-5179 | PB host.rs:357, 875-889 | same | lifecycle.ps1 test 2 asserts the log line, no flag, server alive and answering |
| 81 | Stop-ActiveSpeech before closing | 5177 | shell/src/commands/voice.rs:257-265 (the voice plugin on `RunEvent::Exit`) | same | `close_leaving_server` ends with `app.exit(0)`, whose `RunEvent::Exit` stops the line (checked by C8; the first read missed the plugin) |

#### 2. Gaps

- G1 (#56-78) Updater not wired on PB: no check, timer, channel, banner states, dismiss or Download update; the update
  button and the tray's "Check for updates" do nothing beyond showing the window. Players get no update prompt. Owner
  C6 (in progress; C6wip has most of it). Fix: land C6wip `update.js`, `core::update`, `commands/update.rs`, `win/http.rs`.
- G2 (#1-55) WoW and Health tabs are placeholders on PB; all their parity lives in PR #25 (C4, open, draft). Until it
  merges a player has no addon detection, voice checks or tools in the exe (the tray still has Doctor and logs). Owner
  C4. Fix: merge #25 once the Windows job at feff38d is green.
- G3 (#81) withdrawn by C8: the voice plugin stops the line on `RunEvent::Exit`, which `close_leaving_server` reaches.
- G4 (#71, C6wip) Ready banner sentence changed ("Your voice models and settings stay.") without a decision. Cosmetic.
  Owner C6. Fix: keep it (the clean reinstall keeps models) or restore the WPF words; note it in the PR.
- G5 (#29) GPU tier says "<model> on the NVIDIA GPU" for any model; a CPU or non-NVIDIA engine would read wrongly once
  engines are data. Owner C4 (later the SoVITS cluster, which reports engines). Fix: drop "NVIDIA" or take the device
  from `/health`.
- G6 (#54) Two Doctor launchers: tray `host::run_kit_cmd` (2 candidate folders) and Health `tools::kit_file_candidates`
  (4). A dev checkout could start Doctor from one and not the other. Owner C2/C4. Fix: tray uses `tools::tool_launch`.
- G7 (#46) The pipeline line shows the default port 41729 until the first voice_checks answer, and keeps it if the
  checks fail. Only differs from WPF when the install chose another port. Owner C4. Fix: seed it from `app_info.port`.

#### 3. Bugs spotted

- B1 withdrawn by C8: `app.exit(0)` raises `RunEvent::Exit`, and the voice plugin (`commands/voice.rs:257-265`) stops the `--speak` child then. A live check of an update during a line stays on the section 10 list.
- B2 C4 ui/js/tabs/health.js:159-165. `showModel` only writes when `model_name` is non-empty and never puts the WPF
  words back, so after the server goes offline the GPU tier keeps naming the last model. Cosmetic.
- B3 C4 ui/js/tabs/health.js:179-186. On a failed re-check rows get `data-level="none"` and "Not checked" for the
  screen reader, but the old glyph path and detail line stay, so a sighted player sees a faint tick with the previous
  run's detail next to "The checks did not run". Only reachable if `voice_checks` errors after a successful run. Fix:
  reset `d` to `MARKS.pending` and clear `.check-detail` there.
- B4 (C6wip, unmerged) ui/js/update.js:115-127: after Download update the banner switches to state `current`, which
  hides the Download button for good; if get-kafka.ps1 fails and the app stays open, the only way back to it is a new
  manual check. Minor; note for C6.
