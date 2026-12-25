---
name: kafka-shm-ring
description: Sound between two Koaxia TTS processes through shared memory (the unfinished KafkaShm ring, that is a mapping, named events, one writer and one reader, request and cancel counters), and how to review unsafe code of that kind. It covers the measured reason the ring needs first, names and security, the layout, the ring, waiting, failure and tests. Use before finishing, wiring in or reviewing shm.rs, or anything else that maps memory two processes share.
---

# A ring of sound in shared memory (KafkaShm)

`app/core/src/server/shm.rs` is on `wip/speed-pipelines`, in one commit with the SoVITS speed work. It is not merged,
and no check has run on it: it was read here, not built. It holds a mapping (`CreateFileMappingW`, `MapViewOfFile`),
two named auto-reset events and a ring of 786,432 16-bit samples (1.5 MiB) for one writer and one reader. The commit
also adds `Win32_System_Memory` to `app/core/Cargo.toml` and `pub mod shm;` to `server/mod.rs`, and makes `Security`
in `win/pipe.rs` `pub(crate)`. Nothing calls the module. The sections below are requirements, not what exists: the
one before the last lists where the branch does not meet them.

## Before you finish it: the measured reason

`docs/RUST_PLAN.md`, section 3, says: "Do not build a shared-memory PCM ring buffer. Audio is 48 KB/s. The ring
buffer only wins when frames are tiny and many, and here they are neither. Keep it as a note in case profiling ever
says otherwise." So the first work is a number, not code.

- The number: what the link that the ring replaces costs for one line today, against the ring. On the owner's PC
  with the game running, as `kafka-onnx-voice` says ("Measuring"). A number from CI is not that number.
- Bridge to server is measured: `pipe::tests::overhead` in `bridge/src/pipe.rs`, a TCP connection for each run
  against the kept pipe. `bridge-windows` in `bridge.yml` runs it, and it fails when the pipe takes 2 ms a run.
- Server to voice worker has no test of its cost. Write one like `overhead` first: a stub that answers a short
  line, today's way and through the ring. The plan's "3 to 6 ms" was both hops over TCP, before the pipe.
- In use, a link's cost is the difference between two logs of one line: `bridge.log` (`first audio after ...`),
  `server.log` (`line ...: qwen, N ms`) and `qwen.log` (`... in N ms, the first after M ms`).
- `app/core/src/server/timings.rs` measures nothing: it holds the limits a line lives by (`first_audio`, `stall`,
  `look`). Without a number that is heard, or that keeps lines clear of a limit, the ring is not merged.

## Which link, and what stays

`shm.rs` names its link: the server and its Rust voice worker, in place of the connection each line makes today. It
carries the request as well (the line's text and rate), not only the sound.

| Link | Today | With a ring |
| :-- | :-- | :-- |
| Voice worker to server | `Service::speak` to `Supervisor::relay`, a port of 127.0.0.1 | `shm.rs` is for it; unwired |
| Server to bridge | The pipe: `win/pipe.rs`, `bridge/src/pipe.rs` | A second copy in `bridge/`, inside WoW |
| Backup voice to server | stdin and stdout (`piper.rs`) | Its process is Python today |

- The server's HTTP API and `guard.py` do not change (`AGENTS.md`). Requests stay HTTP. A Python worker and an
  engine added by hand cannot use the ring, so it is a second way for the sound and never the only one.
- The contract is `app/core/src/server/frames.rs`: a `u32` little-endian count, then 16-bit mono at `SAMPLE_RATE`,
  at most `MAX_FRAME_SAMPLES` a frame, `END` ends the line. What the bridge gets is byte for byte what it gets now.
- The limits stay: no sound after 4.8 s and the backup voice takes the line, the bridge gives up at 6 s
  (`first_audio_timeout` in `bridge/src/client.rs`), a gap of 10 s breaks a line, a hang-up is seen within 0.25 s.
- A line ends with its end frame, or fails before the first sound (the backup voice says it) or after it (nobody
  does). Today the last two are a closed connection, and a hang-up tells the worker to stop
  (`frames::watch_hangup`, `over` in `Voice::say`). A ring has no close: it must say each in another way.

## Names and who may open them

- Session-local names: `Local\KafkaTTS-...`, as `launch::APP_MUTEX`. Never `Global\`: Windows asks a privilege for
  a mapping there. Mappings, events, mutexes and jobs share one namespace: each object gets a name of its own.
- An unguessable part, new for every start of the worker: 128 random bits, as `worker::fresh_key` makes them.
- It reaches the other process in its environment, as `frames::KEY_ENV` does: set in `Worker::start`, taken out by
  `take_key` in `voice_worker.rs`. Never on the command line, which others can read (`win::process::command_line`).
  The pipe's name is no model: it is the user's SID (`launch::pipe_name`), safe only by descriptor and owner check.
- The descriptor: `Security::for_me()` in `win/pipe.rs`, from `sddl_for`: owned by this user, inheritance cut off,
  network and anonymous logons denied, everything allowed to this user's SID alone, the handle not inherited. Private
  to `pipe.rs` on `main`, `pub(crate)` on the branch: share it, no second SDDL. Never null attributes or a null DACL.
- Creating: when the name exists, Windows opens that object as it is and still returns a handle, with
  `ERROR_ALREADY_EXISTS`. That is a failure: read it as `only_server` (`win/pipe.rs`) and `claim_as` do. Opening:
  the least access that works, and the owner checked first, as `owner_is_mine` does for the pipe (check this).

## Layout of the mapping

- A `#[repr(C)]` header of `u32`, `u64`, `AtomicU32`, `AtomicU64` and explicit padding, sizes and offsets fixed
  by `const` assertions. No `usize`, pointer or reference. No `bool` or enum: a wrong bit in one is undefined.
- First `magic`, `version`, the header's length and `capacity`, written once, `magic` last (a new mapping is all
  zeros). The opener compares each with its own constants, and maps the length it worked out itself.
- No Rust reference into the mapping outlives one call, and none is to plain data: the other process may write
  while it lives. Counters through `&AtomicU64`, sound with `ptr::copy_nonoverlapping`, never `&[u8]` over it.
- The other process is not trusted. Every value from the mapping is loaded once into a local, checked, then used:
  a second load may differ. Each end keeps its own counter in a local and only stores it. At most `capacity` bytes
  wait, each offset is taken modulo `capacity`, each copy is one or two ranges inside the sound area, or the line ends.

## One writer, one reader

- The writer alone stores `head`, the reader alone `tail`: with `Release`, after the bytes are copied. Each loads
  the other's with `Acquire`. That pair makes the bytes visible before the counter. `Relaxed` here is a bug.
- 1.5 MiB is 1,572,864 bytes, 3 times 2^19: no power of two. So `& (capacity - 1)` is wrong: use `% capacity`. A
  `u32` counter that runs free breaks when it wraps, since 2^32 is no multiple of it: use `u64` byte counts.
  Waiting is `head - tail`: 0 is empty, `capacity` is full (almost 33 s of sound), more is a broken ring.
- A copy that passes the end of the area is two copies. The ring carries the bytes the connection carries, and
  `FrameEnd::feed` follows frames cut anywhere (`frame_end_is_found_across_chunks`): a frame's boundary needs no
  help over the wrap. A count is checked against the contract (`no_frame_is_empty_odd_or_long`) before it is a size.
- The writer moves `head` only when a whole frame is in, so half a frame is seen only when the writer died. A frame
  that does not fit waits for room, with a time limit. It never overwrites unread sound and never drops any.
- One writer is one thread. `Service::say` sends a line said before while another is being made: two lines at
  once, each on its own connection today. With one ring that is two writers. Settle it before wiring.

## Events and waiting

- An auto-reset event stays set until one waiter is released, also when nobody waits yet. So a set before the wait
  is not lost. What is lost: many sets wake once, and a wake may find nothing. Go by the counters, never by wakes.
- Always in a loop: look; if there is nothing, wait with a limit; look again. After each look check the deadline,
  the cancel counter and whether the other process lives. One waiter for an event. Never `PulseEvent`.
- Store the counter, then set the event, every time. Leaving out the set because "nobody waits" is the lost
  wake-up, unless both ends use `SeqCst` for that flag and look again after setting it.
- Never `INFINITE` on what the other process sets. A wait of at most `Timings::look` keeps the checks of
  `Supervisor::relay` running. Or wait on the event and the other's process handle in one call
  (`WaitForMultipleObjects`: `AppInstance::wait` uses it for its two events, with no process handle).

## Request and cancel counters

- What they mean, and `shm.rs` has them so: the asking end owns both. `req_gen` names the line asked last,
  `cancel_gen` the newest line nobody wants. Both only grow, as `u64`. A line's number is taken once, when it is
  asked, and kept in a local: current means equal to it. The worker stores `resp_gen`, the line it took, and holds
  a line for cancelled when `cancel_gen` has reached it or `req_gen` has passed it (`is_cancelled`).
- Sound carries its line's number inside the ring. Time cannot tell lines apart: a writer that has not seen the
  cancel still writes after the reader has emptied the ring.
- The reader skips sound of an older line whole: never passed on, never counted (`said`, `first_sound_after`,
  `line_was_slow`). Sound of a line not asked yet is a broken ring.
- A cancel is a hang-up, with all that follows today: the voice stops at its next token, a line that waited its
  turn is never begun, and one that goes on for 30 s ends the worker. Set the event after storing the cancel.

## Lifetimes and failure

- `OwnedHandle` in `win/mod.rs` closes the mapping's and the events' handles on drop, and `Security` frees its
  descriptor. A view needs an owner type that calls `UnmapViewOfFile` on drop and lends no pointer or reference:
  `main` has none, and the branch's `Mapping` unmaps on drop but lends `&Layout`.
- The other end dies in a write: `head` did not move, so the reader sees silence, and the limits decide as today.
  The backup voice takes a line with no sound yet (`Supervisor::speak`), a line with sound stops.
- A new worker gets a new mapping under a new name. The worker is in the server's Job Object (`proc::Spawner`,
  `win/job.rs`) and ends with it. The mapping goes with its last handle and view: nothing is left on disk.
- The release profile in `app/Cargo.toml` is `panic = "abort"`: a panic over shared data ends the server and both
  voices. No `unwrap`, no index and no `assert!` on a value from the mapping outside tests.

## Reviewing the `unsafe`

- In `app/core` it lives in `src/win/` (`kafka-rust-review`), built on Windows only: the mapping, the events and
  the pointer work go there. The ring's logic has no `unsafe`, behind a small trait for the memory. If `shm.rs`
  sits in `server/` with Windows calls in it, move them, or say in the PR body why not.
- One block for one operation, with a comment that names the invariant and who keeps it, as in `win/pipe.rs`:
  ``// SAFETY: `buf` outlives the operation (`overlapped` waits for it to end).``
- Ask of each block: where was each length and offset checked? Can the other process change one between the check
  and the use? Does a reference leave the block? Is the pointer aligned? Is the view still mapped? What if the
  call fails? An `unsafe impl Send` or `Sync` for the view says who may touch which counter.
- The memory calls need `windows-sys`'s `Win32_System_Memory`, which the branch adds to `app/core/Cargo.toml`
  (`Cargo.lock` does not change). No new crate: nothing like `loom` is in either lock file, and one needs a reason.

## Tests

- On Linux (the core crate builds and tests there), the logic over plain memory: the wrap at every offset, full
  and empty, a frame cut at the end of the area, an older line's sound skipped, a slow reader.
- Two threads, one writing and one reading some millions of frames of random lengths, every byte checked.
- Hostile values: a `head` behind `tail`, more waiting than `capacity`, a count of 3 and one near 4 GiB, a wrong
  `magic`, `version` and `capacity`, a counter that changes between two looks. Each is refused without a panic.
- On Windows only, in the `windows` job of `app.yml` (`kafka-windows-ci`): the mapping and the events, a name that
  exists already, an anonymous caller refused (as `only_this_user_may_open_it`), two real processes, one ended in
  the middle of a line. Then the cases of `app/core/src/server/voice_worker/tests.rs` over the ring.
- From `app/`, as in `AGENTS.md`: `cargo test -p kafka_app_core --locked`,
  `cargo clippy -p kafka_app_core --all-targets --locked -- -D warnings`, both again with `--features test-hooks`
  after `--locked`, `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings`.

## Where `wip/speed-pipelines` stands against this

Read in `shm.rs` on 24 December, not built or run. The rules above stand: every gap here is work to do.

- **It does not compile:** `gen` is a keyword in edition 2024 (`app/Cargo.toml`), and it is a field, a parameter
  and a local here, on Windows and off it. After a rename, `-D warnings` would stop on Windows at the unused `null`
  and `null_mut`, and at `sample_rate`, which is written and never read.
- **No measurement.** "< 15 us wake" is a comment. Every read copies into a new `Vec`: it is not "zero-copy".
- **Place and tests:** the `unsafe`, the Windows calls and the ring's logic are all in `server/shm.rs` behind
  `cfg(windows)`, with stubs off Windows: nothing of it runs on Linux. One test, Windows only, two threads in one
  process. Its 50 ms limit times the `cancel()` call, not the worker's stop.
- **Names:** `Local\KoaxiaShm-<128 random bits>`, and the events with `-req` and `-data` after it: not the
  `KafkaTTS-` prefix. `ERROR_ALREADY_EXISTS` is read after none of the three creates. The worker opens with
  `FILE_MAP_ALL_ACCESS` and `EVENT_ALL_ACCESS` and checks no owner. Nothing sets `SHM_ENV` or takes it out. Met:
  all three are made with `Security::for_me()`.
- **Layout:** `HostCtrl` (`magic`, `version`, `ring_cap`, `sample_rate`, `req_gen`, `cancel_gen`, `read_pos`,
  `req_rate`, `req_text_len`) and `WorkerCtrl` (`worker_ready`, `resp_gen`, `state`, `write_pos`, `err_len`) are
  `repr(C, align(64))` with implicit padding, no `const` assertion and no header length. `magic` is written first.
  The opener compares `magic`, `version` and `ring_cap`. Positions count samples, as `u64`, `% RING_SAMPLES`.
- **References:** `Mapping::layout` lends `&Layout` over all of it (plain fields, both text areas, the ring) while
  the other process writes. `accept_request` and `read_err` make `&[u8]` over it. `write_samples` reads its own
  `write_pos` back from the mapping, and more waiting than the ring holds is not refused.
- **Not the contract:** bare samples, no counts, no end frame: a line ends by `state`. The text and the rate go
  through the mapping too, where requests stay HTTP. Sound has no line number: both positions start at 0 for each
  line, and the reader goes by `resp_gen`.
- **Two lines:** `begin` waits for the line before only while `resp_gen` equals it. One cancelled before the worker
  took it is not waited for: `req_text` is then written while `accept_request` may read it, against both `SAFETY`
  comments. The server's `turn` lock lasts a whole line, so a line said before waits behind the one being made.
  `Mapping` is `Sync` and `write_samples` takes `&self`: nothing stops two writers.
- **A lost tail:** `ShmCall::next` loads `write_pos`, then `state`. Samples written between the two are dropped
  when the state is already an end: look at `write_pos` again after an end.
- **Waiting:** `wait_request`, `wait_signal` and a full ring in `write_samples` share one event, and a set wakes one
  of them. `write_samples` waits for room with no time limit. No wait looks at the other process.
- **Failure:** a view stays mapped when an event cannot be made or opened after it. A failed `SetEvent` is not
  seen. The second `CreateEventW` and the second `OpenEventW` have no `SAFETY` comment of their own.

## Not known yet

- Whether a measurement justifies the ring at all. The branch has none.
- Whether the branch builds once `gen` is renamed, and whether its one test passes: no build or run is reported.
- How sound gets its line's number, and how a line said before plays while another is made, with one ring.
- Whether an unnamed mapping, its handle given to the child, fits how `proc::Spawner` starts it: no name to take.
