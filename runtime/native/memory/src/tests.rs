// SPDX-License-Identifier: MIT

use super::*;

const GIB: u64 = 1 << 30;
const PAGE: u64 = 4096;
const HOST: &str = "MemTotal:       12582912 kB\nMemFree:         1048576 kB\nMemAvailable:    8388608 kB\nSwapFree:        4194304 kB\n";
const EVENTS_EMPTY: &str = "populated 0\nfrozen 0\n";

fn request() -> Request {
    Request {
        page_size: PAGE,
        requested_max: 8 * GIB,
        minimum_high: GIB,
        recovery_reserve: 2 * GIB,
        working_set: GIB,
        wired_bytes: GIB / 4,
        pressure_margin: GIB / 2,
    }
}

fn evidence(ancestors: &[Ancestor]) -> Evidence<'_> {
    Evidence {
        host: HostAvailable::parse_meminfo(HOST).unwrap(),
        complete_ancestors: Some(ancestors),
        memory_enabled_for_child: true,
        swap_accounting: true,
    }
}

#[test]
fn host_meminfo_uses_unique_available_ram_and_ignores_swap() {
    assert_eq!(HostAvailable::parse_meminfo(HOST), Ok(HostAvailable(8 * GIB)));
    for invalid in [
        "MemTotal: 8 kB\nMemFree: 4 kB\nSwapFree: 100 kB\n",
        "MemTotal: 8 kB\nMemAvailable: 9 kB\n",
        "MemTotal: 8 kB\nMemAvailable: 4 kB\nMemAvailable: 4 kB\n",
        "MemTotal: 8 kB\nMemAvailable: 4\n",
    ] {
        assert_eq!(HostAvailable::parse_meminfo(invalid), Err(Error::AmbiguousAvailability), "{invalid}");
    }
    assert_eq!(
        HostAvailable::parse_meminfo("MemTotal: 18446744073709551615 kB\nMemAvailable: 1 kB\n"),
        Err(Error::InvalidValue)
    );
}

#[test]
fn budget_retains_the_reserve_and_rounds_down_to_a_page() {
    let host = HostAvailable::parse_meminfo("MemTotal: 12582912 kB\nMemAvailable: 8388611 kB\n").unwrap();
    let plan = plan(request(), Evidence { host, ..evidence(&[]) }).unwrap();
    assert_eq!(plan.memory_min(), GIB);
    assert_eq!(plan.memory_high(), 5 * GIB + GIB / 2);
    assert_eq!(plan.memory_max(), 6 * GIB);
    assert_eq!(plan.swap_max(), 0);
}

#[test]
fn most_restrictive_ancestor_high_or_max_bounds_the_budget() {
    let high = Ancestor::parse("1073741824\n", "6442450944\n", "max\n").unwrap();
    let max = Ancestor::parse("2147483648\n", "max\n", "7516192768\n").unwrap();
    for ancestors in [&[high][..], &[max], &[high, max]] {
        let plan = plan(request(), evidence(ancestors)).unwrap();
        assert_eq!(plan.memory_max(), 3 * GIB);
        assert_eq!(plan.memory_high(), 2 * GIB + GIB / 2);
    }
}

#[test]
fn admission_refuses_insufficient_capacity_and_missing_controller_evidence() {
    let over_high = Ancestor::parse("1073741825\n", "1073741824\n", "max\n").unwrap();
    assert_eq!(plan(request(), evidence(&[over_high])), Err(Error::InsufficientHeadroom));
    let request_with_large_working_set = Request { working_set: 6 * GIB, ..request() };
    assert_eq!(plan(request_with_large_working_set, evidence(&[])), Err(Error::InsufficientHeadroom));
    for evidence in [
        Evidence { swap_accounting: false, ..evidence(&[]) },
        Evidence { memory_enabled_for_child: false, ..evidence(&[]) },
    ] {
        assert_eq!(plan(request(), evidence), Err(Error::MissingController));
    }
    assert_eq!(
        plan(request(), Evidence { complete_ancestors: None, ..evidence(&[]) }),
        Err(Error::MissingAncestorSnapshot)
    );
}

#[test]
fn admission_refuses_impossible_lock_targets_and_unaligned_values() {
    for invalid in [
        Request { page_size: 0, ..request() },
        Request { recovery_reserve: 2 * GIB + 1, ..request() },
        Request { wired_bytes: PAGE + 1, ..request() },
        Request { wired_bytes: GIB + PAGE, ..request() },
    ] {
        assert_eq!(plan(invalid, evidence(&[])), Err(Error::InvalidValue));
    }
}

fn readback() -> ChildReadback<'static> {
    ChildReadback {
        memory_min: "1073741824\n",
        memory_high: "5905580032\n",
        memory_max: "6442450944\n",
        memory_current: "0\n",
        memory_swap_max: "0\n",
        memory_swap_current: "0\n",
        cgroup_events: EVENTS_EMPTY,
    }
}

#[test]
fn admission_verifies_child_controls_and_empty_state() {
    let plan = plan(request(), evidence(&[])).unwrap();
    assert_eq!(plan.validate_empty_child(readback()), Ok(()));
    for mismatch in [
        ChildReadback { memory_swap_max: "max\n", ..readback() },
        ChildReadback { memory_swap_current: "4096\n", ..readback() },
        ChildReadback { memory_min: "0\n", ..readback() },
        ChildReadback { memory_high: "max\n", ..readback() },
        ChildReadback { memory_max: "max\n", ..readback() },
    ] {
        assert_eq!(plan.validate_empty_child(mismatch), Err(Error::ReadbackMismatch));
    }
    for occupied in [
        ChildReadback { cgroup_events: "populated 1\nfrozen 0\n", ..readback() },
        ChildReadback { memory_current: "4096\n", ..readback() },
    ] {
        assert_eq!(plan.validate_empty_child(occupied), Err(Error::ChildNotEmpty));
    }
    for cgroup_events in ["frozen 0\n", "populated 0\npopulated 1\n", "populated 0 garbage\n"] {
        assert_eq!(plan.validate_empty_child(ChildReadback { cgroup_events, ..readback() }), Err(Error::InvalidValue));
    }
}

#[test]
fn bootstrap_must_establish_the_entire_wired_set() {
    let request = request();
    let plan = plan(request, evidence(&[])).unwrap();
    assert_eq!(plan.wired_bytes(), request.wired_bytes);
    assert_eq!(plan.validate_wired_set(request.wired_bytes), Ok(()));
    assert_eq!(plan.validate_wired_set(request.wired_bytes - PAGE), Err(Error::WiredSetIncomplete));
    assert_eq!(plan.validate_wired_set(request.wired_bytes + PAGE), Err(Error::WiredSetIncomplete));
}

fn candidate(pid: u32, kind: TaskKind, private_bytes: u64) -> Candidate {
    Candidate { id: TaskId { pid, start_ticks: 100 }, kind, in_guest: true, protected: false, private_bytes }
}

#[test]
fn pressure_requests_return_when_the_host_reserve_or_no_swap_rule_is_breached() {
    let plan = plan(request(), evidence(&[])).unwrap();
    let host = HostAvailable(request().recovery_reserve);
    assert_eq!(pressure(plan, plan.min, 0, host, &[]), Decision::WithinBudget);
    assert_eq!(pressure(plan, plan.min, 1, host, &[]), Decision::ReturnToHost);
    assert_eq!(pressure(plan, plan.min, 0, HostAvailable(host.0 - 1), &[]), Decision::ReturnToHost);
    assert_eq!(pressure(plan, plan.max, 0, host, &[]), Decision::ReturnToHost);
}

#[test]
fn pressure_prefers_suspended_apps_and_excludes_host_or_protected_tasks() {
    let plan = plan(request(), evidence(&[])).unwrap();
    let host = evidence(&[]).host;
    let a = candidate(41, TaskKind::Suspended, 2 * PAGE);
    let b = candidate(40, TaskKind::Suspended, 2 * PAGE);
    let small = candidate(30, TaskKind::Suspended, PAGE);
    let background = candidate(42, TaskKind::Background, 100 * PAGE);
    let excluded = [
        candidate(43, TaskKind::Foreground, GIB),
        candidate(44, TaskKind::Critical, GIB),
        candidate(45, TaskKind::Recovery, GIB),
        candidate(46, TaskKind::Unknown, GIB),
        Candidate { protected: true, ..candidate(47, TaskKind::Suspended, GIB) },
        Candidate { in_guest: false, ..candidate(48, TaskKind::Suspended, GIB) },
        candidate(1, TaskKind::Suspended, GIB),
        candidate(49, TaskKind::Suspended, 0),
        Candidate { id: TaskId { pid: 50, start_ticks: 0 }, ..candidate(50, TaskKind::Suspended, GIB) },
    ];
    assert_eq!(pressure(plan, plan.high, 0, host, &excluded), Decision::NoEligibleVictim);
    assert_eq!(pressure(plan, plan.high, 0, host, &[a, b, small, background]), Decision::ReclaimOne(b.id));
    assert_eq!(pressure(plan, plan.high - 1, 0, host, &[a]), Decision::WithinBudget);
}
