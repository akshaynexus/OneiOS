# Working on OneiOS

OneiOS runs iOS alongside One UI. The Galaxy S24 Ultra is the primary test phone.
Check [current support](README.md), [architecture](docs/architecture.md) and
[build instructions](docs/building.md) for the device, engine and build you are changing.

## Fixes and verification

1. Start with existing evidence in `out/session-logs/`, the iOS log and `xnuhost.log`.
   Trace symptoms to code. For performance issues, check for leaks, busy loops, repeated events,
   redundant redraws and per-frame or per-key work.
2. Fix the cause. Add durable diagnostics alongside a fix when useful. Do not spend a commit,
   helper task or phone boot solely on temporary instrumentation.
3. Run relevant host checks, build the affected components and update their docs in the same commit.
   Use `runtime/host-tests.sh`, `kernel/tests/host.sh` and applicable unit tests.
   Skip QEMU boots (including `QEMU=1` and bench boots) unless the owner requests them.
4. Report the change, host checks and remaining work. For each phone tested, give the model,
   build and relevant log lines. Otherwise say **not booted** and list what to stage and how to verify it.

| Decision | Evidence required |
| --- | --- |
| Fix or close an issue | Phone testing is optional unless explicitly requested. Use the issue criteria below. |
| Verify runtime behavior | Use an authorized phone. Host tests alone cannot establish device behavior. |
| Ship a changed S24 Ultra default | Compare baseline and candidate boots on the phone using `frame:`, `touch:` and `thermal:` logs. Without that comparison, retain the current default. |
| Change public device status | Use a phone boot with a public source. Follow the tracker rules below. |

## Protect the return to One UI

- Root phone tools must restore what they change. Keep `xnuhost` and helpers in their namespace
  and cgroup. Never grab side keys (`event0`, `event2`, `event4`), lower OOM scores, write to
  `/sys/power`, reboot or use realtime scheduling outside the exception below. See [the interface](oneos/interface.md).
- In Android takeover on every device, battery temperature **≥55 °C** must request return to One UI
  and hold CPU at **60% or lower** until return. Preserve stricter caps. Test the latched limit and
  return with a cool case and with another cap active. Keep this enabled in all defaults.
  Any exception requires an explicit user opt-out.
- Keep guest RAM fixed, prefaulted and locked (`ram-giveback=0`, `mlock`). Allocate what fits
  after `ram-session-reserve`. Use all CPU cores and avoid project GPU caps. Preserve thermal safeguards.

### Realtime scheduling exception

Only `--mode ikernel` may run iOS-designated realtime threads (Mach time-constraint or realtime
`USER_INTERACTIVE`) at `SCHED_FIFO` 1–40. Only the return guard may run above that band, at FIFO 50.
Enforce `RLIMIT_RTPRIO`, drop `CAP_SYS_NICE`, set `RLIMIT_RTTIME` to 200 ms and never write
`sched_rt_runtime_us`. Disable with `ikernel-realtime=0`. See
[realtime.rs](runtime/xnuhost/src/ikernel_host/realtime.rs).

## Runtime and kernel changes

- Enable validated fixes in the applicable device or backend defaults so existing installs benefit
  on update. Preserve explicit settings. Avoid new settings or image rebuilds unless necessary.
  Provide a switch or documented rollback for risky changes. The S24 Ultra release check applies
  to runtime config, display, Metal switches and capability flags.
- Get owner approval before disabling a working capability or downgrading a shipping backend.
  Releases default to `metal2vulkan-rt`. Publishing legacy `624bab3` also requires `ONEIOS_ALLOW_LEGACY_METAL=1`.
- Run per-frame processing on the GPU. If CPU work is unavoidable, split scans, hashes, blits,
  conversions and shader or buffer processing across workers such as `COPY_POOL`.
- Put hosted kernel changes in numbered `#if XNU_HOSTED` patches. Fix panic causes and document
  any assertion removal in the patch. Gate optional and diagnostic hooks **at the call site**
  before evaluating arguments, casting or dereferencing IOKit or XNU pointers.
- Keep upstream patches separate and ordered, including through rebases and conflict resolution.
  Have `oneios-tool` fetch or reuse the pinned series, skip changes already upstream and identify
  which patches local adaptations replace. Verify clean application from the pinned base before
  committing or pushing. Combined diffs belong only in ignored build output.
- For binary or hypervisor analysis, summarize the relevant symbols and selector chains. Omit raw disassembly dumps.

## Builds and tooling

- Use a supported local host or a runner you control. Never search for maintainer machines.
  Only if an existing `gh api --hostname github.com user --jq .login` succeeds as exactly
  `akshaynexus`, prefer suitable local Linux, then the configured Linux runner over Tailscale.
  Use the configured Mac for macOS work. Use only endpoints already authorized for this session.
  Do not install `gh`, sign in or switch accounts to activate this preference.
- Check free space on the target volume before kernel builds or large copies. Preview cleanup
  with `./clean.sh`. Preserve active jobs, uncommitted changes and rollback files.
- Use `oneios-tool build all --profile 24B156` for a full build with that profile, or
  `oneios-tool build <component>` for one stage. Implement new build steps in Rust under
  `tools/oneios-tool`. Support both paths and route GUI builds through `build all`.
  Include components by default and document opt-outs. Share caches and artifacts, build each
  component once and use all CPUs unless `JOBS` or `--jobs` limits them.
- Keep invocation, validation, staging and packaging in Rust. Migrate callers and remove obsolete
  launchers in the same change. Use POSIX shell only for auxiliary scripts and `oneios-tool json`
  for JSON. No Python in project files, CI or documented commands. Pinned dependencies may use it internally.
- For supported apps, check `xtool sdk status` and `swift sdk list`. Prefer source builds with
  the xtool Darwin SDK, Swift and Clang. Honor SDK overrides, document required alternatives
  or prebuilts and verify the app bundle.
- After each Rust edit run `cargo fmt --all` in each touched workspace. Run
  `cargo fmt --all --check` before committing.
- Keep Apple files and derivatives in ignored `inputs/` or `out/`. Never commit or release them.
  Never send the owner's email to any service.

### Long jobs

Run long jobs in the background with saved logs. Use the environment's completion notifications
or `scripts/bg.sh NAME CMD` with tmux for persistent jobs. Follow filtered logs and verify the
exit status. Do not poll or use sleep loops.

Under AK Code (`T3CODE_PROGRESS_URL`, `AKCODE_PROGRESS_URL` or `T3CODE_THREAD_ID`), preserve
`T3CODE_*` and `AKCODE_*` variables. Keep default or `--progress text` output for long commands.
Only suppress progress when machine-readable output requires it. Route new long-running commands
and wrappers through `oneios_common::progress`.

## Phone workflow

1. Find the authorized phone with `adb devices -l` or `adb mdns services` on the connected host.
   Use `oneios-tool phone`, `app` and `cycle`. For missing operations, document any direct adb
   fallback and add CLI support.
2. Save the previous kernel and its hash (`oneios-tool phone sums`). Stage runtime changes with
   `oneios-tool phone stage runtime-asis DIR` and changed image files with
   `oneios-tool phone manifest DIR --stage`. Include matching kernel hashes. Start with
   `oneios-tool phone switch` and return with `oneios-tool phone return`.
3. Use `oneios-tool phone conf` for session settings. The mutable
   `/data/local/tmp/oneios/config/xnuhost.conf` overrides the legacy image overlay and needs
   no manifest update. Remove diagnostic switches after testing the fix.
4. Follow `oneios-tool phone log --follow --grep PATTERN`. Save host logs with
   `oneios-tool phone log --save FILE` and collect iOS logs with `oneios-tool phone pull-log DIR`.
   Analyze with `oneios-tool log summary` and `oneios-tool ioslog`. Pull the full store only
   when needed. Avoid copying `data.img` for logs.
5. Capture the GPU framebuffer with `oneios-tool phone screenshot --out PATH`
   (`oneios_phone::snapshot::run`). Reserve `--photos` and `oneios_phone::screenshot::run`
   for explicit tests of the iOS screenshot and Photos workflow.

## Git and collaboration

- Split independent work among parallel helpers on the same branch and worktree. Assign disjoint
  files. Use a separate worktree only for isolation. Apply the same verification rules to isolated work.
  Run host tests before merging. Archive interrupted work, including untracked files,
  before cleanup. Remove the temporary worktree and branch after merge.
- Review each diff. Commit only your paths with `git commit -- <paths>`. Never use `git add -A`
  or include someone else's changes. Before pushing to `main`, rebase onto or merge current `origin/main`.
- For [device forks](docs/forks.md), follow [CONTRIBUTING.md](CONTRIBUTING.md). Target
  `akshaynexus/OneiOS` on `main` and isolate device changes behind a profile or backend option.
  Leave S24 Ultra defaults unchanged.
- In T3 Code, link every issue you take on and PR you create, push to, review-fix or merge
  (`link_issue`, `link_pull_request(s)`). Unlink closed issues and closed or merged PRs.

## Releases

1. Run and fix host tests separately. Check the S24 Ultra release requirement above.
2. Before publishing, [preview both bodies](docs/building.md#public-release-notes) with
   `oneios-tool release-notes`. Put main changes in `docs/changelogs/v<VERSION>.md` and
   kit-only changes in `docs/changelogs/sapd-kit-<VERSION>.md`.
3. Use `oneios-tool release VERSION --skip-tests`. Keep runtime package and auth add-on checks enabled.
4. After publication, review all open issues using the rules below.

Use short, user-facing bullets under sentence case `##` headings. Link each change to its PR
or commit when possible. Keep migration warnings and compatibility limits. GitHub supplies the
title and the CLI adds comparison links and APK updater metadata. Omit routine setup reminders,
test and phone results, logs, checksums, build details, raw commit lists and issue triage.

## Issues

- Include `Fixes #N` or `Closes #N` in PR descriptions for fully resolved issues.
- After every public release, read every open report and latest comments, including older issues.
  Match the device, engine, build and symptoms to the published tag and shipped assets, including
  the app revision. A changelog entry or commit on `main` alone is insufficient.
- Recheck before closing. Close confirmed fixes as completed. Keep partial fixes, uncertain matches,
  regressions on the new build and active trackers open. Verify closures and report links to fixes
  and reasons for leaving issues open.
- **Galaxy A-series iKernel** is unsupported unless a merged support PR covers the model.
  Check the engine, model, comments and linked PRs. Keep reports open during active support PRs
  and review those PRs on merit. Otherwise reply once and close individual unsupported requests
  and reports as **not planned**. Community boots and automatic profiles do not establish support.
  Assess hosted XNU, mixed trackers and supported-device bugs separately. Resolve uncertainty first.

## Public device tracker

Follow [the tracking guide](.claude/skills/track/SKILL.md) and the saved `auto`, `ask` or `off`
preference in `~/.config/iosonand/agent-prefs.json` for [iOSOnAnd](https://hackios.appaiproxy.com).
Use `akshaynexus/OneiOS` and `s24-ultra` for this port. Forks use their own phone and
[generic tracker guide](skills/iosonand/SKILL.md).

- After pushing the boot evidence, use `status-set` for each changed area with the observation,
  device, date and public commit or doc. Ask before changing manual states or posting any media.
- Read `cli.mjs` before first use. Use gist proof (`node cli.mjs login`), never `login --token`.
  If `whoami` returns 401, skip the update and tell the owner to run `/track` once.
  Do not upload personal details or Apple files.

## Documentation

Update affected docs with the code. Give working commands and separate verified results from
assumptions. Keep status tables plain and concise. No emojis in docs, README or its sync script.

| You changed | Update |
|---|---|
| How far the boot gets | `README.md` "Status", `kernel/patches/oneios-hosted/README.md` "How far it boots" |
| A build or run step, a script's options, an output path | `docs/building.md` (and the script's header comment) |
| How the parts fit together | `docs/architecture.md` |
| xnuhost, the loader (`runtime/loader`, the device tree), `hostcall.h` | `docs/booter.md` |
| A kernel patch | `kernel/patches/oneios-hosted/series` comments and `README.md` |
| The prelink, `kernel.kc` | `kernel/prelink/README.md` |
| The kernel build, the iPhone profile | `kernel/README.md`, `kernel/profiles/iphone18-2-ios27.md` |
| The image set, the IPSW profile | `docs/image-format.md` |
| Root tweaks, daemon policy, the device identity, guest helpers | `docs/userland.md` |
| A hardware bridge or driver (touch, pen, audio, camera, encoder, Wi-Fi, ...) | `docs/hardware.md` and its `README.md` |
| The GPU path | `docs/gpu.md` |
| The display helper | `runtime/display/README.md` |
| The runtime package, releases, CI, the `app/` submodule | `docs/releases.md` (and `oneos/interface.md` for the fork's ABI) |
| `oneios-tool` (any command) | `tools/oneios-tool/README.md`, `docs/building.md` section 10 (phone and cycle: sections 6 and 7) |
| A reference repo or pin | `docs/references.md`, `scripts/setup/get-references.sh` |
