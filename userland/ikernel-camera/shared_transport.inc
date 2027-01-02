// SPDX-License-Identifier: GPL-3.0-or-later
// Shared camera transport V2. One preview arena plus optional high-resolution still arena; no
// reinterpretation of legacy records. The producer owns slots until released,
// the guest copies into its normal Fig pools before it returns a slot.
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

enum {
  OneIOSSharedOptIn = 7,    // exact preview header size, not a capability claim
  OneIOSSharedPhotoOptIn = 12, // after marker 7, outside logical zoom digits
  OneIOSSharedRequiredOptIn = 15, // S26U: all processed NV12 must use the negotiated arena
  OneIOSSharedOffer = 4,
  OneIOSSharedFrame = 5,
  OneIOSSharedStill = 6,
  OneIOSHighresOffer = 16,
  OneIOSHighresStill = 17,
  OneIOSPhoto24Failed = 18, // terminal, complete record boundary; never an image
  OneIOSHighresPhoto = 0x29,
  OneIOSSharedReady = 0x26,
  OneIOSSharedRelease = 0x27,
  // The largest packed wire surface is bounded by the helper camera ABI.
  // Swapping axes is legal; e.g. the front camera may publish portrait frames.
  OneIOSSharedLongEdge = 4096,
  OneIOSSharedShortEdge = 3072,
  OneIOSSharedSlots = 4,
  OneIOSSharedMaxSlotBytes = OneIOSSharedLongEdge * OneIOSSharedShortEdge * 3 / 2,
  OneIOSSharedOfferBytes = 16,
  OneIOSSharedLeaseBytes = 20,
  OneIOSSharedFrameBytes = 28,
};

struct OneIOSSharedArena {
  uint8_t *data;
  uint64_t epoch;
  uint64_t lastSeq;
  size_t slotBytes;
  unsigned slots;
};

static uint32_t oneios_shared_u32(const uint8_t *p) {
  return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static uint64_t oneios_shared_u64(const uint8_t *p) {
  return oneios_shared_u32(p) | (uint64_t)oneios_shared_u32(p + 4) << 32;
}

// A terminal Photo24 failure before the ordinary 16-byte geometry header.
// Any short, malformed, 50MP or non-Photo response is NOT fallback evidence.
static bool oneios_photo24_failure_header(const void *data, size_t length) {
  if (!data || length!=16) return false;
  const uint8_t *p=data;
  return !oneios_shared_u64(p) && oneios_shared_u32(p+8)==0x46343250u &&
         oneios_shared_u32(p+12)==1u; // P24F, version 1
}

static bool oneios_photo24_failure_record(uint8_t tag, uint8_t code, int pendingApplied, int stillRole, int arenaFd) {
  return tag==OneIOSPhoto24Failed && code==1 && pendingApplied<0 && stillRole<0 && arenaFd<0;
}

// Full native group intent is independent of current HAL/mux readiness.
static bool oneios_photo24_required(bool qualified, bool movie, bool front, bool wideOwner,
                                   bool standby, bool fullGroup) {
  return qualified && !movie && !front && wideOwner && !standby && fullGroup;
}
static bool oneios_photo24_default_provision(bool mandatory, bool canonical, bool stillBound, bool hasEvidence) {
  return mandatory && canonical && !stillBound && !hasEvidence;
}
static bool oneios_photo24_binding_failure(bool explicit24, bool pool24, bool explicit50, bool incompatible) {
  return (explicit24 || pool24) && !explicit50 && incompatible;
}
static bool oneios_photo24_promotion_allowed(bool mandatoryGroup, bool running, uint8_t hires, bool fallback) {
  return !mandatoryGroup || !running || hires || fallback;
}

// Per-stream, single-use permit. A fresh Start increments generation; Fig
// may issue one explicit Stop during graph rebind. No previous shutter is replayed.
struct OneIOSPhoto24Fallback {
  uint64_t failedAt, failedSession, failedRevision;
  float groupBase;
  uint8_t ownerRole;
};
static void oneios_photo24_note_failure(struct OneIOSPhoto24Fallback *p, uint64_t now,
                                       uint64_t session, uint64_t revision, float groupBase, uint8_t ownerRole) {
  *p = (struct OneIOSPhoto24Fallback){now,session,revision,groupBase,ownerRole};
}
static bool oneios_photo24_take_fallback(struct OneIOSPhoto24Fallback *p,
    uint64_t now, uint64_t session, uint64_t revision, float groupBase, uint8_t ownerRole, bool exactNative12) {
  if (!p->failedAt || now<p->failedAt || now-p->failedAt>UINT64_C(10000000000) ||
      session<=p->failedSession || session-p->failedSession>2 || revision<=p->failedRevision ||
      groupBase!=p->groupBase || ownerRole!=p->ownerRole || !exactNative12) return false;
  *p=(struct OneIOSPhoto24Fallback){0};
  return true;
}

static size_t oneios_request_shared(uint8_t *opts, size_t n, size_t capacity,
                                    bool nativeStart) {
  // Native requests commit atomically with byte 6 last; do not invent a
  // commit for legacy requests (a SelectRole payload can end in a small integer).
  if (!n || n >= capacity || (nativeStart && opts[n - 1] != 6)) return n;
  if (nativeStart) opts[n - 1] = OneIOSSharedOptIn;
  opts[n++] = nativeStart ? 6 : OneIOSSharedOptIn;
  return n;
}

// Called only after a complete atomic marker7 startup; maintain READY last.
static size_t oneios_require_shared(uint8_t *opts, size_t n, size_t cap,
                                    bool native, bool offered) {
  if (!native || !offered || !n || n >= cap || opts[n-1] != 6) return 0;
  opts[n-1] = OneIOSSharedRequiredOptIn;
  opts[n++] = 6;
  return n;
}

// Only the exact proven Wide Photo tuples may be selected. Code and geometry
// are local facts; a host offer cannot broaden the mapping cap.
static uint8_t oneios_highres_photo_code(uint32_t w, uint32_t h) {
  if (w == 5712 && h == 4284) return 1;
  if (w == 8160 && h == 6120) return 2;
  return 0;
}
// Apple's exact 48MP native geometry differs from the qualified HAL source.
static uint8_t oneios_highres_native_code(uint32_t w, uint32_t h) {
  if (w == 5712 && h == 4284) return 1;
  if (w == 8064 && h == 6048) return 2;
  return 0;
}
static bool oneios_highres_shutter_geometry_ready(uint8_t code, bool bound, uint32_t w, uint32_t h) {
  return bound && code && oneios_highres_native_code(w,h)==code;
}
static size_t oneios_highres_slot_bytes(uint32_t w, uint32_t h) {
  return oneios_highres_photo_code(w,h) ? (size_t)w * h * 3 / 2 : 0;
}
static size_t oneios_request_highres_photo(uint8_t *opts, size_t n, size_t cap, uint8_t code) {
  if (!n || n > cap || cap-n < 3 || opts[n-1] != 6 || code < 1 || code > 2) return 0;
  opts[n-1] = OneIOSHighresPhoto;
  opts[n++] = 1;
  opts[n++] = code;
  opts[n++] = 6;
  return n;
}

// Called under the StreamState lock. A highres request remains exclusive
// until the copied Fig delivery returns, even after its host lease is free.
static bool oneios_highres_capture_ready(unsigned pending, bool delivering) {
  return !pending && !delivering;
}
// Fig may install the next row's exact pool before it selects FormatIndex.
// Accept it as a pending binding, never as permission to change the active
// transport. The old source's shutter stays closed on geometry mismatch.
static int oneios_highres_pending_format(bool selected48, uint8_t next, uint8_t mask,
                                         unsigned pending, bool delivering, bool wide, uint16_t milli) {
  if (!next || next==(selected48?2:1)) return 0;
  if (next>2 || !(mask & (1u<<(next-1))) || !oneios_highres_capture_ready(pending,delivering) ||
      (next==2 && (!wide || milli!=1000))) return -1;
  return 1;
}
// Only a bound, qualified change of highres mode may replace the immutable arena.
// 0: no change, 1: restart, -1: refuse while busy or outside Wide1x for 48MP.
static int oneios_highres_rebind(uint8_t current, bool fallback12, uint8_t next, uint8_t mask,
                                 unsigned pending, bool delivering, bool wide, uint16_t milli) {
  // Only an authorized live 12MP fallback may return to an actual highres
  // binding within this row; an ordinary standalone 12MP source is unchanged.
  if ((current!=1 && current!=2 && !(current==0 && fallback12)) ||
      !next || next>2 || current==next) return 0;
  if (!(mask & (1u<<(next-1))) || !oneios_highres_capture_ready(pending,delivering) ||
      (next==2 && (!wide || milli!=1000))) return -1;
  return 1;
}
// A failed explicit 48MP binding must not silently permit the old 24MP pool.
// Only a fresh explicit native binding can clear this shutter guard.
static bool oneios_photo48_rebind_blocked(bool blocked, bool stillUpdate, bool claimed48,
                                          uint8_t bound, bool accepted48) {
  if (!stillUpdate) return blocked;
  if (claimed48 || bound==2) return !accepted48;
  return bound==1 ? false : blocked;
}
static bool oneios_highres_take_delivery(unsigned *pending, bool *delivering) {
  if (*pending!=1 || *delivering) return false;
  *pending=0; *delivering=true;
  return true;
}
static void oneios_highres_finish_delivery(bool *delivering, uint64_t session, uint64_t owner) {
  if (session==owner) *delivering=false;
}

// RAW16 is a distinct sensor record, never copied NV12 or a V1 fallback.
static bool oneios_required_image_allowed(uint8_t tag, bool mapped,
                                            bool pending, bool rawAllowed) {
  if (tag == 0 || tag == 1) return false;
  if (tag == OneIOSSharedFrame) return mapped;
  if (tag == OneIOSSharedStill || tag == OneIOSHighresStill) return mapped && pending;
  if (tag == 3) return mapped && pending && rawAllowed;
  return true; // the normal metadata/offer parser validates all other tags
}

static size_t oneios_shared_slot_bytes(uint32_t w, uint32_t h) {
  if (w < 2 || h < 2 || ((w | h) & 1) ||
      w > OneIOSSharedLongEdge || h > OneIOSSharedLongEdge ||
      (w > OneIOSSharedShortEdge && h > OneIOSSharedShortEdge)) return 0;
  return (size_t)w * h * 3 / 2;
}

// Receive tag bytes via recvmsg, never read(), because the offer's sole file
// descriptor is attached to exactly that byte. Close all surprising rights.
static bool oneios_shared_read_tag(int socketFd, uint8_t *tag, int *arenaFd) {
  union {
    struct cmsghdr alignment;
    uint8_t bytes[CMSG_SPACE(4 * sizeof(int))];
  } controls;
  struct iovec iov = {.iov_base = tag, .iov_len = 1};
  struct msghdr msg;
  ssize_t n;
  do {
    memset(&msg, 0, sizeof(msg));
    memset(&controls, 0, sizeof(controls));
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    msg.msg_control = controls.bytes;
    msg.msg_controllen = sizeof(controls.bytes);
    n = recvmsg(socketFd, &msg, 0);
  } while (n < 0 && errno == EINTR);
  *arenaFd = -1;
  if (n <= 0) return false;
  bool valid = n == 1 && !(msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC));
  unsigned count = 0;
  for (struct cmsghdr *cmsg = CMSG_FIRSTHDR(&msg); cmsg; cmsg = CMSG_NXTHDR(&msg, cmsg)) {
    const uint8_t *begin = (const uint8_t *)cmsg;
    const uint8_t *end = controls.bytes + (msg.msg_controllen < sizeof(controls.bytes)
        ? msg.msg_controllen : sizeof(controls.bytes));
    if (begin > end || (size_t)(end - begin) < sizeof(*cmsg) ||
        cmsg->cmsg_len < CMSG_LEN(0) || cmsg->cmsg_len > (size_t)(end - begin)) {
      valid = false;
      break;
    }
    size_t bytes = cmsg->cmsg_len - CMSG_LEN(0);
    if (cmsg->cmsg_level != SOL_SOCKET || cmsg->cmsg_type != SCM_RIGHTS) {
      valid = false;
      continue;
    }
    if (bytes % sizeof(int)) valid = false;
    for (size_t offset = 0; offset + sizeof(int) <= bytes; offset += sizeof(int)) {
      int item;
      memcpy(&item, CMSG_DATA(cmsg) + offset, sizeof(item));
      if (count++ == 0) *arenaFd = item;
      else close(item);
    }
  }
  const bool offer = *tag == OneIOSSharedOffer || *tag == OneIOSHighresOffer;
  // The optional paired V3 route was retired. Never interpret its tag or rights as V2.
  if (*tag == 9 || *tag == 10) valid = false;
  if (!valid || (offer ? count != 1 : count != 0)) {
    if (*arenaFd >= 0) close(*arenaFd);
    *arenaFd = -1;
    return false;
  }
  if (*arenaFd >= 0 && fcntl(*arenaFd, F_SETFD, FD_CLOEXEC) != 0) {
    close(*arenaFd);
    *arenaFd = -1;
    return false;
  }
  return true;
}

static void oneios_shared_unmap(struct OneIOSSharedArena *arena) {
  if (arena->epoch) munmap(arena->data, arena->slotBytes * arena->slots);
  memset(arena, 0, sizeof(*arena));
}

// Own fd from read_tag on every path. Require the exact, bounded, read-only
// shared file negotiated by the host; never mmap a socket or writable handle.
enum OneIOSSharedMapResult {
  OneIOSSharedInvalid,
  OneIOSSharedMapped,
  OneIOSSharedUnavailable, // trustworthy offer, but local mmap failed
};

typedef void *(*OneIOSSharedMapFn)(void *, size_t, int, int, int, off_t);

static enum OneIOSSharedMapResult oneios_shared_map_slots(
    struct OneIOSSharedArena *arena, int fd, const uint8_t offer[OneIOSSharedOfferBytes],
    size_t expectedSlotBytes, unsigned slots, size_t maxBytes, OneIOSSharedMapFn map) {
  enum OneIOSSharedMapResult result = OneIOSSharedInvalid;
  uint64_t epoch = oneios_shared_u64(offer);
  struct stat st;
  int flags = fcntl(fd, F_GETFL);
  // expectedSlotBytes is derived locally from the negotiated output
  // dimensions; never size a map or compute a stride from the peer alone.
  if (!arena->epoch && epoch && expectedSlotBytes >= 6 && expectedSlotBytes <= maxBytes &&
      expectedSlotBytes % 6 == 0 && flags >= 0 && (flags & O_ACCMODE) == O_RDONLY &&
      oneios_shared_u32(offer + 8) == expectedSlotBytes && oneios_shared_u32(offer + 12) == slots &&
      fcntl(fd, F_SETFD, FD_CLOEXEC) == 0 && fstat(fd, &st) == 0 && S_ISREG(st.st_mode) &&
      st.st_size == (off_t)(expectedSlotBytes * slots)) {
    size_t arenaBytes = expectedSlotBytes * slots;
    void *mapped = map(NULL, arenaBytes, PROT_READ, MAP_SHARED, fd, 0);
    if (mapped == MAP_FAILED) {
      result = OneIOSSharedUnavailable;
    } else if (!mapped) {
      munmap(mapped, arenaBytes);
      result = OneIOSSharedUnavailable;
    } else {
      arena->data = mapped;
      arena->slotBytes = expectedSlotBytes;
      arena->slots = slots;
      arena->epoch = epoch;
      result = OneIOSSharedMapped;
    }
  }
  if (fd >= 0) close(fd);
  return result;
}

static enum OneIOSSharedMapResult oneios_shared_map_with(
    struct OneIOSSharedArena *arena, int fd, const uint8_t offer[OneIOSSharedOfferBytes],
    size_t expectedSlotBytes, OneIOSSharedMapFn map) {
  return oneios_shared_map_slots(arena, fd, offer, expectedSlotBytes, OneIOSSharedSlots,
                                OneIOSSharedMaxSlotBytes, map);
}
static enum OneIOSSharedMapResult oneios_highres_map(
    struct OneIOSSharedArena *arena, int fd, const uint8_t offer[OneIOSSharedOfferBytes],
    uint32_t width, uint32_t height) {
  size_t expected = oneios_highres_slot_bytes(width,height);
  return oneios_shared_map_slots(arena, fd, offer, expected, 1, expected, mmap);
}
static enum OneIOSSharedMapResult oneios_shared_map(
    struct OneIOSSharedArena *arena, int fd, const uint8_t offer[OneIOSSharedOfferBytes],
    size_t expectedSlotBytes) {
  return oneios_shared_map_with(arena, fd, offer, expectedSlotBytes, mmap);
}

static uint8_t *oneios_shared_frame(struct OneIOSSharedArena *arena,
                                    const uint8_t frame[OneIOSSharedFrameBytes], size_t bytes, int64_t *timestamp) {
  uint64_t epoch = oneios_shared_u64(frame);
  uint64_t seq = oneios_shared_u64(frame + 8);
  uint32_t slot = oneios_shared_u32(frame + 16);
  uint64_t ts = oneios_shared_u64(frame + 20);
  if (!bytes || bytes > arena->slotBytes || !arena->epoch || epoch != arena->epoch || seq <= arena->lastSeq ||
      slot >= arena->slots || !ts || ts > INT64_MAX)
    return NULL;
  __atomic_thread_fence(__ATOMIC_ACQUIRE);
  arena->lastSeq = seq;
  *timestamp = (int64_t)ts;
  // The historical fill API accepts uint8_t * but the source is read-only.
  // No pointer/reference to this region is attached to any Fig output.
  return arena->data + (size_t)slot * arena->slotBytes;
}
