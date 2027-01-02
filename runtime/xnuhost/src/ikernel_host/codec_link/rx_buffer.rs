// SPDX-License-Identifier: MIT
//! Receive one bounded chunk directly into the codec wire buffer. Keep existing
//! packet validation, FIFO dispatch, EOF/error policy, and PTS transport.
use super::{HEADER_LEN, MAX_PAYLOAD};
use std::io;
use std::os::fd::RawFd;

// A maximum-sized packet still fits in one buffer. Dispatch must inspect the
// header and drain complete messages between receives. A coalesced suffix may
// arrive in the same chunk but cannot grow this allocation beyond one max frame.
const LIMIT: usize = HEADER_LEN + MAX_PAYLOAD;
const CHUNK: usize = 64 * 1024;

/// The fd is the existing nonblocking codec socket. On EOF or error no bytes
/// are appended, including EINTR and EAGAIN. Capacity is retained for the next
/// packet, without re-zeroing input bytes or making a stack-buffer copy.
pub(super) fn receive(fd: RawFd, rx: &mut Vec<u8>) -> io::Result<usize> {
    // SAFETY: read initializes exactly its positive return count, bounded by len.
    // It never retains the address. The caller owns rx exclusively.
    unsafe {
        receive_with(rx, |dst, len| {
            let n = libc::read(fd, dst.cast(), len);
            if n < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        })
    }
}

/// # Safety
/// The reader initializes the first n bytes of the supplied spare capacity
/// whenever it returns Ok(n). It must neither access bytes beyond len nor
/// retain the pointer after returning.
unsafe fn receive_with(rx: &mut Vec<u8>, read: impl FnOnce(*mut u8, usize) -> io::Result<usize>) -> io::Result<usize> {
    let old_len = rx.len();
    let available = LIMIT.saturating_sub(old_len).min(CHUNK);
    if available == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "codec receive buffer full"));
    }
    let needed = old_len + available;
    if rx.capacity() < needed {
        // Geometric growth, but clamp to the protocol's maximum message
        // size rather than allowing automatic growth past 32 MiB + header.
        let capacity = rx.capacity().max(CHUNK).saturating_mul(2).min(LIMIT).max(needed);
        rx.try_reserve_exact(capacity - old_len).map_err(|_| io::Error::from_raw_os_error(libc::ENOMEM))?;
    }
    let dst = rx.spare_capacity_mut()[..available].as_mut_ptr().cast::<u8>();
    let n = read(dst, available)?;
    if n > available {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "codec read exceeded receive capacity"));
    }
    // SAFETY: reader initialized these n bytes under the contract above, and
    // both old_len+n and available are bounded by LIMIT and rx.capacity().
    unsafe { rx.set_len(old_len + n) };
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn direct_receive_appends_only_the_initialized_prefix_in_place() {
        let mut rx = Vec::with_capacity(CHUNK + 16);
        rx.extend_from_slice(b"head");
        let base = rx.as_ptr().wrapping_add(rx.len());
        // SAFETY: fixture writes exactly the reported 3 bytes within the provided capacity.
        let n = unsafe {
            receive_with(&mut rx, |dst, len| {
                assert_eq!(dst.cast_const(), base);
                assert_eq!(len, CHUNK);
                std::ptr::copy_nonoverlapping(b"abc".as_ptr(), dst, 3);
                Ok(3)
            })
        }
        .unwrap();
        assert_eq!(n, 3);
        assert_eq!(rx, b"headabc");
    }

    #[test]
    fn errors_and_eof_preserve_buffered_fragment() {
        let mut rx = b"fragment".to_vec();
        for errno in [libc::EINTR, libc::EAGAIN, libc::EIO] {
            // SAFETY: the fixture returns no initialized bytes.
            let error = unsafe { receive_with(&mut rx, |_, _| Err(io::Error::from_raw_os_error(errno))) };
            assert_eq!(error.unwrap_err().raw_os_error(), Some(errno));
            assert_eq!(rx, b"fragment");
        }
        let (mut sender, receiver) = UnixStream::pair().unwrap();
        receiver.set_nonblocking(true).unwrap();
        assert_eq!(receive(receiver.as_raw_fd(), &mut rx).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        sender.write_all(b"tail").unwrap();
        assert_eq!(receive(receiver.as_raw_fd(), &mut rx).unwrap(), 4);
        assert_eq!(rx, b"fragmenttail");
        drop(sender);
        assert_eq!(receive(receiver.as_raw_fd(), &mut rx).unwrap(), 0);
        assert_eq!(rx, b"fragmenttail");
    }

    #[test]
    fn maximum_frame_clamps_input_and_rejects_stalled_full_buffer() {
        let mut rx = vec![0x5a; LIMIT - 3];
        // SAFETY: the fixture initializes exactly 3 bytes.
        let n = unsafe {
            receive_with(&mut rx, |dst, max| {
                assert_eq!(max, 3);
                std::ptr::write_bytes(dst, 0xc4, 3);
                Ok(3)
            })
        }
        .unwrap();
        assert_eq!(n, 3);
        assert_eq!(rx.len(), LIMIT);
        assert_eq!(rx[LIMIT - 4..], [0x5a, 0xc4, 0xc4, 0xc4]);
        assert_eq!(
            // SAFETY: full buffer never calls the fixture.
            unsafe { receive_with(&mut rx, |_, _| panic!("read outside protocol bound")) }.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(rx.len(), LIMIT);
        rx.clear();
        // Dispatch may retain capacity; a fresh valid packet can reuse it.
        assert_eq!(
            // SAFETY: the fixture writes exactly the reported 3 bytes within the provided capacity.
            unsafe {
                receive_with(&mut rx, |dst, _| {
                    std::ptr::copy_nonoverlapping(b"new".as_ptr(), dst, 3);
                    Ok(3)
                })
            }
            .unwrap(),
            3
        );
        assert_eq!(rx, b"new");
    }
}
