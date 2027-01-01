# Progress output and guest build options

[CLI reference](../README.md)

Use text progress for unattended jobs. Preserve AK Code environment variables unless a machine-readable protocol requires different output.

`build --progress json` emits `@@BUILD_PROGRESS ` records on stderr for the desktop GUI and other clients.
Builds emit phase changes, completed units, measured units per second, and a phase ETA when available.
Long-running build, release, fetch, GSI, image, fwprep, and phone commands also report live progress, stages,
and ETA through `akcode-progress` (`oneios-common/src/progress.rs`):
- In AK Code (`T3CODE_PROGRESS_URL` / `AKCODE_PROGRESS_URL` / `T3CODE_THREAD_ID`) and interactive OSC 9;4
  terminals, every pipeline, task, and parallel orchestrator (`build all`, `release`) streams `akcode-progress`
  v0.3.2 `BuildReporter` / `LaneHandle` updates via HTTP or OSC 9;4 (per-stage or parallel-lane
  progress, EWMA ETAs, child PIDs, and live process-tree CPU/RAM/Disk I/O telemetry) with RAII cleanup on
  drop or failure.
- For a local AK Code server bound to a specific network interface, keep the thread's environment intact.
  The reporter verifies that the local listener matches `T3CODE_HOST`, `T3CODE_PORT` and the progress URL
  before sending the session token. Loopback listeners continue to work without a host override.
- When `stderr` is non-interactive or `T3CODE_THREAD_ID` is set, throttled plain-text single-line milestones
  go to `stderr` only on stage transitions, every >=10% step or >=15s elapsed, and on done/error
  (`[oneios progress] 42% | Stage 2/4: ... | ... | ETA ...`), keeping `stdout` clean and forwarding child
  subprocess output (`curl`, `git`, `ninja`, `cmake`, `cargo`, `adb`, `fastboot`).
- Passing `--quiet` / `-q`, `--json`, `--progress off`, `--progress json`, or setting `AKCODE_PROGRESS=0`
  disables AK Code and agent progress emission so machine-readable output and `serve`/`mcp` protocols stay
  untouched.
The guest builder uses `UniXNU/NativeMetal` (`NativeAdrenoMetalV2`) by default for `xnuhost` (zero `metal2vulkan`/Turnip
linkage). `--metal-rt` (or `--metal-runtime rt`) selects the `metal2vulkan-rt` + Turnip fallback, and `--no-metal-rt`
explicitly selects the legacy `624bab3` backend. Run `oneios-tool build guest nativemetal test` for the
`UniXNU/NativeMetal` Rust workspace and `xnuhost` `VirtGpuChannel` unit tests. Build commands skip test suites
by default and still validate the artifacts they produce. `build image` and `image build` accept
`--patch-fairplay DIR` and `--patch-sapd DIR` to include local materials in the new Data seed and overlay.
The sapd option enables the boot service without editing the OS launchd cache; on the addon path the store/AMS
daemons load the Mescal hook from hosted patch 0124 (exec-time `DYLD_INSERT_LIBRARIES`, gated on the sapd
enabled marker), not from the launchd cache. See docs/sapd.md.
Run `oneios-tool build guest metal-rt test` for the pinned Metal RT host tests and the large
render-constant shader regression. The regression requires `llvm-as` (LLVM with opaque-pointer
IR support) and `spirv-val` (SPIRV-Tools with Vulkan 1.3 validation). This command does not
require a handset or iOS SDK.

See [Building and testing OneiOS](../../../docs/building.md#build-from-one-cli).
