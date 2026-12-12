# Native guest memory policy

The native supervisor supplies fresh `/proc/meminfo` data and the
`memory.current`, `memory.high`, and `memory.max` values for the complete
non-root ancestor chain. Admission budgets from the tightest limit and leaves
the configured One UI recovery reserve. It rounds down to a host page and
rejects a budget that cannot support the required working set and reclaim
margin. The working set becomes the requested `memory.min`. The kernel can
reduce effective protection when ancestor budgets are tighter.

Before letting the bootstrap attach, the supervisor applies the plan to an
exclusive, empty child group, including `memory.swap.max=0`.
`validate_empty_child` checks the configured limits, `cgroup.events`, and
current memory and swap charges. Keep ownership through attachment because
these reads do not constitute an atomic snapshot. The bootstrap must enter the
group before allocating guest memory. It must prefault and successfully lock
the required wired ranges before handing control to guest code.
`validate_wired_set` checks the distinct bytes actually wired.

During a session, `pressure` uses fresh memory and swap charges together with
host `MemAvailable`. Any guest swap use or loss of recovery headroom requests
return to One UI. Above `memory.high` it can suggest one suspended or
background guest app for reclaim. Revalidate its process birth identity and
guest membership before acting and take a fresh pressure sample before
choosing again.

The policy does not write cgroup files, prefault or lock pages, or act on a
reclaim decision. Those operations belong to the supervisor and bootstrap. The
crate is standalone, and the no-swap and wiring behavior has fixture coverage
only. Run `cargo test --offline` in this directory.
