---
name: kafka-installer-ux
description: Which Koaxia TTS installer runs, its windows and consoles, who is in front. Use before changing them.
---

# Installers and the setup window

Read this before you change which installer runs, what it shows, when its window closes, or which window is in front.
`docs/R3_INSTALLER.md` says what the installer in the exe does, `docs/REDESIGN.md` section 12 is the look, and
`docs/PHASE2_DECISIONS.md` wins over both. Shots, the owner's look rules and accessibility are `kafka-ui-review`.

## 1. Which installer runs when

`InstallerEngine` (`SOFTWARE\KafkaTTS`, HKCU then HKLM) is read by `Get-InstallerEngine` in `get-kafka.ps1` and by
`win::settings::installer_engine` (`install::options::Engine`). Only `rust` is the exe. Anything else is `ps`.

| Entry | `ps` (the default) | `rust` |
| :-- | :-- | :-- |
| The pasted line, `get-kafka.ps1` | PowerShell, download screen, WPF installer | the first two, then `--setup` |
| Download update in the app | PowerShell without a window, then the row above | banner, then `--setup --watch` |
| `install/Install.cmd` in a kit | cmd window, then the WPF installer | the same: it never reads the setting |
| `--install`, `--update`, `--uninstall` by hand | not read | not read |

- **The pasted line is a PowerShell window by design.** `Start-DownloadHud` adds `download-ui.ps1`. Step 7 starts
  `installer-ui.ps1` (WPF) as administrator, and Windows asks first. With `rust` it starts the kit's
  `Koaxia TTS.exe --setup` as the player (a kit with `install\setup-window.txt`): Windows asks when Install is pressed.
- **The app with `ps`:** `sys::run_update` in `app/shell/src/commands/update.rs` starts `powershell.exe` with
  `update::update_args` and `CREATE_NO_WINDOW` (task T4): no console. It has no input, and what it writes goes to
  `update_console.log` in the app's data folder. The player sees the download screen, the WPF installer and the app's
  banner, which says how the script ended when this app is still there (`update::script_end`). Windows asks after the
  download. Closing the download window, or Quit, ends the script (`Script::wait`, `stop_for_quit`).
- **The app with `rust`:** `fetch::start` starts `--update` as administrator, and Windows asks at the click. The app
  opens the kit's window (`fetch::open_window`) and the installer gets `--window <run>`: no console. When
  `fetch::updater()` is `None` (not the installed exe, or a folder others can change), it is the `ps` row again.
- **`--setup` shows no window** as administrator, without WebView2, or when its page says nothing for `PAGE_WAIT`
  (45 s): `win::setup::install_in_console`. `--install` without `--window` opens a console (`console::open`).

The default stays `ps` until the owner says otherwise (`AGENTS.md`). The decision of 2026-12-22 asks first for the
audit's findings fixed, green Windows CI with all three switches on, the owner's live check and the owner's OK. The
PowerShell window in an update ended before that decision, with a change to how `run_update` runs the script.

## 2. Console windows

- Windows makes the console when it starts a console program, before any of that program's code runs. A child shares
  its parent's console unless told otherwise. A GUI program has none until it calls `AllocConsole`. `CREATE_NO_WINDOW`
  runs a console program without a window (Microsoft Learn: "Creation of a Console", "Process Creation Flags").
- So `-WindowStyle Hidden` as an argument of `powershell.exe` hides a window that is there already: it can flash.
  `Start-Process -WindowStyle Hidden` asks for a hidden window from the start (check this on Windows 11).

| Where | Starts | Window |
| :-- | :-- | :-- |
| `commands/update.rs` `sys::run_update` | PowerShell, the pasted line | `CREATE_NO_WINDOW`: none |
| `get-kafka.ps1` `Start-DownloadHud` | PowerShell, `download-ui.ps1` | `Start-Process -WindowStyle Hidden` |
| `get-kafka.ps1` step 7, `ps` | PowerShell: `installer-ui.ps1`, else `install.ps1` | `-Verb RunAs`, the first hidden |
| `common.ps1` `New-InstallerStartInfo` | `cmd.exe /c`, PowerShell, `install.ps1` | `CreateNoWindow` |
| `common.ps1` `Invoke-VoiceTest` | PowerShell, `test-voice.ps1`, by a task | `-WindowStyle Hidden` argument |
| `win/install/console.rs` `open` | the exe's own console | the parent's, else `AllocConsole` |
| `python::hardened`, `python::ran`, `fetch::run_quietly` | Python, pip, curl, tar | `CREATE_NO_WINDOW` |

- Already done: the release exe is a GUI program (`app/shell/src/main.rs`). With `--window`, `run::install` opens no
  console, and `python::hardened` gives what it starts none (`watched::is()`).
- A hidden console that waits for a key waits for ever. `update::update_command` sets `KAFKA_KIT_PAUSE=1`, and
  `get-kafka.ps1` then ends a stop with `Read-Host`. So `run_update` gives the script no input: each `Read-Host` gets
  an end of input and the script ends. Its stop is read from its progress file or from `update_console.log`
  (`update::script_end`, `update::console_says`), and a test holds `get-kafka.ps1` to the lines that are read. A hidden
  program also needs a way to be stopped: here closing the download window, and Quit. Hide any other console only with
  all three of these.
- When a console appears, read its title ("installing, do not close this window" is `console::open`) and the logs:
  `app.log` has "download update: get-kafka.ps1" or "the console installer runs", the updater's `update.log` has
  "no window came for the installer: it opens a console" (none within 15 s).

## 3. Who is in front

Windows' rules (Microsoft Learn, `SetForegroundWindow`), in plain words. A process may take the foreground only when
it is the foreground process, or that process started it, or it got the last input, or nothing is in the foreground,
or the lock time-out has passed (or one of the two is being debugged). Otherwise its taskbar button flashes. A process
that may can hand the right on with `AllowSetForegroundWindow(pid)`. The next input for anyone else takes it away.

- `run::reopen_app` calls `com::open_as_user`: `explorer.exe <the Start menu entry, else the exe>`. `Start-VoiceStudio`
  (`common.ps1`) calls `Open-AsUser`: the same, or a task of the player's (`Invoke-AsPlayer`) when another account
  approved the install. Both run only when the app was open and no window follows the installer, and neither can hand
  on a right by itself: Explorer starts the app.
- Since task T4 the installer's window opens the app, because it is the one in front: `win::front::open_app` (the
  `--setup` window) and `Open-AppInFront` (`installer-ui.ps1`) call `AllowSetForegroundWindow` for any process, start
  the app, and the window goes once the app's is in front (12 s at most).
- Unless Start with Windows is off, step 6 has started the tray task, so the app is in the tray. The reopen is then a
  second start: `host::claim_instance` signals `SHOW_EVENT` and ends, and the first app runs `host::show_window`
  (`show`, `set_focus`, `set_always_on_top` on and off).
- `set_focus` is not polite. In the window library (tao 0.38.0, `force_window_active`) it sends a made-up Alt key when
  Windows refuses, and asks again. `show` in `setup.rs` calls it too. Both can take the foreground from anything.
- Both windows are 1224 x 700 and centred (`begin` in `setup.rs` copies the main window's): one covers the other.

The order at the end is one rule for both engines and both entries (`session::at_the_end`; `Show-InstallDone` and
`Add_Closing` in `installer-ui.ps1`): one window is in front, never two.

1. The app was open and the install left nothing to read: the window opens the app in front and goes by itself.
2. Something to read (a stop, a note): the window stays alone. When the player closes it, or presses Open Koaxia TTS,
   the app opens in front and the window goes.
3. The app was not open: Done stays until Finish, and only Open Koaxia TTS opens the app.
4. The installer does not open the app when a window follows it: `rules::window_follows` (`--window <run>` and a
   live `--setup` process) writes `reopen` to the progress file; `install.ps1 -NoReopen` writes an `Open again:` line.
   A console install opens it as before, but not over a game.

Keep the updater's `--watch <run>` working with earlier kits. When the window itself starts the installer,
`rules::window_run` adds its process id to the run name before the random digits. This includes Try again in a
window that still has its first `--watch`. Each attempt has a fresh name and exactly one window to reopen the app.
In PowerShell, `Complete-Install` collects the last log lines and the exit code once, even when Close beats the timer.
`install/tests/handoff_checks.ps1` drives the real PowerShell handlers with a simulated desktop.

**Hard rule: never take the foreground from a running game.** WoW is known by `wow::is_wow_exe` (`PROCESS_NAMES`),
asked by `win::process::wow_running` (`Test-WowRunning` in `common.ps1`). Installers wait for it only before they
change anything: `run.rs` (`watched::game`), `fetch::wait_for_the_game`, `install.ps1`, step 7 of `get-kafka.ps1`.
The player may start WoW after that, so code that brings a window up for the installer asks first whether the window
in front is the game's (`win::front::game_in_front`, `Test-GameInFront`), and leaves the app in the tray meanwhile:
`front::open_app`, `run::open_again`, `show` in `setup.rs`, `$openAppAgain` in `install.ps1`, `installer-ui.ps1`.
`host::show_window` checks again just before showing a window on a start of the exe, including one already in
the tray. The game may have come forward while WebView2 started. `show_main` answers a direct click in the tray.

## 4. When setup closes

- The screens and their words are `Screen` and `View` in `app/core/src/setup/session.rs`. Never an exit code.
- `over` in `app/shell/src/setup.rs` does what `session::at_the_end` says (section 3). With nothing to read and an
  app to open, the window goes as soon as the app is in front; with no app to open, an update's Done stays `DONE_FOR`
  and exits. Done with amber notes stays. A first install's Done stays until Finish or Open Koaxia TTS.
  Closed while it installs, the window hides: it comes back for a stop or a note, else it exits.
- It never closes on a failure: Stopped keeps the reason, Try again, Close and Show log (`win::setup::log_end`, the
  end of `install-live.log`; "Open the log file" is Notepad by its full path).
- The player sees one window hand over to the next, never a console, and after an update the app (`REDESIGN.md`,
  "When it shows" and "Done"). Setup stays long enough to read "Koaxia TTS is installed", not longer.
- Exit codes are a contract with `get-kafka.ps1` (0, 3, 5; with a window also 4 and 6). It waits with
  `$run.WaitForExit()`, not `-Wait`, so that the app the window opens does not hold it.

## 5. The look

`docs/REDESIGN.md` section 12, "How the window looks", is the spec for `app/ui/installer.html`, `css/installer.css`
and `js/installer.js`. Run `node tools/shot_installer.js` and `node tools/ui_contrast.js --installer`, and look at the
pictures. The PowerShell screens keep their look (decision of 2026-12-23) and their shared KIT and HERO blocks
(`install/tests/test_ui_design.py`). Then `kafka-ui-review`, with `design-critique` and `accessibility-review`.

## 6. Tests, and what only the owner's PC shows

- Linux: `cargo test -p kafka_app_core setup` (the screens and their words) and `install::options::tests`.
- The `windows` job of `.github/workflows/app.yml`: `install/tests/setup_window_checks.ps1` ("the installer it started
  has no window of its own"), `update_checks.ps1` ("the app that was open is closed, and opened again after the stop")
  and `switches_checks.ps1` ("the window is gone: closed, or by itself with nothing to read": it knows `DONE_FOR`).
- `KafkaWindows` (`app/shell/tests/windows.ps1`) knows `Shown`, `Open`, `FrontPid`, `ToFront`, `Visible`, `Consoles`
  (console windows on the whole desktop, whoever hosts them) and `Close`.
  These checks need a Windows desktop and `rustc`. The test builds `app/shell/tests/fixtures/window_probe.rs`
  in temporary storage and runs it with `CreateNoWindow` so the probe cannot add to its own console count.
  Only this test program simulates a key press to give the installer focus. It stays out of the kit.
  `setup_window_checks.ps1` asks which window is in front at the end ("One window in front at the end": a stop that
  stays alone, an update whose window goes, a game in front) and runs Download update without a console: a stand-in
  script that stops in words, one whose download window is closed (the script and what it started are ended), and
  `get-kafka.ps1` itself. A stand-in waits for a file the check writes, never for a time a slow runner could outlast.
  `reinstall_checks.ps1` checks the PowerShell helpers. Most other checks pass `--no-launch`.
- A runner has no Windows question, and its game in front is a file the test build is told of
  (`KAFKA_APP_TEST_GAME_IN_FRONT`): a real game's window is the owner's check.

So these go to the owner, as steps for `docs/ALPHA_TODO.md` section 10:

- [ ] Download update with the app open. Count the windows. Did a text window show, even for a moment? Its title?
- [ ] Windows' question came up in front, not as a flashing button in the taskbar.
- [ ] At the end: which is in front, Koaxia TTS or Setup? Can you type in it at once? How long did Setup stay?
- [ ] The same with the app on a second monitor: where did each window open?
- [ ] Start WoW while the voice test runs: at the end the game is still in front and has the keyboard.

## 7. Safety a change must not lose

- `docs/R3_INSTALLER.md`, "Safety checks kept, and the deferred security items fixed", and `kafka-rust-review`,
  "Windows and unsafe" and "Security". Run `security-review` on any change to how a process starts.
- The `--setup` window never runs as administrator (`win::setup::may_show`), and the installer and the updater never
  start it. The app opens as the player, never with an administrator's rights.
- A program starts by its full path (`sys::system32`, `sys::windows_dir`, `Start-Program`) with a list of arguments,
  never a shell string. The window opens only what it works out itself, never a path from the progress file.

## Not known yet

- Which window is on top at the end, for each row of section 1, on a real PC, and on which monitor both open.
- Whether `Start-Process -WindowStyle Hidden` shows a console for a moment on Windows 11, and whether Windows'
  question comes up in front when `get-kafka.ps1` asks after a long download.
- Whether `com::open_as_user` works when another account approved the install (`Open-AsUser` has `Invoke-AsPlayer`).
- How the app can tell a start by the installer from the player's own click.
