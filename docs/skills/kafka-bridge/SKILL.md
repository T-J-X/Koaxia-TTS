---
name: kafka-bridge
description: Write, change and test the Koaxia TTS bridge (bridge/, the SAPI 5 voice DLL that runs inside the game). Use before touching bridge/, when a line goes to the fallback voice or to the wrong server, when the kit's DLL is stale, and when a bridge test skips or a bridge check is red.
---

# The bridge (bridge/)

`bridge/` is the crate `kafka_sapi`, a workspace of its own with its own `Cargo.lock` (not a member of `app/`'s): a
SAPI 5 voice engine, an in-process COM server that runs inside the game's process. For reviewing its panics, `unsafe`
and pipe use the `kafka-rust-review` skill; for its cross lint and when to rebuild `bridge/dist`, `kafka-windows-ci`.

## Where things are

| In `bridge/src` | |
| :-- | :-- |
| `client.rs` | The server protocol: one `POST /speak` per run of text, PCM frames back; a reply at another `X-Sample-Rate` than 24000 is refused. Also the two switches |
| `parts.rs` | SAPI's fragments as runs, silences and marks. The addon's `{sp:N}`, `spmap:` and `spwho:` and its lines at volume 0 are never read out |
| `resample.rs` | The fallback voice's sound to 24 kHz 16-bit mono |
| `log.rs` | `bridge.log` |
| `engine.rs` | ISpTTSEngine, the voice token's settings, waking the server |
| `exports.rs` | `DllMain`, `DllGetClassObject`, the class factory |
| `fallback.rs` | Speaking through another installed voice |
| `pipe.rs`, `owner.rs` | The server's named pipe, and whose process is at the other end |

The first four are `pub mod` in `bridge/src/lib.rs`: they build and are tested on any OS. The others are private
and behind `#[cfg(windows)]`.

## Inside the game

- `DllMain` only calls `log::start()`: the loader lock is held there.
- `SetObjectToken` only reads the token's values. WoW makes an engine for every line. Leave the switches, the
  layout check and reaching the server to `Speak`.
- The DLL is never unloaded.
- The server is started only through the token's `StartCommand`, run hidden at most once every 30 s (on Alpha with
  the Rust server only after `HAND_OVER`, 3 s without any server). The installers make it run `start-server.cmd`, which
  starts the server's scheduled task, or the server itself when the task cannot run.
- `ProxySite` in `fallback.rs` stays written by hand and checks every out-pointer.

## The settings it reads

- The voice token's values (both installers write them: `install/install.ps1`, `app/core/src/win/install/run.rs`):
  `ServerHost` (default `127.0.0.1`), `ServerPort` (DWORD, default 41729), `FirstAudioMs` (DWORD, default 6000,
  below 500 ignored: no audio by then and the line goes to the fallback voice), `StartCommand`, `FallbackToken` (the
  full registry id of the voice that speaks when the server cannot; one with this engine's CLSID is refused).
- `route.rs` checks the local HKLM install folder. With the app and no `server\kafka_server.py`, the bridge
  always uses Rust, skips `ServerEngine` and skips the three-second wait. A leftover venv makes no difference.
- `Transport` and, on Alpha, `ServerEngine` under `SOFTWARE\KafkaTTS`, HKCU then HKLM. The pipe works only
  with Rust. The defaults (`DEFAULT_TRANSPORT` pipe and `DEFAULT_ENGINE_IS_RUST` true in `client.rs`) change only
  together with those in `app/core/src/launch.rs` and `server/kafka_server.py`: the tests of all three read
  `server/tests/switch_vectors.txt`.

## Whose server a line goes to

- With `Transport` http, in a process that never met the server's pipe, no pipe is even looked for
  and a run goes over the port as before, with no check of whose server it is.
- Otherwise a line goes only to this user's server: the pipe is opened at the identification level and
  `owner::pipe_is_mine` must pass before a byte is sent; without the pipe the port has the run only when
  `owner::peer_is_mine` passes for that connection, else the fallback voice.
- A line that was heard in part is never said again.

## The build, and the DLL the kit ships

- `crate-type = ["cdylib", "rlib"]`; release with `panic = "unwind"`, `lto = true`, `codegen-units = 1`; the only
  dependencies are `windows` and `windows-core`, for `cfg(windows)`. `.cargo/config.toml` links the C runtime
  statically for `x86_64-pc-windows-msvc` only.
- The kit ships the committed `bridge/dist/kafka_sapi.dll`, a MinGW build: `python tools/bridge_dll.py build` makes
  it, `python tools/bridge_dll.py take FILE.dll` takes the `kafka_sapi-dll-dist` artifact of `bridge.yml` instead.
- `build.rs` puts a fingerprint (`KAFKA_SAPI_SOURCE`) of `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `build.rs`
  and each `.rs` file under `src` up to its test module into the DLL; `tools/bridge_dll.py` computes the same and
  finds it by the text of `BUILD` in `exports.rs`. Change the three together. A change of tests alone needs no new
  DLL.
- In each file under `src` the tests are `#[cfg(test)]` and, on the next line, `mod tests {`, each at the start of
  the line, at the file's end, with no `#[cfg(test)]` before them, or `check` fails.
- The crate's version is never raised.

## Tests, and what makes them skip

- `cargo test` on Linux runs the tests of `client.rs`, `parts.rs`, `resample.rs` and `log.rs`, and none of those in
  `engine.rs`, `owner.rs` and `pipe.rs`, which only the `bridge-windows` job runs.
- `bridge/tests/stub_server.rs` (the client against the Python server with `--stub`) passes as skipped when neither
  `KAFKA_TTS_PYTHON`, `python3` nor `python` has numpy, unless `KAFKA_TTS_REQUIRE_STUB` is set, as in CI.
- Two tests in `owner.rs` pass as skipped under Wine (no program named for a connection, nothing on port 135); with
  `CI` set that is a failure. `pipe::tests::overhead` is `#[ignore]`.
- On Windows, as administrator, the DLL as a real SAPI voice (CI gives them `bridge/dist/kafka_sapi.dll`):
  `bridge/tests/sapi_smoke.ps1` (`bridge.yml`), `bridge/tests/sapi_pipe.ps1` (`app.yml`),
  `bridge/tests/sapi_sovits.ps1` (`sovits.yml`). `sapi_smoke.ps1` prints `[skip]` and goes on when the pipe's name
  is taken, when no Windows voice is there for the fallback, and when no interactive user can run the scheduled
  task.

## Checks

As the `bridge-linux` job of `bridge.yml` has them, in `bridge/`, with numpy installed and
`KAFKA_TTS_REQUIRE_STUB=1` for the first three:

```
cargo fmt --all -- --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo clippy --release --target x86_64-pc-windows-gnu -- -D warnings
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Then in the root: `python tools/bridge_dll.py check`. After a change in `bridge/src`, run
`python tools/bridge_dll.py build` first, and commit `bridge/dist`.
