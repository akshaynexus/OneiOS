// SPDX-License-Identifier: GPL-3.0-or-later
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include "shared_transport.inc"

// The released wire ABI is independent of the current provider definitions.
_Static_assert(OneIOSSharedOffer == 4 && OneIOSSharedFrame == 5 && OneIOSSharedStill == 6 &&
               OneIOSSharedReady == 0x26 && OneIOSSharedRelease == 0x27, "wire tags");
_Static_assert(OneIOSSharedSlots == 4 && OneIOSSharedOfferBytes == 16 &&
               OneIOSSharedLeaseBytes == 20 && OneIOSSharedFrameBytes == 28, "wire sizes");

// Minimal provider constants for the same startup builder embedded by
// build_ikernel_guest.rs. Do not parse roles/FPS out of arbitrary raw bytes.
#define ONEIOS_OP_SELECT_ROLE 0x10u
#define ONEIOS_OP_SET_SIZE    0x22u
#define ONEIOS_OP_SET_FPS     0x25u
#define ONEIOS_ROLE_WIDE      1u
#define ONEIOS_ROLE_FRONT     2u
#include "../camera-zoom/startup_options.inc"

static void put32(uint8_t *p, uint32_t v) {
  for (unsigned i = 0; i < 4; ++i) p[i] = (uint8_t)(v >> (i * 8));
}
static void put64(uint8_t *p, uint64_t v) {
  for (unsigned i = 0; i < 8; ++i) p[i] = (uint8_t)(v >> (i * 8));
}

static void send_tag(int socketFd, uint8_t tag, int *fds, size_t count) {
  struct iovec iov = { .iov_base = &tag, .iov_len = 1 };
  union {
    struct cmsghdr align;
    uint8_t bytes[CMSG_SPACE(4 * sizeof(int))];
  } control = {0};
  struct msghdr msg = { .msg_iov = &iov, .msg_iovlen = 1 };
  if (count) {
    assert(count <= 4);
    msg.msg_control = control.bytes;
    msg.msg_controllen = CMSG_SPACE(count * sizeof(int));
    struct cmsghdr *header = CMSG_FIRSTHDR(&msg);
    header->cmsg_len = CMSG_LEN(count * sizeof(int));
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    memcpy(CMSG_DATA(header), fds, count * sizeof(int));
  }
  assert(sendmsg(socketFd, &msg, 0) == 1);
}

static void *reject_mapping(void *address, size_t size, int prot, int flags, int fd, off_t offset) {
  (void)address; (void)size; (void)prot; (void)flags; (void)fd; (void)offset;
  errno = ENOMEM;
  return MAP_FAILED;
}

static void check_startup(void) {
  const struct { int w, h, fps; bool native; } modes[] = {
    {0, 0, 0, false}, {4000, 3000, 0, true},  // Photo, no fixed movie FPS
    {1280, 720, 30, false}, {1280, 720, 120, true},
    {1920, 1080, 24, true}, {1920, 1080, 25, true}, {1920, 1080, 30, true}, {1920, 1080, 60, true},
    {3840, 2160, 24, true}, {3840, 2160, 30, true}, {3840, 2160, 60, true},
  };
  for (uint8_t role = 1; role <= 5; ++role) { // Wide, front, ultra, tele3, tele5
    for (size_t i = 0; i < sizeof(modes)/sizeof(modes[0]); ++i) {
      const int wire[] = {modes[i].w, modes[i].h, modes[i].fps};
      const bool native = oneios_use_profiled_start(true, modes[i].native, false);
      uint8_t original[32] = {0}, opts[32];
      size_t n = oneios_initial_options(original, native, role, wire);
      memcpy(opts, original, sizeof(opts));
      assert(oneios_request_shared(opts, n, n, native) == n);
      assert(!memcmp(opts, original, sizeof(opts))); // No partial opt-in with no space.
      size_t used = oneios_request_shared(opts, n, sizeof(opts), native);
      assert(used == n + 1);
      size_t at = native ? n - 1 : n;
      assert(!memcmp(opts, original, at)); // Role/tuple/legacy controls unchanged.
      assert(opts[at++] == 7);
      if (native) { assert(original[n - 1] == 6); assert(opts[at++] == 6); }
      assert(at == used);
      if (native) {
        assert(oneios_require_shared(opts, used, used, true, true) == 0);
        assert(oneios_require_shared(opts, used, sizeof(opts), true, false) == 0);
        assert(oneios_require_shared(opts, used, sizeof(opts), true, true) == used+1);
        assert(opts[used-1] == 15 && opts[used] == 6);
      } else assert(oneios_require_shared(opts, used, sizeof(opts), false, true) == 0);
    }
  }
  for (unsigned mapped=0; mapped<2; ++mapped) for (unsigned pending=0; pending<2; ++pending) {
    assert(!oneios_required_image_allowed(0,mapped,pending,true));
    assert(!oneios_required_image_allowed(1,mapped,pending,true));
    assert(oneios_required_image_allowed(5,mapped,pending,false) == !!mapped);
    assert(oneios_required_image_allowed(6,mapped,pending,false) == !!(mapped && pending));
    assert(oneios_required_image_allowed(3,mapped,pending,true) == !!(mapped && pending));
    assert(!oneios_required_image_allowed(3,mapped,pending,false));
    assert(oneios_required_image_allowed(4,mapped,pending,false));
  }
  uint8_t invalid[5] = {4, 2};
  assert(oneios_request_shared(invalid, 0, sizeof(invalid), true) == 0);
  assert(oneios_request_shared(invalid, 2, sizeof(invalid), true) == 2 && invalid[1] == 2);
}

static void check_mapping(uint32_t w, uint32_t h) {
  const size_t slotBytes = oneios_shared_slot_bytes(w, h);
  assert(slotBytes == (size_t)w * h * 3 / 2);
  const size_t arenaBytes = slotBytes * OneIOSSharedSlots;
  char path[] = "/tmp/oneios-camera-shared-XXXXXX";
  int writable = mkstemp(path);
  assert(writable >= 0 && !ftruncate(writable, (off_t)arenaBytes));
  int ro = open(path, O_RDONLY);
  assert(ro >= 0 && !unlink(path));
  uint8_t *producer = mmap(NULL, arenaBytes, PROT_READ | PROT_WRITE, MAP_SHARED, writable, 0);
  assert(producer != MAP_FAILED);

  int sv[2];
  assert(!socketpair(AF_UNIX, SOCK_STREAM, 0, sv));
  uint8_t tag = 0;
  int fd = -1;
  send_tag(sv[0], 0, NULL, 0);
  assert(oneios_shared_read_tag(sv[1], &tag, &fd) && tag == 0 && fd < 0);
  send_tag(sv[0], OneIOSSharedOffer, NULL, 0);
  assert(!oneios_shared_read_tag(sv[1], &tag, &fd) && fd < 0);
  send_tag(sv[0], OneIOSSharedOffer, (int[]){ro,ro}, 2);
  assert(!oneios_shared_read_tag(sv[1], &tag, &fd) && fd < 0);
  send_tag(sv[0], OneIOSSharedFrame, &ro, 1);
  assert(!oneios_shared_read_tag(sv[1], &tag, &fd) && fd < 0);

  // Removed V3 tags must close any attached descriptor and fail; even a
  // peer that sends them without SCM_RIGHTS must not advance the protocol.
  for (uint8_t retired=9; retired<=10; ++retired) {
    send_tag(sv[0], retired, &ro, 1);
    assert(!oneios_shared_read_tag(sv[1], &tag, &fd) && fd < 0);
    send_tag(sv[0], retired, NULL, 0);
    assert(!oneios_shared_read_tag(sv[1], &tag, &fd) && fd < 0);
  }
  uint8_t offer[OneIOSSharedOfferBytes] = {0};
  put64(offer, 17); put32(offer + 8, (uint32_t)slotBytes); put32(offer + 12, OneIOSSharedSlots);
  struct OneIOSSharedArena arena = {0};
  // Neither the offer nor a file of the wrong size may dictate the stride.
  assert(oneios_shared_map(&arena, dup(writable), offer, slotBytes) == OneIOSSharedInvalid);
  assert(oneios_shared_map(&arena, dup(ro), offer, slotBytes - 6) == OneIOSSharedInvalid);
  put32(offer + 8, (uint32_t)(slotBytes + 6));
  assert(oneios_shared_map(&arena, dup(ro), offer, slotBytes + 6) == OneIOSSharedInvalid);
  put32(offer + 8, (uint32_t)slotBytes);
  put32(offer + 12, 5);
  assert(oneios_shared_map(&arena, dup(ro), offer, slotBytes) == OneIOSSharedInvalid);
  put32(offer + 12, OneIOSSharedSlots);
  int unavailable = dup(ro);
  assert(oneios_shared_map_with(&arena, unavailable, offer, slotBytes, reject_mapping) == OneIOSSharedUnavailable);
  assert(!arena.epoch && !arena.data && fcntl(unavailable, F_GETFL) < 0);
  assert(oneios_shared_map_with(&arena, dup(writable), offer, slotBytes, reject_mapping) == OneIOSSharedInvalid);
  send_tag(sv[0], OneIOSSharedOffer, &ro, 1);
  assert(oneios_shared_read_tag(sv[1], &tag, &fd) && tag == OneIOSSharedOffer && fd >= 0);
  assert(oneios_shared_map(&arena, fd, offer, slotBytes) == OneIOSSharedMapped);
  assert(fcntl(fd, F_GETFL) == -1 && errno == EBADF);
  assert(arena.slotBytes == slotBytes);
  assert(oneios_shared_map(&arena, dup(ro), offer, slotBytes) == OneIOSSharedInvalid); // only one arena/connection

  uint8_t frame[OneIOSSharedFrameBytes] = {0};
  put64(frame, 17); put64(frame + 8, 1); put32(frame + 16, 3); put64(frame + 20, 123456789);
  producer[3 * slotBytes] = 77;
  producer[arenaBytes - 1] = 99;
  int64_t timestamp = 0;
  assert(!oneios_shared_frame(&arena, frame, 0, &timestamp)); // no still opt-in or invalid header
  assert(!oneios_shared_frame(&arena, frame, slotBytes + 6, &timestamp)); // old preview-only offer
  assert(!arena.lastSeq);
  uint8_t *data = oneios_shared_frame(&arena, frame, slotBytes, &timestamp);
  assert(data && timestamp == 123456789 && data[0] == 77 && data[slotBytes - 1] == 99);
  assert(!oneios_shared_frame(&arena, frame, slotBytes, &timestamp)); // duplicate lease denied
  put64(frame + 8, 2);
  put32(frame + 16, 4);
  assert(!oneios_shared_frame(&arena, frame, slotBytes, &timestamp)); // out of arena
  put32(frame + 16, 0); put64(frame, 16);
  assert(!oneios_shared_frame(&arena, frame, slotBytes, &timestamp)); // wrong epoch
  put64(frame, 17); put64(frame + 20, UINT64_MAX);
  assert(!oneios_shared_frame(&arena, frame, slotBytes, &timestamp)); // signed timestamp overflow
  put64(frame + 20, 200);
  producer[0] = 22;
  assert(oneios_shared_frame(&arena, frame, slotBytes, &timestamp)[0] == 22);
  for (uint8_t other = 1; other <= 3; ++other) {
    // Snapshot, lens feedback and RAW use their original record formats.
    send_tag(sv[0], other, NULL, 0);
    assert(oneios_shared_read_tag(sv[1], &tag, &fd) && tag == other && fd < 0);
  }
  oneios_shared_unmap(&arena);
  oneios_shared_unmap(&arena);
  assert(!oneios_shared_frame(&arena, frame, slotBytes, &timestamp));
  munmap(producer, arenaBytes);
  close(ro); close(writable); close(sv[0]); close(sv[1]);
}

static void check_highres(uint32_t w,uint32_t h,uint8_t code) {
  size_t bytes=oneios_highres_slot_bytes(w,h);
  assert(bytes==(size_t)w*h*3/2 && !oneios_shared_slot_bytes(w,h));
  uint8_t startup[12]={4,7,15,6};
  assert(oneios_request_highres_photo(startup,4,6,code)==0);
  assert(oneios_request_highres_photo(startup,4,sizeof(startup),code)==7);
  assert(startup[3]==OneIOSHighresPhoto && startup[4]==1 && startup[5]==code && startup[6]==6);
  char path[]="/tmp/oneios-hires-XXXXXX";
  int wr=mkstemp(path); assert(wr>=0 && ftruncate(wr,(off_t)bytes)==0);
  int ro=open(path,O_RDONLY); assert(ro>=0 && !unlink(path));
  uint8_t sentinel=91;
  assert(pwrite(wr,&sentinel,1,(off_t)bytes-1)==1);
  int sockets[2]; assert(!socketpair(AF_UNIX,SOCK_STREAM,0,sockets));
  uint8_t tag; int fd;
  send_tag(sockets[0],OneIOSHighresOffer,NULL,0);
  assert(!oneios_shared_read_tag(sockets[1],&tag,&fd));
  send_tag(sockets[0],OneIOSHighresStill,&ro,1);
  assert(!oneios_shared_read_tag(sockets[1],&tag,&fd));
  uint8_t offer[16]={0}; put64(offer,101); put32(offer+8,(uint32_t)bytes); put32(offer+12,4);
  struct OneIOSSharedArena still={0};
  assert(oneios_highres_map(&still,dup(ro),offer,w,h)==OneIOSSharedInvalid);
  put32(offer+12,1);
  assert(oneios_shared_map(&still,dup(ro),offer,bytes)==OneIOSSharedInvalid);
  assert(oneios_highres_map(&still,dup(wr),offer,w,h)==OneIOSSharedInvalid);
  assert(oneios_highres_map(&still,dup(ro),offer,h,w)==OneIOSSharedInvalid);
  send_tag(sockets[0],OneIOSHighresOffer,&ro,1);
  assert(oneios_shared_read_tag(sockets[1],&tag,&fd) && tag==OneIOSHighresOffer);
  assert(oneios_highres_map(&still,fd,offer,w,h)==OneIOSSharedMapped);
  assert(still.slots==1 && still.slotBytes==bytes && still.epoch==101);
  uint8_t frame[28]={0}; put64(frame,101); put64(frame+8,1); put32(frame+16,1); put64(frame+20,100);
  int64_t timestamp=0;
  assert(!oneios_shared_frame(&still,frame,bytes,&timestamp));
  put32(frame+16,0); put64(frame,102);
  assert(!oneios_shared_frame(&still,frame,bytes,&timestamp));
  put64(frame,101);
  assert(oneios_shared_frame(&still,frame,bytes,&timestamp)[bytes-1]==sentinel && timestamp==100);
  assert(!oneios_shared_frame(&still,frame,bytes,&timestamp));
  oneios_shared_unmap(&still);
  close(ro);close(wr);close(sockets[0]);close(sockets[1]);
}

static void check_photo24_fallback(void) {
  assert(oneios_photo24_required(true,false,false,true,false,true)); // full master, no mux yet
  assert(!oneios_photo24_required(true,false,false,true,false,false)); // canonical row alone is not group intent
  assert(!oneios_photo24_required(false,false,false,true,false,true)); // unqualified device
  assert(!oneios_photo24_required(true,true,false,true,false,true)); // Video
  assert(!oneios_photo24_required(true,false,true,true,false,true)); // Front
  assert(!oneios_photo24_required(true,false,false,false,false,true)); // nonmaster
  assert(!oneios_photo24_required(true,false,false,true,true,true)); // standby
  assert(oneios_photo24_default_provision(true,true,false,false)); // group preview-only
  assert(!oneios_photo24_default_provision(true,true,true,false)); // actual still binding
  assert(!oneios_photo24_default_provision(true,true,false,true)); // explicit 12 or malformed config
  assert(!oneios_photo24_default_provision(false,true,false,false)); // standalone preview-only
  assert(!oneios_photo24_default_provision(true,false,false,false)); // stale/missing canonical marker
  assert(!oneios_highres_shutter_geometry_ready(1,false,5712,4284)); // unbound provision/invalid NV12
  assert(!oneios_highres_shutter_geometry_ready(2,false,8064,6048));
  assert(oneios_highres_shutter_geometry_ready(1,true,5712,4284));
  assert(oneios_highres_shutter_geometry_ready(2,true,8064,6048));
  assert(!oneios_highres_shutter_geometry_ready(2,true,8160,6120)); // HAL source is not Apple native
  assert(oneios_highres_photo_code(8160,6120)==2 && oneios_highres_native_code(8160,6120)==0);
  assert(oneios_highres_photo_code(8064,6048)==0 && oneios_highres_native_code(8064,6048)==2);
  assert(!oneios_highres_shutter_geometry_ready(1,true,4000,3000));
  assert(!oneios_highres_shutter_geometry_ready(1,true,8160,6120));
  assert(!oneios_highres_shutter_geometry_ready(0,true,4000,3000));
  assert(!oneios_photo24_binding_failure(false,false,false,true)); // initial actual 12 pool is NOT failed24
  assert(oneios_photo24_binding_failure(true,false,false,true)); // explicit 24, incompatible pool
  assert(oneios_photo24_binding_failure(false,true,false,true)); // exact 24 pool, incompatible
  assert(!oneios_photo24_binding_failure(true,true,false,false)); // successful binding
  assert(!oneios_photo24_binding_failure(true,false,true,true)); // explicit50 never gives 12 ticket
  assert(!oneios_photo24_promotion_allowed(true,true,0,false)); // live standalone12 cannot join logical group
  assert(oneios_photo24_promotion_allowed(true,true,1,false));
  assert(oneios_photo24_promotion_allowed(true,true,2,false));
  assert(oneios_photo24_promotion_allowed(true,true,0,true));
  assert(oneios_photo24_promotion_allowed(true,false,0,false));
  assert(oneios_photo24_promotion_allowed(false,true,0,false));
  uint8_t header[16]={0};
  memcpy(header+8,"P24F",4); put32(header+12,1);
  assert(oneios_photo24_failure_header(header,sizeof header));
  assert(!oneios_photo24_failure_header(header,sizeof header-1));
  assert(!oneios_photo24_failure_header(NULL,sizeof header));
  for (size_t i=0;i<sizeof header;++i) {
    header[i]^=1; assert(!oneios_photo24_failure_header(header,sizeof header)); header[i]^=1;
  }
  assert(oneios_photo24_failure_record(18,1,-1,-1,-1));
  assert(!oneios_photo24_failure_record(18,0,-1,-1,-1)); // ordinary12
  assert(!oneios_photo24_failure_record(18,2,-1,-1,-1)); // explicit50
  assert(!oneios_photo24_failure_record(18,1,1000,-1,-1)); // applied sideband incomplete
  assert(!oneios_photo24_failure_record(18,1,-1,1,-1)); // still role sideband incomplete
  assert(!oneios_photo24_failure_record(18,1,-1,-1,2)); // unexpected FD
  assert(!oneios_photo24_failure_record(17,1,-1,-1,-1));
  struct OneIOSPhoto24Fallback p={0};
  assert(!oneios_photo24_take_fallback(&p,100,2,11,2,1,true)); // no failed24
  oneios_photo24_note_failure(&p,100,1,10,2,1);
  assert(!oneios_photo24_take_fallback(&p,101,1,11,2,1,true)); // same session, no teardown
  assert(!oneios_photo24_take_fallback(&p,101,2,11,2,1,false)); // stale/wrong pool not consumed
  assert(!oneios_photo24_take_fallback(&p,101,2,10,2,1,true)); // old graph revision cannot consume

  assert(!oneios_photo24_take_fallback(&p,101,2,11,1,1,true)); // different group
  assert(!oneios_photo24_take_fallback(&p,101,2,11,2,3,true)); // wrong owner
  assert(!oneios_photo24_take_fallback(&p,101,4,11,2,1,true)); // stale generation
  assert(!oneios_photo24_take_fallback(&p,99,2,11,2,1,true)); // invalid clock
  assert(!oneios_photo24_take_fallback(&p,UINT64_C(10000000101),2,11,2,1,true)); // expired
  assert(oneios_photo24_take_fallback(&p,101,2,11,2,1,true));
  assert(!oneios_photo24_take_fallback(&p,102,3,11,2,1,true)); // no replay
  oneios_photo24_note_failure(&p,200,7,10,2,1);
  assert(oneios_photo24_take_fallback(&p,UINT64_C(10000000200),9,11,2,1,true)); // one Stop + rebind
  oneios_photo24_note_failure(&p,0,9,10,2,1);
  assert(!oneios_photo24_take_fallback(&p,100,10,11,2,1,true)); // bad clock cannot grant
}

int main(void) {
  check_startup();
  check_photo24_fallback();
  assert(oneios_photo48_rebind_blocked(false,true,true,2,false));
  assert(oneios_photo48_rebind_blocked(false,true,true,0,false));
  assert(oneios_photo48_rebind_blocked(false,true,false,2,false));
  assert(oneios_photo48_rebind_blocked(true,false,false,1,false));
  assert(oneios_photo48_rebind_blocked(true,true,false,0,false));
  assert(!oneios_photo48_rebind_blocked(true,true,false,1,false));
  assert(!oneios_photo48_rebind_blocked(true,true,true,2,true));
  // An exact pool for another row may arrive before FormatIndex. It must
  // never authorize an arena change or an old-geometry shutter.
  assert(oneios_highres_pending_format(false,2,3,0,false,true,1000)==1);
  assert(oneios_highres_pending_format(true,1,3,0,false,true,1000)==1);
  assert(oneios_highres_pending_format(false,1,3,0,false,true,1000)==0);
  assert(oneios_highres_pending_format(true,2,3,0,false,true,1000)==0);
  assert(oneios_highres_pending_format(false,0,3,0,false,true,1000)==0);
  assert(oneios_highres_pending_format(false,2,1,0,false,true,1000)==-1);
  assert(oneios_highres_pending_format(false,2,3,0,false,true,1100)==-1);
  assert(oneios_highres_pending_format(false,2,3,0,false,false,1000)==-1);
  assert(oneios_highres_pending_format(false,2,3,1,false,true,1000)==-1);
  assert(oneios_highres_pending_format(true,1,3,0,true,true,1000)==-1);
  assert(!oneios_highres_shutter_geometry_ready(1,true,8064,6048));
  assert(!oneios_highres_shutter_geometry_ready(2,true,5712,4284));
  assert(oneios_highres_rebind(1,false,2,3,0,false,true,1000)==1);
  assert(oneios_highres_rebind(2,false,1,3,0,false,true,1000)==1);
  assert(oneios_highres_rebind(1,false,1,3,0,false,true,1000)==0);
  assert(oneios_highres_rebind(1,false,0,3,0,false,true,1000)==0);
  assert(oneios_highres_rebind(0,false,2,3,0,false,true,1000)==0);
  assert(oneios_highres_rebind(1,false,2,1,0,false,true,1000)==-1);
  assert(oneios_highres_rebind(1,false,2,3,1,false,true,1000)==-1);
  assert(oneios_highres_rebind(2,false,1,3,0,true,true,1000)==-1);
  assert(oneios_highres_rebind(1,false,2,3,0,false,true,1100)==-1);
  assert(oneios_highres_rebind(1,false,2,3,0,false,false,1000)==-1);
  // A genuine new native pool may restore 24MP after a permitted 12MP graph.
  assert(oneios_highres_rebind(0,true,1,1,0,false,false,3000)==1);
  assert(oneios_highres_rebind(0,false,1,1,0,false,false,3000)==0);
  assert(oneios_highres_rebind(0,true,0,1,0,false,false,3000)==0); // no exact highres pool
  assert(oneios_highres_rebind(0,true,1,0,0,false,true,1000)==-1);
  assert(oneios_highres_rebind(0,true,1,1,1,false,true,1000)==-1);
  assert(oneios_highres_rebind(0,true,1,1,0,true,true,1000)==-1); // queued fallback still
  assert(oneios_highres_rebind(0,true,2,3,0,false,true,1000)==1); // same explicit 48 constraints
  assert(oneios_highres_rebind(0,true,2,3,0,false,false,1000)==-1);
  assert(oneios_highres_rebind(0,true,2,3,0,false,true,1100)==-1);

  unsigned pending=0; bool delivering=false;
  assert(oneios_highres_capture_ready(pending,delivering));
  pending=1;
  assert(!oneios_highres_capture_ready(pending,delivering));
  assert(oneios_highres_take_delivery(&pending,&delivering) && delivering && !pending);
  assert(!oneios_highres_capture_ready(pending,delivering));
  assert(oneios_highres_rebind(0,true,1,1,pending,delivering,true,1000)==-1);
  assert(!oneios_highres_take_delivery(&pending,&delivering)); // unsolicited second frame
  oneios_highres_finish_delivery(&delivering,12,11); // old session callback
  assert(delivering && !oneios_highres_capture_ready(pending,delivering));
  assert(oneios_highres_rebind(0,true,1,1,pending,delivering,true,1000)==-1);
  oneios_highres_finish_delivery(&delivering,12,12);
  assert(oneios_highres_capture_ready(pending,delivering)); // next shutter
  assert(oneios_highres_rebind(0,true,1,1,pending,delivering,true,1000)==1);

  check_highres(5712,4284,1); check_highres(8160,6120,2);
  assert(!oneios_highres_slot_bytes(8064,6048));
  assert(!oneios_highres_slot_bytes(4000,3000));
  static const uint32_t valid[][2] = {
    {2,2}, {640,480}, {1280,720}, {1920,1080}, {1080,1920},
    {3840,2160}, {4000,3000}, {4096,3072}, {3072,4096},
  };
  for (size_t i = 0; i < sizeof(valid)/sizeof(valid[0]); ++i)
    check_mapping(valid[i][0], valid[i][1]);
  static const uint32_t invalid[][2] = {
    {0,2}, {2,0}, {1279,720}, {1920,1079}, {4098,2}, {2,4098},
    {3200,3200}, {UINT32_MAX-1,UINT32_MAX-1},
  };
  for (size_t i = 0; i < sizeof(invalid)/sizeof(invalid[0]); ++i)
    assert(!oneios_shared_slot_bytes(invalid[i][0], invalid[i][1]));
  puts("guest shared camera startup and wire matrix passed");
  return 0;
}
