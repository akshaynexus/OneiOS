// SPDX-License-Identifier: MIT
//! Host-testable validation and ownership bookkeeping for a future native display backend.
//! No driver access, DMA-BUF imports, fence polling, or presentation happens here.

#![forbid(unsafe_code)]

/// Bytes of a DRM FourCC in little-endian order.
pub const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
pub const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
pub const MOD_LINEAR: u64 = 0;

/// Packed, single-plane buffer layout proposed by a future trusted import adapter.
/// The allocation size must come from that adapter, not an unverified guest claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Descriptor {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub pitch: u32,
    pub offset: u64,
    pub allocation_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    Dimensions,
    Format,
    Modifier,
    Pitch,
    Offset,
    Overflow,
    AllocationTooSmall,
}

impl Descriptor {
    /// Exclusive end of the visible span; padding after the last row need not be present.
    /// This checks a layout subset, not support by a particular plane or device.
    pub fn visible_end(self) -> Result<u64, LayoutError> {
        if self.width == 0 || self.height == 0 {
            return Err(LayoutError::Dimensions);
        }
        if !matches!(self.fourcc, XRGB8888 | ARGB8888) {
            return Err(LayoutError::Format);
        }
        // Unknown, implicit, and compressed layouts need a separate capability check and layout path.
        if self.modifier != MOD_LINEAR {
            return Err(LayoutError::Modifier);
        }
        let row = self.width.checked_mul(4).ok_or(LayoutError::Overflow)?;
        if self.pitch < row || self.pitch % 4 != 0 {
            return Err(LayoutError::Pitch);
        }
        // KMS framebuffer descriptors carry the plane offset in a 32-bit field.
        if self.offset > u64::from(u32::MAX) || self.offset % 4 != 0 {
            return Err(LayoutError::Offset);
        }
        let end = self
            .offset
            .checked_add(u64::from(self.height - 1) * u64::from(self.pitch))
            .and_then(|n| n.checked_add(u64::from(row)))
            .ok_or(LayoutError::Overflow)?;
        if end > self.allocation_bytes {
            return Err(LayoutError::AllocationTooSmall);
        }
        Ok(end)
    }
}

/// Evidence checked by the caller. Only a positive signal is sufficient for presentation.
/// Pending, errored and unavailable fences cannot authorize reuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceStatus {
    Signaled,
    Pending,
    Failed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    InFlight,
    AcquireNotReady(FenceStatus),
    TicketsExhausted,
}

pub struct Submission<B> {
    ticket: Ticket,
    buffer: B,
}

/// Conservative one-commit-at-a-time ownership. `B` should own the imported resources and should
/// not be recreated as a second live owner of the same underlying buffer without producer coordination.
pub struct Scanout<B> {
    active: Option<B>,
    pending: Option<Submission<B>>,
    sequence: u64,
}

impl<B> Default for Scanout<B> {
    fn default() -> Self {
        Self { active: None, pending: None, sequence: 0 }
    }
}

impl<B> Scanout<B> {
    /// Reserve ownership before asking the device to commit. An error gives ownership back.
    pub fn queue(&mut self, buffer: B, acquire: FenceStatus) -> Result<Ticket, (QueueError, B)> {
        if self.pending.is_some() {
            return Err((QueueError::InFlight, buffer));
        }
        if acquire != FenceStatus::Signaled {
            return Err((QueueError::AcquireNotReady(acquire), buffer));
        }
        let Some(num) = self.sequence.checked_add(1) else {
            return Err((QueueError::TicketsExhausted, buffer));
        };
        self.sequence = num;
        let ticket = Ticket(num);
        self.pending = Some(Submission { ticket, buffer });
        Ok(ticket)
    }

    /// Returns the proposed buffer only after the caller has proof the commit was not queued.
    /// An ambiguous error must not be reported through this method.
    pub fn definitely_rejected(&mut self, ticket: Ticket) -> Option<B> {
        self.take_pending(ticket)
    }

    /// Completion of this specific commit installs the pending buffer as active. Only the *previous*
    /// active buffer may be returned at this point. Other ticket IDs or statuses change nothing.
    pub fn complete(&mut self, ticket: Ticket, release: FenceStatus) -> Option<B> {
        if release != FenceStatus::Signaled {
            return None;
        }
        let buffer = self.take_pending(ticket)?;
        self.active.replace(buffer)
    }

    /// Returns the last active buffer once the caller proves the output is no longer reading it.
    /// An outstanding commit must be settled separately before disabling the output.
    pub fn confirmed_disabled(&mut self) -> Option<B> {
        if self.pending.is_some() {
            return None;
        }
        self.active.take()
    }

    pub fn active(&self) -> Option<&B> {
        self.active.as_ref()
    }

    pub fn pending_ticket(&self) -> Option<Ticket> {
        self.pending.as_ref().map(|pending| pending.ticket)
    }

    fn take_pending(&mut self, ticket: Ticket) -> Option<B> {
        if self.pending_ticket() != Some(ticket) {
            return None;
        }
        self.pending.take().map(|pending| pending.buffer)
    }
}
