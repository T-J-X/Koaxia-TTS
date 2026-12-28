# R3: the installer in the exe

`Koaxia TTS.exe --install --kit <unpacked kit>` does what `install/install.ps1` does, `Koaxia TTS.exe --uninstall`
what `install/uninstall.ps1` does, and `Koaxia TTS.exe --update` what `get-kafka.ps1` does for the app's Download
update: updates run no PowerShell. Only the first install's one-liner, `get-kafka.ps1`, stays PowerShell (the only
thing a stock PC can start from a line pasted in).

The setting `InstallerEngine` chooses which installer runs: `HKCU\SOFTWARE\KafkaTTS`, then
`HKLM\SOFTWARE\KafkaTTS` (the first one set wins); `ps` or nothing is `install.ps1` (the default until the owner's
live check), `rust` is the exe. It is read by `get-kafka.ps1` (first install and any run of the one-liner) and by
the app's Download update (`app/core/src/win/settings.rs` `installer_engine`).

Code: `app/core/src/install/` (names, the command line, the rules and decisions, `ours`: what in an install folder is the
kit's, the update's download plan; tested on Linux) and `app/core/src/win/install/` (the Windows side: `sys` registry, link-safe files and
permissions; `com` scheduled tasks and shortcuts; `sign`; `procs`; `python`; `steps`; `run` the orchestration;
`fetch` the updater; `step` the test build's `--install-step`).

## An update from the app

1. The player presses Download update. Windows asks **at once**, before anything is downloaded (with get-kafka.ps1 it
   asks after the download): the app starts the installed exe again as administrator with `--update --channel <c>
   --owner <the app's process id>`. It takes nothing that says what to download or from where.
2. That process, the updater, downloads the newest kit on the channel into `%ProgramData%\KafkaTTS\update`, which only
   administrators can change, checks every file against its SHA-256 and unpacks it there. The banner in the app shows
   how far it is, and why it stopped if it did (there is no other window). It stops when the app is closed; what came
   down stays, and the next try carries on from it. It does not start while an installer is at work.
3. It asks the kit's own installer whether it can go ahead: `<kit>\app\Koaxia TTS.exe --install --kit <kit>
   --no-questions [--fast-update] --check` (no window; exit 0 yes, 5 this PC needs the full kit, else the reason on the
   last line it prints). So the new kit decides whether a fast update can keep this PC's Python environment, not the
   old one. On 5 the updater gets the full kit.
4. While World of Warcraft runs, it waits. Then it asks the app, through its progress file, to open the kit's own window
   (below), starts the same command without `--check` but with `--window <run>`, and ends: the installer closes the app
   and installs. When no window comes within 15 s (the app has closed), the installer gets a console instead.
5. At the end the window opens the app again, in front, and goes ("The end", below).

Every kit is unpacked into a folder of its own (`kit\<tag>-1`, `-2`...: an installer that waits for Enter still runs from
its one). A full kit stays there until an install has finished, and the next try uses it again when it is whole and still
the one GitHub has (`unpacked.json`); of a fast update the small archive stays, and is unpacked again. Once a kit is
installed, wherever it came from, the installer deletes all of it (`fetch::forget`; an exe that still runs from a kit is
set aside first).

These arguments and exit codes are a contract between kits: the updater of one kit starts the installer of a later one
(`install::options::installer_args`, `options::tests::what_the_updater_starts_the_kits_installer_with`).

When the installed exe or a folder above it could be changed by other programs (a custom folder inside one the player
owns, such as `D:\Games`), the app does not start it as administrator: get-kafka.ps1 does the update, as with
`InstallerEngine` `ps`, and starts the kit's own exe.

### With `InstallerEngine` `ps`: get-kafka.ps1, without a console

The default still runs `get-kafka.ps1` in Windows PowerShell (`update::update_args`; the script is the one on `main`, and
is not changed for this). Since task T4 that PowerShell has no window (`commands/update.rs` `run_update`): the player sees
the script's download window, then the installer's, and the app's banner. What the hidden script needs from the app:

- **Nothing to type.** Its input is empty, so each question it asks (go on without a drive that is gone, install the same
  version again, Enter after a stop) gets an end of input and it goes on or ends; it never waits for a key nobody can press.
- **Its words are kept.** Everything it writes goes to `%LOCALAPPDATA%\KafkaTTS\update_console.log`, a new file each time.
- **Its end is said in the app, once.** When the script has ended and the app is still there, the app reads how
  (`update::script_end`): the kit is installed (`KOAXIA TTS // DONE`: nothing to say); the newest was installed already
  (the banner says so); the player closed the installer before it began (the script's one sentence); or it stopped. For a
  stop the reason is the one in the script's own progress file when it wrote one, else the `STOPPED:` lines at the end of
  the log (what failed, and "Do this: ..."), else PowerShell's own error when the script did not even come down, else
  what the script said after its last step's title (`update::console_says`; a test holds the script to the lines that
  are read, and the log is read in the console's code page). The banner shows it with Try again. With the app's window out
  of sight the tray says "Update stopped" for a stop (nothing takes the foreground for it). While the script still runs,
  an end its file already names is held back (`update_progress`), so the page hears it once, with the reason.
  A retry ignores the progress file it inherited until the active updater writes a new one. An earlier message
  cannot make a retry look finished or keep Quit from stopping a download.
- **The player can stop it.** The download window is all they see of the script, so closing it ends the script and what
  it started, and the banner says "The download window was closed. What it has is kept for the next try."
  (`Script::wait` in `commands/update.rs`: only while the script's progress file says it is at work, and only when the
  window ended the way a closed one does). The download screen must be a PowerShell child that runs
  `-File ...\download-ui.ps1` with the script's `-OwnerPid`. Held handles keep process ids from being reused
  during the checks. Quit ends the download too (`stop_for_quit`). Once the kit is ready the installer has it.
- **It does not depend on its log.** When `update_console.log` cannot be made, the script runs without one.
- **Before the script has said anything** the banner shows that it is at work (`KitProgress::at_work`), and a second press
  starts no second script.

What stays as it was: Windows asks after the download, the download window and `installer-ui.ps1`, and a kit without
`installer-ui.ps1` (a very old one) still gets the console installer in a console of its own. When the player quits the
app while the script downloads and it then stops, only the log has the reason; the next Download update carries on.

## Before anything changes, and after a stop

`run::prepare` asks everything that can stop an install before the app is closed or a file is touched: the kit is whole
(a kit behind a junction is read from where it is), the folder (also that it can be held where it is), the disk space, the
graphics card, the installer's own temporary folder, and for a fast update whether the Python environment there can be
kept. Exit 5 and exit 3 have changed nothing.

Step 2 then puts the app first, so that a stop leaves one to open, whether it comes from an error, a closed window or a
power cut (there is none only for the moment in which an earlier folder moves, or one others could change is locked):

1. The app, the tray and the server are closed. The app stays closed until the installer ends or stops: it holds the app's
   name (`procs::keep_app_closed`), so one the player opens meanwhile ends again. Nothing has changed yet when the bridge
   DLL turns out to be in use.
2. The old tasks go, an earlier folder moves in (`steps::take_over`), and the folder is locked and held
   (`steps::protect_install_folder`).
3. `kit-version.txt` says `unfinished`, and on its second line which kit is being installed (`steps::mark_unfinished`; in a
   folder others could change, before the Python there goes). That is no version, so the app says "Install not finished" and
   offers that kit again, or a newer one (`version::kit_to_offer`,
   `version::tests::an_unfinished_install_is_offered_its_own_kit_again_or_a_newer_one`). Never an older one: the newest on
   the stable channel may be from long before and could not finish it, so the alpha channel's is offered then.
4. The new app goes in, with its Start menu entry and its place in the tray at logon. Only then the old shortcuts and the
   old kit's code go (`steps::clean`).
5. The rest of the kit follows. The bridge DLL is signed under another name and only then takes the old one's place, so
   WoW always has one it may load. When the folder moves, the DLL goes into the new one first, and the voice names it there
   (`steps::voice_moved`).

No file is written over: each is made beside its place (`X.new`) and put there whole (`sys::make_whole`, and
`sys::write_user_file` in the player's folders). Signing writes in the file itself, so the app and the scripts are
signed in a folder of the installer's own first. The kit's Python is copied to `python.copying`, and only then takes the
place of the one that is there. A stop leaves the old file or the new one, and at most an `X.new` or `python.copying`,
which the next install takes away. What HKLM says of the folders is on the disk before a file moves (`sys::flush_key`),
and what goes to another drive is on that disk before the old one is deleted (`sys::flush_copy`): a power cut loses
neither.

A server that another program started since (by speaking a line) is ended again before the signed files go in, before
the installer replaces `python\` and before it registers its own (`run::close_again`). The Python environment counts as
unfinished (no `.kafka-ok`) from the moment its Python is replaced.

`kit-version.txt` gets the kit's own version only once WoW can use the voice, nothing that is left can stop the install,
and all of it is on the disk (`sys::flush_disk`: a power cut could else leave files of the right size with nothing in
them. For that Windows opens the whole disk; where a guard such as its Controlled folder access refuses, the install
goes on without). After an error before that, the app that is there (else the kit's) gets its entry and its task again
(`run::put_back`) and is opened if it was open; the window says how to try again (Download update in the app, when the
kit is one it downloaded).

Tests: the Rust unit tests (`cargo test -p kafka_app_core`, on Linux and in CI's `windows` job, where the Windows-only
ones run as administrator); `install/tests/update_checks.ps1`, the whole installer and updater on Windows: a full
install with the kit's Python and pip, updates against a stand-in for GitHub (a fast one, one that needs the full kit
over a connection that drops, ones that cannot go ahead), an installer closed at three moments of step 2, an install
that stops part way and its next try, a custom folder in a folder the player owns, and the uninstall from the installed
exe; `install/tests/reinstall_checks.ps1` and `keep_files_checks.ps1`, the same checks run for both engines in CI
(`-Engine ps`, and `-Engine rust`, where each common.ps1 function the checks call is replaced by the test build's
`--install-step` of its Rust port: `rust_steps.ps1`); `install/tests/migration_checks.ps1 -Engine ps|rust`, an update
over a simulated 0.13.3 install (the Koaxia rename's migration), `rust` running the whole `--install`; and
`install/tests/kit_exe_checks.ps1`, with the exe players get: which kit it installs.

## The window

The PowerShell installer still runs its own WPF window on Windows PowerShell 5.1. The foreground grant
belongs to that process. Its `Initialize-FrontCalls` in `install/common.ps1` binds three functions in the
Windows system copy of `user32.dll` in memory, using the .NET Framework. It reads the foreground window
and its process id and grants permission with `AllowSetForegroundWindow`. If policy blocks interop,
opening the app as the signed-in player still works and Windows decides which window comes forward.
The Rust installer makes those calls directly in `app/core/src/win/front.rs`.

`<kit>\app\Koaxia TTS.exe --setup --kit <kit> [--fast-update] [--watch <run>]` is the installer's window
(`REDESIGN.md` section 12): `app/ui/installer.html`, `app/shell/src/setup.rs`, `app/core/src/setup/` (what it shows and
says, tested on Linux) and `app/core/src/win/setup.rs`. It never runs as administrator.

- **Who starts it.** On a first install `get-kafka.ps1`, and the window starts the installer when the player presses
  Install (Windows asks then). In an update the app, for the installer the updater starts (`--watch`). Both only when the kit
  has `install\setup-window.txt`: older kits have no `--setup`. The updater and the installer, which are administrators,
  never start it.
- **What the installer tells it** (`win/install/watched.rs`). With `--window <run>` the installer opens no console and asks
  nothing. It writes where it is to `%ProgramData%\KafkaTTS\install-progress.json`: only administrators can write there, and
  each writing is a whole new file. The window takes nothing from it but text and numbers, and only of its own `<run>`.
- **What the window tells the installer.** Its command line, which the installer checks by its own rules as any other, and
  cancel: the event `Local\KafkaTTS-Setup-Cancel-<run>`, which the player's account may set and nothing more. The
  installer looks at it only before it changes anything.
- **Closed while it installs**, the window hides and waits for the installer. It comes back when the install stopped or
  left something to read.
- **The end: one window in front** (`setup::session::at_the_end`). The app that was open when the install began is opened
  again by the window, never by the installer behind it, and the window goes once the app's window is in front
  (`win::front::open_app`; 12 s at most). That happens by itself when the install worked and left nothing to read; when
  the player presses Open Koaxia TTS; and when the player closes a window that had something to read (a stop, a note), which
  until then stays in front alone, with no app behind it. An app that was not open is opened only by the button.
  Windows lets a program take the foreground only when the one that has it agrees: the window has it, says so
  (`AllowSetForegroundWindow`) and then starts the app, so neither takes anything by force. The installer knows that a window
  follows it from `--window <run>`, which every updater passes already, and from that window's process being there
  (`rules::window_follows`). The updater's window watches `--watch <run>`. For an install the window starts itself,
  including Try again, the run name contains its process id before the 16 random digits. A retry in the same
  window still has the first `--watch` on its command line. For either match the installer writes `reopen` to the
  progress file. Without a window it opens the app itself.
- **A game in front keeps its place.** When the window in front is World of Warcraft's, nothing opens over it by itself:
  the app starts by the clock (`--minimized`) and the window goes; one with something to read stays where it is, and one
  the player had closed comes back in the taskbar, which flashes. The app checks again before showing its window,
  including a second start of one in the tray. A click on the tray icon still shows the app.
- **The PowerShell installer does the same** with its own window (`installer-ui.ps1`): it passes `-NoReopen` to
  `install.ps1`, which then writes an `Open again:` line instead of starting the app; the window opens the app
  (`common.ps1` `Open-AppInFront`) and closes once the app is in front, by the same rule. With a game in front it stays on
  its last screen until the player comes back to it (the app is by the clock already when it starts with Windows).
  A close before the last timer tick still collects the exit code and remaining log before deciding what to open.
- **No window** as an administrator, without the WebView2 Runtime, when Windows cannot make the window, or when its page has
  said nothing for 45 seconds: `--setup` starts the console installer. It ends with the
  installer's exit code (3: closed before anything began). As an administrator it loads DLLs from `System32` only.
- **What the app believes.** It opens the window of an update only when it does not run as an administrator itself, only once
  the updater's folder is one that only administrators can change, and only from a kit in there.
- **When the two lose each other.** An installer that could not make the event says so, and the window offers no Cancel. One
  that is gone without a last word has "ended": the window does not say that it failed. After a try that stopped half way
  it never says "nothing was changed", and never ends with 3.

Tests: `cargo test -p kafka_app_core setup`; `node tools/shot_installer.js` (a picture of every screen, every button);
`install/tests/handoff_checks.ps1` (PowerShell window handlers and a simulated desktop),
`install/tests/setup_window_checks.ps1` (Windows CI: a real install through the window's own buttons, with the game running,
a cancel, a stop half way, and the window closed), and the app's update in `switches_checks.ps1`.

## What is not the kit's stays

An install, an update and an uninstall take away only what a kit put there. `install::ours` tells it by name, also as a
stopped install leaves it (`X.new`, `X.copying`, `kafka_sapi.new.dll`, `removed-<n>-<n>.exe`). A clip, a Piper voice and the
voice model it tells by content as well (`ours::kit_content`: size and SHA-256), because players put their own in the place
of the kit's, by the same name. The voice model is 4 GB, so it is read only where one may go that is the player's
(`ours::kit_model` goes by its size). A copy of the kit's that was stopped has its size too, and ends in zeros
(`ours::half_copy`): it is nobody's own, and no installed voice model either. The names and contents are the ones in
common.ps1, and a unit test holds the two against each other. Everything else in an install folder is the player's or
another program's:

- **Choosing a folder.** One with anything else in it than an install keeps is refused, in Program Files too
  (`folder::install_folder_problem`), unless a kit is in it already, it is the registered one, or it has the kit's own name.
  One that the kit has left, but for a file that was in use, has no kit in it any more. So is one inside the folders of another
  install refused.
- **The kit's files going in.** A clip, Piper voice or model of the player's in the place where the kit's goes is moved
  to `set aside\` in the same folder first (`steps::copy_voice_file`, `steps::set_aside`), a model also when something
  is missing that a voice needs, or when it is saved in parts (`ours::own_model`). Behind a link it stays, and the kit's
  does not go there; when it lacks something, the install stops for it before anything changes
  (`run::own_model_in_the_way`). A `pyvenv.cfg` right in the folder goes there too: the Python in there would follow it
  to another one. So does a file by the name of one of the kit's folders (`models`, say).
- **Whose Python and environment.** Another program may have a `python\` and a `venv\` of its own in a folder it shares with a
  kit, or with what a kit left there. An environment is the kit's by its mark: `.kafka-ok` in a finished one, and
  `.kafka-made`, which this installer puts in one before anything else. What is left of one is too: it has no `pyvenv.cfg` any
  more, as those of conda and of an old virtualenv, but these have a Python in them. One without a mark (install.ps1 has begun
  it) is the kit's only where nothing else is in the folder. That `python\` is the kit's when the kit's environment was made from
  it (`ours::theirs`). It is asked before anything moves or goes (`steps::theirs`). What is not the kit's stays in an earlier
  folder and is named, and is set aside where the kit's own goes (`steps::make_room`).
- **ONNX Runtime and DirectML beside the app** (`onnxruntime.dll`, `DirectML.dll`) are the kit's by content alone
  (`ours::kits_file`, `Test-KitRuntime`): games have files by these names beside their exe. Another program's stays where it
  is, with a warning, and the kit's own is then not put there (`steps::install_runtime`, `Install-KitRuntime`). It is not set
  aside, as that program runs with it. A file with the kit's very bytes goes at an uninstall, whoever put it there. That is
  accepted: the file in ONNX Runtime's package is not the one Microsoft gives out for other programs (the same size, other
  bytes), and a kit shares a folder with another program only where a kit up to 0.13.5 was installed into one. A copy that
  fails only warns: the voice in the exe needs them, nothing else does. `onnxruntime-licenses.txt` is the kit's by name.
- **The old kit's code** goes by name. Other files in `server\`, such as a copy of the lexicon, stay
  (`steps::remove_kit_code`). An environment that is not kept goes after its `python\`, whose owner it names. Half copies of a
  move to here that nothing went on with, up to all the voice models, go too (`ours::half_copies`).
- **A folder others could change** is locked, and code in it that is not the kit's goes to `set aside\`, where nothing runs
  it (`steps::clear_open_code`). So does a file with a second name elsewhere on the disk (a hard link, by which others could
  still change it), with the voice model or the voice engine it belongs to (`steps::set_second_names_aside`).
- **An earlier folder's things** move into the new one, the player's other files in `server\` too
  (`steps::move_earlier_folder`). The old folder is held in place first, and only then asked who could change it
  (`steps::hold_earlier`). What cannot move, or is there twice with something else in it, keeps the old folder. All of
  it is named, and HKLM `MovedFrom` has the next install look into the folder again (`steps::moved_from`), also after a
  move that was stopped half way. Two copies are compared by what is in them (`folder::lost_with`), and one that is, or
  is reached through, a link is none; nor is a folder one of a link, which may be all that leads to the player's voices.
  An install on a drive that is not plugged in is remembered in the same way (`steps::save_install_elsewhere`), and a
  folder that is not there stays known: another disk may have its letter today. So does one whose drive goes away while things
  move out of it. Of several earlier folders each is remembered before the first one moves, in that order: the newest first, so
  what it brings stays, and the same by an older one is named. One file in use keeps back what it belongs to, not every voice.
  To another disk the kit's own model goes first, and what the install can do without only as long as the room that it still needs
  stays free there (`steps::still_needs`): a voice that does not fit stays where it is, and is named. So the free space it asks
  for has no room for the player's voices in it (`steps::room_for`; the script's `Get-RoomFor` counts them). What an earlier move
  has left half copied goes before the first thing moves (`steps::remove_half_copies`).
- **A Python environment and its Python stay together,** whatever a run that was stopped has left where. Without its Python
  an environment would be thrown away, and a fast update brings no other. So both stay when something in the Python, or the
  file that names it (`pyvenv.cfg`), is in use, and the next try moves them. In the install folder itself the installer stops
  when it cannot read that file, before anything goes (`steps::unreadable`). What is left of an environment, or one whose
  Python is gone, does not move: it would take whatever Python is there for its own. In the new folder, half a Python or half
  an environment gives way to a whole one (`ours::whole_venv`), and a Python to the one that the environment names
  (`steps::clear_venv_places`). As soon as a Python has moved, every environment that was made from it is told, also one that
  an earlier run left in another folder (`steps::python_moved`). When either goes, what runs it goes first, so what is left
  of it never passes for a whole one (`sys::remove_tree_in_order`).
- **What is left of an earlier folder** then goes, and last of it the uninstaller and what tells that the folder is the
  kit's (`ours::LAST`: with the bridge DLL and `kit-version.txt`). With a file in there in use they stay too, so the
  next install knows the folder and takes the rest away. A folder that was locked on the way and stays for something of
  the player's needs administrator rights from then on: the log says so.
- **Out of a folder with other things in it,** a game's say, only what has a name of the kit's moves, and models named as
  the installer names one. What else is in `models\`, `piper\`, `refs\` and `server\` may be the game's: it stays, and is
  named.
- **Weights of the player's** in the folder of the kit's voice model make that folder theirs: known by their names, also with
  more behind it (`model.safetensors.bak`), and anything over 10 MB, whatever its name (`ours::other_weights`).
- **An uninstall** takes the folder away whole only when nothing in it is the player's (`ours::players_things`: lexicon
  edits, voice engines, clips, Piper voices and models of their own, weights of their own beside the kit's voice model,
  any other file). Else only the kit's own goes (`steps::remove_kit_parts`), and what stays is named. In an earlier
  folder that an update left, the voice models stay whatever their names: they may be why it was left. When a file in
  use keeps this install's folder, HKLM `InstallDir` still names it; an earlier one goes back into `MovedFrom`. Neither
  passes for a whole kit. One file in use keeps nothing else (`sys::InUse`). An install on a drive that is not there is
  named.
- **Shortcuts and start.** The player's own shortcuts on a desktop stay, and lead to the app where it is now
  (`steps::update_desktop_shortcuts`). The app starts with Windows after an update when it did before
  (`steps::start_with_windows`, HKLM `StartWithWindows` while the installer has the logon task taken away).
- **A first install that stops** goes on in the folder it was to go to, and an uninstall finds it: HKLM `InstallDir` names that
  one before anything is copied there (`steps::known_here`). That one has finished is what `TokenKey` says.

The end of the install names the earlier folders that are still there and what is in `set aside\`, from this run or an
earlier one (`steps::earlier_note`, `steps::aside_note`).

`install/tests/keep_files_checks.ps1` checks this for both installers.

## install.ps1, step by step

| PowerShell (install.ps1) | Rust | Test |
| :-- | :-- | :-- |
| Parameters (`-InstallDir`, `-VoiceName`, `-PlayerName`, `-User`, `-Checkpoint`, `-RefAudio`, `-RefText`, `-Speaker`, `-Port`, `-Python`, `-SkipPython`, `-Standard`, `-NoTask`, `-StartWithWindows`, `-Yes`) | `install::options::parse` (`--install-dir`, `--voice-name`, ... `--fast-update` = `-SkipPython -Yes`); every value cleaned as `New-InstallerStartInfo` cleans it (`rules::clean_arg`), the name as the app cleans it. `--python`, `--ref-audio`, `--ref-text`, `--checkpoint`, `--speaker` and `--standard` only in a test build | `options::tests::*`, `rules::tests::clean_arg_*` |
| `Assert-Admin` | `run::is_admin` (`IsUserAnAdmin`) | reinstall checks run elevated |
| `-InstallDir` default `Program Files\KafkaTTS`, `Get-LinkedInstall` | `folder::resolve_install_dir`: `Program Files\Koaxia TTS`; the old default becomes the new one; a custom folder is kept, unless its disk is gone (`folder::registered_here`). One that an administrator made a link to another drive goes on where it leads (`steps::linked_install`) | `folder::tests::the_install_folder_moves_to_the_koaxia_name_unless_one_was_chosen`, `a_registered_folder_on_a_disk_that_is_gone_is_forgotten`; keep-files checks (both) |
| `Get-PlayingUser` | `steps::playing_user` (the console session's user, WTS) | migration checks (rust): "who plays is who Get-PlayingUser says" |
| Saved player name (HKCU, then HKLM), `Get-CleanPlayerName` | `win::settings::player_name`, `health::clean_player_name` | reinstall checks: "Get-CleanPlayerName cleans as the app does" (both engines) |
| `Global\KafkaTTS-Install` mutex (one installer at a time) | `run::InstallMutex` (the same name: the two engines never run together; the uninstall takes it too) | - |
| `Test-KitManifest` | `rules::manifest_entries` + `run::kit_manifest_missing` | `rules::tests::manifest_lines_are_size_and_path` |
| `Unblock-File` on the kit | `steps::strip_zone` on what is copied into the install folder (never writes in the kit, a folder the player can write) | migration checks (rust) |
| `$checkInstallDir`: drive root, `Get-InstallFolderProblem`, kit inside or around the folder, free space (`Get-RoomFor`) | `run::check_install_dir`, `steps::room_for`, `steps::install_folder_problem` -> `folder::install_folder_problem` (the folder an earlier kit registered and the usual one are taken where they are, as install.ps1 takes them; one only named with `--install-dir` must also be safe from above), and `sys::pin_dir` tried once, on it or on the folder it will be made in | `folder::tests::folder_problems_as_get_install_folder_problem`, `another_programs_folder_is_refused_in_program_files_too`, `a_folder_among_an_installs_own_files_is_found`, `the_registered_install_folder_is_kept_where_the_player_put_it`, `a_new_folder_inside_a_game_that_users_can_change_is_refused`, `steps::tests::the_room_an_install_needs`; reinstall and keep-files checks (both); update checks: "A custom folder" |
| `Get-NvidiaGpus`, memory warning; no NVIDIA card: stop | `run::check_gpu`, `rules::parse_gpu_line`; when nvidia-smi is missing or names no card, `rules::no_gpu_line` on the cards DXGI lists (as `Win32_VideoController`) | `rules::tests::small_parsers`, `no_card_from_nvidia_smi` |
| WoW running: wait | `procs::wow_running` + a console question (Q stops, exit 3); the updater waits before it opens the installer | - |
| Interactive menu | A console question: install now (Y) or cancel (Q, exit 3); `--yes` skips it | - |
| Checkpoint, `Get-CheckpointKind`, `Test-Checkpoint`, reference clip and transcript | `rules::is_repo_id`, `rules::checkpoint_kind`, `rules::checkpoint_problem` | `rules::tests::checkpoints_are_checked_as_test_checkpoint` |
| `Find-BridgeDll` and its SHA-256 check | `run::check_bridge`: `bridge\dist\kafka_sapi.dll` checked against `.sha256` (`rules::sha256_from_text`, `run::file_sha256`); the kit's cargo build path is not used by players' kits | `rules::tests::small_parsers`; migration checks (rust) |
| `Stop-VoiceStudio`, `Stop-KafkaTray` | `procs::stop_app` (exit event, then WM_CLOSE, then end), `procs::keep_app_closed`, `procs::stop_tray` | reinstall checks: "the app closed through its exit event" (both); update checks: "the app cannot be opened while the installer works" |
| DLL in use: stop with nothing removed | `run::dll_in_use` (also the old folder's DLL) | - |
| `Remove-EarlierKits` | `steps::stop_all` (nothing is removed when something cannot be ended; `procs::may_end_any_program`, so that an installer another account's password started can end the player's app), `steps::take_over`, `steps::clean` | reinstall checks (both) |
| ... `Remove-KitTasks` | `steps::remove_kit_tasks` (Task Scheduler COM; the folders their actions ran from) | reinstall checks: "the old tasks are gone" (both) |
| ... `Stop-KafkaServer`, `Get-KafkaServerProcesses` | `procs::stop_server` (`win::process::stop_servers`) | reinstall checks: "no ... server or worker" (both) |
| ... leftovers: stop | `procs::leftovers` | - |
| ... (new) `Get-EarlierKitFolders`, `Get-MovedFrom`, `Save-MoveOrder`, `Move-EarlierKitFolder`, `Clear-VenvPlaces`, `Move-KitItem`, `Copy-FolderWhole`, `Get-LostWith`, `Test-LexiconLost`, `Copy-EditedLexicon`, `Get-KitParts`, `Remove-KitParts`, `Remove-MarkedFolder`, `Update-MovedVenv` | `steps::earlier_kit_folders`, `steps::moved_from`, `steps::save_move_order`, `steps::move_earlier_folder`, `steps::clear_venv_places`, `steps::move_item`, `steps::copy_whole`, `folder::whole_move_allowed`, `folder::lost_with`, `folder::lexicon_lost`, `steps::copy_edited_lexicon`, `ours::kit_parts`, `steps::remove_kit_parts`, `sys::remove_tree_in_order`, `steps::voice_moved`, `steps::python_moved`, `rules::rewrite_venv_cfg`: the same rename (5 tries), keep and DLL rules. A folder other programs could change is locked first, as an install folder is; one that cannot be locked stays whole, and only a copy of the lexicon comes along | `folder::tests::moving_an_earlier_folder`, `what_only_the_old_folder_has_is_named`, `a_file_is_compared_to_its_end`, `lexicon_edits_only_the_old_folder_has_are_not_lost`, `ours::tests::*`, `rules::move_tests::*`, `steps::tests::all_of_the_players_things_move_and_what_does_not_is_named`, `a_folder_with_other_things_in_it_keeps_them`, `what_may_be_another_programs_stays_with_it_and_is_named`, `a_link_to_the_old_folder_is_no_copy_of_it`, `an_earlier_folder_swapped_for_another_is_never_believed`, `a_copy_that_was_ended_part_way_does_not_count`, `what_goes_to_another_drive_is_whole_there_and_gone_here`, `a_file_by_the_name_of_a_folder_of_the_kits_is_never_deleted`, `a_kit_that_is_in_use_stays_known_beside_other_things`, `another_programs_python_in_the_new_folder_gives_way_to_the_kits`, `an_environment_stays_with_a_python_that_cannot_move`, `an_environment_and_its_python_come_together`, `a_games_own_environment_and_python_are_never_taken_for_the_kits`, `a_voice_in_use_keeps_back_only_itself`, `sys::tests::a_folder_that_cannot_go_whole_keeps_its_marks`; migration and keep-files checks (both) |
| ... `Remove-KitShortcuts`, `Get-KitShortcutFolders`, `Update-DesktopShortcuts` | `steps::remove_kit_shortcuts`, `steps::shortcut_folders` (old and new names and Start menu folders; not the new app's own entry, which is there already, nor the player's own on a desktop), `steps::update_desktop_shortcuts` | reinstall checks: "every older shortcut is gone" (both); migration checks; `rules::tests::a_shortcut_says_where_it_leads`; keep-files checks (both) |
| ... `Clear-AppQuitFlag`, `Clear-LoadTries` | `steps::clear_quit_flag_and_tries` (`sys::remove_user_file`: deleted through a handle that was checked to be where the path says) | reinstall checks: "delete nothing through a planted junction" (both); `sys::tests::a_file_behind_a_junction_is_never_deleted` |
| ... `Remove-KitCode`, `Test-KeptVenv`, `Remove-KitTree` | `steps::remove_kit_code` (by name: what else is in `server\` stays; also the exe's earlier names; engines added by hand in `server\engines` are kept whole and not looked into), `python::kept_venv` (the pins read from `site-packages\*.dist-info`, never by running the venv), `sys::remove_tree` (`std::fs::remove_dir_all`: handle-relative, never follows a link) | reinstall checks: the Remove-KitCode and Test-KeptVenv checks (both); update checks: the engines |
| `Protect-InstallFolder`, `Move-Aside`, `Test-KitsVenv`, `Test-TheirPython`, `New-AdminOnlyAcl`, `Test-AdminOnlyAcl`, `Test-AdminOwned`, `Get-LinksInside` | `steps::protect_install_folder` (the folder is held in place by an open handle from before the last check until the install ends: `sys::pin_dir`), `sys::create_admin_only_dir` / `sys::lock_folder` (`folder::ADMIN_ONLY_SDDL`), `sys::admin_only_acl` (`folder::admin_only`), `sys::admin_owned`, `sys::links_inside`; `sys::lock_tree` for what is inside (from the top down, each thing by a handle to it; `icacls /T` goes through a junction, with `/L` too); a folder in Program Files that was opened to users is one like any other; when others could change the folder, the kit's code in it goes, any other is set aside (`steps::clear_open_code`, `folder::open_code`, `ours::kit_file`: the bridge DLL stays until the new one is in, and the kit's app is copied in at once), its `python\` and `venv\` go, or are set aside when they may be another program's (`ours::theirs`), and engines added by hand are turned off (`engine.json` renamed). While that is not finished, HKLM has a value `Locking <folder>` (both installers read it): the next run does all of it again | `folder::tests::admin_only_acl_as_test_admin_only_acl`, `sys::tests::a_pinned_folder_cannot_be_swapped_while_the_installer_works_in_it`, `locking_a_folder_changes_nothing_behind_its_links`, `a_folder_that_turned_into_a_link_is_not_emptied`; reinstall checks: the Protect-InstallFolder checks (both); migration checks (rust): "a game's folder in Program Files is no install folder"; `steps::tests::code_others_left_is_set_aside_and_what_is_the_players_stays`, `steps::tests::a_file_with_a_second_name_is_set_aside_and_not_deleted`, `ours::tests::a_python_beside_other_things_is_the_kits_when_its_environment_was_made_from_it`, `whose_an_environment_is`; update checks: "A custom folder"; keep-files checks (both) |
| Copy `kit-version.txt`, the DLL, `server\` (no `__pycache__`), the lexicon rule | `run::install_inner` section 2, `rules::lexicon_action`, `sys::copy_file` (a new file under another name, then renamed over the old one) / `sys::copy_tree_files` (a link in the kit is an error). `kit-version.txt` last, once WoW can use the voice | `rules::tests::lexicon_and_fallback_rules`; reinstall checks: the lexicon (both); update checks |
| `Install-AppExe` | `steps::install_app_exe` (the kit's `app\Koaxia TTS.exe` to `<install folder>\Koaxia TTS.exe`), first of all the kit's files | reinstall checks: "Install-AppExe copies the app" (both); update checks: "its window closed" |
| `Install-KitRuntime`, `Test-KitRuntime` | `steps::install_runtime` (`onnxruntime.dll`, `DirectML.dll` and `onnxruntime-licenses.txt` from the kit's `app\` to beside the exe), `ours::kits_file` (the DLLs are the kit's by content: another program's stays) | switches checks: "ONNX Runtime, DirectML and their licences are beside the app" (rust); whole-install checks: "the update brings ONNX Runtime" (PowerShell) |
| Tools, assets, Piper, the reference clips, `Copy-VoiceFile`, `Test-KitContent` | `run::install_inner` section 2 (`names::KIT_TOOL_FILES`), `steps::copy_voice_file` (the player's own by the same name is set aside first), `ours::kit_content` | migration checks (rust); `steps::tests::a_clip_of_the_players_is_set_aside_before_the_kits_takes_its_place`, `ours::tests::what_has_the_name_of_the_kits_and_something_else_in_it_is_the_players`; keep-files checks (both) |
| `Protect-BridgeDll`, `Remove-BridgeCertificates` | `sign::sign_and_trust`, `sign::remove_certificates_but` (a CNG machine key, non-exportable, deleted after signing; the certificate never in a personal store; trusted from its bytes in memory; `SignerSignEx`; each file checked Valid with `WinVerifyTrust`; the last install's certificate goes once the new DLL is in place) | `sign::tests::signs_a_file_this_pc_then_trusts` (Windows CI, elevated); migration checks (rust); update checks |
| `Install-VCRuntime` | `python::install_vc_runtime` (copied to or downloaded into an admin-only folder, Microsoft's signature checked, held against writes while it runs) | `checks::tests::who_signed_a_setup`; the setup itself: `vc_runtime_checks.ps1` (PowerShell) |
| The kit's Python copied to `python\`; `Find-Python` | `python::find_python` (HKLM `PythonCore` and Program Files only, never the `py` launcher; each checked by `python::trusted_interpreter` before it runs, then run with `-I`) | update checks: the kit's Python |
| `Test-VenvBase`, half-made venv, `python -m venv`, pip (offline wheels, lock file, online PyTorch, faster-qwen3-tts or qwen-tts, piper-tts and pystray), `.kafka-ok` | `python::venv_base_ok`, `python::make_venv` (without pip, then `ensurepip`, each with `-I`), `run::install_inner` section 3; what the programs print goes to the window and the log (`python::run_shown`) | update checks: the kit's pip and wheels (small stand-ins at the pinned versions). The real PyTorch: the owner's live check |
| PyTorch probe, card too old | `rules::TORCH_PROBE`, `rules::torch_too_old` (what Python said on both its streams) | `rules::tests::small_parsers`; update checks: the probe, on a stand-in torch |
| The model: bundled copy, already installed, Hugging Face download | `run::install_inner` section 3 (`sys::tree_sizes`, `run::checkpoint_problem`); a whole one by the kit's name with other weights in it is the player's and is set aside first | update checks (copied from the kit, then kept); migration checks (rust): "the models of both engines" |
| `$serverArgs`, `Write-StartServerCmd` (OEM code page), `Get-BasePythonw` | `rules::ServerSpec::args`, `rules::start_server_cmd`, `run::write_oem`, `python::base_pythonw` | `rules::tests::server_args_match_install_ps1`, `rules::tests::start_server_cmd_doubles_percent_and_uses_the_base_interpreter` |
| `ServerPythonw`, `ServerArgs`, `ServerDir` (HKLM) | `run::install_inner` section 4 | migration checks (rust) |
| `Register-ServerTask`, started unless `-NoTask` | `steps::register_server_task` (`rules::TaskSpec::server().xml()`, registered from memory with the user's interactive token) | `rules::tests::task_xml_has_the_definitions_of_common_ps1`, `com::tests::a_task_registers_runs_and_goes`; reinstall checks: "the server task has no trigger" (both) |
| `Remove-KitVoiceRegistration` | `steps::remove_kit_voice_registration` | reinstall checks: "the voice's registration is gone" (both) |
| COM class, `Get-TokenKeyName`, the voice token, `Save-OtherVoice`, `Test-VoiceEngine`, `Find-FallbackToken`, `Get-LostVoiceNote`, the attributes | `run::install_inner` section 5, `rules::token_key_name`, `steps::save_other_voice` (another engine's voice by this name, the newest one), `steps::voice_can_speak`, `rules::fallback_token`, `rules::lost_voice_note` | `rules::tests::token_keys_as_common_ps1_makes_them`, `lexicon_and_fallback_rules`, `another_engines_voice`; migration checks (rust); update checks: "the voicepack's own voice" |
| HKLM settings (`InstallDir`, `Checkpoint`, `Voice`, `TokenKey`, `User`, `PlayerName`, `Certificate`), HKCU `PlayerName` | `run::install_inner` section 5 | migration checks (rust): the name kept |
| Desktop icons | `run::install_inner` (`com::save_shortcut`) | migration checks (rust) |
| `New-AppShortcut`, `Set-ShortcutAppId`, the guide shortcut | `steps::new_app_shortcut` (`com::save_shortcut`: `IShellLinkW`, `IPropertyStore`; made beside its place, then put there whole), `names::GUIDE_SHORTCUT` | `com::tests::a_shortcut_carries_its_target_and_app_id`, `a_shortcut_is_replaced_whole_never_written_over`; reinstall checks: "the Start menu entry carries the app's AppUserModelID" (both); update checks: the id as common.ps1 reads it |
| `Test-WebView2Runtime`, `Install-WebView2Runtime` | `win::webview::runtime_version`, `run::install_webview2` (admin-only folder, Microsoft's signature, held) | reinstall checks: "the WebView2 Runtime is found" |
| `Get-WineKey`, the Wine key's backup and removal | `run::backup_and_remove_wine_key` (the player's hive, the backup in `%ProgramData%\KafkaTTS`) | - |
| `Get-VoiceChecks`, `Show-VoiceChecks`: stop on a problem | `win::checks::facts` + `checks::evaluate` (the Health tab's checks), the player's Wine key | `checks::tests::*`; migration checks (rust) |
| `Register-StudioTrayTask`, started, wait for the app; `Get-StartWithWindows`, `Save-StartWithWindows` | `steps::register_tray_task`, `procs::app_processes`; `steps::start_with_windows` | reinstall checks: "the tray task starts the exe --minimized at logon" (both); `rules::tests::start_with_windows_stays_as_the_player_had_it`; keep-files checks (both) |
| `test-voice.ps1 -StartServer -WaitSeconds 600` (elevated) | `run::voice_test`: the server's task, `/health` until ready (an error the server gets over by itself is waited for: `rules::gave_up`; the window says every 15 s what it waits for), then the app's `--speak` run as the player through a short-lived task (nothing written as administrator in the player's folders). Which voice spoke is what the server counted (`rules::who_spoke`): the window never calls a backup voice Kafka | `rules::tests::a_server_that_starts_its_worker_again_has_not_given_up`, `what_the_voice_test_waits_for`, `who_spoke_the_test_line`, `a_task_that_has_not_started_yet_has_not_ended`; update checks (a runner has no sound device); the voice itself: the owner's live check |
| Summary box, `Get-AddedEnginesNote`, `Get-EarlierLeftNote`, `Get-MovedAsideNote`, `Start-VoiceStudio` when it was open | `run::install_inner` end, `steps::engines_note`, `steps::earlier_note`, `steps::aside_note`, `run::open_again`: the installer's window opens it ("The end", above), else `run::reopen_app` (through Explorer, as the player; not over a game in front) | `rules::tests::what_became_of_the_engines_added_by_hand`, `the_end_names_what_stayed_behind_and_what_was_set_aside`; update checks |
| Window titles (working, finished, stopped) and the red stop text | `console::open` (QuickEdit off: a click must not stop the install), `console::title`, `run::install` (`%ProgramData%\KafkaTTS\install-live.log`; a stop waits for Enter, unless nobody watches: `--yes`) | `options::tests::a_stopped_update_stays_on_screen_unless_nobody_is_there` |

## uninstall.ps1

| PowerShell | Rust | Test |
| :-- | :-- | :-- |
| Settings (`InstallDir`, `TokenKey`, `User`) | `run::uninstall_inner`; also the usual folders when a kit is in one (an install that stopped early registered none), and those in `MovedFrom` | reinstall checks (both) |
| `Suspend-ServerTask`, `Stop-VoiceStudio`, `Remove-KitTasks`, `Stop-KafkaTray`, `Stop-KafkaServer`, `Clear-AppQuitFlag` | `steps::stop_all`, the DLL in use: stop with nothing removed; `steps::remove_kit_tasks`, `steps::clear_quit_flag_and_tries` | reinstall checks: "uninstall: no app process", "both tasks are gone" (both) |
| `Remove-KitShortcuts`, the Start menu folder | `steps::remove_kit_shortcuts`, both Start menu folders | reinstall checks: "the Start menu entry is gone" (both) |
| The voice removed and the other engine's put back (while it can still speak; one its setup has put back since stays), the COM class, `Remove-BridgeCertificates`, the settings key | `run::uninstall_inner`, `sign::remove_certificates` (the settings keep `InstallDir`, or `MovedFrom` for an earlier folder, while one could not go) | update checks: "The uninstall" |
| The exe, and ONNX Runtime, DirectML and their licences beside it when they are the kit's (even with `-KeepFiles`) | `run::remove_install`: the exe under its new and earlier names; the one that runs is renamed out of the folder (into `%ProgramData%\KafkaTTS`, or from another disk beside the folder) and goes at the next restart (`run::set_aside`) | reinstall checks: "the exe is gone (even with -KeepFiles)" (both); update checks, by the installed exe itself |
| The install folder (after exit when run from inside it), `Get-PlayersThings`, `Remove-KitParts`, `Remove-InstallerData` | `run::remove_install`: held in place, looked through, then emptied when nothing in it is the player's (`ours::players_things`); else only the kit's own things go (`steps::remove_kit_parts`) and the rest is named. The updater's folder too (`fetch::remove_all`) | reinstall checks: "-KeepFiles: the models stay" (both); update checks; keep-files checks (both) |

## get-kafka.ps1, as the updater does it

| PowerShell (get-kafka.ps1) | Rust | Test |
| :-- | :-- | :-- |
| 1. The newest kit on the channel, its parts, `kit.json` or `SHA256SUMS.txt` | `win::install::fetch::update`, `version::select_kit_update`, `install::fetch::plan` (only files of this repository's release: `fetch::own_repo`), `fetch::parse_kit_json`, `fetch::parse_sums` | `fetch::tests::*`; update checks |
| 2. The fast update's conditions (`$canFastUpdate`) | `win::install::fetch::may_be_fast` (what is there), then the new kit's own answer (`fetch::fits`, `run::kept_python_problem`) | update checks: "A kit that needs other packages" |
| 3. Free disk space | `install::fetch::space_needed`, `fetch::no_room` (with what the installer itself will ask for, on its own disk too) | `fetch::tests::*` |
| Fast update: download, `.sha256`, unpack | `win::install::fetch::get_kit` (Windows' own `curl.exe` and `tar.exe`, in a job that ends them with the updater) | update checks: "A fast update from the app" |
| 4. Parts downloaded with resume, each checked | `win::install::fetch::download`, `fetch::fill` (`curl -C -`, `.partial`, SHA-256, one more try for a damaged file; one longer than GitHub's list says stops it) | update checks: a part that stops half way, a damaged file, a longer one |
| 5. Join, check the zip | `win::install::fetch::join_parts` | update checks |
| 6. Unpack, `kit-manifest.txt` sizes; an unpacked kit is used again after a stop | `win::install::fetch::unpack`, `not_whole` (the manifest, the app, the bridge DLL against its SHA-256; asked again right before the installer starts, and only then the zip goes), `remembered` | `fetch::tests::an_unpacked_kit_is_remembered_and_only_a_plain_one_believed`, `a_kit_is_never_unpacked_over_another`; update checks: "An install that stops part way" |
| `Set-DownloadHud` (the banner's progress) | `win::install::fetch::hud` (`%ProgramData%\KafkaTTS\update\ui\progress.json`, read by `kit_progress`) | `kit_progress::tests::*`; `tools/shot_app.js`, the update scenes |
| 7. Start the installer elevated | the updater is elevated already: `win::install::fetch::start_installer` | update checks |

`get-kafka.ps1` itself, with `InstallerEngine` `rust`, starts the kit's window (`--setup`, above), or for a kit without one and
unattended `app\Koaxia TTS.exe --install --kit <kit>` (`--fast-update` for a fast update, `--yes` unattended) elevated,
instead of `installer-ui.ps1`; exit codes: 0
installed, 3 cancelled before anything changed, 5 a fast update cannot keep this PC's Python environment (nothing
changed; the window says how to get the full kit), anything else failed or, with a window, 4 another installer runs and 6
there is no safe folder for the log (the log is
`%ProgramData%\KafkaTTS\install-live.log`).

## Safety checks kept, and the deferred security items fixed

Every check of the PowerShell is kept (the tables above). The items deferred from PR #57 and the 0.13.1 security
review, and the findings of R3's own security and Rust reviews, each fixed in the Rust installer:

| Item | Fix in the Rust installer |
| :-- | :-- |
| A planted DLL beside the elevated exe (the kit is in `%LOCALAPPDATA%\KafkaKit`) | The exe is linked with `/DEPENDENTLOADFLAG:0x800` (imports resolved before `main` come from System32 only; CI reads the flag from the release exe) and calls `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` first thing in `--install`, `--uninstall`, `--update` and `--install-step` (`win::install::harden_dll_search`). What it runs from the kit's folder (the Visual C++ setup) is copied into an admin-only folder and its signature checked first. |
| Test environment variables, and the player's environment, in elevated runs | The exe players get reads no test variable (`KAFKA_APP_TEST_*` only in the `test-hooks` build; CI checks the release exe has none); its own folders come from the shell (`SHGetKnownFolderPath`). Every program it starts, the Visual C++, Python and WebView2 setups included, gets a clean environment (`python::hardened`): only Windows' folders, an admin-only `TEMP` and profile (`%ProgramData%\KafkaTTS\tmp`; without that folder the install stops before it changes anything), `PIP_CONFIG_FILE=nul` (no pip config, `C:\ProgramData\pip` included), no pip cache, no user site-packages, no proxy and no root certificates from the player's own settings (pip), `System32` as its working folder; every Python runs with `-I`, the one that puts pip into a new venv too (without it, folders a program of the player's names in `HKCU\Software\Python` are on its path: update checks plant one); curl with `-q` (no curlrc), https only and a stall limit. A Python finds no shell: its `platform` module starts one, and `cmd` would run what the player's registry tells it to (`AutoRun`). |
| User-renamable parents of a custom folder | A folder named with `--install-dir` is refused when a folder above it is owned by anyone but SYSTEM, Administrators or TrustedInstaller (the player's own account is not enough: a program they run unelevated has the same SID) or lets anyone else delete, rename or re-permission what is in it (`sys::open_parent` / `folder::parent_is_safe`; inside Program Files too, where some games let every user change theirs). The folder an earlier kit **registered** is updated where it is, as install.ps1 does: the installer holds it by an open handle, which keeps Windows from renaming it or any folder above it until the install ends, asks its questions again, locks it, and believes no code it finds in it. Once the install has ended such a folder can be renamed again, and with it what WoW loads: the installer says that Program Files is safer, and the app does not start that exe as administrator. |
| A kept `python\` from an open folder | `steps::protect_install_folder`: when a custom folder had to be locked, its `python\` goes with its `venv\`, engines added by hand are turned off, and code beside the app and the server goes or is set aside (`steps::clear_open_code`). An earlier folder that other programs could change is locked the same way before anything moves out of it. |
| A per-user Python accepted by the elevated `Find-Python`, and a venv run unchecked | `python::find_python` looks only at HKLM's `PythonCore` and Program Files (never the `py` launcher, which honours the player's `py.ini` and registrations); `python::trusted_interpreter` checks the file, its folder, `Lib`, `Lib\site-packages` and `DLLs` (nobody else may add or change anything) and every folder above before anything runs. A venv runs only when `python::trusted_venv` passes (its interpreter and its `home` both trusted, no link inside); otherwise it is made again, or a fast update stops and names the full install. |
| A `pyvenv.cfg` planted above the kit's Python | Python reads one beside its exe and one folder above it (`-I` does not stop that) and takes code from the folder its `home` names: in an install folder that others could once change, that is `<install>\pyvenv.cfg`. It is set aside when such a folder is locked (`folder::open_code`) and at every install (`steps::remove_kit_code`: a folder locked long ago can still hold one). `python::trusted_interpreter` refuses an interpreter that has one, or whose folder above lets others add files (a venv's own is one folder above its exe; one beside that exe comes first, so it is refused). Update checks plant one. |
| Fixed `%TEMP%` names for the Python and VC++ setups run elevated | `python::download_signed` / `python::install_vc_runtime`: a fresh admin-only folder under `%ProgramData%\KafkaTTS` (a name that is taken is never reused), the publisher's signature checked (Microsoft, Python Software Foundation: the organisation as a field of its own in the certificate, under a root this PC trusts for everyone, `win::checks::publisher`), held against writes while it runs. A `%ProgramData%\KafkaTTS` a user made first is put aside and made again (`sys::admin_data_folder`). A `C:\ProgramData` that was moved to another disk, with a junction in its place, is followed when only administrators can change where it points (`sys::program_data`); else the installer stops before any change and says so. |
| The elevated voice test writing in the player's log folders | `run::voice_test`: the test line is spoken by the app's `--speak` run as the player through a short-lived scheduled task; the elevated installer only deletes there (the quit flag, the restarts record) and never through a link; its own log is in `%ProgramData%\KafkaTTS`, started only once it holds the install mutex. What it reads there (the end of `app.log`) it reads from a handle checked to be the player's own file (`sys::read_user_file`): every account can read the installer's log. |
| Reads from the kit through a link | `sys::copy_file` / `sys::copy_tree_files` refuse a source with a link anywhere on its way. |
| Deleting something a user could redirect | A file in a folder the player can write (the quit flag, the restarts record, old shortcuts) is opened first, without following a link, and deleted through that handle only when Windows says it is where its path says (`sys::remove_user_file`). `--uninstall` holds the install folder in place, looks at it again and then empties it (`run::remove_install`); deletes are handle-relative (`remove_dir_all`), never through `cmd /c rmdir`. In an install folder others could change, each thing goes by a handle of its own that was checked first (`sys::remove_user_tree`). |
| The kit swapped between its check and the elevated start | For an update from the app: the updater runs as administrator before it downloads, and everything it checks is in a folder only administrators can change. `--install` installs only the kit the exe came with (`run::own_kit`). It runs as that kit's `app\Koaxia TTS.exe`, as the kit brings it: without a signature, which an installed one has (`sign::this_exe_is_signed`). A kit says which one it is (`kit-version.txt`), and a full one lists its files (`rules::kit_version_text`). It takes no Python, reference clip or online packages from its command line. |
| Files moved or copied over ones the player owns or has open | `sys::copy_file` makes a new file and renames it over the old one. |
| Signing keys | `sign::remove_certificates` deletes every leftover `KafkaTTS-sign-*` machine key, and no other: not the one a certificate names, which anyone can write into the player's own store. |

Still open:

- **A release is not signed.** The SHA-256 values come from the same GitHub release as the files, so whoever could change
  a release could change both. That needs a certificate, or a key whose public half is built into the exe: the owner's
  decision.
- **The first install, and an update by get-kafka.ps1,** unpack the kit into `%LOCALAPPDATA%\KafkaKit`, a folder the
  player's programs can write, and start it from there. A program already running as the player could swap a file
  between the check and the start. With the window that time is longer: Windows asks once the player has pressed Install.
- **A folder others could change** is locked before the installer works in it, but a program that had opened it before
  that, with the right to change its permissions, keeps that right until it closes it: it could open the folder again while
  the installer runs. Program Files has no such moment.
- Started from a PowerShell window without the installer's own window (get-kafka.ps1, no WebView2), the installer can end up writing and asking in that window, where a
  program of the player's could answer for them. Its questions are yes or no (install now; install Python or WebView2 from their makers),
  never a folder or a command.
- Any program can start the installed exe as administrator with `--update` or `--uninstall`, and any user can create
  the `Global\KafkaTTS-Install` mutex first and block installs. Windows still asks for the first.
- Windows' Settings > Apps does not list Koaxia TTS: `--uninstall` is started by hand, or `Uninstall.cmd` runs
  uninstall.ps1.

## The Koaxia rename's migration

An update over any earlier kit (0.12.x, 0.13.x): the app's processes are found by every image name it ever had
(`Koaxia TTS.exe`, `True Kafka TTS.exe`, `true_kafka_tts.exe`) and closed; the tasks (names kept) are removed and made
again pointing at the new exe; the earlier folder (`Program Files\KafkaTTS`, or the folder it was registered in)
moves into `Program Files\Koaxia TTS` (renamed whole when it can be, else each kept item: `models\`, `piper\`,
`refs\`, `python\`, `venv\`, the lexicon), the venv's `pyvenv.cfg` and the voice's COM class following at once; the
old exe and the kit's shortcuts by any name, and both Start menu folders (`Kafka voice`, `Koaxia TTS`), go before the new
ones are made. Kept: the models, the player's settings (HKCU), the lexicon, the player's name and own files, and the SAPI voice
"Spoken Players Kafka" (its token, CLSID and settings keys keep their names). Both engines do it
(`common.ps1` `Resolve-KitInstallDir` / `Move-EarlierKitFolder`; Rust `folder::resolve_install_dir`,
`steps::move_earlier_folder`).

## The owner's live checks

Not with 0.13.4 or 0.13.5: their Rust installer has the faults this document's second and third sections fix. From the
first kit after them:

1. With `InstallerEngine` `rust` (`reg add HKCU\SOFTWARE\KafkaTTS /v InstallerEngine /d rust /f`): Download update in the
   app. Windows asks at once; the banner shows the download; then the installer's window opens and shows its seven steps;
   at the end it goes and the app is the one window in front (`ALPHA_TODO.md` section 10 has the steps for both
   installers); WoW speaks with "Spoken Players Kafka"; the models were not downloaded again.
2. The renamed app: Task Manager shows "Koaxia TTS"; Start menu > Koaxia TTS > Koaxia TTS opens it; the window says
   Koaxia TTS.
3. Old names gone: no `C:\Program Files\KafkaTTS`, no "Kafka voice" Start menu folder, no `True Kafka TTS.exe`
   running or on disk, one app icon in the tray.
