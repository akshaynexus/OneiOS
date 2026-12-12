// SPDX-License-Identifier: MIT
//! Pure admission and pressure policy for a future native guest runtime.
//! This crate reads or mutates no live cgroups and never signals a process.
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidValue,
    AmbiguousAvailability,
    MissingController,
    MissingAncestorSnapshot,
    InsufficientHeadroom,
    ReadbackMismatch,
}

fn bytes(value: &str) -> Result<u64, Error> {
    let value = value.trim();
    if value.is_empty() || !value.as_bytes().iter().all(u8::is_ascii_digit) {
        return Err(Error::InvalidValue);
    }
    value.parse().map_err(|_| Error::InvalidValue)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Limit {
    Max,
    Bytes(u64),
}

impl Limit {
    pub fn parse(value: &str) -> Result<Self, Error> {
        match value.trim() {
            "max" => Ok(Self::Max),
            value => bytes(value).map(Self::Bytes),
        }
    }
}

/// A unique, valid Linux MemTotal/MemAvailable pair, in bytes.
/// MemFree, cached RAM and swap are never used as substitutes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostAvailable(u64);

impl HostAvailable {
    pub fn parse_meminfo(input: &str) -> Result<Self, Error> {
        let mut total = None;
        let mut available = None;
        for line in input.lines() {
            let Some((key, rest)) = line.split_once(':') else { continue };
            let dst = match key {
                "MemTotal" => &mut total,
                "MemAvailable" => &mut available,
                _ => continue,
            };
            let mut fields = rest.split_whitespace();
            let value = fields.next().ok_or(Error::AmbiguousAvailability)?;
            if dst.is_some() || fields.next() != Some("kB") || fields.next().is_some() {
                return Err(Error::AmbiguousAvailability);
            }
            *dst = Some(bytes(value)?.checked_mul(1024).ok_or(Error::InvalidValue)?);
        }
        match (total, available) {
            (Some(total), Some(available)) if total != 0 && available <= total => Ok(Self(available)),
            _ => Err(Error::AmbiguousAvailability),
        }
    }
}

/// One verified cgroup v2 ancestor (excluding the root with no memory files).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ancestor {
    current: u64,
    high: Limit,
    max: Limit,
}

impl Ancestor {
    pub fn parse(current: &str, high: &str, max: &str) -> Result<Self, Error> {
        Ok(Self { current: bytes(current)?, high: Limit::parse(high)?, max: Limit::parse(max)? })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Evidence<'a> {
    pub host: HostAvailable,
    /// None means discovery did not establish a complete hierarchy. An empty
    /// known hierarchy is valid only for a direct child of the cgroup v2 root.
    pub complete_ancestors: Option<&'a [Ancestor]>,
    pub memory_enabled_for_child: bool,
    /// Both memory.swap.max and memory.swap.current are supported and readable.
    pub swap_accounting: bool,
}

/// All sizes must be multiples of the host page size. Use the existing
/// configured recovery reserve; this policy never replaces it with a default.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub page_size: u64,
    pub requested_max: u64,
    pub minimum_high: u64,
    pub recovery_reserve: u64,
    /// Leave this gap between memory.high and memory.max for reclaim.
    pub pressure_margin: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    high: u64,
    max: u64,
}

impl Plan {
    pub fn memory_high(self) -> u64 {
        self.high
    }
    pub fn memory_max(self) -> u64 {
        self.max
    }
    pub fn swap_max(self) -> u64 {
        0
    }

    /// Read back the actual child before starting a guest; an inherited or
    /// raced setting must not silently disable the guard or allow swap.
    pub fn validate_readback(self, high: &str, max: &str, swap_max: &str, swap_current: &str) -> Result<(), Error> {
        if Limit::parse(high)? != Limit::Bytes(self.high)
            || Limit::parse(max)? != Limit::Bytes(self.max)
            || Limit::parse(swap_max)? != Limit::Bytes(self.swap_max())
            || bytes(swap_current)? != 0
        {
            return Err(Error::ReadbackMismatch);
        }
        Ok(())
    }
}

/// Budget an initially empty child from a fresh host and complete ancestor
/// snapshot. The returned values are a ceiling, not an allocation/reservation.
pub fn plan(request: Request, evidence: Evidence<'_>) -> Result<Plan, Error> {
    if !evidence.memory_enabled_for_child || !evidence.swap_accounting {
        return Err(Error::MissingController);
    }
    let ancestors = evidence.complete_ancestors.ok_or(Error::MissingAncestorSnapshot)?;
    let page = request.page_size;
    if !page.is_power_of_two()
        || [request.requested_max, request.minimum_high, request.recovery_reserve, request.pressure_margin]
            .into_iter()
            .any(|value| value == 0 || value % page != 0)
    {
        return Err(Error::InvalidValue);
    }
    let mut capacity = evidence.host.0;
    for ancestor in ancestors {
        for limit in [ancestor.max, ancestor.high] {
            if let Limit::Bytes(limit) = limit {
                let free = limit.checked_sub(ancestor.current).ok_or(Error::InsufficientHeadroom)?;
                capacity = capacity.min(free);
            }
        }
    }
    let budget = capacity.checked_sub(request.recovery_reserve).ok_or(Error::InsufficientHeadroom)?;
    let max = request.requested_max.min(budget - budget % page);
    let high = max.checked_sub(request.pressure_margin).ok_or(Error::InsufficientHeadroom)?;
    if high < request.minimum_high {
        return Err(Error::InsufficientHeadroom);
    }
    Ok(Plan { high, max })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct TaskId {
    pub pid: u32,
    /// Kernel birth identity; the caller must revalidate this before acting.
    pub start_ticks: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum TaskKind {
    /// An unprotected, suspended guest app.
    Suspended,
    /// An unprotected background guest app.
    Background,
    Foreground,
    Critical,
    Recovery,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub id: TaskId,
    pub kind: TaskKind,
    /// True only for a task whose membership was verified in this guest.
    pub in_guest: bool,
    pub protected: bool,
    /// Best-effort estimate of private reclaimable bytes (not total RSS).
    pub private_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    WithinBudget,
    ReclaimOne(TaskId),
    NoEligibleVictim,
    /// Ask the existing recovery owner to return to the host. Never kill
    /// critical/protected/host tasks to make the memory budget appear to fit.
    ReturnToHost,
}

/// Choose at most one victim per fresh pressure observation, preferring
/// suspended apps and then more private bytes. Re-read pressure and confirm
/// identity and membership before execution; this is not an OOM guarantee.
pub fn pressure(plan: Plan, current: u64, recovery_reserve_intact: bool, candidates: &[Candidate]) -> Decision {
    if !recovery_reserve_intact || current >= plan.max {
        return Decision::ReturnToHost;
    }
    if current < plan.high {
        return Decision::WithinBudget;
    }
    candidates
        .iter()
        .filter(|candidate| {
            candidate.in_guest
                && !candidate.protected
                && candidate.id.pid > 1
                && candidate.id.start_ticks != 0
                && candidate.private_bytes != 0
                && matches!(candidate.kind, TaskKind::Suspended | TaskKind::Background)
        })
        .min_by_key(|candidate| (candidate.kind, core::cmp::Reverse(candidate.private_bytes), candidate.id))
        .map(|candidate| Decision::ReclaimOne(candidate.id))
        .unwrap_or(Decision::NoEligibleVictim)
}
