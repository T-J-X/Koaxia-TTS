# R3: the installer in the exe

`Koaxia TTS.exe --install --kit <unpacked kit>` does what `install/install.ps1` does, `Koaxia TTS.exe --uninstall`
what `install/uninstall.ps1` does, and the app's Download update fetches, checks and unpacks the kit itself before
it starts the kit's own exe elevated with `--install`: updates run no PowerShell. Only the first install's
one-liner, `get-kafka.ps1`, stays PowerShell (the only thing a stock PC can start from a line pasted in).

The setting `InstallerEngine` chooses which installer runs: `HKCU\SOFTWARE\KafkaTTS`, then
`HKLM\SOFTWARE\KafkaTTS` (the first one set wins); `ps` or nothing is `install.ps1` (the default until the owner's
live check), `rust` is the exe. It is read by `get-kafka.ps1` (first install and any run of the one-liner) and by
the app's Download update (`app/core/src/win/settings.rs` `installer_engine`).

Code: `app/core/src/install/` (names, the command line, the rules and decisions, the update's download plan;
tested on Linux) and `app/core/src/win/install/` (the Windows side: `sys` registry, link-safe files and
permissions; `com` scheduled tasks and shortcuts; `sign`; `procs`; `python`; `steps`; `run` the orchestration;
`fetch` the in-app update; `step` the test build's `--install-step`).

Tests: the Rust unit tests (`cargo test -p kafka_app_core`, on Linux and in CI's `windows` job, where the
Windows-only ones run as administrator); `install/tests/reinstall_checks.ps1`, the same checks run for both engines
in CI (`-Engine ps`, and `-Engine rust`, where each common.ps1 function the checks call is replaced by the test
build's `--install-step` of its Rust port); `install/tests/migration_checks.ps1 -Engine ps|rust`, an update over a
simulated 0.13.3 install (the Koaxia rename's migration), `rust` running the whole `--install`.

## install.ps1, step by step

| PowerShell (install.ps1) | Rust | Test |
| :-- | :-- | :-- |
| Parameters (`-InstallDir`, `-VoiceName`, `-PlayerName`, `-User`, `-Checkpoint`, `-RefAudio`, `-RefText`, `-Speaker`, `-Port`, `-Python`, `-SkipPython`, `-Standard`, `-NoTask`, `-Yes`) | `install::options::parse` (`--install-dir`, `--voice-name`, ... `--fast-update` = `-SkipPython -Yes`); every value cleaned as `New-InstallerStartInfo` cleans it (`rules::clean_arg`), the name as the app cleans it | `options::tests::*`, `rules::tests::clean_arg_*` |
| `Assert-Admin` | `run::is_admin` (`IsUserAnAdmin`) | reinstall checks run elevated |
| `-InstallDir` default `Program Files\KafkaTTS` | `folder::resolve_install_dir`: `Program Files\Koaxia TTS`; the old default becomes the new one; a custom folder is kept | `folder::tests::the_install_folder_moves_to_the_koaxia_name_unless_one_was_chosen` |
| `Get-PlayingUser` | `steps::playing_user` (the console session's user, WTS) | `--install-step playing-user` (used by migration checks) |
| Saved player name (HKCU, then HKLM), `Get-CleanPlayerName` | `win::settings::player_name`, `health::clean_player_name` | reinstall checks: "Get-CleanPlayerName cleans as the app does" (both engines) |
| `Global\KafkaTTS-Install` mutex (one installer at a time) | `run::InstallMutex` (the same name: the two engines never run together) | - |
| `Test-KitManifest` | `rules::manifest_entries` + `run::kit_manifest_missing` | `rules::tests::manifest_lines_are_size_and_path` |
| `Unblock-File` on the kit | `steps::strip_zone` on what is copied into the install folder (never writes in the kit, a folder the player can write) | migration checks (rust) |
| `$checkInstallDir`: drive root, `Get-InstallFolderProblem`, kit inside or around the folder, free space | `run::check_install_dir`, `steps::install_folder_problem` -> `folder::install_folder_problem` | `folder::tests::folder_problems_as_get_install_folder_problem`; reinstall checks (both) |
| `Get-NvidiaGpus`, memory warning; no NVIDIA card: stop | `run::check_gpu` (without nvidia-smi, the cards DXGI lists, as `Win32_VideoController`), `rules::parse_gpu_line` | `rules::tests::small_parsers` |
| WoW running: wait | `procs::wow_running` + a console question (Q stops, exit 3) | - |
| Interactive menu | A console question: install now (Y) or cancel (Q, exit 3); `--yes` skips it | - |
| Checkpoint, `Get-CheckpointKind`, `Test-Checkpoint`, reference clip and transcript | `rules::is_repo_id`, `rules::checkpoint_kind`, `rules::checkpoint_problem` | `rules::tests::checkpoints_are_checked_as_test_checkpoint` |
| `Find-BridgeDll` and its SHA-256 check | `bridge\dist\kafka_sapi.dll` checked against `.sha256` (`rules::sha256_from_text`, `run::file_sha256`); the kit's cargo build path is not used by players' kits | `rules::tests::small_parsers`; migration checks (rust) |
| `Stop-VoiceStudio`, `Stop-KafkaTray` | `procs::stop_app` (exit event, then WM_CLOSE, then end), `procs::stop_tray` | reinstall checks: "the app closed through its exit event" (both) |
| DLL in use: stop with nothing removed | `run::dll_in_use` (also the old folder's DLL) | - |
| `Remove-EarlierKits` | `steps::remove_earlier_kits` | reinstall checks (both) |
| ... `Remove-KitTasks` | `steps::remove_kit_tasks` (Task Scheduler COM; the folders their actions ran from) | reinstall checks: "the old tasks are gone" (both) |
| ... `Stop-KafkaServer`, `Get-KafkaServerProcesses` | `procs::stop_server` (`win::process::stop_servers`) | reinstall checks: "no ... server or worker" (both) |
| ... leftovers: stop | `procs::leftovers` | - |
| ... (new) `Move-EarlierKitFolder`, `Move-KitItem`, `Test-KitItemLinked`, `Update-MovedVenv` | `steps::move_earlier_folder`, `steps::move_item` (robocopy `/MOVE /XJ` across drives), `folder::whole_move_allowed`, `folder::may_move_item`, `folder::foreign_entries`, `folder::may_remove_old`, `folder::com_repoint`, `rules::rewrite_venv_cfg`: the same trust, rename (5 tries), keep and DLL rules | `folder::tests::moving_an_earlier_folder`, `rules::move_tests::*`; migration checks (both) |
| ... `Remove-KitShortcuts`, `Get-KitShortcutFolders` | `steps::remove_kit_shortcuts`, `steps::shortcut_folders` (old and new names and Start menu folders) | reinstall checks: "every older shortcut is gone" (both); migration checks |
| ... `Clear-AppQuitFlag`, `Clear-LoadTries` | `steps::clear_quit_flag_and_tries` (`sys::remove_user_file`: never through a link) | reinstall checks: "delete nothing through a planted junction" (both) |
| ... `Remove-KitCode`, `Test-KeptVenv`, `Remove-KitTree` | `steps::remove_kit_code` (also the exe's earlier names), `python::kept_venv` (the pins read from `site-packages\*.dist-info`, never by running the venv), `sys::remove_tree` (`std::fs::remove_dir_all`: handle-relative, never follows a link) | reinstall checks: the Remove-KitCode and Test-KeptVenv checks (both) |
| `Protect-InstallFolder`, `New-AdminOnlyAcl`, `Test-AdminOnlyAcl`, `Test-AdminOwned`, `Get-LinksInside` | `steps::protect_install_folder`, `sys::create_admin_only_dir` / `sys::set_admin_only` (`folder::ADMIN_ONLY_SDDL`), `sys::admin_only_acl` (`folder::admin_only`), `sys::admin_owned`, `sys::links_inside`; `icacls.exe` for what is inside, as before | `folder::tests::admin_only_acl_as_test_admin_only_acl`; reinstall checks: the Protect-InstallFolder checks (both) |
| Copy `kit-version.txt`, the DLL, `server\` (no `__pycache__`), the lexicon rule | `run::install_inner` section 2, `rules::lexicon_action`, `sys::copy_file` / `sys::copy_tree_files` (a link in the kit is never followed) | `rules::tests::lexicon_and_fallback_rules`; reinstall checks: the lexicon (both) |
| `Install-AppExe` | `steps::install_app_exe` (the kit's `app\Koaxia TTS.exe` to `<install folder>\Koaxia TTS.exe`) | reinstall checks: "Install-AppExe copies the app" (both) |
| Tools, assets, Piper, the reference clips | `run::install_inner` section 2 (`names::KIT_TOOL_FILES`) | migration checks (rust) |
| `Protect-BridgeDll`, `Remove-BridgeCertificates` | `sign::sign_and_trust`, `sign::remove_certificates` (a CNG machine key, non-exportable, deleted after signing; the certificate never in a personal store; trusted from its bytes in memory; `SignerSignEx`; each file checked Valid with `WinVerifyTrust`) | `sign::tests::signs_a_file_this_pc_then_trusts` (Windows CI, elevated); migration checks (rust) |
| `Install-VCRuntime` | `python::install_vc_runtime` (copied to or downloaded into an admin-only folder, Microsoft's signature checked, held against writes while it runs) | - (needs a PC without the runtime) |
| The kit's Python copied to `python\`; `Find-Python` | `python::find_python` (HKLM `PythonCore` and Program Files only, never the `py` launcher; each checked by `python::trusted_interpreter` before it runs, then run with `-I`) | - |
| `Test-VenvBase`, half-made venv, `python -m venv`, pip (offline wheels, lock file, online PyTorch, faster-qwen3-tts or qwen-tts, piper-tts and pystray), `.kafka-ok` | `python::venv_base_ok`, `run::install_inner` section 3 | - (needs PyTorch: owner's live check) |
| PyTorch probe, card too old | `rules::TORCH_PROBE`, `rules::torch_too_old` | `rules::tests::small_parsers` |
| The model: bundled copy, already installed, Hugging Face download | `run::install_inner` section 3 (`run::tree_sizes`, `run::checkpoint_problem`) | migration checks (rust: "already installed") |
| `$serverArgs`, `Write-StartServerCmd` (OEM code page), `Get-BasePythonw` | `rules::ServerSpec::args`, `rules::start_server_cmd`, `run::write_oem`, `python::base_pythonw` | `rules::tests::server_args_match_install_ps1`, `rules::tests::start_server_cmd_doubles_percent_and_uses_the_base_interpreter` |
| `ServerPythonw`, `ServerArgs`, `ServerDir` (HKLM) | `run::install_inner` section 4 | migration checks (rust) |
| `Register-ServerTask`, started unless `-NoTask` | `steps::register_server_task` (`rules::TaskSpec::server().xml()`, registered from memory with the user's interactive token) | `rules::tests::task_xml_has_the_definitions_of_common_ps1`, `com::tests::a_task_registers_runs_and_goes`; reinstall checks: "the server task has no trigger" (both) |
| `Remove-KitVoiceRegistration` | `steps::remove_kit_voice_registration` | reinstall checks: "the voice's registration is gone" (both) |
| COM class, `Get-TokenKeyName`, the voice token, `Copy-RegistryKey` of another engine's voice, `Find-FallbackToken`, the attributes | `run::install_inner` section 5, `rules::token_key_name`, `sys::copy_tree` (`RegCopyTreeW`), `rules::fallback_token` | `rules::tests::token_keys_as_common_ps1_makes_them`, `rules::tests::lexicon_and_fallback_rules`; migration checks (rust) |
| HKLM settings (`InstallDir`, `Checkpoint`, `Voice`, `TokenKey`, `User`, `PlayerName`, `Certificate`), HKCU `PlayerName` | `run::install_inner` section 5 | migration checks (rust): the name kept |
| Desktop icons | `run::install_inner` (`com::save_shortcut`) | migration checks (rust) |
| `New-AppShortcut`, `Set-ShortcutAppId`, the guide shortcut | `steps::new_app_shortcut` (`com::save_shortcut`: `IShellLinkW`, `IPropertyStore`), `names::GUIDE_SHORTCUT` | `com::tests::a_shortcut_carries_its_target_and_app_id`; reinstall checks: "the Start menu entry carries the app's AppUserModelID" (both) |
| `Test-WebView2Runtime`, `Install-WebView2Runtime` | `win::webview::runtime_version`, `run::install_webview2` (admin-only folder, Microsoft's signature, held) | reinstall checks: "the WebView2 Runtime is found" |
| `Get-WineKey`, the Wine key's backup and removal | `run::backup_and_remove_wine_key` (the player's hive, the backup in `%ProgramData%\KafkaTTS`) | - |
| `Get-VoiceChecks`, `Show-VoiceChecks`: stop on a problem | `win::checks::facts` + `checks::evaluate` (the Health tab's checks), the player's Wine key | `checks::tests::*`; migration checks (rust) |
| `Register-StudioTrayTask`, started, wait for the app | `steps::register_tray_task`, `procs::app_processes` | reinstall checks: "the tray task starts the exe --minimized at logon" (both) |
| `test-voice.ps1 -StartServer -WaitSeconds 600` (elevated) | `run::voice_test`: the server's task, `/health` until ready, then the app's `--speak` run as the player through a short-lived task (nothing written as administrator in the player's folders) | - (needs the voice: owner's live check) |
| Summary box, `Start-VoiceStudio` when it was open | `run::install_inner` end, `run::reopen_app` (through Explorer, as the player) | - |
| Window titles (working, finished, stopped) and the red stop text | `console::open`, `console::title`, `run::install` (`%ProgramData%\KafkaTTS\install-live.log`) | - |

## uninstall.ps1

| PowerShell | Rust | Test |
| :-- | :-- | :-- |
| Settings (`InstallDir`, `TokenKey`, `User`) | `run::uninstall_inner` | reinstall checks (both) |
| `Suspend-ServerTask`, `Stop-VoiceStudio`, `Remove-KitTasks`, `Stop-KafkaTray`, `Stop-KafkaServer`, `Clear-AppQuitFlag` | `procs::stop_app`, `steps::remove_kit_tasks`, `procs::stop_tray`, `procs::stop_server`, `steps::clear_quit_flag_and_tries` | reinstall checks: "uninstall: no app process", "both tasks are gone" (both) |
| `Remove-KitShortcuts`, the Start menu folder | `steps::remove_kit_shortcuts`, both Start menu folders | reinstall checks: "the Start menu entry is gone" (both) |
| The voice put back or removed, the COM class, `Remove-BridgeCertificates`, the settings key | `run::uninstall_inner`, `sign::remove_certificates` | - |
| The exe (even with `-KeepFiles`) | the exe under its new and earlier names | reinstall checks: "the exe is gone (even with -KeepFiles)" (both) |
| The install folder (after exit when run from inside it) | `run::uninstall_inner` (and the old default folder when it is the kit's) | reinstall checks: "-KeepFiles: the models stay" (both) |

## get-kafka.ps1 steps the app's Download update does itself (InstallerEngine rust)

| PowerShell (get-kafka.ps1) | Rust | Test |
| :-- | :-- | :-- |
| 1. The newest kit on the channel, its parts, `kit.json` or `SHA256SUMS.txt` | `update::fetch_releases`, `version::select_kit_update`, `install::fetch::plan`, `fetch::parse_kit_json`, `fetch::parse_sums` | `fetch::tests::*` |
| 2. The fast update's conditions (`$canFastUpdate`) | `win::install::fetch::can_fast_update`, `install::fetch::can_fast_update` | `fetch::tests::fast_update_needs_everything_whole` |
| Fast update: download, `.sha256`, unpack, `install\install.ps1` present | `win::install::fetch::update` (Windows' own `curl.exe` and `tar.exe`) | `fetch::tests::fast_when_the_pc_can_and_the_release_has_both_files` |
| 4. Parts downloaded with resume, each checked | `win::install::fetch::download` (`curl -C -`, `.partial`, SHA-256, one retry) | - |
| 5. Join, check the zip | `win::install::fetch::update` | - |
| 6. Unpack, `kit-manifest.txt` sizes | `win::install::fetch::unpack` + the manifest check | - |
| `Set-DownloadHud` (the banner's progress) | `win::install::fetch::hud` (the same `ui\progress.json`, read by `kit_progress`) | `kit_progress::tests::*` |
| 7. Start the installer elevated | `win::install::fetch::run_elevated` (`ShellExecuteExW` `runas`): `<kit>\app\Koaxia TTS.exe --install --kit <kit> [--fast-update]` | - |

`get-kafka.ps1` itself, with `InstallerEngine` `rust`, starts the kit's `app\Koaxia TTS.exe --install --kit <kit>`
(`--fast-update` for a fast update, `--yes` unattended) elevated instead of `installer-ui.ps1`; exit codes: 0
installed, 3 cancelled before anything changed, anything else failed (the log is
`%ProgramData%\KafkaTTS\install-live.log`).

## Safety checks kept, and the deferred security items fixed

Every check of the PowerShell is kept (the tables above). The items deferred from PR #57 and the 0.13.1 security
review, and the findings of R3's own security and Rust reviews, each fixed in the Rust installer:

| Item | Fix in the Rust installer |
| :-- | :-- |
| A planted DLL beside the elevated exe (the kit is in `%LOCALAPPDATA%\KafkaKit`) | The exe is linked with `/DEPENDENTLOADFLAG:0x800` (imports resolved before `main` come from System32 only) and calls `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` first thing in `--install`, `--uninstall` and `--install-step` (`win::install::harden_dll_search`). What it runs from the kit's folder (the Visual C++ setup) is copied into an admin-only folder and its signature checked first. |
| Test environment variables, and the player's environment, in elevated runs | The exe players get reads no test variable (`KAFKA_APP_TEST_*` only in the `test-hooks` build; CI checks the release exe has none); its own folders come from the shell (`SHGetKnownFolderPath`). Every program it starts gets a clean environment (`python::hardened`): only Windows' folders, an admin-only `TEMP` (`%ProgramData%\KafkaTTS\tmp`), `PIP_CONFIG_FILE=nul` (no pip config, `C:\ProgramData\pip` included), no pip cache, no user site-packages, `System32` as its working folder; every Python runs with `-I`; curl with `-q` (no curlrc), https only and a stall limit. |
| User-renamable parents of a custom folder | `sys::open_parent` / `folder::parent_is_safe`: a custom folder outside Program Files is refused when a folder above it is owned by anyone but SYSTEM, Administrators or TrustedInstaller (the player's own account is not enough: a program they run unelevated has the same SID) or lets anyone else delete, rename or re-permission what is in it. Folders above it that are not there yet are made admin-only (`sys::create_parents_admin_only`) and the whole way is checked again. |
| A kept `python\` from an open folder | `steps::protect_install_folder`: when a custom folder had to be locked, its `python\` goes with its `venv\`. The move never brings `venv\` or `python\` from a folder users could change, nor anything that is or holds a link, and resets what it moved to the new folder's permissions. |
| A per-user Python accepted by the elevated `Find-Python`, and a venv run unchecked | `python::find_python` looks only at HKLM's `PythonCore` and Program Files (never the `py` launcher, which honours the player's `py.ini` and registrations); `python::trusted_interpreter` checks the file, its folder, `Lib`, `Lib\site-packages` and `DLLs` (nobody else may add or change anything) and every folder above before anything runs. A venv runs only when `python::trusted_venv` passes (its interpreter and its `home` both trusted, no link inside); otherwise it is made again, or a fast update stops and names the full install. |
| Fixed `%TEMP%` names for the Python and VC++ setups run elevated | `python::download_signed` / `python::install_vc_runtime`: a fresh admin-only folder under `%ProgramData%\KafkaTTS` (a name that is taken is never reused), the publisher's signature checked (Microsoft, Python Software Foundation), held against writes while it runs. A `%ProgramData%\KafkaTTS` a user made first is put aside and made again (`sys::admin_data_folder`). |
| The elevated voice test writing in the player's log folders | `run::voice_test`: the test line is spoken by the app's `--speak` run as the player through a short-lived scheduled task; the elevated installer only deletes there (the quit flag, the restarts record) and never through a link; its own log is in `%ProgramData%\KafkaTTS`, started only once it holds the install mutex. |
| Reads from the kit through a link | `sys::copy_file` / `sys::copy_tree_files` refuse a source with a link anywhere on its way. |
| Deleting a folder a user could redirect | `--uninstall` deletes a custom folder only when no folder above it can be renamed by a user and it is owned by administrators; deletes are handle-relative (`remove_dir_all`); the exe's own folder goes at the next restart (`MoveFileEx`), never through `cmd /c rmdir`. |
| A signing key left by a stopped install | `sign::remove_certificates` also deletes any leftover `KafkaTTS-sign-*` machine key. |

Not fixed yet (as in the PowerShell installer; for the owner): the kit itself is trusted as it is unpacked in
`%LOCALAPPDATA%\KafkaKit`, a folder the player's programs can write. Its SHA-256 values come from the same GitHub
release, and nothing is checked again between the check and the elevated start, so a program already running as
the player could swap a file in the kit (the exe, a wheel, the kit's Python) before the install runs. The real fix
needs the release signed (an Authenticode certificate for the exe, or a key whose public half is built into the
exe and checks a signed manifest of every file), which is the owner's decision (a certificate costs money). Also as
before: any user can create the `Global\KafkaTTS-Install` mutex first and block installs.

## The Koaxia rename's migration

An update over any earlier kit (0.12.x, 0.13.x): the app's processes are found by every image name it ever had
(`Koaxia TTS.exe`, `True Kafka TTS.exe`, `true_kafka_tts.exe`) and closed; the tasks (names kept) are removed and made
again pointing at the new exe; the earlier folder (`Program Files\KafkaTTS`, or the folder it was registered in)
moves into `Program Files\Koaxia TTS` (renamed whole when it can be, else each kept item: `models\`, `piper\`,
`refs\`, `python\`, `venv\`, the lexicon), the venv's `pyvenv.cfg` and the voice's COM class following at once; the
old exe and every shortcut by any name, and both Start menu folders (`Kafka voice`, `Koaxia TTS`), go before the new
ones are made. Kept: the models, the player's settings (HKCU), the lexicon, the player's name, and the SAPI voice
"Spoken Players Kafka" (its token, CLSID and settings keys keep their names). Both engines do it
(`common.ps1` `Resolve-KitInstallDir` / `Move-EarlierKitFolder`; Rust `folder::resolve_install_dir`,
`steps::move_earlier_folder`).

## The owner's live checks

1. With `InstallerEngine` `rust` (`reg add HKCU\SOFTWARE\KafkaTTS /v InstallerEngine /d rust /f`), on the PC with
   0.13.3: Download update in the app. The installer's console opens after Windows asks; it ends with "INSTALLATION
   COMPLETE"; WoW speaks with "Spoken Players Kafka"; the models were not downloaded again.
2. The renamed app: Task Manager shows "Koaxia TTS"; Start menu > Koaxia TTS > Koaxia TTS opens it; the window says
   Koaxia TTS.
3. Old names gone: no `C:\Program Files\KafkaTTS`, no "Kafka voice" Start menu folder, no `True Kafka TTS.exe`
   running or on disk, one app icon in the tray.
