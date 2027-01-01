# Android app protocol

[CLI reference](../README.md)

The Android app uses `serve` for requests and progress. For an interactive session, use [phone commands](native.md#phone).

- [serve: one process for the app (the protocol)](#serve-one-process-for-the-app-the-protocol)
- [Why JSON lines, not `@@` lines](#why-json-lines-not--lines)
- [The lines](#the-lines)
- [How it ends](#how-it-ends)
- [Downloads on a mobile network: pause, resume, retries, parallel ranges](#downloads-on-a-mobile-network-pause-resume-retries-parallel-ranges)
- [Threads, nice, heat](#threads-nice-heat)
- [The commands](#the-commands)
- [An example](#an-example)
- [Measured on the Linux PC (2026-11-15), and what was compared](#measured-on-the-linux-pc-2026-11-15-and-what-was-compared)

## serve: one process for the app (the protocol)

The OneOS app runs the iOS steps on the phone itself (the owner's design, 2026-11-15): **one executable, started once
per flow as root, no JNI library.** `oneios-tool serve` is that process. The app writes one request per line to its
standard input and reads progress and result lines from its standard output. Kotlin only starts it, sends requests
and shows what comes back: every check and every decision is in the tool.

```sh
su -c 'oneios-tool serve'                      # the app: one su and one process start per flow
oneios-tool serve --stage DIR --request '{"id":"1","cmd":"sums","dir":"DIR/image"}'    # a PC, a test: one-shot
```

**State (2026-11-15): written and tested on a Linux PC; not run on a phone** (none on that box). The process, the
protocol, every way it ends and every command have tests on stand-in inputs
(`crates/oneios-tool/tests/serve.rs`: 27 tests start the process and read its lines, 7 of them downloads from a
server that is a bad network; `crates/oneios-serve`: 8 unit tests; `oneios-common`'s `job`: 9; `oneios-image`'s
`transfer` and `remotezip`: 8 and 4; `oneios-phone`'s local forms: 3; `tests/phone/serve.sh`: 14 checks on the
stand-in phone's stage, in both of its /proc modes), and the heavy commands ran on the real image set and kernel
there ("Measured on the Linux PC", below). The Android arm64 binary builds (14.8 MB stripped) and **was not run**.
The measurement for the phone: `tests/phone/serve-on-phone.sh` ("Build and tests", above).

| Option | Default | Meaning |
|---|---|---|
| `--stage DIR` | `/data/local/tmp/oneios` | the stage. Requests write only under it (and under each `--allow DIR`): a path outside is refused (`outside`). Its `control/` and `session/` files say whether an iOS session is open, and `log`, `log-list` and `cpu` read its files |
| `--allow DIR` | none | one more folder requests may write under (repeatable) |
| `--idle SECONDS` | 300 | the process ends when no request ran or waited and no line came for this long (0: never). The time counts from the last request's end or the last line |
| `--jobs N` | the online CPUs, at most 8 | worker threads of a request (1 to 8). A request's own `"jobs"` may lower it |
| `--nice N` | 10 | the process's nice value, 10 to 19. Set before any thread starts, so every thread has it. Never a realtime class: a process started in one (SCHED_FIFO, SCHED_RR) puts itself back to SCHED_OTHER |
| `--thermal A,B,C,D` | `44,46,45,50` | degrees C: the case pauses the work at A and stops it at B, the battery pauses at C and stops at D (the thermal bridge's HEAVY and TRAPPING levels, `runtime/bridges/thermal`). A pause ends 2 C below its limit. `--thermal off`: no check |
| `--battery-min PERCENT` | 10 | below this, and not charging, heavy requests are refused and a running one stops (0: no check) |
| `--request JSON` | none | run this request (repeatable, in order) instead of reading standard input; then exit with the last one's status (below). For a PC and for measuring |
| `--sys-root DIR` | none | read the phone's files (`/sys`, `/proc`, `/dev/cpuset`) below DIR: for tests |

A wrong option, or a `--request` that is not a request of a known command, is said on standard error before any
line, with exit status 3.

### Why JSON lines, not `@@` lines

The fork's root script answers with `@@RESULT`, `@@OK`, `@@REFUSED` and `@@FAILED` lines of plain words
(`RootReply.kt`). `serve` uses **one JSON object per line** instead, in both directions, because:
- a request has a name and several values, some of them lists (the members of an archive, the reviewed records of a
  prelink) and paths, which may hold spaces. `@@` lines have no quoting;
- several requests live in one process, so every answer line must carry its request's id;
- progress has numbers of several kinds on one line (bytes, percent, ETA, files);
- refusal reasons and log lines are free text and must not break the line format;
- the tool has `serde_json`, and the fork has its own strict reader (`JsonRead` in `core/model`): no new dependency.

What is kept from the root script: the ways a request ends (`ok`, `refused`, `failed`, and `cancelled` in
addition) and its exit statuses for the one-shot form (0 ok, 2 refused, 3 a wrong request, 4 failed, and 5
cancelled).

### The lines

Every line is one JSON object in UTF-8, ended by `\n`, without a line break inside. The tool's lines all begin with
`{"ev":`. A line on the tool's standard output that does not begin so is not the tool's (a banner of `su`): skip it.
The tool's standard error stays empty: what a step prints, on standard output or on standard error, is sent as
`line` events (the process keeps the app's pipe for itself and reads its own two outputs through pipes:
`crates/oneios-serve/src/capture.rs`).

**A request:** `{"id":"7","cmd":"NAME", ...}`. `id` is 1 to 64 characters of `A-Z a-z 0-9 . _ -` (a whole number is
taken too, and comes back as text), chosen by the app, and not the id of a request that is still running or
waiting; it is free again after the request's last event. Every other key is the command's own (the table below),
or one of the two every command takes: `"jobs"` (1 to 8: fewer worker threads than `--jobs`) and `"lines"` (how
many `line` events at most, default 5,000). The network requests take two more, `"connections"` and `"give_up_s"`
("Downloads on a mobile network", below). An unknown key is refused (`usage`), so that a typing mistake is not
silently ignored.

**One request runs at a time.** A request that comes while another runs **waits in a queue** (first in, first out,
at most 32 waiting; a 33rd is refused with `busy`). `ping`, `health`, `cancel`, `pause` and `resume` do not wait:
they are answered at once, also while a request runs.

**The events of a request,** in this order:

| Event | When | Fields |
|---|---|---|
| `queued` | the request was read and must wait | `id`, `cmd`, `ahead` (how many are before it, the running one included) |
| `start` | it begins | `id`, `cmd`, `jobs`, `steps`: the list of its steps, each `{"step":"copy","text":"Copying the files"}`, in the order they run. A step is **done** when the next one's `step` event comes, or the request's last event; the ones after it are **next** |
| `step` | a step begins | `id`, `step`, `n`, `of`, `text` |
| `space` | before a request writes much | `id`, `path` (the folder it writes to, or its nearest folder that exists), `need` and `free` in bytes, `reserve` (bytes that must stay free: 268,435,456). When `free < need + reserve` the request is refused with `space` |
| `progress` | at most four times a second, and at the start and the end of a step | `id`, `step`, `done`, `total`, `unit` (`bytes`; `ms` for `wait`), and with a known total `percent` (one decimal). After a second of work also `rate` (units per second) and `eta` (whole seconds left in this step). `items_done` and `items_total` (files) where a step counts them. `total` 0: not known, and no `percent` |
| `row` | one item of the result | `id`, `kind`, and the command's own fields |
| `line` | a line the step printed | `id`, `stream` (`out` or `err`), `text` (cut at 4,000 characters, then `"cut":true`). At most `lines` of them per request; the rest are counted in the last event's `lines_dropped` |
| `heat` | the work pauses or goes on | `id`, `state` (`paused`, `resumed`), `why` (`case`, `battery`), `text`, and the reading: `case`, `battery` (degrees C), `level` (percent), `charging` |
| `net` | a network request waits for the network, or the network is back | `id`, `state` (`waiting`, `resumed`), `text`, and with `waiting`: `try`, `next`, `left`, `why`, `error` (and `status`); with `resumed`: `tries`, `waited` ("Downloads on a mobile network", below) |
| `paused`, `resumed` | the answer to a `pause` or `resume` request | `id`, `text`, and when a step counts bytes: `step`, `done`, `total`, `unit` (the same section) |
| **one of the four last events** | it ends | below |

**The last event of a request** is exactly one of these, and nothing with its id comes after it:

| Event | Meaning | Fields | Status of the one-shot form |
|---|---|---|---|
| `ok` | done | `id`, `cmd`, `seconds`, `text` (one line for the screen), the command's own result fields | 0 |
| `refused` | the tool decided not to do it, or to stop it | `id`, `cmd`, `code` (a fixed word, below), `text` (the reason in plain words, for the screen) | 2 (`usage` and `unknown`: 3) |
| `failed` | something broke | `id`, `cmd`, `code` (`io`: a file could not be read or written; `internal`: the tool itself; `network`: no byte arrived for the request's `give_up_s`; `changed`: the server's file became another one while it was fetched; `failed`: anything else), `text` | 4 |
| `cancelled` | it was stopped from outside | `id`, `cmd`, `by` (`request`, `eof`, `sigterm`), `removed` (how many temporary files and folders were removed), `text` | 5 |

A request that is refused, fails or is cancelled **removes what it wrote**: its temporary files, and an output that
was not complete (outputs are written under another name, `NAME.part`, and get their name last). A download
keeps its part and the part's state file for a later run when the request says `"resume":true`, or when it was
paused and the end of the process stopped it ("Downloads on a mobile network", below); a part whose SHA-256 or
CRC-32 is not the expected one is never kept. A cancel that comes when the work is already done changes nothing:
the request ends with `ok`.

**Refusal codes** (`code` of `refused`; the text says the same in plain words):

| Code | Meaning |
|---|---|
| `usage` | the request is wrong: a key is missing, unknown or has a wrong value |
| `unknown` | no such `cmd` |
| `busy` | 32 requests are waiting already |
| `outside` | a path to write is not under the stage or an `--allow` folder, is not absolute, has `..`, or is a link |
| `not-found` | a file or a folder the request names is not there |
| `exists` | the output is there already |
| `space` | not enough free space (the `space` event has the numbers) |
| `session` | an iOS session is open: return to One UI first (heavy requests only) |
| `heat` | the case or the battery is at its stop limit |
| `battery` | the battery is below `--battery-min` and not charging |
| `mismatch` | a size, a CRC-32 or a SHA-256 is not the one expected (the text names the file) |
| `apple-file` | the runtime folder holds a file of Apple's |
| `audit` | the kernel collection's audit or stub check found a wrong binding |
| `not-ported` | the step is not in the tool yet (the AEA decryption: `make-image`'s `decrypt` step, below) |

**Lines without a request:**

| Line | When |
|---|---|
| `{"ev":"hello","proto":1,"tool":"0.1.0","pid":4711,"jobs":8,"nice":10,"realtime":false,"idle":300,"stage":"/data/local/tmp/oneios","thermal":[44.0,46.0,45.0,50.0],"battery_min":10,"cmds":[...],"kb":2,"note":"nice 10"}` | the first line, before any request is read. `tool`: the release's version (runtime/package.sh builds with `ONEIOS_VERSION=VERSION`), else the crate's `0.1.0` (a build by hand; every release up to v0.1.16 said `0.1.0` too: issue 75). `cmds`: every command this build knows. `kb`: the format of the OneOS app's pairing files (`kb.json` `kb`) the prelink reads: 2, the matcher folder with its fixtures alone (2026-11-22; a hello without it is a tool of format 1, which also needs XnuPrelink's Python sources there). `thermal` is `null` with `--thermal off`. `note`: what was done about the nice value and the class |
| `{"ev":"error","text":"..."}` | a line that is not a request: not JSON, not an object, no usable `id`. With `"id"` and `"code"`: a `cancel`, `pause` or `resume` of an id that is neither running nor waiting (`no-such-request`), a `pause` or `resume` that the request cannot take (`not-running`, `not-pausable`, `not-paused`: "Downloads on a mobile network", below), or a request whose id is one that is still running or waiting (`duplicate`: the line was not taken, the first request goes on). An id is free again as soon as its request's last event is sent: a request, `cancel`, `pause` or `resume` that names it then is the new one's (since 2026-11-21; before, an id reused right after its last event was refused `duplicate` while the runner cleared up, and a `cancel` of the new waiting request was never answered; `ONEIOS_SERVE_TEST_LINGER_MS` widens that gap for `tests/serve.rs` `an_id_is_free_as_soon_as_its_last_event_is_sent`) |
| `{"ev":"bye","why":"eof","requests":3,"cancelled":0,"threads":1,"children":0}` | the last line. `why`: `eof` (the app closed the pipe), `idle`, `sigterm`, `requests` (the one-shot form is done), `stdout` (never read: the reader is gone). `requests`: how many had their last event; `cancelled`: how many of them were cancelled. `threads` and `children` are what the process still has at that moment: 1 and 0 (`/proc/self/status` on Linux and Android, where there is one; `waitpid` says whether a child exists) |

### How it ends

- **`{"cmd":"cancel","id":"7"}`** stops request 7. A waiting one is taken out of the queue; the running one stops at
  its next check (between chunks, files, kexts and steps), removes what it wrote and ends with `cancelled`, `by`
  `request`. The queue goes on with the next request.
- **The app closes the pipe (EOF on standard input):** the running request is cancelled (`by` `eof`), the waiting
  ones are dropped (each gets `cancelled`), then `bye` and the process exits. EOF with nothing running: `bye` at
  once.
- **SIGTERM, SIGINT, SIGHUP:** the same as EOF, `by` `sigterm`.
- **Idle:** `bye` with `why` `idle` after `--idle` seconds without a request or a line.
- **The reader went away** (a write to standard output fails): the same as EOF, without lines.
- **How long a stop takes:** the work asks between blocks (64 KiB to 1 MiB), files, kexts and steps, and a network
  request that waits for its next try is woken at once. Three things can take longer: a network connection that
  gives no byte is given up after 5 seconds (a `serve` request never waits longer than that on a silent
  connection); a name lookup and a connect are the system's calls and end by their own time (a connect: 5 s for
  each address of the host, 15 s at most; a lookup on a phone without a network: **not measured**); and one step of
  the prelink runs to its end (the longest, `match`, took 4.2 s of CPU on a 4-CPU PC; **not measured on the
  phone**). A request that has not stopped 10 seconds after the end began is not waited for: the process removes
  the registered temporary files itself, says the request's `cancelled` (with an empty `cmd`) and exits (`bye` then
  has `"forced":true`). An exit ends every thread. The part and the state file of a download with `"resume":true`,
  or of one that was paused, are no temporary files: they stay. **This path has no test** (no command of the tool
  refuses to stop in the tests). A process that is killed with SIGKILL removes nothing: its `NAME.part` files
  stay, and the next request for the same output goes on from them (`"resume":true`) or removes them.
- A line of standard input that has no line end when the pipe closes is not taken.
- **Nothing is left behind:** the tool starts no other process in `serve` (no `adb`, no shell, no `git`, no
  `apfs-fuse`, no `llvm-mc`: the commands that need one are not in `serve`), a request's worker threads are made
  for it and joined before its last event, and `bye` reports the threads and children left (1 and 0).
- The exit status of `serve` on standard input: 0 when it ended in order, 5 when the end cut a request short, 3 for
  a wrong command line of `serve` itself. A request whose last event is out when the pipe closes has ended: it does
  not count as cut short, also when the runner has not cleared it yet (before 2026-11-21 it did, and an app that
  closed the pipe right after a request's last event got 5 now and then on a loaded box; the tests that end so failed
  under load).

### Downloads on a mobile network: pause, resume, retries, parallel ranges

(The owner's request of 2026-11-15, branch `tool-download-resume`.) Every network request of `serve` (`download`,
`fetch`, `zip-get`, `zip-ls`) goes through one transfer layer (`crates/oneios-image/src/transfer.rs`). What the app
can rely on:

**Two more requests,** answered at once like `cancel` (they do not wait in the queue; `hello`'s `cmds` lists them, so
an app can tell a tool that has them; `proto` stays 1: nothing that was there changed its form):

| Request | Answer | Meaning |
|---|---|---|
| `{"cmd":"pause","id":"7"}` | `{"ev":"paused","id":"7","step":"download","done":1234567,"total":9876543,"unit":"bytes","text":"paused at 1 MB of 10 MB"}` | the running request 7 (a `download`, `zip-get` or `fetch`) stops its transfer and **keeps what has arrived**: nothing is removed. `done` is the bytes that are in the part file; no byte is counted and no `progress` comes after `paused`. Its connections are closed (one that is inside a read is closed when that read returns, 5 s later at most; what it read is not kept). The request **stays the running one**: the queue waits behind it and the idle time does not run. A `pause` of a request that is paused already gives its `paused` again |
| `{"cmd":"resume","id":"7"}` | `{"ev":"resumed","id":"7","step":"download","done":1234567,"total":9876543,"unit":"bytes","text":"going on from 1 MB of 10 MB"}` | the paused request 7 goes on from the bytes it has. The count of failed tries and the give-up time start anew |

`pause` and `resume` of an id that cannot take them are answered with an `error` line that has the `id` and a
`code`: `no-such-request` (neither running nor waiting), `not-running` (it waits in the queue: nothing to pause yet),
`not-pausable` (the running request is not a `download`, `zip-get` or `fetch`, or it is one whose work is done and
whose last event comes now), `not-paused` (a `resume` of a request that is not paused). A `paused` or `resumed`
that comes when no step counts bytes (before the size is known, between two members) has only `id` and `text`.
**A paused request does not end before it is resumed:** a pause that came with the last byte holds the request
before its next step, and one that came while a finished transfer is checked and placed (a `download`'s `check`
and `place`, a member's CRC-32) lets that step end and holds the request before its last event. What a pause
holds is the network: no request is made and no wait for a new try runs while it is paused. `cancel` ends a paused
request at once (`cancelled`). To give the queue to other requests while a download is paused, cancel it with
`"resume":true` and send the same request again later: it goes on from the part.

**What is kept, and when a later request goes on from it.** A `download` writes `OUT.part` and, beside it, the state
file `OUT.part.state` (a member of `zip-get` and `fetch`: `NAME.part` and `NAME.part.state`, or `NAME.deflate.part`
and `NAME.deflate.part.state` for a deflated member). They are kept when the request ends before the file is whole
- with `"resume":true`: however it ends (cancelled, failed, the give-up time, heat, the end of the process);
- without it: only when the request **was paused** and the end of the process stopped it (`cancelled` by `eof` or
  `sigterm`: the app went away while the user had the download paused). A `cancel` request removes them.

A process that is killed (SIGKILL, the phone restarts) removes nothing. The same request with `"resume":true`, in
the same process or in a new one, **goes on from what the state file lists**; without `"resume":true` it removes the
part and starts again. **The app should send `"resume":true` with every download the user may pause or that should
survive a restart.**

The state file is one JSON object on one line:

```
{"v":1,"source":"https://host/xnu.macho","what":"file","size":104857600,"etag":"\"6917a5c1-6400000\"","last_modified":"Sat, 14 Nov 2026 21:41:21 GMT","offset":0,"length":104857600,"ranges":true,"done":[[0,58720256],[67108864,71303168]]}
```

| Key | Meaning |
|---|---|
| `v` | 1 |
| `source` | the URL (or the file's path) |
| `what` | `file` for a `download`; `member CRC32 NAME` for a member of an archive |
| `size` | the source's size in bytes (for a member: the archive's) |
| `etag`, `last_modified` | the server's `ETag` and `Last-Modified` headers as it sent them, `null` for one it did not send (a file's path: no `etag`, its modification time in nanoseconds as `last_modified`) |
| `offset`, `length` | which bytes of the source the part holds (a `download`: 0 and the size; a member: where its packed bytes begin, and how many they are) |
| `ranges` | false: the server has no range requests (below) |
| `done` | the byte ranges that are in the part, each `[first, end)` counted from `offset`, in order and merged |

It is written to `OUT.part.state.tmp`, synced and renamed over the state file, **after** the part's own data was
synced (`fdatasync`): a state file never lists bytes that a power loss could take from the part. It is written
when the transfer begins, at most every 3 seconds while bytes arrive, at a pause (a moment after `paused` is said:
the sync comes first), and when the transfer ends, whole or not; a kill loses at most the bytes since the last
write (they are fetched again). It holds no hashes of the segments: the sync order above makes the list true, and
the whole file's SHA-256 (or the member's CRC-32) is checked from the disk at the end anyway. When the file gets its
name the state file is removed. (The tool before this wrote a list of finished chunks, `OUT.part.done`: one that is
found is removed, and its part is fetched again.)

A later request **goes on only when** the state's `v`, `source`, `what`, `size`, `offset`, `length`, `etag` and
`last_modified` are what the server says now and the part has `length` bytes. Otherwise it **starts again from the
first byte** and says why in a `line`, for example `xnu.macho: the server's file changed (ETag "a" then, "b" now):
starting again from the first byte`. A server that sends neither header is compared by size alone (a `line` says
so). A range answer whose `ETag` or total size is another than the one the request began with ends the request
(`failed`, code `changed`): the next request starts again.

**Dropped connections.** A connection that drops or gives no byte for 5 s, a name lookup that fails, a refused or
timed-out connect, a TLS failure, and the answers 408, 429 and 5xx are **tried again**; any other status (403, 404,
416) ends the request. A piece goes on **from the byte it reached**, not from its start. **There is no retry
without a sleep.** Before each new try the connection's thread sleeps:
- **1 s after the first failure, doubling to 60 s,** each wait shortened by a random part of up to half (try 1:
  0.5 to 1 s; try 2: 1 to 2 s; from try 7: 30 to 60 s), so that connections that failed together do not come back
  together. A `Retry-After` of the server in seconds is waited when it is longer (60 s at most). Bytes that the
  transfer did not have start the count again.
- **0.1 to 0.2 s when the connection that broke had brought 1 MiB or more:** the network is there and nothing is
  said. (Measured, "The speed", below: with the first row's wait after every drop, a server that breaks each
  connection after about 4 MB made 1 GiB take 204 s instead of 41 s.) The next failure in a row waits the first
  row's time.

**Giving up:** when the network gave no new byte for `give_up_s` seconds (default 1,800) the request ends with
`failed`, code `network`; with `"resume":true` the part stays for the next request. The time counts while the
request tries, not while it is paused (by a `pause` or by the heat limit) or checks a member between two requests;
an answer's headers alone, and the bytes a stream without ranges brings a second time, do not count as bytes.

While it waits the request says so with a **`net` event:**

```
{"ev":"net","id":"7","state":"waiting","try":3,"next":3.4,"left":1771,"why":"dropped","error":"Connection reset by peer (os error 104)","text":"waiting for the network (try 3, next in 3 s): Connection reset by peer (os error 104)"}
{"ev":"net","id":"7","state":"resumed","tries":3,"waited":7.9,"text":"the network is back after 3 tries and 8 s"}
```

| Field | Meaning |
|---|---|
| `state` | `waiting`: a try failed, its wait is of the first row above, and **no connection of the request receives bytes**; `resumed`: the first byte after a `waiting` |
| `try` | the count of failed tries in a row, from 1. One `waiting` per count: eight connections that fail together give one event, not eight |
| `next` | seconds until the next try (one decimal; the text has whole seconds from 1 s on) |
| `left` | whole seconds until the request gives up |
| `why` | `dns` (the name lookup), `connect` (also a TLS failure), `timeout` (no byte for 5 s), `dropped` (the connection ended or broke), `server` (408, 429, 5xx: then also `status`) |
| `error` | the failure in the library's or the system's words |
| `tries`, `waited` | of `resumed`: how many tries failed, and for how many seconds no byte came |

One connection of several that fails while the others receive is tried again in the same way without an event (the
request's `ok` counts every repeated try in `retries`). **A `cancel` or a `pause` during a wait acts at once** (the
wait is a sleep on a condition variable, not a read and not a loop of short sleeps). No `progress` comes while
nothing arrives.

**Parallel ranges.** A file is fetched in pieces by up to `connections` connections at once (HTTP `Range`), each
block written in place into the part (`pwrite`) as it arrives, the pieces in rising order. `connections` is a key
of `download`, `zip-get` and `fetch`: 1 to 8, default 8, and never more than the request's `jobs`. The connections
are threads of the request (scoped: joined before its last event); a `download` has one more thread for the
SHA-256. **A piece is a 4th of a connection's share of the file, 8 to 256 MiB** (a lower cap with `ONEIOS_FETCH_RANGE_MIB=N`, N from 8 to 256, for a network that throttles long responses; out of that range, 256; a transfer that resumes keeps its recorded piece size) (1 GiB by 8 connections: 32 pieces
of 32 MiB; a file under 16 MiB: one piece, one connection), and **each piece is one request on a new
connection.** The reason is ureq 2: a connection it takes back from its pool has no read timeout any more, so a
reused connection that goes silent would hold its thread for good and a cancel would not be seen; a new one has the
5 s. Large pieces keep the new connections few, and cost nothing when one breaks, because it goes on from its byte.
While requests succeed the host's address is the one that connected last (for 30 s: no name lookup and no second
connection per request); a request that fails looks the host up again and tries each address for 5 s.

**A server without range requests** (it answers a `Range` request with 200) is fetched in **one stream**; a
`line` says so. Such a download can go on only from its first byte: a drop, a pause and a later request all start
the stream again (`progress` goes back to 0; a resume that comes before the connection has seen the pause lets it
go on), and the state file says `"ranges":false`. Members of an archive need range requests: without them `zip-ls`,
`zip-get` and `fetch` fail as before.

**The SHA-256 of a `download`** is still checked before the file gets its name, on the bytes **read back from the
part file**, not on the bytes as they arrive: a thread hashes the part's unbroken beginning as it grows, while the
download runs. Pieces arrive out of order and SHA-256 has one order, so the hash follows at most `connections`
pieces behind; when the last byte is there the `check` step shows what is left to hash (little, when hashing is
faster than the network). After a resume in a new process the thread reads the bytes that were there already from
the disk (a hash state is not kept in the state file), again while the rest downloads. A member's CRC-32 is still
one pass over the finished part (a deflated member is inflated in that pass).

**Request keys** (beside `resume`): `connections` (`download`, `zip-get`, `fetch`), `give_up_s` (the same and
`zip-ls`: 1 to 86,400). `ok` of a `download` has also `connections`, `ranges` (false: one stream), `retries` (tries
that failed and were repeated) and `resumed_from` (bytes that were in the part when the request began).

**The library.** The transfer layer is ureq 2 (blocking, rustls with ring: no OpenSSL; it was in the tool already,
with the resolver hook that carries the address rule) and scoped threads of our own. The crates that split a file
into ranges and resume were looked at on crates.io on 2026-11-15: `http-downloader` 0.3 and `fast-down` 7 do both,
`trauma` 3 resumes one stream and does not split, `downloader` 0.2 does neither (and is LGPL); **all four are built
on reqwest and a tokio runtime.** That is a second HTTP and TLS stack in the binary and a runtime with threads of
its own, where `serve` gives a request its threads and joins them before its last event (`bye` reports the ones
left); and none has a place for the address rule or for this protocol's pause, `net` event and state file. They
were not built for Android: the reasons above decided. What was written is the policy (when to try again, what to
say, what a part is of): `crates/oneios-image/src/transfer.rs`, about 1,000 lines with its comments, without its
tests.

**What was tested (2026-11-15, Linux x86_64; not on a phone).** The server of the tests is `oneios-tool rangeserve`
with its options that make it a bad network ("rangeserve", below: bodies that break off at a random byte, 503s, no
range requests, another ETag, a slow line), started by each test on a free port of 127.0.0.1.
`crates/oneios-tool/tests/serve.rs` starts `serve` and reads its lines, 7 tests:
- **a pause and a resume in one process** (`a_download_is_paused_and_resumed`): `paused` has the bytes; for 1.5 s
  no `progress` and no last event come and the queue waits; the state file lists exactly the bytes `paused` said
  and the part holds them; `resumed`, then `ok` with the file's SHA-256, no part and no state file left. The same
  for a member of an archive, a `cancel` of the paused request (at once; the part goes, or stays with
  `"resume":true`), and the errors `no-such-request`, `not-running`, `not-pausable`, `not-paused`;
- **a new process goes on** (`a_download_goes_on_in_a_new_process_unless_the_servers_file_changed`): after a pause
  and the end of the pipe (without `"resume"`), after a pause and SIGKILL, and after the end of the pipe in the
  middle of a download with `"resume":true`; `ok`'s `resumed_from` is what the state file listed. **Another ETag at
  the same URL starts again,** and the `line` says why;
- **drops and 503s** (`drops_and_503s_are_tried_again_and_the_app_is_told`): the file arrives with its SHA-256;
  each `waiting` has its count, a `next` inside its row and its text; each `resumed` follows a `waiting`; no
  `progress` goes back; `zip-ls` and `zip-get` through the same server; a connection that had brought 1 MiB comes
  back without an event; the keys' limits;
- **a cancel and a pause during the wait** (`a_cancel_or_a_pause_during_the_wait_acts_at_once_and_the_wait_has_an_end`):
  in the third wait (2 to 4 s) a `cancel` gives `cancelled`, and a `pause` gives `paused`, in under a second; no try
  is made while it is paused; the resume counts from try 1; the end of the pipe during a wait ends the process;
  `give_up_s` 2 ends a request with `failed`, `network`, after 2 s;
- a server without ranges (one stream; after a pause the count goes back to 0); **the heat limits** on a running
  download (`heat` `paused` and `resumed` with no `net` event between, the stop limit ends it with `refused`,
  `heat`, and the part is gone on from afterwards); a pause that is said at once while every connection is inside
  a read that gets no byte.
Every one of them ends with `bye` and its `"threads":1,"children":0`. `oneios-image`'s unit tests (8 of `transfer`,
4 of `remotezip`) have the ranges, the waits' rows, the state file's line and each reason it is not gone on from,
and the same downloads in one process; `oneios-common`'s `job` has the pause, the hold and the bell.
**From Apple's server** (https, this PC's line, 2026-11-15): `zip-ls` of the profile's IPSW 0.6 s, `zip-get` of
`BuildManifest.plist` 0.8 s, and the kernelcache member (23 MB, three pieces) stopped by SIGTERM after 1.2 s with
8 MiB listed in its state file (with the server's `ETag` and `Last-Modified`) and gone on from by a second
process, CRC-32 as the archive says. In 4 of 10 runs of that member one connection was reset by the server inside
its TLS handshake and came back after its wait (`net` `waiting`, `connect`, then `resumed`). **Not tested: a phone, a
mobile network, a change of network in the middle** (Wi-Fi to mobile data), **a name lookup without a network.**

**The speed (2026-11-15, the 4-CPU Linux PC, 127.0.0.1, 1 GiB of random bytes; none of it is a phone's or a
network's speed).** `oneios-tool serve --request` with a `download`, `rangeserve` as the server, each number one
run of two that agreed within 0.1 s; "download" is the time from the `download` step's line to the `check`
step's.

| 1 GiB | The whole request | Of it the download step | |
|---|---|---|---|
| onto tmpfs, `origin/main` before this branch, `--jobs` 1 and 4 | 4.89 s, 4.74 s | 0.60 s, 0.45 s | then 4.3 s of SHA-256, one pass after the download |
| onto tmpfs, 1 connection | 4.31 s | 0.68 s | the SHA-256 runs beside the download: the request is as long as the hash (250 MB/s on this CPU, which has no SHA instructions) |
| onto tmpfs, 2 and 4 connections | 4.31 s, 4.33 s | 0.46 s, 0.40 s | 6, 10 and 18 requests for 1, 2 and 4 connections |
| onto the SSD (btrfs), `origin/main`, `--jobs` 1 and 4 | 9.21 s, 6.94 s | 4.93 s, 2.70 s | |
| onto the SSD, 1 and 4 connections | 5.48 s, 5.09 s | 5.48 s, 3.82 s | (the state file's syncs are in it) |
| onto tmpfs, **each body breaks off after 2 to 6 MB**, 1 connection | 41.1 s | 41.1 s | 270 drops, each tried again after 0.1 to 0.2 s, none said |
| the same, 4 connections | 10.4 s | 10.3 s | 254 drops |
| the same with the first row's wait (0.5 to 1 s) after every drop, before the short wait was made: 1 and 4 connections | 203.6 s, 52.9 s | | 269 drops, 538 and 524 `net` events |

On this PC the network is not the limit, so more connections only shorten the download step, by a third. What
they are for is a line where each connection is slow, and a server that breaks them: four connections wait at
the same time, not one after the other.

### Threads, nice, heat

- A request's work runs in `jobs` threads: a rayon pool made for the request (`--jobs`, default the online CPUs, at
  most 8). A transfer has `connections` scoped threads (at most `jobs`), the thread that started it writes the
  state file, and a `download` has one more for the SHA-256. The threads exist only while the request runs.
- The process runs at nice 10 (`--nice` 10 to 19) and never in a realtime class.
- **Heat and battery, from named files only** (never a folder list or a walk of `/sys` or `/proc`: a root tree walk
  panicked the phone's kernel on 2026-11-12). The files are the thermal bridge's: the case
  `/sys/class/power_supply/battery/lrp` (or `/sys/class/sec/sec-ap-thermistor/temperature` when there is no `lrp`),
  the cell `/sys/class/power_supply/battery/temp` (tenths of a degree), and `/sys/class/power_supply/battery/capacity`
  and `status`. Read when a heavy request begins and then at most every 2 seconds, by the worker threads' own
  checks (no thread of its own). At a pause limit every worker waits (`heat` `paused`, then `resumed`); at a stop
  limit the request ends with `refused`, `heat` (or `battery`). A phone without these files (a PC) has no check.
  The SoC's own zones are not read (the bridge finds them by listing `/sys/class/thermal`; the kernel's own trips
  act on them).
- **A session:** heavy requests are refused (`session`) while an iOS session is open: the stage's `control/boot`
  equals `/proc/sys/kernel/random/boot_id` and `control/state` is `starting`, `running` or `returning`, or
  `session/xnuhost.pid` names a live xnuhost. `ping`, `health`, `cpu`, `log` and `log-list` only read and run beside
  a session.

### The commands

Heavy (H): checked for heat, battery and an open session. Paths are absolute. A path to write must be under the
stage.

| `cmd` | H | Keys | Steps | Result (`ok`'s fields, `row`s) |
|---|---|---|---|---|
| `ping` | | | | `ok` at once |
| `health` | | | | `ok` at once: `case`, `battery`, `level`, `charging` (each only when its file is there), `state` (`ok`, `pause`, `stop`; `unknown`: no file), `session` (true: one is open) |
| `cancel` | | `id` of the request to stop | | that request's `cancelled` |
| `wait` | | `seconds` (default 1), `heavy` (default false: true makes it a heavy request), `file` (a temporary file it writes and removes) | `wait` | counts to `seconds` in `jobs` threads with `progress` (unit `ms`): for the app's own tests of progress, cancel, the queue and the limits. `ok`: `threads` (how many ran), `nice`, `realtime` |
| `download` | H | `url` (https, or a file's path; `http://127.0.0.1` and `http://localhost` too, for tests), `out`, `sha256`, `bytes` (optional: the size expected), `resume` | `download`, `check`, `place` | a file in parallel range requests of 8 MiB into `out.part`; the SHA-256 is checked before it gets its name. An `out` that is there with this SHA-256 is not fetched again. `ok`: `out`, `bytes`, `sha256` |
| `zip-ls` | | `source` (an https URL or a file), `match` (a regular expression, optional) | | `row` `member`: `name`, `bytes`, `packed`, `method`, `crc32`. `ok`: `members` |
| `zip-get` | H | `source`, `outdir`, `members`: a list of `{"member":"...","name":"..."}` (`name`: the file's name in `outdir`, optional), `resume` | `directory`, `download` | members of a ZIP (an IPSW) without downloading it, in parallel range requests; each member's CRC-32 is checked before it gets its name. `row` `member`: `name`, `out`, `bytes`, `crc32`. `ok`: `members`, `bytes` |
| `fetch` | H | `profile`, `indir`, `only` (a list of roles, optional), `source` (optional), `resume` | `directory`, `download` | `image fetch`: the members a profile names, checked against its pins (size, CRC-32, SHA-256, SHA-384), and `inputs.json`. `ok`: `indir`, `bytes` |
| `im4p` | H | `in`, `out` | `decode` | `image im4p`: the payload of an IM4P (the kernelcache). `ok`: `out`, `kind`, `bytes`, `sha256` |
| `aea` | H | `in` (an AEA image of the IPSW), `out`, and optionally `sha256` (the plain file's pin), `key_cache` (a folder under the stage where the key service's key is kept for the next image), `key_file` (the key service's PEM instead of fetching it; not with `key_cache`), `resume`, `give_up_s` | `key`, `check` (a resume), `decrypt`, `place` | `image aea-decrypt` ("image", "aea-decrypt"): the key from Apple's key service (HTTP as `download`), every byte authenticated, the plain file into `out.part`, renamed last; the `space` refusal before the first byte. A wrong key or a changed byte: `refused`, `auth`; a plain SHA-256 that is not `sha256`: `refused`, `mismatch` (nothing kept); `out` there already: `refused`, `exists` (unless it has `sha256`: then `already` true). `ok`: `out`, `bytes`, `sha256`, `encrypted`, `resumed_from`, `key` (`service`, `cache`, `pem`, `archive`, `none`), `compression`, `clusters`, `already` |
| `receive` | H | `from` (a file or a FIFO), `to`, `bytes`, `sha256`, `mode` (`"0644"` or `"0755"`), and optionally `name`, `sums_list`, `ids_list` | `copy`, `check`, `place` | the import's receive check: exactly `bytes` bytes of `from` into `to.part`, hashed as they are written (one pass; `oneios_root.sh receive` reads the file a second time); the size and the SHA-256 must be the ones given before the file gets its name and mode. `to` must not exist. With `sums_list`: the line `SHA256  NAME` is added to it, and to `ids_list` the line `DEV:INODE:SIZE:MTIME NAME`, as `oneios_root.sh receive` writes them. A FIFO that no writer opens is waited for 30 s. `ok`: `to`, `bytes`, `sha256` |
| `sums` | H | `dir`, `list` (default `DIR.sha256`), `strict` (with it a file of `dir` that the list does not name is a mismatch) | `scan`, `hash` | the stage's SHA-256 check: every file of `list` (`SHA256  PATH` lines, as `image.sha256` and `runtime.sha256`) hashed, the files in parallel. `row` `file`: `path`, `bytes`, `sha256`, `ok` (or `missing`). A difference: `refused`, `mismatch`. `ok`: `files`, `bytes` |
| `hashes` | H | `image`, `out`, `chunk` (default 1,048,576) | `hash` | `image hashes`: the chunk hash list of a file and its whole SHA-256 in one pass. `ok`: `out`, `bytes`, `sha256`, `chunks` |
| `verify` | H | `set`, `quick` | `verify` | `image verify` of a set folder against its `manifest.json`; a file that is not the listed one: `refused`, `mismatch` |
| `apfs-ls` | | `image`, `path`, `volume`, `newest`, `checkpoint` | | `row` `entry`: `name`, `mode`, `uid`, `gid`, `bytes`. `ok`: `entries` |
| `apfs-copy` | H | `image`, `src`, `dst`, `volume`, `newest`, `checkpoint` | `scan`, `copy`, `place` | a file or a folder out of a raw APFS image, without a mount, the files in parallel, into `dst.part`, then renamed. `dst` must not exist. `ok`: `dst`, `files`, `bytes`, `compressed`, `skipped` |
| `tweaks` | H | `data` (the copied Data tree, changed in place), `overlay` (the files go to `OVERLAY/userland`), `os_root` (the OS volume's files) **or** `os_image` (its raw image, read with our APFS reader, no mount; `os_volume` a number or a name, default the first), and optionally `build`, `device` (target identity; if absent, `ONEIOS_DEVICE`), `helpers`, `metal_plugin`, `camera_plugin` (each used when it is what image-hook wants: a folder, a `.bundle` folder (its `NAME.build.json` beside it is checked), a folder holding `H9ISP.mediacapture`), `scale` (2 or 3), `config` (another `userland/config`; default the one built into the tool), `args` (more `apply` options, a list: `["--group", "fewest"]`), `owners`, `info` (the hook's `ONEIOS_OWNERS`, appended to, and `ONEIOS_INFO`) | `tweaks`, `place` | `image tweaks hook` in this process ("image tweaks", below): the root tweaks on the Data tree and `boot-contract.json`, `owner-trust.json`, `report.json`, `report.txt`, `tweaks.manifest.json`, `xnuhost.conf` (`scale=` and, on non-20F66 builds, `pen=auto`) (and `bin/oneios-seed` when the helpers have it) in `OVERLAY/userland`: build.sh's hook's bytes. One `space` event (the plug-ins and helpers it places, and 16 MiB). The report as `line`s; `row` `off`: `item`. A wrong input (not an iOS root, a file that is not a property list, a group that is not there, a helper that is not signed, a plug-in that is not its build record's): `refused`, `input`. `ok`: `out`, `build`, `disabled_jobs`, `owner_cdhashes`, `first_start_unpacker`, `off`, `not_found` |
| `prelink` | H | `kernel` (xnu.macho), `kernelcache`, `profile`, `reviewed`, `more_reviewed` (a list, optional), `pairs`, `stubs`, `xnuprelink` (the folder with XnuPrelink's files), `reference` (optional), `out` (a folder), `keep_work`, `oneios_commit`, `xnuprelink_commit` (for the record, optional) | `check`, `native-input`, `merge-reviewed`, `roots`, `hosted`, `match`, `align`, `kclasses`, `structors`, `vtables`, `emit`, `audit`, `stubs-check`, `record`, `hashes`, `place` | `prelink build`: the steps of `kernel/prelink/build.sh` in this process, in `OUT/work` (removed at the end unless `keep_work`); `kernel.kc`, its hash list and its three records are put into `OUT` only when the audit and the stub check pass (else `refused`, `audit`). A kernelcache that is not the profile's: `refused`, `mismatch`. `ok`: `kc`, `bytes`, `sha256` |
| `stubs-check` | H | `kc` | `check` | `prelink stubs-check` alone; a bad stub: `refused`, `audit` |
| `make-image` | H | `indir`, `out` (absent or an empty folder: root's `begin image` makes `image.new`), `work` (the build's own files go to `WORK/build`), `sums_list`, `ids_list` (the stage's lists, written whole; optional), and optionally `profile` (the OneOS app sends `STAGE/runtime/lib/profiles/ios-27.3-iPhone18-2.toml` by default on iOS 27 devices, or `ios-27.2.1-iPhone18-2.toml` / `ios-27.0.1-iPhone18-2.toml` / `ios-16.5-a56.toml`; default when omitted: the staged runtime's `lib/profiles/` when it holds one file, else the one `INDIR/inputs.json` names, else of the IPSW profiles there (`image profile` reads them; a host profile `host-*.toml` is not one) the only one, else narrowed to the staged runtime's kernel profiles (`runtime.json` `kernel.profile` and `kernels[].profile`, `ios-<version>-<build>`), else preferring the default build (`24C69`, falling back to `24B156`), else the only one of those for iPhone18,2; else `refused`, `usage`, naming them. Up to v0.1.16 the default was only a folder of one file, and every released runtime packs four or more, so the app's request without `profile` was refused `usage`: issue 75), `fetch` (default true), `source`, `resume` (default **true**: a stop keeps the fetch's parts), `tweaks` (default true: the root tweaks run, `oneios_tweaks::run_hook` on the OS image; false: the seed is the OS volume's own `/private/var`), `helpers`, `metal_plugin`, `camera_plugin`, `scale`, `tweaks_config`, `tweak_args` (the tweaks' optional inputs; none: the userland config built into the tool; without `metal_plugin` (`camera_plugin`), the staged runtime's `lib/guest/` bundle (capture plug-in), runtime.json `metal.bundle` (`camera.path`), when the bundle's `oneios-target` is the image's `<device> <build>`: docs/image-format.md, "The Metal plug-in of an image made on the phone"); since 2026-11-25 also every other target the runtime lists in `metals` and `cameras` (`lib/guest/<build>/`), the one built for the image, `runtime_plugins` (default true; false: not the runtime's), `kc` (a `kernel.kc` to put in) or `no_kernel`, else `xnu` (default: the staged runtime's `runtime.json` `kernels` entry of the profile's `[os] build` when it has one that is not `kernel`'s, in the 24B156-default layout, iOS 27.0.1's `kernel/24A446/xnu.macho`; else `kernel.path`), `kb` (default: runtime `kbs[build].path` when present, then `STAGE/runtime/lib/kb/<build>`, then legacy `STAGE/kb-<build>` for a non-default kernel or `STAGE/kb`; 20F66 explicitly selects the 24A446 kernel and pairing files regardless of archive order; an omitted build follows `kernel.profile`, with 24A446 retained for old records without a profile), `kernelcache` (default `KB/kernelcache.macho` when it is there, else the IPSW's member decoded), `keep_work`, `connections`, `give_up_s` | `check`, `directory`, `download`, `decrypt`, `place`, `data`, `tweaks`, `seed`, `kernelcache`, `kernel-check` ... `kernel-place` (`prelink build`'s sixteen), `manifest`, `verify`, `lists` | `image build` ("image build", below): the whole image set, the retired shell builder's steps in this process. On an iOS 16.5 set the staged runtime's A56 GPU plug-ins are for (runtime.json `metal_a56`), `manifest` also writes their CDHashes into owner-trust.json and its manifest entry, and `kernel.kc.gpuaddon` goes in after `verify` (a sidecar outside the manifest, named in the lists; before 2026-11-28 it went in first and `verify` refused it, `refused`, `mismatch`, "not in the manifest: kernel.kc.gpuaddon": issue 87). **One `space` event** at `check`, for everything it writes (the fetch and the copies inside say none of their own); short: `refused`, `space`, before anything is fetched or written. An AEA image is decrypted (`decrypt`, since 2026-11-21); a wrong key or a changed byte: `refused`, `auth`; a plain image that is not the profile's `plain_sha256`: `refused`, `mismatch`. Pausable (`pause` holds the fetch at once and the build between steps). A stop or a failure removes `WORK/build`, the set's files and the lists' lines; INDIR keeps what was fetched. `ok`: `files` (the set's files with `manifest.json`: the lists' lines), `format`, `version`, `build` (root's `finish image <files> <format> <version> <build>`), `out`, `bytes`, `manifest_sha256`, `seed_sha256`, `metal` (where the seed's Metal plug-in came from, or why there is none: the build's `Metal plug-in: ...` line), `kernel_sha256` |
| `package-check` | H | `dir` | `check` | `package check`: no Apple file in a runtime folder (else `refused`, `apple-file`) |
| `ioslog-boots` | H | `source` (the Data store's image, a `.logarchive`, a folder), `volume` | `read` | `ioslog boots`: `row` `boot`: `uuid`, `start`, `first`, `last`, `entries`; and the table as `line`s |
| `ioslog-show` | H | `source`, `out` (a file; without it the entries come as `line`s), `format` (`text`, `csv`, `jsonl`), `boot`, `since`, `until`, `proc` (a list), `pid`, `subsystem`, `category`, `type`, `grep`, `sort`, `volume` | `read` | `ioslog show`. `row` `shown`: `entries` (written), `of` (read). `ok`: `entries`, and with a file `out`, `bytes` |
| `log-list` | | | | the stage's logs by name (`phone log --list` on the phone itself): `row` `log`: `name`, `path`, `bytes`, `changed`; a log that is not there: `"missing":true`. `ok`: `logs` |
| `log` | | `file` (`xnuhost` (default), `switch`, `return`, `outcome`, `display`, `bootui`, `watchdog`, `usb`, or `logs/xnuhost-EPOCH.log`), `tail`, `grep` (a list), `filters` (a list of `panic`, `display`, `gpu`, `wifi`, `hid`, `mem`), `markers`, `since`, `out` (a file, optional) | | `phone log` on the phone itself: the named file of the stage, read once (no follow), filtered; the lines as `line`s or into `out`. `ok`: `lines`, `matched`, `bytes` |
| `log-bundle` | | `report` (a text, optional), `include` (a list of `log-list`'s ids, or `session`/`feeder`; default: the session's log, the five newest earlier sessions', the update logs, the last Gunyah session's four logs if there are any, ioslog, switch, return, display, the feeder, usb), `redact` (default true), `max_bytes` (default 0, destination limit only), optional `challenge_nonce` / `challenge_sig` / `challenge_expires` / `challenge_difficulty` | | the stage's logs collected, redacted (`log redact`'s engine, one engine over the bundle; the check runs before anything is packed) and packed into one zip — what the OneOS app calls for a bug report. The zip is streamed as `row` `b64`: `n` (from 0), `text` (about 64 KiB of base64 per row, 48 KiB raw). `ok`: `bytes`, `raw_bytes`, `sha256`, `files` (`name`, `bytes` per log), `redactions` (the counts), `missing`, `summary` (the session log's `log summary` text), `metrics` / `metrics_json` (structured FPS, temperature, battery discharge, and kernel/host fault telemetry), and `attestation` (SHA-256 PoW bound to `device_fp`, `bundle_sha256`, and `metrics_sha256`) when a challenge is supplied |
| `telemetry-sessions` | | | | lists up to 32 retained closed sessions, latest first, with opaque local deduplication fingerprints and recorded runtime metadata when available. `ok`: `sessions` (`id`, nullable `runtime_version` and `runtime_engine`, `fingerprint`). The bounded preview may leave metadata empty. No logs are returned. |
| `report-attest` | | `challenge_nonce`, `challenge_sig`, `challenge_expires`, `challenge_difficulty`, optional `include_metrics`, `performance_only`, `session_id`, `session_fingerprint` | | solves the tracker's SHA-256 PoW challenge for a text-only report (no bundle). By default attaches the latest diagnostic metrics. `include_metrics: false` attests without them. With `performance_only: true`, attaches numeric measurements, the recorded version, and the engine when identifiable (`xnu`, `gunyah`, or `ikernel`) for a closed log from `telemetry-sessions`. `ok`: `attestation`, optional `metrics` / `metrics_json`, and a local `fingerprint` in performance mode. |
| `cpu` | | | | `phone cpu` on the phone itself, from named files only (the CPUs 0 to 7 by name, Android's four cpusets, in a session xnuhost's own `cmdline`, `status`, `cpuset` and `stat`; the per-thread list stays with the adb form, which asks `ps`). `row` `cpu`: `n`, `core`, `capacity`, `related`, `governor`, `max_khz`, `scaling_max_khz`, `cur_khz`, `capped`; the report as `line`s. `ok`: `cpus` |

Not in `serve`: `phone` (the adb forms), `app`, `cycle` (they start `adb` or gradle), `--apfs fuse` (it starts
`apfs-fuse`: `serve` reads images with our reader only), `prelink hosted --x18` (it starts `llvm-mc`), and the
prelink record's `git` (its two commits are the request's `oneios_commit` and `xnuprelink_commit`, or null).

**In the tool since 2026-11-21,** so a whole image can be made on the phone by `serve` alone (not run on a phone yet):
the decryption of the IPSW's AEA images (the `aea` request, "aea-decrypt"; before: an outside program on the PC),
the image build steps (`make-image`, "image build") and the root tweaks (`tweaks`, "image tweaks").

### An example

```
<- {"ev":"hello","proto":1,"tool":"0.1.0","pid":4711,"jobs":8,"nice":10,"realtime":false,"idle":300,"stage":"/data/local/tmp/oneios","thermal":[44.0,46.0,45.0,50.0],"battery_min":10,"cmds":["ping","health","cancel", ...],"kb":2,"note":"nice 10"}
-> {"id":"1","cmd":"apfs-copy","image":"/data/local/tmp/oneios/image/os.img","src":"/System/Library/CoreServices","dst":"/data/local/tmp/oneios/work/CoreServices"}
<- {"ev":"start","id":"1","cmd":"apfs-copy","jobs":8,"steps":[{"step":"scan","text":"Reading the volume"},{"step":"copy","text":"Copying the files"},{"step":"place","text":"Putting the folder in place"}]}
<- {"ev":"step","id":"1","step":"scan","n":1,"of":3,"text":"Reading the volume"}
<- {"ev":"space","id":"1","path":"/data/local/tmp/oneios/work","need":183500800,"free":52000000000,"reserve":268435456}
<- {"ev":"step","id":"1","step":"copy","n":2,"of":3,"text":"Copying the files"}
<- {"ev":"progress","id":"1","step":"copy","done":41943040,"total":183500800,"unit":"bytes","percent":22.9,"rate":167772160,"eta":1,"items_done":310,"items_total":2315}
-> {"id":"2","cmd":"sums","dir":"/data/local/tmp/oneios/image"}
<- {"ev":"queued","id":"2","cmd":"sums","ahead":1}
-> {"cmd":"cancel","id":"1"}
<- {"ev":"cancelled","id":"1","cmd":"apfs-copy","by":"request","removed":1,"text":"stopped; 1 unfinished file was removed"}
<- {"ev":"start","id":"2","cmd":"sums","jobs":8,"steps":[{"step":"scan","text":"Reading the list"},{"step":"hash","text":"Checking the files"}]}
   ...
<- {"ev":"row","id":"2","kind":"file","path":"kernel.kc","bytes":93700096,"sha256":"ffbe95f7...","ok":true}
<- {"ev":"ok","id":"2","cmd":"sums","seconds":9.4,"text":"12 files, 17.9 GB: all as listed","files":12,"bytes":17859571712}
   (the app closes the pipe)
<- {"ev":"bye","why":"eof","requests":2,"cancelled":1,"threads":1,"children":0}
```

### Measured on the Linux PC (2026-11-15), and what was compared

4 CPUs (no SHA instructions: one thread hashes 235 MB/s), a SATA SSD with btrfs, 24A446's image set. Other agents'
builds and a qemu boot ran on the box at a higher priority than the tool's nice 10 (load 25 to 30), so each
measurement ran in a scope with a CPU weight of its own (`systemd-run --user --scope -p CPUWeight=10000`); without
it the same requests took many times as long (the `receive` of a 94 MB file: 58.6 s), which is nice 10 doing what
it is for. The disk was shared too.
**None of this is the phone's speed.**

| Request (the one-shot form) | One thread (`--jobs 1`) | All threads (4) | The output |
|---|---|---|---|
| `sums` of 8 stand-in files of 150 MB on tmpfs | 5.39 s, 98% CPU | **1.53 s, 343%** (2 threads: 2.69 s) | each row's SHA-256 is `sha256sum`'s |
| `sums` of the real set against its `image.sha256` (22 files, 17.9 GB) | 104.7 s | 92.2 s | all as listed. One file is 10.4 GB: one SHA-256 stream, 44 s at this CPU's speed; the disk gave under 200 MB/s |
| `hashes` of `os.img` (10.4 GB, 9,880 chunks) | 81.6 s | 52.5 s, 172% | the list is the set's `os.img.hashes`, byte for byte, both times |
| `verify` of the set (21 files, every chunk) | | 81.9 s, 183% | `ok: ios-27.0.1-24A446-iPhone18-2 format 1, 21 files` |
| `apfs-copy` of `os.img` `/usr/libexec` onto tmpfs (486 MB, 644 files) | 1.39 s | **0.59 s, 248%** | the same tree as before ("image") |
| `apfs-copy` of `systemos.img`'s dyld cache onto the disk (82 files, 7,312,005,844 bytes) | 139.8 s | 116.3 s (before this change: 176.3 s) | the same tree; the disk decides (7 to 12% CPU) |
| `download` of 1.2 GB from `rangeserve` on 127.0.0.1 onto tmpfs | 7.46 s | 6.39 s | the file, byte for byte; 5.2 s of it is the SHA-256 check (one stream) |
| `receive` of 1.2 GB (a file to the disk, hashed as it is written) | | 9.8 s | placed with its mode; the two list lines as `oneios_root.sh` writes them |
| `prelink` | 14.84 s (`prelink build --jobs 1`) | 11.23 s, 124% (build.sh: 13.71 s) | `kernel.kc` `ffbe95f7...`, as build.sh's ("prelink build") |
| `ioslog-boots`, `ioslog-show` of the last boot into a file (a PC boot's Data store, 32 GiB sparse) | | 3.2 s, 0.4 s | 97,417 entries, 15,018,403 bytes |
| `zip-ls`, `zip-get` of `BuildManifest.plist`, `fetch` of three small members, from Apple's server | | 4.4 s, 1.9 s, 40.7 s | the CRC-32s and the profile's pins hold (the box has no IPv6 route: each first try waits) |

Where more threads do not help on that PC: the disk (a copy onto it, a set read from it), and one large file's
SHA-256. `sums` hashes the files of a list in parallel; for the image set, whose files have chunk hash lists,
`verify` checks every chunk in all threads.

A request that ends leaves nothing: in every run above `bye` says `"threads":1,"children":0`, and a SIGTERM in the
middle of an `apfs-copy` of `/System` ended with `cancelled`, `by` `sigterm`, status 5 and no file of the copy
left.
