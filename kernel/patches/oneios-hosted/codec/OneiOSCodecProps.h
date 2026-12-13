// SPDX-License-Identifier: BSD-2-Clause-Patent
//
// OneiOS's encoder properties of the staged DroidVMVTHost.cpp (edit 13 of the codec archive,
// tools/oneios-tool/crates/oneios-kernel/src/staged/codec_props.rs), in plain C so that the host test
// (tests/test_props.c, run by kernel/tests/host.sh) runs the code the kernel runs:
//   oneios_codec_prop_table  the properties the encoder lists in esup (VTSessionCopySupportedPropertyDictionary) beside
//                            UsingHardwareAcceleratedVideoEncoder: AVAssetWriterInput refuses an output setting whose key
//                            is not in that dictionary (zm187: Instagram's "Compression property AverageBitRate is not
//                            supported for video codec type hvc1")
//   oneios_plist_*           a reader of the binary property lists eset's ,val and emul's ,pro carry (booleans, integers,
//                            reals without floating point, ASCII strings, arrays, dictionaries)
//   oneios_codec_prop_set    one property taken into the session's oneios_codec_props
//   oneios_codec_props_asked what the session asks of the device (virtio-media's V4L2 controls, which xnuhost's encoder
//                            gives MediaCodec): the bit rate and its mode, the frame rate, the key frame interval
// No Apple file, no file of another project.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

// The properties listed, in the table's order.
enum {
    ONEIOS_PROP_AVERAGE_BIT_RATE,        // AverageBitRate: bits a second (the device's V4L2_CID_MPEG_VIDEO_BITRATE)
    ONEIOS_PROP_CONSTANT_BIT_RATE,       // ConstantBitRate: bits a second, the mode CBR
    ONEIOS_PROP_DATA_RATE_LIMITS,        // DataRateLimits: [bytes, seconds, ...]; the tightest pair caps the bit rate
    ONEIOS_PROP_EXPECTED_FRAME_RATE,     // ExpectedFrameRate: frames a second (S_PARM)
    ONEIOS_PROP_MAX_KEY_INTERVAL,        // MaxKeyFrameInterval: frames (V4L2_CID_MPEG_VIDEO_GOP_SIZE); 0: the encoder's
    ONEIOS_PROP_MAX_KEY_DURATION,        // MaxKeyFrameIntervalDuration: seconds; 0: no limit
    ONEIOS_PROP_ALLOW_REORDERING,        // AllowFrameReordering: taken; the phone's encoder is opened without B frames
    ONEIOS_PROP_ALLOW_TEMPORAL,          // AllowTemporalCompression: false is key frames only
    ONEIOS_PROP_PROFILE_LEVEL,           // ProfileLevel: taken and given back; the phone's encoder keeps its own
    ONEIOS_PROP_REAL_TIME,               // RealTime: taken (the phone's encoder always codes in real time)
    ONEIOS_PROP_POWER_EFFICIENCY,        // MaximizePowerEfficiency: taken (a hint)
    ONEIOS_PROP_SPEED_OVER_QUALITY,      // PrioritizeEncodingSpeedOverQuality: taken (a hint)
    ONEIOS_PROP_H264_ENTROPY_MODE,       // H264EntropyMode (H.264 only): taken and given back
    ONEIOS_PROP_COUNT
};

struct oneios_codec_prop {
    const char *name;
    char kind;       // 'n' a number, 'b' a boolean, 'e' an enumeration (a string), 'a' an array
    bool h264_only;
};

static const struct oneios_codec_prop oneios_codec_prop_table[ONEIOS_PROP_COUNT] = {
    {"AverageBitRate", 'n', false},
    {"ConstantBitRate", 'n', false},
    {"DataRateLimits", 'a', false},
    {"ExpectedFrameRate", 'n', false},
    {"MaxKeyFrameInterval", 'n', false},
    {"MaxKeyFrameIntervalDuration", 'n', false},
    {"AllowFrameReordering", 'b', false},
    {"AllowTemporalCompression", 'b', false},
    {"ProfileLevel", 'e', false},
    {"RealTime", 'b', false},
    {"MaximizePowerEfficiency", 'b', false},
    {"PrioritizeEncodingSpeedOverQuality", 'b', false},
    {"H264EntropyMode", 'e', true},
};

// Whether a session of the codec (hevc or H.264) lists property `index`.
static inline bool oneios_codec_prop_listed(int index, bool hevc) {
    return index >= 0 && index < ONEIOS_PROP_COUNT && !(hevc && oneios_codec_prop_table[index].h264_only);
}

// The index of the property `name`, -1 when the codec does not list it.
static inline int oneios_codec_prop_index(const char *name, bool hevc) {
    for (int i = 0; i < ONEIOS_PROP_COUNT; ++i)
        if (!strcmp(name, oneios_codec_prop_table[i].name)) return oneios_codec_prop_listed(i, hevc) ? i : -1;
    return -1;
}

// --- A binary property list ("bplist00") --------------------------------------------------------------------------------------
struct oneios_plist {
    const uint8_t *bytes;
    uint32_t size;                 // without the 32-byte trailer
    uint32_t offset_size, ref_size;
    uint64_t objects, top, table;
};

struct oneios_plist_value {
    char kind;                     // 0: not read; 'b', 'n' (an integer or a real), 's' (ASCII), 'a', 'd'
    int64_t milli;                 // 'b': 0 or 1000; 'n': the number times 1000, rounded, saturated
    const uint8_t *bytes;          // 's': the characters; 'a', 'd': the object references
    uint32_t length;               // 's': characters; 'a': items; 'd': pairs (the keys' references, then the values')
};

static inline uint64_t oneios_plist_be(const uint8_t *p, uint32_t n) {
    uint64_t v = 0;
    for (uint32_t i = 0; i < n; ++i) v = v << 8 | p[i];
    return v;
}

static inline bool oneios_plist_open(struct oneios_plist *pl, const uint8_t *bytes, uint32_t size) {
    if (!bytes || size < 8 + 1 + 1 + 32 || memcmp(bytes, "bplist00", 8)) return false;
    const uint8_t *trailer = bytes + size - 32;
    pl->bytes = bytes;
    pl->size = size - 32;
    pl->offset_size = trailer[6];
    pl->ref_size = trailer[7];
    pl->objects = oneios_plist_be(trailer + 8, 8);
    pl->top = oneios_plist_be(trailer + 16, 8);
    pl->table = oneios_plist_be(trailer + 24, 8);
    if (!pl->offset_size || pl->offset_size > 4 || !pl->ref_size || pl->ref_size > 4) return false;
    if (!pl->objects || pl->objects > pl->size || pl->top >= pl->objects || pl->table > pl->size) return false;
    return pl->objects * pl->offset_size <= pl->size - pl->table;
}

#define ONEIOS_MILLI_MAX INT64_MAX

static inline int64_t oneios_milli_of_int(int64_t v) {
    if (v > ONEIOS_MILLI_MAX / 1000) return ONEIOS_MILLI_MAX;
    if (v < -(ONEIOS_MILLI_MAX / 1000)) return -ONEIOS_MILLI_MAX;
    return v * 1000;
}

// A real's bits (IEEE 754, `bytes` 4 or 8) as thousandths, rounded to nearest, without floating point (the kernel's
// code has none): the mantissa times 1000, shifted by the exponent.
static inline int64_t oneios_milli_of_real(uint64_t bits, uint32_t bytes) {
    const bool negative = bytes == 8 ? bits >> 63 : (bits >> 31) & 1;
    const int exponent_bits = bytes == 8 ? 11 : 8, mantissa_bits = bytes == 8 ? 52 : 23;
    const int raw = (int)((bits >> mantissa_bits) & ((1u << exponent_bits) - 1));
    uint64_t mantissa = bits & ((UINT64_C(1) << mantissa_bits) - 1);
    if (raw == (1 << exponent_bits) - 1) return mantissa ? 0 : negative ? -ONEIOS_MILLI_MAX : ONEIOS_MILLI_MAX;   // NaN: 0
    int shift;                                               // the value is mantissa * 2^shift
    if (raw) { mantissa |= UINT64_C(1) << mantissa_bits; shift = raw - ((1 << (exponent_bits - 1)) - 1) - mantissa_bits; }
    else shift = 1 - ((1 << (exponent_bits - 1)) - 1) - mantissa_bits;
    uint64_t milli = mantissa * 1000;                        // below 2^63: 2^53 * 1000
    if (shift >= 0) {
        if (shift >= 63 || milli > ((uint64_t)ONEIOS_MILLI_MAX >> shift)) milli = (uint64_t)ONEIOS_MILLI_MAX;
        else milli <<= shift;
    } else if (shift <= -64) {
        milli = 0;
    } else {
        const uint64_t half = UINT64_C(1) << (-shift - 1);
        milli = (milli >> -shift) + ((milli & half) ? 1 : 0);
    }
    return negative ? -(int64_t)milli : (int64_t)milli;
}

// The object `index` of the list. False for an object outside the list or of a kind not read (a date, data, a UTF-16
// string, a UID).
static inline bool oneios_plist_object(const struct oneios_plist *pl, uint64_t index, struct oneios_plist_value *v) {
    v->kind = 0;
    v->milli = 0;
    v->bytes = NULL;
    v->length = 0;
    if (index >= pl->objects) return false;
    const uint64_t at = oneios_plist_be(pl->bytes + pl->table + index * pl->offset_size, pl->offset_size);
    if (at < 8 || at >= pl->table) return false;
    const uint8_t marker = pl->bytes[at];
    const uint64_t room = pl->table - at - 1;                // the bytes after the marker, up to the offset table
    const uint8_t *body = pl->bytes + at + 1;
    const uint32_t low = marker & 0x0f;
    switch (marker >> 4) {
    case 0x0:
        if (marker != 0x08 && marker != 0x09) return false;
        v->kind = 'b';
        v->milli = marker == 0x09 ? 1000 : 0;
        return true;
    case 0x1: {
        const uint32_t n = 1u << low;
        if (low > 4 || n > room) return false;
        // 1, 2 and 4 bytes are unsigned, 8 signed, 16 (CFNumber's 128-bit) the low 8 signed
        const uint64_t raw = n == 16 ? oneios_plist_be(body + 8, 8) : oneios_plist_be(body, n);
        v->kind = 'n';
        v->milli = oneios_milli_of_int(n >= 8 ? (int64_t)raw : (int64_t)(raw & UINT64_C(0xffffffff)));
        return true;
    }
    case 0x2: {
        const uint32_t n = 1u << low;
        if ((n != 4 && n != 8) || n > room) return false;
        v->kind = 'n';
        v->milli = oneios_milli_of_real(oneios_plist_be(body, n), n);
        return true;
    }
    case 0x5: case 0xa: case 0xd: {
        uint64_t count = low, header = 0;
        if (low == 0x0f) {
            if (room < 1 || (body[0] & 0xf0) != 0x10 || (body[0] & 0x0f) > 2) return false;
            const uint32_t n = 1u << (body[0] & 0x0f);
            if (room < 1 + n) return false;
            count = oneios_plist_be(body + 1, n);
            header = 1 + n;
        }
        const uint64_t each = (marker >> 4) == 0x5 ? 1 : (marker >> 4) == 0xa ? pl->ref_size : 2 * (uint64_t)pl->ref_size;
        if (count > (room - header) / each) return false;
        v->kind = (marker >> 4) == 0x5 ? 's' : (marker >> 4) == 0xa ? 'a' : 'd';
        v->bytes = body + header;
        v->length = (uint32_t)count;
        return true;
    }
    default:
        return false;
    }
}

// Item `i` of an array, or of a dictionary's references (its keys are 0 to length - 1, its values length to
// 2 * length - 1), as an object index.
static inline uint64_t oneios_plist_ref(const struct oneios_plist *pl, const struct oneios_plist_value *v, uint32_t i) {
    return oneios_plist_be(v->bytes + (uint64_t)i * pl->ref_size, pl->ref_size);
}

// A string object into `out` (NUL-terminated); false when it is no string or does not fit.
static inline bool oneios_plist_string(const struct oneios_plist *pl, uint64_t index, char *out, uint32_t out_size) {
    struct oneios_plist_value v;
    if (!out_size || !oneios_plist_object(pl, index, &v) || v.kind != 's' || v.length >= out_size) return false;
    memcpy(out, v.bytes, v.length);
    out[v.length] = 0;
    return true;
}

// --- A session's properties ---------------------------------------------------------------------------------------------------
struct oneios_codec_props {
    uint32_t set;                              // bit i: property i was set
    int64_t milli[ONEIOS_PROP_COUNT];          // a number's or a boolean's value times 1000
    int64_t limit_bps;                         // DataRateLimits' tightest pair in bits a second; 0: none
    char text[ONEIOS_PROP_COUNT][48];          // an enumeration's value
};

// What the session asks of the device. 0 (gop: -1) is "not asked": the device keeps its own.
struct oneios_codec_asked {
    uint32_t bitrate;                          // bits a second
    uint32_t cbr;                              // 1: constant bit rate
    uint32_t fps;                              // frames a second
    int32_t gop;                               // frames from key frame to key frame; 1: key frames only
};

static inline bool oneios_codec_prop_is_set(const struct oneios_codec_props *p, int index) {
    return (p->set >> index) & 1;
}

static inline int64_t oneios_codec_round(int64_t milli) {
    return milli >= 0 ? milli / 1000 + (milli % 1000 >= 500) : -(-(milli + 1) / 1000 + ((-(milli + 1)) % 1000 >= 499));
}

// One property (its name; its value the object `index` of `pl`) taken into the session's. The property's index; -1 for
// a name the codec does not list or a value of another kind (nothing is kept: the caller still answers the set with 0, as
// before).
static inline int oneios_codec_prop_set(struct oneios_codec_props *p, bool hevc, const char *name,
                                        const struct oneios_plist *pl, uint64_t index) {
    const int i = oneios_codec_prop_index(name, hevc);
    struct oneios_plist_value v;
    if (i < 0 || !oneios_plist_object(pl, index, &v)) return -1;
    switch (oneios_codec_prop_table[i].kind) {
    case 'n':
        if (v.kind != 'n') return -1;
        p->milli[i] = v.milli;
        break;
    case 'b':
        if (v.kind != 'b' && v.kind != 'n') return -1;       // a CFNumber 0 or 1 is taken as CFBooleanGetValue's callers do
        p->milli[i] = v.milli ? 1000 : 0;
        break;
    case 'e':
        if (v.kind != 's' || v.length >= sizeof p->text[i]) return -1;
        memcpy(p->text[i], v.bytes, v.length);
        p->text[i][v.length] = 0;
        break;
    case 'a': {
        // DataRateLimits: pairs of bytes and seconds; the pair with the fewest bits a second. An empty array: no limit.
        if (v.kind != 'a') return -1;
        int64_t tightest = 0;
        for (uint32_t k = 0; k + 1 < v.length; k += 2) {
            struct oneios_plist_value bytes, seconds;
            if (!oneios_plist_object(pl, oneios_plist_ref(pl, &v, k), &bytes) || bytes.kind != 'n' ||
                !oneios_plist_object(pl, oneios_plist_ref(pl, &v, k + 1), &seconds) || seconds.kind != 'n') return -1;
            if (bytes.milli <= 0 || seconds.milli <= 0) continue;
            // bytes * 8 / seconds, both in thousandths: the thousands cancel
            const int64_t bps = bytes.milli > ONEIOS_MILLI_MAX / 8 ? ONEIOS_MILLI_MAX : bytes.milli * 8 / seconds.milli;
            if (bps > 0 && (!tightest || bps < tightest)) tightest = bps;
        }
        p->limit_bps = tightest;
        break;
    }
    default:
        return -1;
    }
    p->set |= 1u << i;
    return i;
}

static inline uint32_t oneios_codec_clamp_u32(int64_t v, uint32_t top) {
    return v <= 0 ? 0 : v > (int64_t)top ? top : (uint32_t)v;
}

// What the properties set so far ask of the device:
//   bitrate  ConstantBitRate (the mode CBR), else AverageBitRate; never above DataRateLimits' tightest pair, which alone
//            is the bit rate when no other is set
//   fps      ExpectedFrameRate, rounded, at most 240
//   gop      MaxKeyFrameInterval (frames; 0 is "the encoder's own"), MaxKeyFrameIntervalDuration (seconds, at the frame
//            rate asked or 30), the smaller when both are set; 1 when AllowTemporalCompression is false
static inline void oneios_codec_props_asked(const struct oneios_codec_props *p, struct oneios_codec_asked *asked) {
    asked->bitrate = 0;
    asked->cbr = 0;
    asked->fps = 0;
    asked->gop = -1;
    const int64_t constant = oneios_codec_prop_is_set(p, ONEIOS_PROP_CONSTANT_BIT_RATE) ?
                                 oneios_codec_round(p->milli[ONEIOS_PROP_CONSTANT_BIT_RATE]) : 0;
    const int64_t average = oneios_codec_prop_is_set(p, ONEIOS_PROP_AVERAGE_BIT_RATE) ?
                                oneios_codec_round(p->milli[ONEIOS_PROP_AVERAGE_BIT_RATE]) : 0;
    int64_t bitrate = constant > 0 ? constant : average > 0 ? average : 0;
    if (constant > 0) asked->cbr = 1;
    if (oneios_codec_prop_is_set(p, ONEIOS_PROP_DATA_RATE_LIMITS) && p->limit_bps > 0 && (!bitrate || bitrate > p->limit_bps))
        bitrate = p->limit_bps;
    asked->bitrate = oneios_codec_clamp_u32(bitrate, 0x7fffffffu);
    if (oneios_codec_prop_is_set(p, ONEIOS_PROP_EXPECTED_FRAME_RATE))
        asked->fps = oneios_codec_clamp_u32(oneios_codec_round(p->milli[ONEIOS_PROP_EXPECTED_FRAME_RATE]), 240);
    int64_t gop = -1;
    if (oneios_codec_prop_is_set(p, ONEIOS_PROP_MAX_KEY_INTERVAL) && p->milli[ONEIOS_PROP_MAX_KEY_INTERVAL] >= 1000)
        gop = oneios_codec_round(p->milli[ONEIOS_PROP_MAX_KEY_INTERVAL]);
    if (oneios_codec_prop_is_set(p, ONEIOS_PROP_MAX_KEY_DURATION) && p->milli[ONEIOS_PROP_MAX_KEY_DURATION] > 0) {
        const int64_t seconds = p->milli[ONEIOS_PROP_MAX_KEY_DURATION];
        const int64_t fps = asked->fps ? asked->fps : 30;
        int64_t frames = seconds > ONEIOS_MILLI_MAX / 1000 ? ONEIOS_MILLI_MAX : (seconds * fps + 500) / 1000;
        if (frames < 1) frames = 1;
        if (gop < 0 || frames < gop) gop = frames;
    }
    if (oneios_codec_prop_is_set(p, ONEIOS_PROP_ALLOW_TEMPORAL) && !p->milli[ONEIOS_PROP_ALLOW_TEMPORAL]) gop = 1;
    if (gop >= 0) asked->gop = (int32_t)oneios_codec_clamp_u32(gop, 0x7fffffffu);
}

// What ecop (VTSessionCopyProperty) answers for a listed property: a number (rounded), a boolean, or a string. What
// was set is given back; what was not is the encoder's own: AllowFrameReordering false (the phone's encoder is opened
// without B frames, whatever was set), AllowTemporalCompression and RealTime true, the numbers 0, ProfileLevel the
// codec's automatic one.
static inline int64_t oneios_codec_prop_number(const struct oneios_codec_props *p, int index) {
    if (index == ONEIOS_PROP_ALLOW_REORDERING) return 0;
    if (!oneios_codec_prop_is_set(p, index))
        return index == ONEIOS_PROP_ALLOW_TEMPORAL || index == ONEIOS_PROP_REAL_TIME ? 1 : 0;
    return oneios_codec_round(p->milli[index]);
}

static inline const char *oneios_codec_prop_text(const struct oneios_codec_props *p, int index, bool hevc) {
    if (oneios_codec_prop_is_set(p, index)) return p->text[index];
    if (index == ONEIOS_PROP_H264_ENTROPY_MODE) return "CABAC";
    return hevc ? "HEVC_Main_AutoLevel" : "H264_High_AutoLevel";
}
